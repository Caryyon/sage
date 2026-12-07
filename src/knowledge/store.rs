//! The persistent knowledge store (`knowledge.bin`): documents, chunks, embeddings, and
//! per-memory metadata.
//!
//! # File format (version 2)
//!
//! A store is two files: the **base** `knowledge.bin`, a complete store as of its last
//! compaction, never modified in place; and the **log** `knowledge.log` (see [`log_path_for`]),
//! every change saved since, appended one frame per save. Loading reads the base and replays the
//! log. The full contract, with the 1.0 compatibility promise, is `docs/STORE_FORMAT.md`.
//!
//! ```text
//! knowledge.bin
//! offset  size        field
//! 0       6           magic  b"SAGEKS"
//! 6       4           format_version: u32 LE  (= 2; 1 = SAGE 0.7/0.8, no base_id/base_seq)
//! 10      8           base_id: u64 LE   (names the log of this base; fresh on every rewrite; 0 = no log)
//! 18      8           base_seq: u64 LE  (sequence number of the last change in the base)
//! 26      8           meta_len: u64 LE
//! 34      meta_len    bincode(StoreHeader, sources, chunks)   [bincode DefaultOptions: varint]
//! …       8           n_floats: u64 LE  (= chunks × dim)
//! …       4·n_floats  embeddings, f32 LE, row-major, one L2-normalised row per chunk
//! …       8           checksum: u64 LE over every preceding byte (see `Checksum`)
//!
//! knowledge.log
//! 0       40          header: b"SAGEKLOG", log_version u32 (= 1), flags u32, base_id u64,
//!                     base_seq u64, checksum u64 of the 32 bytes before it
//! …                   frames: b"SGLF", flags u32, seq u64 (= previous + 1, starting at
//!                     base_seq + 1), payload_len u64, payload (one save's records, each
//!                     bincode(LogOp)), checksum u64 of the frame's bytes before it
//! ```
//!
//! Embeddings live in one contiguous `Vec<f32>` (row `i` belongs to `chunks()[i]`) so dense
//! retrieval is a straight scan and loading is a bulk read. Lengths are validated against the
//! file size before anything is allocated, and checksums catch bit rot, so a damaged store is
//! always an error — never a silently empty or partial store. A torn tail of the log (a frame
//! cut short by a crash, or one being written) was never committed and is not read; a damaged
//! frame followed by an intact one is an error.
//!
//! Every change to a store goes through one log record (`LogOp`), applied by the same code live
//! and on replay, so the store in memory is exactly what its files replay to.
//!
//! # Writing safely
//!
//! [`KnowledgeStore::save`] appends one frame with the changes since the last load or save and
//! fsyncs it: the commit point. When it can't append (a new store, a format-1 store, a change
//! without a record, or files changed under it by another writer) it rewrites the store:
//! a uniquely named temp file in the same directory, fsync, rename over the base, fsync the
//! directory, delete the old log. [`KnowledgeStore::compact`] does the same on purpose, and
//! `save` does it when the log passes the [`CompactionPolicy`]. A crash at any point leaves
//! the previous or the new store, never a torn one. Concurrent writers are serialised with an
//! advisory lock on the sidecar file `<path>.lock`, which covers base and log:
//!
//! ```no_run
//! # use sage::knowledge::store::{KnowledgeStore, WriteLock};
//! # fn f(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
//! let lock = WriteLock::try_acquire(path)?;   // Err(StoreError::Locked) if another sage is writing
//! let mut store = KnowledgeStore::open(path)?; // load (or `refresh`) *after* locking, so no update is lost
//! // … upsert_document / remove_source …
//! store.save(path)?;
//! drop(lock);                                  // or lock.release()
//! # Ok(()) }
//! ```
//!
//! [`WriteLock::try_acquire`] fails fast with [`StoreError::Locked`] ("another sage process is
//! writing …"); [`WriteLock::acquire`] waits instead. Readers don't lock: a base is replaced
//! only by rename, a reader reads the log up to a frame boundary, and [`KnowledgeStore::open`]
//! starts over if a compaction replaced the base while it read.
//!
//! # Compatibility
//!
//! This build reads formats 1 and 2 (and imports v0.6 `hdc_store.bin`, see
//! [`super::migrate`]) and writes format 2. A format-1 store is rewritten as format 2 by its
//! first save, so SAGE 0.8 refuses it ("upgrade SAGE") rather than reading the base without its
//! log. A change to the layout or a new record kind bumps `format_version` or the log's version.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bincode::Options;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::storelog::{self, HeaderError, LogOp, ScanError, LOG_HEADER_LEN, LOG_VERSION};
use super::types::{Chunk, Document};
use super::vecmath::{dot, l2_normalize};

/// First bytes of every knowledge store file.
pub const MAGIC: [u8; 6] = *b"SAGEKS";
/// The format version this build writes (and the newest it reads).
pub const FORMAT_VERSION: u32 = 2;
/// The oldest format version this build reads.
pub const MIN_FORMAT_VERSION: u32 = 1;

// ── Errors ───────────────────────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub enum StoreError {
    /// The store file does not exist.
    NotFound { path: PathBuf },
    /// An I/O operation failed.
    Io { path: PathBuf, action: &'static str, source: io::Error },
    /// The file isn't a SAGE knowledge store at all (too short, wrong magic bytes).
    NotAStore { path: PathBuf, reason: String },
    /// The file was written by a SAGE with a different store format.
    UnsupportedVersion { path: PathBuf, found: u32, supported: u32 },
    /// The file is a knowledge store but is damaged or inconsistent.
    Corrupt { path: PathBuf, reason: String },
    /// Another process holds the write lock.
    Locked { lock_path: PathBuf },
    /// An embedding has the wrong dimensionality for this store.
    DimMismatch { expected: usize, found: usize },
    /// Bad arguments (e.g. chunk and embedding counts differ, non-finite values).
    InvalidInput(String),
    /// The legacy (pre-v0.7) HDC store couldn't be imported.
    Legacy { path: PathBuf, reason: String },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::NotFound { path } => write!(f, "knowledge store {} does not exist", path.display()),
            StoreError::Io { path, action, source } => write!(f, "could not {action} {}: {source}", path.display()),
            StoreError::NotAStore { path, reason } => {
                write!(f, "{} is not a SAGE knowledge store ({reason})", path.display())
            }
            StoreError::UnsupportedVersion { path, found, supported } if found > supported => write!(
                f,
                "knowledge store {} uses format version {found}, but this SAGE only reads version {supported}; \
                 upgrade SAGE to open it",
                path.display()
            ),
            StoreError::UnsupportedVersion { path, found, supported } => write!(
                f,
                "knowledge store {} uses unsupported format version {found} (this SAGE reads version {supported})",
                path.display()
            ),
            StoreError::Corrupt { path, reason } => write!(
                f,
                "knowledge store {} is damaged ({reason}); it was not modified. Restore a backup or move it \
                 aside and re-learn your documents",
                path.display()
            ),
            StoreError::Locked { lock_path } => write!(
                f,
                "another sage process is writing to the knowledge store (lock {} is held); try again when it \
                 finishes",
                lock_path.display()
            ),
            StoreError::DimMismatch { expected, found } => {
                write!(f, "embedding has {found} dimensions but this knowledge store uses {expected}")
            }
            StoreError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            StoreError::Legacy { path, reason } => {
                write!(f, "could not import legacy store {}: {reason} (the legacy file was not modified)", path.display())
            }
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn io_err<'a>(path: &'a Path, action: &'static str) -> impl FnOnce(io::Error) -> StoreError + 'a {
    move |source| StoreError::Io { path: path.to_path_buf(), action, source }
}

// ── Records ──────────────────────────────────────────────────────────────────────────────────

/// Store-wide header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoreHeader {
    /// Id of the embedder that wrote every embedding (see `crate::embed`).
    pub embedder_id: String,
    pub dim: u32,
    /// Unix seconds.
    pub created_at: u64,
    /// Unix seconds of the last modification.
    pub updated_at: u64,
    /// Next chunk id to hand out. Ids are never reused, even after deletion.
    pub next_id: u64,
}

/// Per-memory metadata: forward-compatible slots for the Memory Cube research track.
/// In v0.7 none of these affect ranking.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryMeta {
    /// Unix seconds when the chunk was stored.
    pub learned_at: u64,
    /// Times an answer used this chunk (bumped only via [`KnowledgeStore::record_access`]).
    pub access_count: u32,
    pub last_accessed: Option<u64>,
    /// `1 − max cosine` to the chunks already stored (other sources) at insert time, in [0, 1]
    /// (negative cosines count as 0). 1.0 when nothing else was stored. `None` = unknown
    /// (e.g. migrated legacy memories).
    pub novelty: Option<f32>,
    pub importance: Option<f32>,
    pub valence: Option<f32>,
    pub arousal: Option<f32>,
}

/// A stored chunk. Its embedding is row `i` of the store's matrix, where `i` is its position
/// in [`KnowledgeStore::chunks`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredChunk {
    pub id: u64,
    /// `Document::source` of the chunk's document.
    pub source: String,
    pub ordinal: u32,
    pub heading_path: Vec<String>,
    pub text: String,
    pub meta: MemoryMeta,
}

/// A stored document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceRecord {
    pub source: String,
    pub title: String,
    pub format: String,
    /// Lowercase hex SHA-256 of the source bytes; empty when unknown (migrated legacy sources).
    pub content_hash: String,
    pub learned_at: u64,
    /// Chunk ids in ordinal order.
    pub chunk_ids: Vec<u64>,
}

/// `SourceRecord::format` of a note (`sage remember`).
pub const NOTE_FORMAT: &str = "note";

/// A note's stored title: `"Note"`, or `"Note (<origin>)"` for a note someone else wrote
/// ("Note (via MCP, written by claude-code)").
pub const NOTE_TITLE: &str = "Note";

/// A note title as SAGE stored it before 0.8.0, with the date it was remembered: "Note from
/// 2026-12-01" or "Note from 2026-12-01 (via MCP, …)". Returns that title without the date
/// ("Note", "Note (via MCP, …)"), or `None` for any other title.
pub fn undated_note_title(title: &str) -> Option<String> {
    let rest = title.strip_prefix("Note from ")?;
    let (date, tail) = rest.split_at_checked(10)?;
    let is_date = date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    (is_date && (tail.is_empty() || tail.starts_with(" ("))).then(|| format!("{NOTE_TITLE}{tail}"))
}

impl SourceRecord {
    pub fn is_note(&self) -> bool {
        self.format == NOTE_FORMAT
    }

    /// A note whose passages were embedded with the date in its title (remembered before 0.8.0
    /// and not re-embedded since): its stored title still carries the date. `sage reindex`
    /// re-embeds it without the date.
    pub fn note_embedded_with_date(&self) -> bool {
        self.is_note() && undated_note_title(&self.title).is_some()
    }

    /// The title that goes in front of the source's passages wherever their text is embedded
    /// or indexed (the lexical index, the reranker's input, `sage reindex`, corrections): the
    /// stored title, except that a note never contributes its date, so that what search finds
    /// doesn't depend on the day something was remembered.
    pub fn index_title(&self) -> std::borrow::Cow<'_, str> {
        match self.is_note().then(|| undated_note_title(&self.title)).flatten() {
            Some(t) => t.into(),
            None => self.title.as_str().into(),
        }
    }

    /// The title shown to people (search hits, `sage sources`, citations): the stored title,
    /// except that a note stored without its date (0.8.0 and later) shows the day it was
    /// remembered, from `learned_at` in local time: "Note from 2026-12-01 (via MCP, …)".
    pub fn display_title(&self) -> std::borrow::Cow<'_, str> {
        if self.is_note() {
            if let Some(tail) = self.title.strip_prefix(NOTE_TITLE).filter(|t| t.is_empty() || t.starts_with(" (")) {
                if let Some(day) = jiff::Timestamp::from_second(self.learned_at as i64).ok() {
                    let day = day.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d");
                    return format!("{NOTE_TITLE} from {day}{tail}").into();
                }
            }
        }
        self.title.as_str().into()
    }
}

/// Summary of a stored document, for listings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SourceInfo {
    pub source: String,
    pub title: String,
    pub format: String,
    pub content_hash: String,
    pub learned_at: u64,
    pub chunks: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StoreStats {
    pub embedder_id: String,
    pub dim: usize,
    pub sources: usize,
    pub chunks: usize,
    pub created_at: u64,
    pub updated_at: u64,
    /// Bytes of chunk text.
    pub text_bytes: usize,
    /// Bytes of embeddings in memory.
    pub embedding_bytes: usize,
    /// Notes whose passages were embedded with their date (remembered before 0.8.0;
    /// [`SourceRecord::note_embedded_with_date`]). `sage reindex` re-embeds them.
    pub notes_embedded_with_date: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpsertOutcome {
    /// A new source.
    Added { added: usize },
    /// The source existed with different content; its old chunks were removed.
    Replaced { removed: usize, added: usize },
    /// The source exists with the same content hash; nothing changed.
    Unchanged,
}

/// Where [`KnowledgeStore::open_or_migrate`] got its store from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Opened an existing `knowledge.bin`.
    Opened,
    /// Imported a legacy `hdc_store.bin` (read-only). Not saved yet: the caller decides.
    Migrated { legacy_path: PathBuf, entries: usize },
}

/// The chunks adjacent to a chunk in its document section.
#[derive(Clone, Copy, Debug, Default)]
pub struct Neighbors<'a> {
    pub prev: Option<&'a StoredChunk>,
    pub next: Option<&'a StoredChunk>,
}

// ── Store ────────────────────────────────────────────────────────────────────────────────────

/// Documents, chunks and their embeddings for one embedder.
#[derive(Clone, Debug)]
pub struct KnowledgeStore {
    header: StoreHeader,
    sources: Vec<SourceRecord>,
    chunks: Vec<StoredChunk>,
    /// `chunks.len() × dim`, row-major, rows L2-normalised.
    embeddings: Vec<f32>,
    source_index: HashMap<String, usize>,
    id_index: HashMap<u64, usize>,
    persist: Persist,
}

#[derive(Serialize)]
struct MetaRef<'a> {
    header: &'a StoreHeader,
    sources: &'a [SourceRecord],
    chunks: &'a [StoredChunk],
}

#[derive(Deserialize)]
struct MetaOwned {
    header: StoreHeader,
    sources: Vec<SourceRecord>,
    chunks: Vec<StoredChunk>,
}

fn bincode_opts() -> bincode::DefaultOptions {
    bincode::DefaultOptions::new()
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl KnowledgeStore {
    /// An empty store for `embedder_id` producing `dim`-dimensional vectors.
    ///
    /// # Panics
    /// If `dim` is 0 or does not fit in `u32`.
    pub fn new(embedder_id: &str, dim: usize) -> Self {
        assert!(dim > 0 && dim <= u32::MAX as usize, "knowledge store dim must be in 1..=u32::MAX, got {dim}");
        let now = now_secs();
        KnowledgeStore {
            header: StoreHeader { embedder_id: embedder_id.to_string(), dim: dim as u32, created_at: now, updated_at: now, next_id: 0 },
            sources: Vec::new(),
            chunks: Vec::new(),
            embeddings: Vec::new(),
            source_index: HashMap::new(),
            id_index: HashMap::new(),
            persist: Persist::default(),
        }
    }

    /// Assemble a store from parts (normalising embeddings), validating consistency.
    pub(crate) fn from_parts(
        header: StoreHeader,
        sources: Vec<SourceRecord>,
        chunks: Vec<StoredChunk>,
        mut embeddings: Vec<f32>,
    ) -> Result<Self, String> {
        let dim = header.dim as usize;
        if dim > 0 {
            embeddings.par_chunks_mut(dim).for_each(|row| {
                l2_normalize(row);
            });
        }
        let mut store = KnowledgeStore {
            header,
            sources,
            chunks,
            embeddings,
            source_index: HashMap::new(),
            id_index: HashMap::new(),
            persist: Persist::default(),
        };
        store.rebuild_indexes();
        store.validate()?;
        Ok(store)
    }

    fn rebuild_indexes(&mut self) {
        self.source_index = self.sources.iter().enumerate().map(|(i, s)| (s.source.clone(), i)).collect();
        self.id_index = self.chunks.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    }

    /// Structural checks shared by `open` and `from_parts`.
    fn validate(&self) -> Result<(), String> {
        let dim = self.header.dim as usize;
        if dim == 0 {
            return Err("embedding dimension is 0".into());
        }
        if self.embeddings.len() != self.chunks.len() * dim {
            return Err(format!(
                "{} embedding values for {} chunks of dimension {dim}",
                self.embeddings.len(),
                self.chunks.len()
            ));
        }
        if self.id_index.len() != self.chunks.len() {
            return Err("duplicate chunk ids".into());
        }
        if self.source_index.len() != self.sources.len() {
            return Err("duplicate source records".into());
        }
        if let Some(c) = self.chunks.iter().find(|c| c.id >= self.header.next_id) {
            return Err(format!("chunk id {} is not below next_id {}", c.id, self.header.next_id));
        }
        let mut per_source: HashMap<&str, usize> = HashMap::new();
        for c in &self.chunks {
            if !self.source_index.contains_key(&c.source) {
                return Err(format!("chunk {} belongs to unknown source {:?}", c.id, c.source));
            }
            *per_source.entry(c.source.as_str()).or_default() += 1;
        }
        for s in &self.sources {
            let n = per_source.get(s.source.as_str()).copied().unwrap_or(0);
            if n != s.chunk_ids.len() {
                return Err(format!("source {:?} lists {} chunks but has {n}", s.source, s.chunk_ids.len()));
            }
            for id in &s.chunk_ids {
                match self.id_index.get(id) {
                    Some(&row) if self.chunks[row].source == s.source => {}
                    _ => return Err(format!("source {:?} lists chunk {id}, which isn't one of its chunks", s.source)),
                }
            }
        }
        if let Some(i) = self.embeddings.iter().position(|x| !x.is_finite()) {
            return Err(format!("non-finite embedding value in chunk row {}", i / dim));
        }
        Ok(())
    }

    // ── Accessors ────────────────────────────────────────────────────────────────────────

    pub fn header(&self) -> &StoreHeader {
        &self.header
    }

    pub fn embedder_id(&self) -> &str {
        &self.header.embedder_id
    }

    pub fn dim(&self) -> usize {
        self.header.dim as usize
    }

    /// Number of chunks.
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// All chunks, in row order (row `i` ↔ [`Self::embedding_row`]`(i)`).
    pub fn chunks(&self) -> &[StoredChunk] {
        &self.chunks
    }

    /// The whole embedding matrix (`len() × dim()`, row-major, rows L2-normalised).
    pub fn embedding_matrix(&self) -> &[f32] {
        &self.embeddings
    }

    pub fn embedding_row(&self, row: usize) -> &[f32] {
        let d = self.dim();
        &self.embeddings[row * d..(row + 1) * d]
    }

    /// Row of chunk `id`.
    pub fn row_of(&self, id: u64) -> Option<usize> {
        self.id_index.get(&id).copied()
    }

    pub fn chunk(&self, id: u64) -> Option<&StoredChunk> {
        self.row_of(id).map(|r| &self.chunks[r])
    }

    /// The (normalised) embedding of chunk `id`.
    pub fn embedding(&self, id: u64) -> Option<&[f32]> {
        self.row_of(id).map(|r| self.embedding_row(r))
    }

    /// Every source record, in learning order.
    pub fn source_records(&self) -> &[SourceRecord] {
        &self.sources
    }

    pub fn source(&self, source: &str) -> Option<&SourceRecord> {
        self.source_index.get(source).map(|&i| &self.sources[i])
    }

    /// The title shown for `source` ([`SourceRecord::display_title`]: a note's shows its date).
    pub fn source_title(&self, source: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.source(source).map(SourceRecord::display_title)
    }

    /// The title embedded and indexed with `source`'s passages ([`SourceRecord::index_title`]:
    /// never a note's date).
    pub fn source_index_title(&self, source: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.source(source).map(SourceRecord::index_title)
    }

    /// Everything learned, in learning order, with display titles.
    pub fn sources(&self) -> Vec<SourceInfo> {
        self.sources
            .iter()
            .map(|s| SourceInfo {
                source: s.source.clone(),
                title: s.display_title().into_owned(),
                format: s.format.clone(),
                content_hash: s.content_hash.clone(),
                learned_at: s.learned_at,
                chunks: s.chunk_ids.len(),
            })
            .collect()
    }

    pub fn stats(&self) -> StoreStats {
        StoreStats {
            embedder_id: self.header.embedder_id.clone(),
            dim: self.dim(),
            sources: self.sources.len(),
            chunks: self.chunks.len(),
            created_at: self.header.created_at,
            updated_at: self.header.updated_at,
            text_bytes: self.chunks.iter().map(|c| c.text.len()).sum(),
            embedding_bytes: self.embeddings.len() * std::mem::size_of::<f32>(),
            notes_embedded_with_date: self.sources.iter().filter(|s| s.note_embedded_with_date()).count(),
        }
    }

    /// True if `source` is stored with exactly this content hash (so re-learning is a no-op).
    /// An empty stored hash (unknown, e.g. migrated) never matches.
    pub fn is_unchanged(&self, source: &str, content_hash: &str) -> bool {
        self.source(source).is_some_and(|s| !s.content_hash.is_empty() && s.content_hash == content_hash)
    }

    /// The chunks before and after `id` in the same source and section (ordinal ± 1 with the
    /// same heading path).
    pub fn neighbors(&self, id: u64) -> Neighbors<'_> {
        let Some(c) = self.chunk(id) else { return Neighbors::default() };
        let Some(src) = self.source(&c.source) else { return Neighbors::default() };
        let Some(pos) = src.chunk_ids.iter().position(|&x| x == id) else { return Neighbors::default() };
        let pick = |p: Option<usize>, ordinal: Option<u32>| -> Option<&StoredChunk> {
            let n = self.chunk(src.chunk_ids[p?])?;
            (Some(n.ordinal) == ordinal && n.heading_path == c.heading_path).then_some(n)
        };
        Neighbors {
            prev: pick(pos.checked_sub(1), c.ordinal.checked_sub(1)),
            next: pick((pos + 1 < src.chunk_ids.len()).then_some(pos + 1), c.ordinal.checked_add(1)),
        }
    }

    // ── Mutation ─────────────────────────────────────────────────────────────────────────

    /// Store `doc`'s chunks with their embeddings (one per chunk, in the same order), replacing
    /// any previous version of `doc.source`. Unchanged when the stored content hash matches
    /// (`chunks`/`embeddings` are then ignored; check [`Self::is_unchanged`] first to skip
    /// embedding). Embeddings are L2-normalised on the way in.
    pub fn upsert_document(
        &mut self,
        doc: &Document,
        chunks: Vec<Chunk>,
        embeddings: Vec<Vec<f32>>,
    ) -> Result<UpsertOutcome, StoreError> {
        self.upsert_document_at(doc, chunks, embeddings, now_secs())
    }

    /// The row the store holds for embedding `v` once it is stored (normalised on insert;
    /// saved and read back as is), bit for bit. For callers that place a vector before it is
    /// stored and must agree with what they compute from the stored row later. (Normalising
    /// twice is not the same: an already normalised row can move by an ulp.)
    pub fn stored_row(v: &[f32]) -> Vec<f32> {
        let mut r = v.to_vec();
        l2_normalize(&mut r);
        r
    }

    /// [`Self::upsert_document`] with an explicit timestamp (Unix seconds).
    pub fn upsert_document_at(
        &mut self,
        doc: &Document,
        chunks: Vec<Chunk>,
        embeddings: Vec<Vec<f32>>,
        now: u64,
    ) -> Result<UpsertOutcome, StoreError> {
        if self.is_unchanged(&doc.source, &doc.content_hash) {
            return Ok(UpsertOutcome::Unchanged);
        }
        if chunks.len() != embeddings.len() {
            return Err(StoreError::InvalidInput(format!(
                "{} chunks but {} embeddings for {}",
                chunks.len(),
                embeddings.len(),
                doc.source
            )));
        }
        let dim = self.dim();
        let mut rows: Vec<f32> = Vec::with_capacity(chunks.len() * dim);
        for (i, e) in embeddings.into_iter().enumerate() {
            if e.len() != dim {
                return Err(StoreError::DimMismatch { expected: dim, found: e.len() });
            }
            if e.iter().any(|x| !x.is_finite()) {
                return Err(StoreError::InvalidInput(format!("embedding {i} of {} has non-finite values", doc.source)));
            }
            let start = rows.len();
            rows.extend_from_slice(&e);
            l2_normalize(&mut rows[start..]);
        }

        let novelty = self.novelty_against_others(&rows, &doc.source);
        let (existed, removed) = match self.source_index.get(&doc.source) {
            Some(&si) => (true, self.sources[si].chunk_ids.len()),
            None => (false, 0),
        };

        // Ids in ordinal order, so a source's chunk_ids are sorted by ordinal.
        let mut order: Vec<usize> = (0..chunks.len()).collect();
        order.sort_by_key(|&i| chunks[i].ordinal);
        let mut chunks: Vec<Option<Chunk>> = chunks.into_iter().map(Some).collect();
        let mut next_id = self.header.next_id;
        let mut ids = Vec::with_capacity(order.len());
        let mut stored = Vec::with_capacity(order.len());
        let mut stored_rows = Vec::with_capacity(rows.len());
        for i in order {
            let c = chunks[i].take().expect("each chunk taken once");
            let id = next_id;
            next_id += 1;
            ids.push(id);
            stored.push(StoredChunk {
                id,
                source: doc.source.clone(),
                ordinal: c.ordinal,
                heading_path: c.heading_path,
                text: c.text,
                meta: MemoryMeta { learned_at: now, novelty: Some(novelty[i]), ..MemoryMeta::default() },
            });
            stored_rows.extend_from_slice(&rows[i * dim..(i + 1) * dim]);
        }
        let added = ids.len();
        let record = SourceRecord {
            source: doc.source.clone(),
            title: doc.title.clone(),
            format: doc.format.clone(),
            content_hash: doc.content_hash.clone(),
            learned_at: now,
            chunk_ids: ids,
        };
        self.commit_op(LogOp::Upsert { record, chunks: stored, rows: stored_rows, next_id, updated_at: now });
        Ok(if existed { UpsertOutcome::Replaced { removed, added } } else { UpsertOutcome::Added { added } })
    }

    /// Make a change: record it for the next [`Self::save`] and apply it. Every change to the
    /// store's contents goes through here or [`Self::apply`] on replay, so the store in memory
    /// is exactly what its files replay to.
    fn commit_op(&mut self, op: LogOp) {
        if self.persist.synced.is_some() && !self.persist.needs_rewrite {
            storelog::encode_op(&op, &mut self.persist.pending);
            self.persist.pending_ops += 1;
        } // else the next save writes the whole store anyway
        if let Err(e) = self.apply(op, None) {
            panic!("a change built in memory must apply to it: {e}");
        }
    }

    /// Apply the records of one log frame payload during a replay (see [`Self::apply`]).
    fn apply_payload(&mut self, payload: &[u8], dead: &mut Vec<bool>) -> Result<(), String> {
        for op in storelog::decode_ops(payload)? {
            self.apply(op, Some(dead))?;
        }
        Ok(())
    }

    /// Drop the rows a replay marked dead, keeping the others in order: the rows an eager
    /// removal after each record would have left, in the same order.
    fn sweep_dead_rows(&mut self, dead: &[bool]) {
        if !dead.iter().any(|&d| d) {
            return;
        }
        let dim = self.dim();
        let mut w = 0;
        for (r, &is_dead) in dead.iter().enumerate().take(self.chunks.len()) {
            if is_dead {
                continue;
            }
            if w != r {
                self.chunks.swap(w, r);
                self.embeddings.copy_within(r * dim..(r + 1) * dim, w * dim);
            }
            w += 1;
        }
        self.chunks.truncate(w);
        self.embeddings.truncate(w * dim);
        self.id_index = self.chunks.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    }

    /// Remove `source`'s rows: now (live), or by marking them in `dead` for
    /// [`Self::sweep_dead_rows`] (replay: one pass over the matrix for a whole log instead of
    /// one per record). Clears the record's chunk list.
    fn drop_rows_of(&mut self, source: &str, dead: Option<&mut Vec<bool>>) {
        let Some(dead) = dead else {
            self.remove_rows_of(source);
            return;
        };
        let Some(&si) = self.source_index.get(source) else { return };
        for id in std::mem::take(&mut self.sources[si].chunk_ids) {
            if let Some(row) = self.id_index.remove(&id) {
                dead[row] = true;
            }
        }
    }

    /// Apply one log record. Errors (only possible when replaying a log that doesn't belong to
    /// this store) leave the store half-changed: the caller discards it.
    ///
    /// With `dead` (a replay: one flag per row), removed rows are only marked, and stay in
    /// place until [`Self::sweep_dead_rows`]; the store is then not consistent until the sweep.
    fn apply(&mut self, op: LogOp, mut dead: Option<&mut Vec<bool>>) -> Result<(), String> {
        match op {
            LogOp::Upsert { record, chunks, rows, next_id, updated_at } => {
                let dim = self.dim();
                if rows.len() != chunks.len() * dim || record.chunk_ids.len() != chunks.len() || next_id < self.header.next_id {
                    return Err(format!("an inconsistent record for {:?}", record.source));
                }
                self.drop_rows_of(&record.source, dead.as_deref_mut());
                self.embeddings.reserve(rows.len());
                for (c, row) in chunks.into_iter().zip(rows.chunks_exact(dim)) {
                    if c.id >= next_id || c.source != record.source || self.id_index.contains_key(&c.id) {
                        return Err(format!("chunk {} of {:?} doesn't fit the store", c.id, record.source));
                    }
                    self.id_index.insert(c.id, self.chunks.len());
                    self.chunks.push(c);
                    self.embeddings.extend_from_slice(row);
                    if let Some(d) = dead.as_deref_mut() {
                        d.push(false);
                    }
                }
                match self.source_index.get(&record.source) {
                    Some(&i) => self.sources[i] = record,
                    None => {
                        self.source_index.insert(record.source.clone(), self.sources.len());
                        self.sources.push(record);
                    }
                }
                self.header.next_id = next_id;
                self.header.updated_at = updated_at;
            }
            LogOp::Remove { source, updated_at } => {
                if let Some(&si) = self.source_index.get(&source) {
                    self.drop_rows_of(&source, dead);
                    self.sources.remove(si);
                    self.source_index = self.sources.iter().enumerate().map(|(i, s)| (s.source.clone(), i)).collect();
                }
                self.header.updated_at = updated_at;
            }
            LogOp::Access { ids, at } => {
                let mut n = 0;
                for id in &ids {
                    if let Some(&r) = self.id_index.get(id) {
                        let m = &mut self.chunks[r].meta;
                        m.access_count = m.access_count.saturating_add(1);
                        m.last_accessed = Some(at);
                        n += 1;
                    }
                }
                if n > 0 {
                    self.header.updated_at = at;
                }
            }
            LogOp::Importance { source, importance } => {
                if let Some(&si) = self.source_index.get(&source) {
                    for id in &self.sources[si].chunk_ids {
                        if let Some(&r) = self.id_index.get(id) {
                            self.chunks[r].meta.importance = importance;
                        }
                    }
                }
            }
            LogOp::Header { header } => {
                if header.dim != self.header.dim || header.next_id < self.header.next_id {
                    return Err("a header record that doesn't fit the store".into());
                }
                self.header = header;
            }
        }
        Ok(())
    }

    /// `1 − max cosine` of each new row against stored rows of other sources.
    fn novelty_against_others(&self, new_rows: &[f32], source: &str) -> Vec<f32> {
        let dim = self.dim();
        let n = new_rows.len() / dim;
        if n == 0 {
            return Vec::new();
        }
        const BLOCK: usize = 512;
        let chunks = &self.chunks;
        let max_cos = self
            .embeddings
            .par_chunks(BLOCK * dim)
            .enumerate()
            .map(|(b, block)| {
                let mut m = vec![f32::NEG_INFINITY; n];
                for (r, row) in block.chunks_exact(dim).enumerate() {
                    if chunks[b * BLOCK + r].source == source {
                        continue;
                    }
                    for (j, q) in new_rows.chunks_exact(dim).enumerate() {
                        m[j] = m[j].max(dot(row, q));
                    }
                }
                m
            })
            .reduce(
                || vec![f32::NEG_INFINITY; n],
                |mut a, b| {
                    for (x, y) in a.iter_mut().zip(b) {
                        *x = x.max(y);
                    }
                    a
                },
            );
        max_cos
            .into_iter()
            .map(|m| if m == f32::NEG_INFINITY { 1.0 } else { 1.0 - m.clamp(0.0, 1.0) })
            .collect()
    }

    /// Remove the chunks (not the record) of `source`. Returns how many were removed.
    fn remove_rows_of(&mut self, source: &str) -> usize {
        let Some(&si) = self.source_index.get(source) else { return 0 };
        let count = self.sources[si].chunk_ids.len();
        if count == 0 {
            return 0;
        }
        let dim = self.dim();
        let mut w = 0;
        for r in 0..self.chunks.len() {
            if self.chunks[r].source == source {
                continue;
            }
            if w != r {
                self.chunks.swap(w, r);
                self.embeddings.copy_within(r * dim..(r + 1) * dim, w * dim);
            }
            w += 1;
        }
        let removed = self.chunks.len() - w;
        self.chunks.truncate(w);
        self.embeddings.truncate(w * dim);
        self.sources[si].chunk_ids.clear();
        self.id_index = self.chunks.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        removed
    }

    /// Forget a source and all its chunks. Returns the number of chunks removed (0 if the
    /// source wasn't stored).
    pub fn remove_source(&mut self, source: &str) -> usize {
        let Some(&si) = self.source_index.get(source) else { return 0 };
        let removed = self.sources[si].chunk_ids.len();
        self.commit_op(LogOp::Remove { source: source.to_string(), updated_at: now_secs() });
        removed
    }

    /// Record that answers used these chunks (`access_count += 1`, `last_accessed = now`).
    /// Opt-in for callers (CLI `ask`/`chat`); retrieval never calls it. Returns how many ids
    /// were found.
    pub fn record_access(&mut self, ids: &[u64], now: u64) -> usize {
        let found: Vec<u64> = ids.iter().copied().filter(|id| self.id_index.contains_key(id)).collect();
        let n = found.len();
        if n > 0 {
            self.commit_op(LogOp::Access { ids: found, at: now });
        }
        n
    }

    /// Set `MemoryMeta::importance` on every chunk of `source` (an explicit user signal such as
    /// `sage remember` or `learn --important`). Recorded only: v0.7 never ranks by it. Returns
    /// how many chunks changed.
    pub fn set_source_importance(&mut self, source: &str, importance: Option<f32>) -> usize {
        let Some(&si) = self.source_index.get(source) else { return 0 };
        let changed = self.sources[si]
            .chunk_ids
            .iter()
            .filter(|id| self.id_index.get(id).is_some_and(|&r| self.chunks[r].meta.importance != importance))
            .count();
        if changed > 0 {
            self.commit_op(LogOp::Importance { source: source.to_string(), importance });
        }
        changed
    }

    /// The highest importance recorded on any chunk of `source` (`None` if none is set).
    pub fn source_importance(&self, source: &str) -> Option<f32> {
        let src = self.source(source)?;
        src.chunk_ids
            .iter()
            .filter_map(|id| self.chunk(*id)?.meta.importance)
            .fold(None, |best: Option<f32>, x| Some(best.map_or(x, |b| b.max(x))))
    }

    /// A copy of this store under a different embedder: same sources, chunk ids, ordinals and
    /// metadata, with `embeddings` (one per chunk, in row order) replacing the old ones. For
    /// `sage reindex`; use [`super::chunk::embed_text_for`] with [`Self::source_index_title`]
    /// to rebuild each chunk's embed text. Notes stored with their date in the title keep it out
    /// of the title from then on, as it is out of their new embeddings
    /// ([`SourceRecord::note_embedded_with_date`]).
    pub fn reembedded(&self, embedder_id: &str, dim: usize, embeddings: Vec<Vec<f32>>) -> Result<Self, StoreError> {
        if dim == 0 || dim > u32::MAX as usize {
            return Err(StoreError::InvalidInput(format!("invalid dimension {dim}")));
        }
        if embeddings.len() != self.chunks.len() {
            return Err(StoreError::InvalidInput(format!(
                "{} embeddings for {} chunks",
                embeddings.len(),
                self.chunks.len()
            )));
        }
        let mut flat = Vec::with_capacity(dim * embeddings.len());
        for e in embeddings {
            if e.len() != dim {
                return Err(StoreError::DimMismatch { expected: dim, found: e.len() });
            }
            flat.extend_from_slice(&e);
        }
        let mut header = self.header.clone();
        header.embedder_id = embedder_id.to_string();
        header.dim = dim as u32;
        header.updated_at = now_secs();
        let sources = self.sources.iter().map(|s| SourceRecord { title: s.index_title().into_owned(), ..s.clone() }).collect();
        Self::from_parts(header, sources, self.chunks.clone(), flat).map_err(StoreError::InvalidInput)
    }

    /// The rows of the notes whose passages were embedded with their date
    /// ([`SourceRecord::note_embedded_with_date`]), in row order.
    pub fn dated_note_rows(&self) -> Vec<usize> {
        let dated: std::collections::HashSet<&str> =
            self.sources.iter().filter(|s| s.note_embedded_with_date()).map(|s| s.source.as_str()).collect();
        if dated.is_empty() {
            return Vec::new();
        }
        self.chunks.iter().enumerate().filter(|(_, c)| dated.contains(c.source.as_str())).map(|(r, _)| r).collect()
    }

    /// Replace the embeddings of the notes embedded with their date: `embeddings` holds one per
    /// row of [`Self::dated_note_rows`], in that order, computed from
    /// [`super::chunk::embed_text_for`] with [`Self::source_index_title`]. Those notes' titles
    /// are stored without the date from then on. Ids, text and metadata are kept. Returns how
    /// many notes were re-embedded.
    pub fn reembed_dated_notes(&mut self, embeddings: Vec<Vec<f32>>) -> Result<usize, StoreError> {
        let rows = self.dated_note_rows();
        if embeddings.len() != rows.len() {
            return Err(StoreError::InvalidInput(format!("{} embeddings for {} note chunks", embeddings.len(), rows.len())));
        }
        let dim = self.dim();
        for (i, e) in embeddings.iter().enumerate() {
            if e.len() != dim {
                return Err(StoreError::DimMismatch { expected: dim, found: e.len() });
            }
            if e.iter().any(|x| !x.is_finite()) {
                return Err(StoreError::InvalidInput(format!("note embedding {i} has non-finite values")));
            }
        }
        for (r, mut e) in rows.into_iter().zip(embeddings) {
            l2_normalize(&mut e);
            self.embeddings[r * dim..(r + 1) * dim].copy_from_slice(&e);
        }
        let mut notes = 0;
        for s in self.sources.iter_mut().filter(|s| s.note_embedded_with_date()) {
            s.title = s.index_title().into_owned();
            notes += 1;
        }
        self.header.updated_at = now_secs();
        // Not a log record: the next save rewrites the store.
        self.persist.needs_rewrite = true;
        Ok(notes)
    }

    // ── Persistence ──────────────────────────────────────────────────────────────────────

    /// Load a store: the base file at `path`, then every committed record of its log (see the
    /// module docs). Every failure is an error: a missing file is [`StoreError::NotFound`], and
    /// an unreadable, foreign or damaged file never yields an empty or partial store. A torn
    /// tail of the log (a save cut short by a crash, or one still being written) is not
    /// damage: it was never committed, and is not read.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let target = if is_symlink(path) { fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) } else { path.to_path_buf() };
        // A compaction can replace the base and drop its log between our reads of the two;
        // then read again.
        for _ in 0..50 {
            let (mut store, base) = Self::read_base(path, &target)?;
            if store.replay_log(path, &target, &base)? {
                return Ok(store);
            }
        }
        Err(StoreError::Io {
            path: path.to_path_buf(),
            action: "read",
            source: io::Error::other("the store kept being replaced while it was read"),
        })
    }

    /// Read the base file (format 1 or 2). The store comes back in sync with it, no log read.
    fn read_base(path: &Path, target: &Path) -> Result<(Self, BaseInfo), StoreError> {
        let file = File::open(path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                StoreError::NotFound { path: path.to_path_buf() }
            } else {
                io_err(path, "open")(e)
            }
        })?;
        let file_len = file.metadata().map_err(io_err(path, "read metadata of"))?.len();
        let mut r = ChecksumReader { inner: BufReader::with_capacity(1 << 20, file), sum: Checksum::new() };
        let corrupt = |reason: String| StoreError::Corrupt { path: path.to_path_buf(), reason };
        let not_a_store = |reason: &str| StoreError::NotAStore { path: path.to_path_buf(), reason: reason.into() };

        if file_len < 10 {
            return Err(not_a_store("file is too short"));
        }
        let mut prefix = [0u8; 10];
        r.read_exact(&mut prefix).map_err(io_err(path, "read"))?;
        if prefix[..6] != MAGIC {
            return Err(not_a_store("wrong magic bytes"));
        }
        let version = u32::from_le_bytes(prefix[6..10].try_into().unwrap());
        if !(MIN_FORMAT_VERSION..=FORMAT_VERSION).contains(&version) {
            return Err(StoreError::UnsupportedVersion { path: path.to_path_buf(), found: version, supported: FORMAT_VERSION });
        }
        // Fixed overhead after the prefix: meta_len, n_floats, checksum.
        let mut remaining = file_len - 10;
        let (base_id, base_seq) = if version >= 2 {
            let id = read_u64(&mut r, &mut remaining).map_err(|e| corrupt(format!("truncated header: {e}")))?;
            let seq = read_u64(&mut r, &mut remaining).map_err(|e| corrupt(format!("truncated header: {e}")))?;
            (id, seq)
        } else {
            (0, 0)
        };
        let meta_len = read_u64(&mut r, &mut remaining).map_err(|e| corrupt(format!("truncated header: {e}")))?;
        if meta_len > remaining.saturating_sub(16) {
            return Err(corrupt(format!("metadata length {meta_len} exceeds the file size")));
        }
        let mut meta_bytes = vec![0u8; meta_len as usize];
        r.read_exact(&mut meta_bytes).map_err(io_err(path, "read"))?;
        remaining -= meta_len;
        let meta: MetaOwned = bincode_opts()
            .deserialize(&meta_bytes)
            .map_err(|e| corrupt(format!("unreadable metadata: {e}")))?;
        drop(meta_bytes);

        let n_floats = read_u64(&mut r, &mut remaining).map_err(|e| corrupt(format!("truncated: {e}")))?;
        if n_floats.checked_mul(4) != Some(remaining.saturating_sub(8)) || remaining < 8 {
            return Err(corrupt(format!(
                "embedding section of {n_floats} values doesn't match the file size (truncated or extended?)"
            )));
        }
        let mut embeddings = Vec::with_capacity(n_floats as usize);
        let mut buf = vec![0u8; 1 << 20];
        let mut left = (n_floats * 4) as usize;
        while left > 0 {
            let take = left.min(buf.len());
            r.read_exact(&mut buf[..take]).map_err(io_err(path, "read"))?;
            embeddings.extend(buf[..take].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
            left -= take;
        }
        let expected = r.sum.finish();
        let mut tail = [0u8; 8];
        r.inner.read_exact(&mut tail).map_err(io_err(path, "read"))?;
        if u64::from_le_bytes(tail) != expected {
            return Err(corrupt("checksum mismatch".into()));
        }

        let mut store = KnowledgeStore {
            header: meta.header,
            sources: meta.sources,
            chunks: meta.chunks,
            embeddings,
            source_index: HashMap::new(),
            id_index: HashMap::new(),
            persist: Persist::default(),
        };
        store.rebuild_indexes();
        store.validate().map_err(corrupt)?;
        store.persist.synced = Some(Synced {
            target: target.to_path_buf(),
            base_id,
            base_seq,
            base_len: file_len,
            log_end: 0,
            last_seq: base_seq,
            frames: 0,
        });
        // A format-1 store becomes format 2 on its first save: one whole rewrite, after which
        // an older SAGE refuses it instead of reading it without its log.
        store.persist.needs_rewrite = version < 2;
        Ok((store, BaseInfo { base_id, base_seq, len: file_len }))
    }

    /// Apply the log of the base just read. `Ok(false)`: the base was replaced meanwhile (a
    /// compaction), read again.
    fn replay_log(&mut self, path: &Path, target: &Path, base: &BaseInfo) -> Result<bool, StoreError> {
        if base.base_id == 0 {
            return Ok(true); // format 1, or a standalone base: no log.
        }
        let log_path = log_path_for(target);
        let corrupt = |reason: String| StoreError::Corrupt { path: log_path.clone(), reason };
        let base_unchanged = || peek_base(target).is_ok_and(|p| p.base_id == base.base_id && p.len == base.len);
        let mut file = match File::open(&log_path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(base_unchanged()),
            Err(e) => return Err(io_err(&log_path, "open")(e)),
        };
        let len = file.metadata().map_err(io_err(&log_path, "read metadata of"))?.len();
        let mut h = [0u8; LOG_HEADER_LEN as usize];
        if len < LOG_HEADER_LEN {
            // Shorter than its header: holds nothing committed (a log is created whole, by
            // rename, with its first record), so there is nothing to read.
            return Ok(base_unchanged());
        }
        file.read_exact(&mut h).map_err(io_err(&log_path, "read"))?;
        let (log_base_id, log_base_seq) = match storelog::decode_header(&h) {
            Ok(v) => v,
            Err(HeaderError::Unsupported(found)) => {
                return Err(StoreError::UnsupportedVersion { path: log_path.clone(), found, supported: LOG_VERSION })
            }
            Err(HeaderError::NotALog(r)) => return Err(corrupt(format!("not a SAGE store log ({r})"))),
            Err(HeaderError::Damaged(r)) => return Err(corrupt(r)),
        };
        if log_base_id != base.base_id {
            // The log of an earlier base, left by a compaction that stopped after its rename
            // (everything in it is in the base now), or the base changed under us.
            return Ok(base_unchanged());
        }
        if log_base_seq != base.base_seq {
            return Err(corrupt(format!("the log continues sequence {log_base_seq}, but its base ends at {}", base.base_seq)));
        }
        let mut dead = vec![false; self.chunks.len()];
        let scan = storelog::scan(&mut file, base.base_id, LOG_HEADER_LEN, len, base.base_seq, |_, payload| {
            self.apply_payload(payload, &mut dead)
        })
        .map_err(|e| match e {
            ScanError::Io(e) => io_err(&log_path, "read")(e),
            ScanError::Corrupt(r) => corrupt(r),
        })?;
        self.sweep_dead_rows(&dead);
        if scan.frames > 0 {
            self.validate().map_err(|r| corrupt(format!("after replaying the log: {r}")))?;
        }
        let _ = path;
        let s = self.persist.synced.as_mut().expect("read_base sets it");
        s.log_end = scan.end;
        s.last_seq = scan.last_seq;
        s.frames = scan.frames;
        Ok(true)
    }

    /// Bring a store loaded from `path` up to date with it: apply the log records saved since
    /// (by another process, or another handle), or read it again if it was rewritten or
    /// compacted. Cheap when nothing changed. Returns whether anything changed. For long-lived
    /// readers and for writers that keep their store between writes (refresh after taking the
    /// [`WriteLock`], instead of loading again). Errors if this store has unsaved changes.
    pub fn refresh(&mut self, path: &Path) -> Result<bool, StoreError> {
        if self.has_unsaved_changes() {
            return Err(StoreError::InvalidInput("refresh: the store has unsaved changes".into()));
        }
        let target = if is_symlink(path) { fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) } else { path.to_path_buf() };
        match self.catch_up(&target) {
            Ok(Some(changed)) => Ok(changed),
            Ok(None) | Err(_) => {
                let policy = self.persist.policy;
                *self = Self::open(path)?;
                self.persist.policy = policy;
                Ok(true)
            }
        }
    }

    /// Whether [`Self::refresh`] can catch this store up with `path` by replaying log records
    /// (the base on disk is the one it was loaded from), rather than reading it again. Cheap
    /// (reads the base's header). A long-lived reader that refreshes a copy of its store uses
    /// it to skip the copy when the whole store will be read again anyway (after a compaction).
    pub fn base_is_current(&self, path: &Path) -> bool {
        let Some(s) = self.persist.synced.as_ref() else { return false };
        let target = if is_symlink(path) { fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) } else { path.to_path_buf() };
        s.base_id != 0 && s.target == target && matches!(peek_base(&target), Ok(p) if p.base_id == s.base_id && p.len == s.base_len)
    }

    /// The incremental part of [`Self::refresh`]: `Ok(None)` when only a full read will do.
    fn catch_up(&mut self, target: &Path) -> Result<Option<bool>, String> {
        let Some(s) = self.persist.synced.clone() else { return Ok(None) };
        if s.base_id == 0 || s.target != target {
            return Ok(None);
        }
        match peek_base(target) {
            Ok(p) if p.base_id == s.base_id && p.len == s.base_len => {}
            _ => return Ok(None),
        }
        let log_path = log_path_for(target);
        let mut file = match File::open(&log_path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound && s.log_end == 0 => return Ok(Some(false)),
            Err(_) => return Ok(None),
        };
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let mut h = [0u8; LOG_HEADER_LEN as usize];
        match file.read_exact(&mut h).map(|_| storelog::decode_header(&h)) {
            Ok(Ok((id, _))) if id == s.base_id => {}
            // A stale log (it names an earlier base), or one shorter than its header (logs are
            // created whole): still nothing to add.
            Ok(Ok(_)) | Err(_) if s.log_end == 0 => return Ok(Some(false)),
            // A log from a newer SAGE, or a damaged header: never "nothing new" (a writer would
            // then replace that log and lose what is in it). Reading the files again reports it.
            _ => return Ok(None),
        }
        let from = if s.log_end == 0 { LOG_HEADER_LEN } else { s.log_end };
        if len < from {
            return Ok(None);
        }
        // Read and decode every new record before changing anything: a damaged log or a read
        // error then leaves this store as it was (refresh reads the files again, and if that
        // fails too, the caller still holds a consistent store, not a half-applied one).
        let mut ops = Vec::new();
        let scan = storelog::scan(&mut file, s.base_id, from, len, s.last_seq, |_, payload| {
            ops.extend(storelog::decode_ops(payload)?);
            Ok(())
        })
        .map_err(|e| format!("{e:?}"))?;
        let mut dead = vec![false; self.chunks.len()];
        for op in ops {
            // Only a record written for another store can fail here, and such a record can't
            // verify in this log (frame checksums are keyed with this base's id).
            self.apply(op, Some(&mut dead))?;
        }
        self.sweep_dead_rows(&dead);
        let synced = self.persist.synced.as_mut().expect("checked above");
        synced.log_end = scan.end;
        synced.last_seq = scan.last_seq;
        synced.frames += scan.frames;
        Ok(Some(scan.frames > 0))
    }

    /// Delete the temp files that interrupted [`Self::save`]s and compactions of `path` left
    /// next to it: a process killed (or Ctrl-C'd) mid-save can't remove its own, and a base
    /// temp file is as large as the store. `lock` must be the [`WriteLock`] for `path`
    /// (otherwise nothing is touched): every writer saves under that lock, so while it is held
    /// such a file belongs to a writer that is gone. Returns how many files were removed.
    pub fn remove_stale_temp_files(path: &Path, lock: &WriteLock) -> usize {
        if lock.lock_path() != WriteLock::lock_path_for(path) {
            return 0;
        }
        let Ok(target) = resolve_store_target(path) else { return 0 };
        let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else { return 0 };
        let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
        let log_name = log_path_for(&target).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let prefixes = [temp_prefix(&name.to_string_lossy()), temp_prefix(&log_name)];
        let Ok(entries) = fs::read_dir(dir) else { return 0 };
        entries
            .flatten()
            .filter(|e| e.file_name().to_str().is_some_and(|n| prefixes.iter().any(|p| n.starts_with(p.as_str()))))
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter(|e| fs::remove_file(e.path()).is_ok())
            .count()
    }

    /// Save the changes made since the store was loaded or last saved. Normally that appends
    /// one record frame to the store's log and fsyncs it: the time it takes depends on the
    /// size of the change, not of the store. The whole store is rewritten instead (see
    /// [`Self::compact`]) when it was never saved to `path`, was loaded from a format-1 file,
    /// was changed by an operation that has no log record ([`Self::reembed_dated_notes`]), or
    /// when the files at `path` are no longer the ones it was loaded from (another writer
    /// saved meanwhile: last writer wins, as always — hold the [`WriteLock`] from loading to
    /// saving). After an append, the log is folded into a new base when the
    /// [`CompactionPolicy`] says it has grown too large. Creates the directory if needed.
    ///
    /// The fsync of the appended frame (or the rename of a rewrite) is the commit point: when
    /// `save` returns `Ok`, the change survives a crash; if it fails, the files at `path` still
    /// hold the previous state, and the unsaved changes stay pending for the next `save`.
    ///
    /// - If `path` is a symlink, the file it points to is replaced (temp file and log go next
    ///   to that file) and the link is kept. A dangling link is an error, never replaced.
    /// - New files keep the base file's permissions; a new store is created owner-only (0600
    ///   on Unix).
    /// - A directory that can't be fsynced (EINVAL / ENOTSUP from filesystems without directory
    ///   fsync, such as VirtualBox shared folders) is not an error; any other failure of a
    ///   directory fsync after the commit point is reported as a warning on stderr.
    pub fn save(&mut self, path: &Path) -> Result<(), StoreError> {
        let target = resolve_store_target(path)?;
        match self.plan_save(&target) {
            SavePlan::Nothing => Ok(()),
            SavePlan::Rewrite => self.rewrite(path, &target),
            SavePlan::Append { log, truncate_to } => {
                self.append(path, &target, log, truncate_to)?;
                if self.compaction_due() {
                    if let Err(e) = self.rewrite(path, &target) {
                        eprintln!("warning: saved {}, but compacting its log failed: {e}", path.display());
                    }
                }
                Ok(())
            }
        }
    }

    /// Fold the log into a new base file and start an empty log (`sage compact`): write the
    /// whole store to a temp file, fsync, rename it over the base, fsync the directory, then
    /// delete the old log, which a crash may leave behind — harmless, as its header names the
    /// old base. Unsaved changes are included. Hold the [`WriteLock`] (and load or
    /// [`Self::refresh`] under it), as for any save.
    pub fn compact(&mut self, path: &Path) -> Result<CompactReport, StoreError> {
        let target = resolve_store_target(path)?;
        let log_bytes_before = fs::metadata(log_path_for(&target)).map(|m| m.len()).unwrap_or(0);
        let base_bytes_before = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
        let rewrote = !matches!(self.plan_save(&target), SavePlan::Nothing) || log_bytes_before > 0;
        if rewrote {
            self.rewrite(path, &target)?;
        }
        let base_bytes_after = self.persist.synced.as_ref().map(|s| s.base_len).unwrap_or(base_bytes_before);
        Ok(CompactReport { base_bytes_before, log_bytes_before, base_bytes_after, rewrote })
    }

    /// Whether changes were made since the store was loaded or last saved.
    pub fn has_unsaved_changes(&self) -> bool {
        self.persist.pending_ops > 0 || self.persist.needs_rewrite || self.persist.synced.is_none()
    }

    /// How this store sits on disk, as of its last load, save or refresh (`None`: never saved).
    pub fn disk_state(&self) -> Option<DiskState> {
        self.persist.synced.as_ref().map(|s| DiskState {
            base_bytes: s.base_len,
            log_bytes: s.log_end,
            log_records: s.frames,
            generation: s.last_seq,
        })
    }

    /// The sequence number of the last save this store reflects. It goes up with every save
    /// that changed something (append or rewrite) and stays put on compaction, so a reader can
    /// use it to tell whether derived data (search indexes) is stale. 0 for a store never saved.
    pub fn generation(&self) -> u64 {
        self.persist.synced.as_ref().map(|s| s.last_seq).unwrap_or(0)
    }

    /// When [`Self::save`] folds the log into a new base (default: [`CompactionPolicy::default`]).
    pub fn set_compaction_policy(&mut self, policy: CompactionPolicy) {
        self.persist.policy = policy;
    }

    /// Whether the log has grown past the [`CompactionPolicy`]'s limits (whether or not the
    /// policy compacts automatically).
    pub fn log_over_limit(&self) -> bool {
        let p = &self.persist.policy;
        let Some(s) = &self.persist.synced else { return false };
        if s.log_end == 0 {
            return false;
        }
        let log = s.log_end.saturating_sub(LOG_HEADER_LEN);
        s.frames >= p.max_records || (log >= p.min_log_bytes && log as f64 > p.max_log_ratio * s.base_len as f64)
    }

    fn compaction_due(&self) -> bool {
        self.persist.policy.auto && self.log_over_limit()
    }

    /// How [`Self::save`] can write the pending changes to `target`. Anything unexpected on
    /// disk means a full rewrite, which is always correct.
    fn plan_save(&self, target: &Path) -> SavePlan {
        let Some(s) = &self.persist.synced else { return SavePlan::Rewrite };
        if self.persist.needs_rewrite || s.base_id == 0 || s.target != target {
            return SavePlan::Rewrite;
        }
        match peek_base(target) {
            Ok(p) if p.version == FORMAT_VERSION && p.base_id == s.base_id && p.len == s.base_len => {}
            _ => return SavePlan::Rewrite,
        }
        let nothing_pending = self.persist.pending_ops == 0;
        let log_path = log_path_for(target);
        let mut file = match OpenOptions::new().read(true).write(true).open(&log_path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound && s.log_end == 0 => {
                return if nothing_pending { SavePlan::Nothing } else { SavePlan::Append { log: None, truncate_to: None } };
            }
            Err(_) => return SavePlan::Rewrite,
        };
        let mut h = [0u8; LOG_HEADER_LEN as usize];
        let header = file.read_exact(&mut h).ok().and_then(|_| storelog::decode_header(&h).ok());
        let ours = matches!(header, Some((id, seq)) if id == s.base_id && seq == s.base_seq);
        if !ours {
            // A log left over from an earlier base: replace it with a new one.
            return match s.log_end {
                0 if nothing_pending => SavePlan::Nothing,
                0 => SavePlan::Append { log: None, truncate_to: None },
                _ => SavePlan::Rewrite,
            };
        }
        if s.log_end == 0 {
            return SavePlan::Rewrite; // someone else started a log for this base
        }
        let Ok(len) = file.metadata().map(|m| m.len()) else { return SavePlan::Rewrite };
        if len < s.log_end {
            return SavePlan::Rewrite;
        }
        let mut truncate_to = None;
        if len > s.log_end {
            match storelog::scan(&mut file, s.base_id, s.log_end, len, s.last_seq, |_, _| Ok(())) {
                // Bytes after our end that aren't a frame: the torn tail of a save that didn't
                // complete. Truncated by the append.
                Ok(scan) if scan.frames == 0 => truncate_to = Some(s.log_end),
                _ => return SavePlan::Rewrite, // another writer committed after our load
            }
        }
        if nothing_pending {
            return SavePlan::Nothing;
        }
        SavePlan::Append { log: Some(file), truncate_to }
    }

    /// Append the pending records as one frame (creating the log if `log` is `None`).
    fn append(&mut self, path: &Path, target: &Path, log: Option<File>, truncate_to: Option<u64>) -> Result<(), StoreError> {
        let s = self.persist.synced.clone().expect("plan_save appends only to a synced store");
        let seq = s.last_seq + 1;
        let frame = storelog::encode_frame(s.base_id, seq, &self.persist.pending);
        let failed = |e: io::Error| StoreError::Io { path: path.to_path_buf(), action: "save knowledge store to", source: e };
        let new_end = match log {
            None => {
                // A new log: header and first frame in a temp file, renamed into place.
                let log_path = log_path_for(target);
                let dir = parent_dir(target);
                let name = log_path.file_name().expect("a log path has a file name").to_string_lossy().into_owned();
                let (tmp, mut file) = create_unique_temp(&dir, &name)?;
                let result = (|| -> io::Result<()> {
                    if let Ok(m) = fs::metadata(target) {
                        file.set_permissions(m.permissions())?;
                    }
                    let mut bytes = storelog::encode_header(s.base_id, s.base_seq);
                    bytes.extend_from_slice(&frame);
                    file.write_all(&bytes)?;
                    file.sync_all()?;
                    drop(file);
                    #[cfg(test)]
                    if fail_point::take() {
                        return Err(io::Error::other("injected failure before rename"));
                    }
                    fs::rename(&tmp, &log_path)
                })();
                if let Err(e) = result {
                    let _ = fs::remove_file(&tmp);
                    return Err(failed(e));
                }
                warn_unsynced_dir(path, &dir);
                LOG_HEADER_LEN + frame.len() as u64
            }
            Some(mut file) => {
                let result = (|| -> io::Result<()> {
                    if let Some(t) = truncate_to {
                        file.set_len(t)?;
                    }
                    file.seek(SeekFrom::Start(s.log_end))?;
                    #[cfg(test)]
                    if let Some(n) = fail_point::take_torn_append() {
                        file.write_all(&frame[..n.min(frame.len())])?;
                        return Err(io::Error::other("injected torn append"));
                    }
                    file.write_all(&frame)?;
                    file.sync_data()
                })();
                result.map_err(failed)?;
                s.log_end + frame.len() as u64
            }
        };
        let synced = self.persist.synced.as_mut().expect("checked above");
        synced.log_end = new_end;
        synced.last_seq = seq;
        synced.frames += 1;
        self.persist.pending.clear();
        self.persist.pending_ops = 0;
        Ok(())
    }

    /// Write the whole store as a new base with an empty log: unique temp file in the same
    /// directory → fsync → rename over `target` → fsync the directory → delete the old log.
    fn rewrite(&mut self, path: &Path, target: &Path) -> Result<(), StoreError> {
        let dir = parent_dir(target);
        fs::create_dir_all(&dir).map_err(io_err(&dir, "create directory"))?;
        let file_name = target
            .file_name()
            .ok_or_else(|| StoreError::InvalidInput(format!("{} is not a file path", path.display())))?
            .to_string_lossy()
            .into_owned();
        let changed = self.has_unsaved_changes();
        let base_seq = self.persist.synced.as_ref().map(|s| s.last_seq).unwrap_or(0) + u64::from(changed);
        let base_id = fresh_base_id();
        let (tmp_path, file) = create_unique_temp(&dir, &file_name)?;

        let result = (|| -> io::Result<u64> {
            // Keep the permissions the user gave the store (e.g. `chmod 600`).
            match fs::metadata(target) {
                Ok(m) => file.set_permissions(m.permissions())?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            let mut w = BufWriter::with_capacity(1 << 20, file);
            self.write_base(&mut w, base_id, base_seq)?;
            let file = w.into_inner().map_err(|e| e.into_error())?;
            file.sync_all()?;
            let len = file.metadata()?.len();
            drop(file);
            #[cfg(test)]
            if fail_point::take() {
                return Err(io::Error::other("injected failure before rename"));
            }
            fs::rename(&tmp_path, target)?;
            Ok(len)
        })();
        let base_len = match result {
            Ok(len) => len,
            Err(e) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(StoreError::Io { path: path.to_path_buf(), action: "save knowledge store to", source: e });
            }
        };
        // Committed. A failed directory fsync can't undo the rename.
        warn_unsynced_dir(path, &dir);
        // The old log's records are in the new base; its header names the old base, so it is
        // ignored if this fails or we crash first.
        match fs::remove_file(log_path_for(target)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => eprintln!("warning: could not remove the old log of {} ({e}); it is ignored", path.display()),
        }
        self.persist.synced = Some(Synced {
            target: target.to_path_buf(),
            base_id,
            base_seq,
            base_len,
            log_end: 0,
            last_seq: base_seq,
            frames: 0,
        });
        self.persist.pending.clear();
        self.persist.pending_ops = 0;
        self.persist.needs_rewrite = false;
        Ok(())
    }

    /// Write the store as one standalone format-2 base file (no log) to `w`.
    #[cfg(test)]
    pub(crate) fn write_to<W: Write>(&self, w: W) -> io::Result<()> {
        self.write_base(w, 0, 0)
    }

    fn write_base<W: Write>(&self, w: W, base_id: u64, base_seq: u64) -> io::Result<()> {
        let mut w = ChecksumWriter { inner: w, sum: Checksum::new() };
        let meta = MetaRef { header: &self.header, sources: &self.sources, chunks: &self.chunks };
        let opts = bincode_opts();
        let meta_len = opts.serialized_size(&meta).map_err(io::Error::other)?;
        w.write_all(&MAGIC)?;
        w.write_all(&FORMAT_VERSION.to_le_bytes())?;
        w.write_all(&base_id.to_le_bytes())?;
        w.write_all(&base_seq.to_le_bytes())?;
        w.write_all(&meta_len.to_le_bytes())?;
        opts.serialize_into(&mut w, &meta).map_err(io::Error::other)?;
        w.write_all(&(self.embeddings.len() as u64).to_le_bytes())?;
        let mut buf: Vec<u8> = Vec::with_capacity(1 << 20);
        for block in self.embeddings.chunks(1 << 18) {
            buf.clear();
            for x in block {
                buf.extend_from_slice(&x.to_le_bytes());
            }
            w.write_all(&buf)?;
        }
        let sum = w.sum.finish();
        w.inner.write_all(&sum.to_le_bytes())?;
        w.inner.flush()
    }

    /// Open `knowledge_path`; if it doesn't exist but `legacy_path` (a pre-v0.7
    /// `hdc_store.bin`) does, import that read-only. `Ok(None)` when neither exists. An
    /// existing but unreadable knowledge store is an error (the legacy store is not consulted).
    ///
    /// A `knowledge_path` that is a symlink whose target is missing (a disk that isn't mounted)
    /// is an error too: treating it as "nothing learned" would let the next write replace the
    /// link with a new, almost empty store.
    pub fn open_or_migrate(knowledge_path: &Path, legacy_path: &Path) -> Result<Option<(Self, Origin)>, StoreError> {
        if knowledge_path.try_exists().map_err(io_err(knowledge_path, "check"))? {
            return Ok(Some((Self::open(knowledge_path)?, Origin::Opened)));
        }
        if is_symlink(knowledge_path) {
            return Err(dangling_link_error(knowledge_path, "open"));
        }
        if legacy_path.try_exists().map_err(io_err(legacy_path, "check"))? {
            let store = super::migrate::import_legacy_hdc(legacy_path)?;
            let entries = store.len();
            return Ok(Some((store, Origin::Migrated { legacy_path: legacy_path.to_path_buf(), entries })));
        }
        Ok(None)
    }

    /// [`Self::open_or_migrate`] at the default paths in the SAGE data directory.
    pub fn open_or_migrate_default() -> Result<Option<(Self, Origin)>, StoreError> {
        Self::open_or_migrate(&crate::paths::knowledge_store_path(), &crate::paths::legacy_hdc_store_path())
    }
}

// ── Persistence state ────────────────────────────────────────────────────────────────────────

/// When [`KnowledgeStore::save`] folds the log into a new base file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompactionPolicy {
    /// Compact in `save` once over the limits. Off: only [`KnowledgeStore::compact`] does
    /// (for a long-running process that compacts at a quiet time instead).
    pub auto: bool,
    /// Log bytes over this fraction of the base file's size …
    pub max_log_ratio: f64,
    /// … once the log has at least this many bytes;
    pub min_log_bytes: u64,
    /// or this many records (frames), however small: each costs a little on every load.
    pub max_records: u64,
}

impl Default for CompactionPolicy {
    /// Compact automatically when the log passes a quarter of the base (and 1 MiB) or 4096
    /// saves.
    fn default() -> Self {
        CompactionPolicy { auto: true, max_log_ratio: 0.25, min_log_bytes: 1 << 20, max_records: 4096 }
    }
}

impl CompactionPolicy {
    /// The default limits, without automatic compaction.
    pub fn manual() -> Self {
        CompactionPolicy { auto: false, ..Self::default() }
    }
}

/// What [`KnowledgeStore::compact`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompactReport {
    pub base_bytes_before: u64,
    pub log_bytes_before: u64,
    pub base_bytes_after: u64,
    /// `false`: there was no log and nothing unsaved, so nothing was written.
    pub rewrote: bool,
}

/// A store's files, as of its last load, save or refresh ([`KnowledgeStore::disk_state`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskState {
    pub base_bytes: u64,
    /// Including the log header; 0 when there is no log.
    pub log_bytes: u64,
    pub log_records: u64,
    /// See [`KnowledgeStore::generation`].
    pub generation: u64,
}

/// Which files on disk the store in memory equals, and what it changed since.
#[derive(Clone, Debug, Default)]
struct Persist {
    /// `None`: never loaded or saved (a new or derived store): the next save writes it whole.
    synced: Option<Synced>,
    /// Encoded records of the changes since then, in order: the next frame's payload.
    pending: Vec<u8>,
    pending_ops: usize,
    /// A change without a log record (or a format-1 base) since then: rewrite on save.
    needs_rewrite: bool,
    policy: CompactionPolicy,
}

#[derive(Clone, Debug)]
struct Synced {
    /// The base file (symlinks resolved).
    target: PathBuf,
    /// 0: a format-1 or standalone base, which has no log.
    base_id: u64,
    base_seq: u64,
    base_len: u64,
    /// Offset just past the last frame applied; 0: no log for this base yet.
    log_end: u64,
    last_seq: u64,
    frames: u64,
}

enum SavePlan {
    Nothing,
    Append { log: Option<File>, truncate_to: Option<u64> },
    Rewrite,
}

struct BaseInfo {
    base_id: u64,
    base_seq: u64,
    len: u64,
}

struct PeekedBase {
    version: u32,
    base_id: u64,
    len: u64,
}

/// The identity of the base file at `path` from its first bytes (version 0: not a store).
fn peek_base(path: &Path) -> io::Result<PeekedBase> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut b = [0u8; 26];
    let n = f.read(&mut b)?;
    if n < 10 || b[..6] != MAGIC {
        return Ok(PeekedBase { version: 0, base_id: 0, len });
    }
    let version = u32::from_le_bytes(b[6..10].try_into().unwrap());
    if version < 2 || n < 18 {
        return Ok(PeekedBase { version, base_id: 0, len });
    }
    Ok(PeekedBase { version, base_id: u64::from_le_bytes(b[10..18].try_into().unwrap()), len })
}

/// The log of the base file `target`: same directory and stem, extension `.log`
/// (`knowledge.bin` → `knowledge.log`; a base already named `*.log` gets `*.log.log`).
pub fn log_path_for(target: &Path) -> PathBuf {
    match target.extension() {
        Some(ext) if ext != "log" => target.with_extension("log"),
        _ => {
            let mut name = target.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            name.push(".log");
            target.with_file_name(name)
        }
    }
}

fn parent_dir(target: &Path) -> PathBuf {
    match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// fsync `dir` after a commit; failures other than "unsupported" are warnings.
fn warn_unsynced_dir(path: &Path, dir: &Path) {
    if let Err(e) = sync_dir(dir) {
        if !dir_sync_unsupported(&e) {
            eprintln!(
                "warning: saved {}, but could not flush its directory to disk ({e}); \
                 a power failure right now could lose this write",
                path.display()
            );
        }
    }
}

/// A new nonzero base id (names the log that belongs to a base).
fn fresh_base_id() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let mut z = nanos ^ (u64::from(std::process::id()) << 32) ^ COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // splitmix64
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    z.max(1)
}

fn read_u64<R: Read>(r: &mut R, remaining: &mut u64) -> io::Result<u64> {
    if *remaining < 8 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "unexpected end of file"));
    }
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    *remaining -= 8;
    Ok(u64::from_le_bytes(b))
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Name prefix of [`KnowledgeStore::save`]'s temp files for a store file named `file_name`.
fn temp_prefix(file_name: &str) -> String {
    format!(".{file_name}.tmp-")
}

pub(crate) fn create_unique_temp(dir: &Path, file_name: &str) -> Result<(PathBuf, File), StoreError> {
    let pid = std::process::id();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let prefix = temp_prefix(file_name);
    for _ in 0..100 {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let p = dir.join(format!("{prefix}{pid}-{nanos}-{n}"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        // Owner-only until `save` copies an existing store's permissions onto it: a new
        // store is private, and the temp file is never briefly world-readable.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        match opts.open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&p, "create temp file")(e)),
        }
    }
    Err(StoreError::Io {
        path: dir.to_path_buf(),
        action: "create a temp file in",
        source: io::Error::new(io::ErrorKind::AlreadyExists, "too many collisions"),
    })
}

/// The file `save` must replace for `path`: `path` itself, or the file a symlink at `path`
/// points to (so the link survives). A dangling symlink is an error.
fn resolve_store_target(path: &Path) -> Result<PathBuf, StoreError> {
    if !is_symlink(path) {
        return Ok(path.to_path_buf());
    }
    match fs::canonicalize(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(dangling_link_error(path, "save knowledge store to")),
        Err(e) => Err(io_err(path, "resolve symlink")(e)),
    }
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn dangling_link_error(path: &Path, action: &'static str) -> StoreError {
    StoreError::Io {
        path: path.to_path_buf(),
        action,
        source: io::Error::new(
            io::ErrorKind::NotFound,
            "it is a symlink whose target is missing (is the disk it points to mounted?); \
             nothing was changed",
        ),
    }
}

/// Errors from fsyncing a directory on a filesystem that doesn't support it.
pub(crate) fn dir_sync_unsupported(e: &io::Error) -> bool {
    #[cfg(unix)]
    {
        // EINVAL, EBADF, ENOTSUP/EOPNOTSUPP (same value on Linux; 45 and 102 on macOS).
        matches!(e.raw_os_error(), Some(code) if code == 22 || code == 9 || code == 95 || code == 45 || code == 102)
            || e.kind() == io::ErrorKind::Unsupported
    }
    #[cfg(not(unix))]
    {
        let _ = e;
        true
    }
}

#[cfg(unix)]
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(test)]
    if let Some(code) = fail_point::take_dir_sync() {
        return Err(io::Error::from_raw_os_error(code));
    }
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
pub(crate) fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

// ── Checksum ─────────────────────────────────────────────────────────────────────────────────

/// A fast non-cryptographic 64-bit checksum (four multiply-rotate lanes over 32-byte blocks,
/// splitmix64 finaliser). Detects truncation and bit rot; not an integrity guarantee against
/// tampering.
pub(crate) struct Checksum {
    lanes: [u64; 4],
    pending: [u8; 32],
    npending: usize,
    total: u64,
}

const LANE_MUL: u64 = 0x9E37_79B9_7F4A_7C15;

impl Checksum {
    pub(crate) fn new() -> Self {
        Checksum {
            lanes: [0x243F_6A88_85A3_08D3, 0x1319_8A2E_0370_7344, 0xA409_3822_299F_31D0, 0x082E_FA98_EC4E_6C89],
            pending: [0; 32],
            npending: 0,
            total: 0,
        }
    }

    #[inline]
    fn block(&mut self, b: &[u8; 32]) {
        for (i, lane) in self.lanes.iter_mut().enumerate() {
            let w = u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap());
            *lane = (*lane ^ w).wrapping_mul(LANE_MUL).rotate_left(29);
        }
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.total += data.len() as u64;
        if self.npending > 0 {
            let take = (32 - self.npending).min(data.len());
            self.pending[self.npending..self.npending + take].copy_from_slice(&data[..take]);
            self.npending += take;
            data = &data[take..];
            if self.npending < 32 {
                return;
            }
            let p = self.pending;
            self.block(&p);
            self.npending = 0;
        }
        let (blocks, rest) = data.as_chunks::<32>();
        for b in blocks {
            self.block(b);
        }
        self.pending[..rest.len()].copy_from_slice(rest);
        self.npending = rest.len();
    }

    pub(crate) fn finish(&self) -> u64 {
        let mut h = self.total;
        for &l in &self.lanes {
            h = (h ^ l).wrapping_mul(LANE_MUL).rotate_left(31);
        }
        for &b in &self.pending[..self.npending] {
            h = (h ^ b as u64).wrapping_mul(LANE_MUL);
        }
        h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        h ^ (h >> 31)
    }
}

struct ChecksumWriter<W> {
    inner: W,
    sum: Checksum,
}

impl<W: Write> Write for ChecksumWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.sum.update(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

struct ChecksumReader<R> {
    inner: R,
    sum: Checksum,
}

impl<R: Read> Read for ChecksumReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.sum.update(&buf[..n]);
        Ok(n)
    }
}

// ── Write lock ───────────────────────────────────────────────────────────────────────────────

/// An exclusive advisory lock on `<store path>.lock`, held until dropped.
///
/// The lock is per open file description (`flock` on Unix, `LockFileEx` on Windows), so it
/// excludes other processes and other `WriteLock`s in the same process alike. The lock file
/// itself is left in place after release.
#[derive(Debug)]
pub struct WriteLock {
    file: File,
    lock_path: PathBuf,
}

impl WriteLock {
    /// `<store path>.lock`.
    pub fn lock_path_for(store_path: &Path) -> PathBuf {
        let mut p = store_path.as_os_str().to_owned();
        p.push(".lock");
        PathBuf::from(p)
    }

    fn open_lock_file(store_path: &Path) -> Result<(File, PathBuf), StoreError> {
        let lock_path = Self::lock_path_for(store_path);
        if let Some(dir) = lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(dir).map_err(io_err(dir, "create directory"))?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(io_err(&lock_path, "open lock file"))?;
        Ok((file, lock_path))
    }

    /// Take the write lock for the store at `store_path`, or fail immediately with
    /// [`StoreError::Locked`] if another writer holds it.
    pub fn try_acquire(store_path: &Path) -> Result<Self, StoreError> {
        for _ in 0..16 {
            let (file, lock_path) = Self::open_lock_file(store_path)?;
            match file.try_lock() {
                Ok(()) if Self::still_at(&file, &lock_path) => return Ok(WriteLock { file, lock_path }),
                // The lock file was removed (a fired pack) after we opened it: a lock on that
                // unlinked file excludes no one. Open the path again.
                Ok(()) => continue,
                Err(fs::TryLockError::WouldBlock) => return Err(StoreError::Locked { lock_path }),
                Err(fs::TryLockError::Error(e)) => return Err(io_err(&lock_path, "lock")(e)),
            }
        }
        let lock_path = Self::lock_path_for(store_path);
        Err(StoreError::Locked { lock_path })
    }

    /// Take the write lock, waiting for another writer to finish if necessary.
    pub fn acquire(store_path: &Path) -> Result<Self, StoreError> {
        loop {
            let (file, lock_path) = Self::open_lock_file(store_path)?;
            file.lock().map_err(io_err(&lock_path, "lock"))?;
            if Self::still_at(&file, &lock_path) {
                return Ok(WriteLock { file, lock_path });
            }
        }
    }

    /// Is the locked `file` still the one at `lock_path` (not unlinked or replaced)?
    #[cfg(unix)]
    fn still_at(file: &File, lock_path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        match (file.metadata(), fs::metadata(lock_path)) {
            (Ok(a), Ok(b)) => a.ino() == b.ino() && a.dev() == b.dev(),
            _ => false,
        }
    }

    #[cfg(not(unix))]
    fn still_at(_file: &File, _lock_path: &Path) -> bool {
        // Windows can't delete a file another process has open: it can't change under us.
        true
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    /// Release the lock (same as dropping it).
    pub fn release(self) {}
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

// ── Test hooks ───────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod fail_point {
    use std::cell::Cell;
    thread_local! {
        static FAIL_NEXT_SAVE: Cell<bool> = const { Cell::new(false) };
        static FAIL_NEXT_DIR_SYNC: Cell<Option<i32>> = const { Cell::new(None) };
        static TORN_NEXT_APPEND: Cell<Option<usize>> = const { Cell::new(None) };
    }
    /// Make the next log append on this thread write only the first `bytes` of its frame and
    /// then fail (a torn write).
    pub(crate) fn arm_torn_append(bytes: usize) {
        TORN_NEXT_APPEND.with(|f| f.set(Some(bytes)));
    }
    pub(crate) fn take_torn_append() -> Option<usize> {
        TORN_NEXT_APPEND.with(|f| f.take())
    }
    /// Make the next directory fsync after a save's rename on this thread fail with `errno`.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn arm_dir_sync(errno: i32) {
        FAIL_NEXT_DIR_SYNC.with(|f| f.set(Some(errno)));
    }
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn take_dir_sync() -> Option<i32> {
        FAIL_NEXT_DIR_SYNC.with(|f| f.take())
    }
    /// Make the next `save` on this thread fail after writing and syncing its temp file,
    /// just before the rename.
    pub(crate) fn arm() {
        FAIL_NEXT_SAVE.with(|f| f.set(true));
    }
    pub(crate) fn take() -> bool {
        FAIL_NEXT_SAVE.with(|f| f.replace(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::types::Section;

    /// magic + version + meta_len.
    const PREFIX_LEN: usize = 6 + 4 + 8;

    fn doc(source: &str, hash: &str, texts: &[&str]) -> (Document, Vec<Chunk>) {
        let d = Document {
            source: source.into(),
            title: format!("Title of {source}"),
            format: "text".into(),
            sections: vec![Section { heading_path: vec![], text: texts.join("\n\n") }],
            content_hash: hash.into(),
        };
        let chunks = texts
            .iter()
            .enumerate()
            .map(|(i, t)| Chunk { heading_path: vec!["H".into()], text: t.to_string(), embed_text: t.to_string(), ordinal: i as u32 })
            .collect();
        (d, chunks)
    }

    fn unit(dim: usize, axis: usize) -> Vec<f32> {
        let mut v = vec![0.0; dim];
        v[axis] = 1.0;
        v
    }

    #[test]
    fn stored_row_is_the_row_read_back_bit_for_bit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let mut s = KnowledgeStore::new("test:unit", 64);
        let texts: Vec<String> = (0..40).map(|i| format!("passage {i}")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let (d, c) = doc("/b.txt", "h9", &refs);
        // Embedder-like vectors: not quite unit length, irregular values.
        let raw: Vec<Vec<f32>> = (0..40).map(|i| (0..64).map(|j| ((i * 31 + j * 17) % 23) as f32 * 0.013 - 0.11).collect()).collect();
        s.upsert_document(&d, c, raw.clone()).unwrap();
        s.save(&path).unwrap();
        let back = KnowledgeStore::open(&path).unwrap();
        for (row, v) in raw.iter().enumerate() {
            let want: Vec<u32> = back.embedding_row(row).iter().map(|x| x.to_bits()).collect();
            let got: Vec<u32> = KnowledgeStore::stored_row(v).iter().map(|x| x.to_bits()).collect();
            assert_eq!(got, want, "row {row}");
        }
    }

    fn sample_store() -> KnowledgeStore {
        let mut s = KnowledgeStore::new("test:unit", 4);
        let (d, c) = doc("/a.txt", "h1", &["alpha one", "alpha two", "alpha three"]);
        s.upsert_document_at(&d, c, vec![unit(4, 0), unit(4, 1), vec![0.0, 0.0, 3.0, 4.0]], 100).unwrap();
        let (d, c) = doc("/b.txt", "h2", &["beta one"]);
        s.upsert_document_at(&d, c, vec![vec![1.0, 1.0, 0.0, 0.0]], 200).unwrap();
        s
    }

    #[test]
    fn upsert_added_replaced_unchanged() {
        let mut s = sample_store();
        assert_eq!(s.len(), 4);
        assert_eq!(s.sources().len(), 2);
        // Embeddings are normalised on insert.
        let e = s.embedding(2).unwrap();
        assert!((e[2] - 0.6).abs() < 1e-6 && (e[3] - 0.8).abs() < 1e-6);

        let (d, c) = doc("/a.txt", "h1", &["ignored"]);
        assert!(s.is_unchanged("/a.txt", "h1"));
        assert_eq!(s.upsert_document_at(&d, c, vec![unit(4, 3)], 300).unwrap(), UpsertOutcome::Unchanged);
        assert_eq!(s.len(), 4);

        let (d, c) = doc("/a.txt", "h1-v2", &["alpha new one", "alpha new two"]);
        let out = s.upsert_document_at(&d, c, vec![unit(4, 2), unit(4, 3)], 300).unwrap();
        assert_eq!(out, UpsertOutcome::Replaced { removed: 3, added: 2 });
        assert_eq!(s.len(), 3);
        let a = s.source("/a.txt").unwrap();
        assert_eq!(a.chunk_ids, vec![4, 5], "ids are monotonic and never reused");
        assert_eq!(a.content_hash, "h1-v2");
        assert_eq!(a.learned_at, 300);
        assert!(s.chunk(0).is_none());
        assert_eq!(s.chunk(4).unwrap().text, "alpha new one");
        assert_eq!(s.embedding(5).unwrap(), &unit(4, 3)[..]);
        assert!((s.embedding(3).unwrap()[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert_eq!(s.header().updated_at, 300);

        let (d, c) = doc("/c.txt", "h3", &[]);
        assert_eq!(s.upsert_document_at(&d, c, vec![], 400).unwrap(), UpsertOutcome::Added { added: 0 });
        assert!(s.is_unchanged("/c.txt", "h3"));
    }

    #[test]
    fn upsert_validates_dimensions_and_counts() {
        let mut s = KnowledgeStore::new("test:unit", 4);
        let (d, c) = doc("/a.txt", "h", &["x", "y"]);
        assert!(matches!(
            s.upsert_document(&d, c.clone(), vec![unit(4, 0)]),
            Err(StoreError::InvalidInput(_))
        ));
        assert!(matches!(
            s.upsert_document(&d, c.clone(), vec![unit(4, 0), vec![1.0; 3]]),
            Err(StoreError::DimMismatch { expected: 4, found: 3 })
        ));
        assert!(matches!(
            s.upsert_document(&d, c, vec![unit(4, 0), vec![f32::NAN, 0.0, 0.0, 0.0]]),
            Err(StoreError::InvalidInput(_))
        ));
        assert!(s.is_empty() && s.sources().is_empty(), "a failed upsert changes nothing");
    }

    #[test]
    fn novelty_is_one_minus_max_cosine_to_other_sources() {
        let mut s = KnowledgeStore::new("test:unit", 4);
        let (d, c) = doc("/a.txt", "h1", &["first"]);
        s.upsert_document_at(&d, c, vec![unit(4, 0)], 1).unwrap();
        assert_eq!(s.chunk(0).unwrap().meta.novelty, Some(1.0), "empty store: fully novel");

        // cos([1,1,0,0], e0) = 0.7071 → novelty 0.2929; orthogonal → 1.0; opposite → clamped 1.0.
        let (d, c) = doc("/b.txt", "h2", &["near", "orthogonal", "opposite"]);
        s.upsert_document_at(&d, c, vec![vec![1.0, 1.0, 0.0, 0.0], unit(4, 2), vec![-1.0, 0.0, 0.0, 0.0]], 2).unwrap();
        let nov = |s: &KnowledgeStore, id| s.chunk(id).unwrap().meta.novelty.unwrap();
        assert!((nov(&s, 1) - (1.0 - std::f32::consts::FRAC_1_SQRT_2)).abs() < 1e-6);
        assert!((nov(&s, 2) - 1.0).abs() < 1e-6);
        assert!((nov(&s, 3) - 1.0).abs() < 1e-6);
        // New chunks in the same batch aren't compared with each other.
        assert_eq!(s.chunk(1).unwrap().meta.learned_at, 2);

        // Replacing /b.txt: its own old chunks don't count, /a.txt still does.
        let (d, c) = doc("/b.txt", "h2-v2", &["same as old b0"]);
        s.upsert_document_at(&d, c, vec![vec![1.0, 1.0, 0.0, 0.0]], 3).unwrap();
        assert!((nov(&s, 4) - (1.0 - std::f32::consts::FRAC_1_SQRT_2)).abs() < 1e-6);
        // Identical to an existing chunk of another source → novelty 0.
        let (d, c) = doc("/c.txt", "h3", &["dup of a"]);
        s.upsert_document_at(&d, c, vec![unit(4, 0)], 4).unwrap();
        assert!(nov(&s, 5).abs() < 1e-6);
        let m = &s.chunk(5).unwrap().meta;
        assert_eq!((m.importance, m.valence, m.arousal, m.access_count, m.last_accessed), (None, None, None, 0, None));
    }

    #[test]
    fn remove_source_and_record_access() {
        let mut s = sample_store();
        assert_eq!(s.remove_source("/a.txt"), 3);
        assert_eq!(s.remove_source("/a.txt"), 0);
        assert_eq!(s.remove_source("/nope"), 0);
        assert_eq!(s.len(), 1);
        assert_eq!(s.sources().iter().map(|x| x.source.as_str()).collect::<Vec<_>>(), vec!["/b.txt"]);
        assert_eq!(s.row_of(3), Some(0));
        assert_eq!(s.embedding_matrix().len(), 4);

        assert_eq!(s.record_access(&[3, 3, 99], 500), 2);
        let m = &s.chunk(3).unwrap().meta;
        assert_eq!((m.access_count, m.last_accessed), (2, Some(500)));
    }

    #[test]
    fn source_importance_is_per_source_and_survives_save() {
        let mut s = sample_store();
        assert_eq!(s.source_importance("/a.txt"), None);
        assert_eq!(s.set_source_importance("/a.txt", Some(0.75)), 3);
        assert_eq!(s.set_source_importance("/a.txt", Some(0.75)), 0, "no change, nothing counted");
        assert_eq!(s.set_source_importance("/nope", Some(1.0)), 0);
        assert_eq!(s.source_importance("/a.txt"), Some(0.75));
        assert_eq!(s.source_importance("/b.txt"), None, "other sources untouched");
        assert!(s.chunks().iter().filter(|c| c.source == "/b.txt").all(|c| c.meta.importance.is_none()));

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        s.save(&path).unwrap();
        let back = KnowledgeStore::open(&path).unwrap();
        assert_eq!(back.source_importance("/a.txt"), Some(0.75));
        assert_eq!(back.chunk(0).unwrap().meta.importance, Some(0.75));
    }

    #[test]
    fn neighbors_stay_within_source_and_section() {
        let mut s = KnowledgeStore::new("test:unit", 2);
        let d = Document {
            source: "/doc.md".into(),
            title: "Doc".into(),
            format: "markdown".into(),
            sections: vec![],
            content_hash: "h".into(),
        };
        let mk = |h: &str, t: &str, o: u32| Chunk { heading_path: vec![h.into()], text: t.into(), embed_text: t.into(), ordinal: o };
        // Given out of order on purpose: ids follow ordinals.
        let chunks = vec![mk("B", "b0", 2), mk("A", "a0", 0), mk("A", "a1", 1), mk("B", "b1", 3)];
        s.upsert_document(&d, chunks, vec![vec![1.0, 0.0]; 4]).unwrap();
        let text = |c: Option<&StoredChunk>| c.map(|c| c.text.clone());
        let id_of = |t: &str| s.chunks().iter().find(|c| c.text == t).unwrap().id;
        assert_eq!(s.source("/doc.md").unwrap().chunk_ids, vec![0, 1, 2, 3]);
        let n = s.neighbors(id_of("a1"));
        assert_eq!((text(n.prev), text(n.next)), (Some("a0".into()), None), "section boundary");
        let n = s.neighbors(id_of("b0"));
        assert_eq!((text(n.prev), text(n.next)), (None, Some("b1".into())));
        let n = s.neighbors(id_of("a0"));
        assert_eq!((text(n.prev), text(n.next)), (None, Some("a1".into())));
        assert!(s.neighbors(999).prev.is_none());
    }

    #[test]
    fn save_and_open_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("knowledge.bin");
        let mut s = sample_store();
        s.record_access(&[1], 777);
        s.save(&path).unwrap();
        let t = KnowledgeStore::open(&path).unwrap();
        assert_eq!(t.header(), s.header());
        assert_eq!(t.chunks(), s.chunks());
        assert_eq!(t.embedding_matrix(), s.embedding_matrix());
        assert_eq!(t.sources(), s.sources());
        assert_eq!(t.chunk(1).unwrap().meta.access_count, 1);
        assert_eq!(t.stats(), s.stats());
        // Only the store file is left behind (no temp files).
        let names: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["knowledge.bin"]);
        // Ids keep counting after a reload.
        let mut t = t;
        let (d, c) = doc("/z.txt", "hz", &["zed"]);
        t.upsert_document(&d, c, vec![unit(4, 1)]).unwrap();
        assert_eq!(t.source("/z.txt").unwrap().chunk_ids, vec![4]);
    }

    #[test]
    fn open_errors_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        assert!(matches!(KnowledgeStore::open(&path), Err(StoreError::NotFound { .. })));

        fs::write(&path, b"").unwrap();
        let e = KnowledgeStore::open(&path).unwrap_err();
        assert!(matches!(e, StoreError::NotAStore { .. }), "{e}");

        fs::write(&path, b"SAGEHDC\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        let e = KnowledgeStore::open(&path).unwrap_err();
        assert!(e.to_string().contains("not a SAGE knowledge store (wrong magic bytes)"), "{e}");

        let mut future = MAGIC.to_vec();
        future.extend_from_slice(&3u32.to_le_bytes());
        future.extend_from_slice(&[0u8; 32]);
        fs::write(&path, &future).unwrap();
        let e = KnowledgeStore::open(&path).unwrap_err();
        assert!(matches!(e, StoreError::UnsupportedVersion { found: 3, supported: 2, .. }));
        assert!(e.to_string().contains("upgrade SAGE"), "{e}");

        // A directory where the file should be.
        let e = KnowledgeStore::open(dir.path()).unwrap_err();
        assert!(matches!(e, StoreError::Io { .. } | StoreError::NotAStore { .. }), "{e:?}");
    }

    #[test]
    fn corrupt_files_are_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        sample_store().save(&path).unwrap();
        let good = fs::read(&path).unwrap();

        // Truncated anywhere after the prefix.
        for cut in [12, PREFIX_LEN + 5, good.len() / 2, good.len() - 9, good.len() - 1] {
            fs::write(&path, &good[..cut]).unwrap();
            let e = KnowledgeStore::open(&path).unwrap_err();
            assert!(matches!(e, StoreError::Corrupt { .. }), "cut at {cut}: {e:?}");
        }
        // Extended.
        let mut longer = good.clone();
        longer.extend_from_slice(&[0; 4]);
        fs::write(&path, &longer).unwrap();
        assert!(matches!(KnowledgeStore::open(&path), Err(StoreError::Corrupt { .. })));
        // A flipped bit anywhere past the version (text, ids, embeddings, checksum).
        for pos in [PREFIX_LEN + 3, PREFIX_LEN + 40, good.len() / 2, good.len() - 20, good.len() - 3] {
            let mut bad = good.clone();
            bad[pos] ^= 0x10;
            fs::write(&path, &bad).unwrap();
            let e = KnowledgeStore::open(&path).unwrap_err();
            assert!(matches!(e, StoreError::Corrupt { .. }), "flip at {pos}: {e:?}");
            assert!(e.to_string().contains("was not modified"));
        }
        // A huge declared metadata length doesn't allocate, it errors.
        let mut huge = good.clone();
        huge[10..18].copy_from_slice(&u64::MAX.to_le_bytes());
        fs::write(&path, &huge).unwrap();
        assert!(matches!(KnowledgeStore::open(&path), Err(StoreError::Corrupt { .. })));
    }

    #[test]
    fn failed_save_leaves_old_file_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let mut v1 = sample_store();
        v1.save(&path).unwrap();
        let before = fs::read(&path).unwrap();

        let mut v2 = v1.clone();
        v2.remove_source("/a.txt");
        fail_point::arm();
        let e = v2.save(&path).unwrap_err();
        assert!(e.to_string().contains("injected failure"), "{e}");
        assert_eq!(fs::read(&path).unwrap(), before, "old store untouched");
        assert_eq!(KnowledgeStore::open(&path).unwrap().len(), 4);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "temp file cleaned up");

        // The next save works and replaces it.
        v2.save(&path).unwrap();
        assert_eq!(KnowledgeStore::open(&path).unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn save_through_a_symlink_replaces_its_target_and_keeps_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let ext = dir.path().join("ext");
        fs::create_dir(&ext).unwrap();
        let real = ext.join("knowledge.bin");
        let link = dir.path().join("knowledge.bin");
        sample_store().save(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let mut v2 = KnowledgeStore::open(&link).unwrap();
        v2.remove_source("/a.txt");
        v2.save(&link).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link is kept");
        assert_eq!(KnowledgeStore::open(&real).unwrap().len(), 1, "the real store was updated");
        // No temp file was left in either directory; the log is next to the real store.
        assert!(ext.join("knowledge.log").exists());
        assert_eq!(fs::read_dir(&ext).unwrap().count(), 2);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_store_symlink_is_an_error_and_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("knowledge.bin");
        let legacy = dir.path().join("hdc_store.bin");
        std::os::unix::fs::symlink(dir.path().join("unmounted/knowledge.bin"), &link).unwrap();
        let e = KnowledgeStore::open_or_migrate(&link, &legacy).unwrap_err();
        assert!(e.to_string().contains("symlink whose target is missing"), "{e}");
        let e = sample_store().save(&link).unwrap_err();
        assert!(e.to_string().contains("symlink whose target is missing"), "{e}");
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link is untouched");
    }

    #[cfg(unix)]
    #[test]
    fn save_keeps_the_stores_permissions_and_creates_new_stores_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        sample_store().save(&path).unwrap();
        assert_eq!(mode(&path), 0o600, "a new store is owner-only");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        sample_store().save(&path).unwrap();
        assert_eq!(mode(&path), 0o640, "a later save keeps the mode the user chose");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        sample_store().save(&path).unwrap();
        assert_eq!(mode(&path), 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_directory_fsync_after_the_rename_is_not_a_failed_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        sample_store().save(&path).unwrap();
        let mut v2 = sample_store();
        v2.remove_source("/a.txt");
        // EINVAL: what a filesystem without directory fsync (vboxsf) returns.
        fail_point::arm_dir_sync(22);
        v2.save(&path).unwrap();
        assert_eq!(KnowledgeStore::open(&path).unwrap().len(), 1);
        // Any other error after the rename is a warning, not an error: the write landed.
        let mut v3 = v2.clone();
        v3.remove_source("/b.txt");
        fail_point::arm_dir_sync(5); // EIO
        v3.save(&path).unwrap();
        assert_eq!(KnowledgeStore::open(&path).unwrap().len(), 0);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "base and log, no temp file left");
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_on_a_removed_lock_file_is_not_a_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let lock_path = WriteLock::lock_path_for(&path);
        let (file, _) = WriteLock::open_lock_file(&path).unwrap();
        assert!(WriteLock::still_at(&file, &lock_path));
        // A pack being fired removes the lock file after this opener opened it.
        fs::remove_file(&lock_path).unwrap();
        assert!(!WriteLock::still_at(&file, &lock_path));
        // try_acquire takes a lock on the file that is at the path now.
        let lock = WriteLock::try_acquire(&path).unwrap();
        assert!(WriteLock::still_at(&lock.file, &lock_path));
    }

    #[test]
    fn write_lock_excludes_second_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data").join("knowledge.bin");
        let lock = WriteLock::try_acquire(&path).unwrap();
        assert_eq!(lock.lock_path(), dir.path().join("data").join("knowledge.bin.lock"));
        let e = WriteLock::try_acquire(&path).unwrap_err();
        assert!(matches!(e, StoreError::Locked { .. }));
        assert!(e.to_string().contains("another sage process is writing"), "{e}");

        // A blocking acquire waits for the holder.
        let (tx, rx) = std::sync::mpsc::channel();
        let p2 = path.clone();
        let waiter = std::thread::spawn(move || {
            let l = WriteLock::acquire(&p2).unwrap();
            tx.send(()).unwrap();
            drop(l);
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "acquired while held");
        lock.release();
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("waiter got the lock after release");
        waiter.join().unwrap();
        // Free again.
        WriteLock::try_acquire(&path).unwrap();
    }

    #[test]
    fn stale_temp_files_are_removed_only_under_the_stores_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        sample_store().save(&path).unwrap();
        let before = fs::read(&path).unwrap();
        // What `save` leaves behind when its process is killed between creating and renaming
        // its temp file, plus files that only look similar.
        let stale = [".knowledge.bin.tmp-4242-17-0", ".knowledge.bin.tmp-4243-99-3"];
        for s in stale {
            fs::write(dir.path().join(s), b"half a store").unwrap();
        }
        let keep = [".other.bin.tmp-1-1-0", "knowledge.bin.tmp-1-1-0", "notes.txt"];
        for k in keep {
            fs::write(dir.path().join(k), b"keep me").unwrap();
        }
        fs::create_dir(dir.path().join(".knowledge.bin.tmp-dir")).unwrap();

        // The lock of another store proves nothing about this one.
        let other = WriteLock::try_acquire(&dir.path().join("other.bin")).unwrap();
        assert_eq!(KnowledgeStore::remove_stale_temp_files(&path, &other), 0);
        assert!(dir.path().join(stale[0]).exists());
        drop(other);

        let lock = WriteLock::try_acquire(&path).unwrap();
        assert_eq!(KnowledgeStore::remove_stale_temp_files(&path, &lock), 2);
        for s in stale {
            assert!(!dir.path().join(s).exists(), "{s} removed");
        }
        for k in keep {
            assert!(dir.path().join(k).exists(), "{k} kept");
        }
        assert!(dir.path().join(".knowledge.bin.tmp-dir").is_dir(), "directories are never removed");
        assert_eq!(fs::read(&path).unwrap(), before, "the store itself is untouched");
        assert_eq!(KnowledgeStore::remove_stale_temp_files(&path, &lock), 0);
    }

    #[test]
    fn open_or_migrate_prefers_existing_store_and_never_hides_errors() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        let kp = crate::paths::knowledge_store_path();
        let lp = crate::paths::legacy_hdc_store_path();
        assert!(KnowledgeStore::open_or_migrate_default().unwrap().is_none());

        let mut legacy = crate::hdc::HdcStore::new(384);
        legacy.insert(&unit(384, 0), "Title: Emma Author: Jane Austen\n\nEmma Woodhouse, handsome.", 0.9);
        legacy.save(&lp).unwrap();
        let (s, origin) = KnowledgeStore::open_or_migrate_default().unwrap().unwrap();
        assert_eq!(origin, Origin::Migrated { legacy_path: lp.clone(), entries: 1 });
        assert_eq!(s.embedder_id(), "fastembed:all-minilm-l6-v2");
        assert!(!kp.exists(), "migration doesn't save; the caller decides");

        sample_store().save(&kp).unwrap();
        let (s, origin) = KnowledgeStore::open_or_migrate_default().unwrap().unwrap();
        assert_eq!((origin, s.len()), (Origin::Opened, 4));

        fs::write(&kp, b"garbage garbage garbage").unwrap();
        assert!(KnowledgeStore::open_or_migrate_default().is_err(), "a damaged store is not replaced by a migration");
    }

    #[test]
    fn reembedded_keeps_everything_but_vectors() {
        let s = sample_store();
        let t = s.reembedded("other:model", 2, vec![vec![1.0, 0.0]; 4]).unwrap();
        assert_eq!((t.embedder_id(), t.dim()), ("other:model", 2));
        assert_eq!(t.chunks(), s.chunks());
        assert_eq!(t.sources(), s.sources());
        assert!(s.reembedded("x", 2, vec![vec![1.0, 0.0]; 3]).is_err());
        assert!(matches!(s.reembedded("x", 2, vec![vec![1.0]; 4]), Err(StoreError::DimMismatch { .. })));
    }

    // ── Format 2: base + append-only log ─────────────────────────────────────────────────────

    /// Same contents, embeddings bit for bit.
    fn same(a: &KnowledgeStore, b: &KnowledgeStore) -> bool {
        a.header == b.header
            && a.sources == b.sources
            && a.chunks == b.chunks
            && a.embeddings.iter().map(|x| x.to_bits()).eq(b.embeddings.iter().map(|x| x.to_bits()))
    }

    #[test]
    fn saves_append_to_the_log_and_replay_to_the_same_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let mut s = sample_store();
        s.save(&path).unwrap(); // a new store: one whole base, no log
        assert!(!log.exists());
        assert_eq!(s.generation(), 1);
        let base = fs::read(&path).unwrap();
        // Every kind of change, over three saves.
        let (d, c) = doc("/c.txt", "h3", &["gamma one", "gamma two"]);
        s.upsert_document_at(&d, c, vec![unit(4, 2), unit(4, 3)], 300).unwrap();
        s.save(&path).unwrap();
        let (d, c) = doc("/a.txt", "h1b", &["alpha replaced"]);
        s.upsert_document_at(&d, c, vec![unit(4, 1)], 400).unwrap();
        assert_eq!(s.record_access(&[4, 5, 999], 450), 2);
        s.save(&path).unwrap();
        assert_eq!(s.set_source_importance("/c.txt", Some(0.7)), 2);
        assert_eq!(s.remove_source("/b.txt"), 1);
        s.save(&path).unwrap();
        s.save(&path).unwrap(); // nothing new: no record
        assert_eq!(fs::read(&path).unwrap(), base, "appends never rewrite the base");
        let st = s.disk_state().unwrap();
        assert_eq!((st.log_records, st.generation), (3, 4));
        assert_eq!(fs::metadata(&log).unwrap().len(), st.log_bytes);
        let back = KnowledgeStore::open(&path).unwrap();
        assert!(same(&back, &s));
        assert_eq!((back.generation(), back.has_unsaved_changes()), (4, false));

        // Compaction folds the log into a new base: same contents, same generation.
        let mut c = back.clone();
        let r = c.compact(&path).unwrap();
        assert!(r.rewrote && r.log_bytes_before == st.log_bytes && r.base_bytes_after == fs::metadata(&path).unwrap().len());
        assert!(!log.exists());
        let back = KnowledgeStore::open(&path).unwrap();
        assert!(same(&back, &s));
        assert_eq!(back.generation(), 4);
        assert!(!c.compact(&path).unwrap().rewrote, "nothing to fold in");
        // Appends go on after it.
        c.remove_source("/a.txt");
        c.save(&path).unwrap();
        assert!(log.exists());
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &c));
    }

    #[test]
    fn the_log_is_compacted_automatically_past_the_policy_limits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let mut s = sample_store();
        s.set_compaction_policy(CompactionPolicy { max_records: 3, ..CompactionPolicy::default() });
        s.save(&path).unwrap();
        for i in 0..3 {
            s.record_access(&[0], 10 + i);
            s.save(&path).unwrap();
        }
        assert!(!log_path_for(&path).exists(), "the third record triggered a compaction");
        assert_eq!(s.disk_state().unwrap().log_records, 0);
        s.set_compaction_policy(CompactionPolicy { max_records: 2, ..CompactionPolicy::manual() });
        for i in 0..3 {
            s.record_access(&[0], 20 + i);
            s.save(&path).unwrap();
        }
        assert!(s.log_over_limit() && log_path_for(&path).exists(), "manual: over the limit, not compacted");
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &s));
    }

    #[test]
    fn a_torn_append_is_ignored_and_cut_off_by_the_next_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let mut s = sample_store();
        s.save(&path).unwrap();
        s.remove_source("/b.txt");
        s.save(&path).unwrap();
        let committed = KnowledgeStore::open(&path).unwrap();
        let good_len = fs::metadata(&log).unwrap().len();
        let (d, c) = doc("/c.txt", "h3", &["gamma"]);
        s.upsert_document_at(&d, c, vec![unit(4, 2)], 300).unwrap();
        fail_point::arm_torn_append(20);
        assert!(s.save(&path).is_err());
        assert_eq!(fs::metadata(&log).unwrap().len(), good_len + 20, "half a frame on disk");
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &committed), "a torn frame is not read");
        assert!(s.has_unsaved_changes(), "the change is still pending");
        s.save(&path).unwrap();
        let back = KnowledgeStore::open(&path).unwrap();
        assert!(same(&back, &s));
        assert_eq!(fs::metadata(&log).unwrap().len(), back.disk_state().unwrap().log_bytes, "no garbage left");
        // A log cut inside its header holds nothing committed (logs are created whole).
        let full = fs::read(&log).unwrap();
        fs::write(&log, &full[..17]).unwrap();
        let mut back = KnowledgeStore::open(&path).unwrap();
        assert_eq!(back.generation(), 1);
        back.record_access(&[0], 9);
        back.save(&path).unwrap();
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &back));
    }

    #[test]
    fn damage_before_an_intact_record_is_corruption_not_a_torn_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let mut s = sample_store();
        s.save(&path).unwrap();
        let mut ends = vec![];
        for i in 0..3 {
            s.record_access(&[0], 1000 + i);
            s.save(&path).unwrap();
            ends.push(s.disk_state().unwrap().log_bytes as usize);
        }
        let good = fs::read(&log).unwrap();
        let mut bad = good.clone();
        bad[LOG_HEADER_LEN as usize + 26] ^= 0x40;
        fs::write(&log, &bad).unwrap();
        let e = KnowledgeStore::open(&path).unwrap_err();
        assert!(matches!(e, StoreError::Corrupt { .. }) && e.to_string().contains("later one"), "{e}");
        // The same in the last record can't be told from a torn write: the others load.
        let mut bad = good.clone();
        bad[ends[1] + 26] ^= 0x40;
        fs::write(&log, &bad).unwrap();
        let back = KnowledgeStore::open(&path).unwrap();
        assert_eq!((back.generation(), back.chunk(0).unwrap().meta.access_count), (3, 2));
        // A damaged header, or a log from a newer SAGE, is refused rather than ignored.
        let mut bad = good.clone();
        bad[20] ^= 1;
        fs::write(&log, &bad).unwrap();
        assert!(matches!(KnowledgeStore::open(&path), Err(StoreError::Corrupt { .. })));
        let mut newer = good.clone();
        newer[8] = 9;
        fs::write(&log, &newer).unwrap();
        let e = KnowledgeStore::open(&path).unwrap_err();
        assert!(matches!(e, StoreError::UnsupportedVersion { found: 9, .. }) && e.to_string().contains("upgrade SAGE"), "{e}");
    }

    #[test]
    fn a_compaction_cut_short_at_any_step_loads_the_same_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let mut s = sample_store();
        s.save(&path).unwrap();
        s.remove_source("/b.txt");
        s.save(&path).unwrap();
        let old_log = fs::read(&log).unwrap();
        // Cut short before the rename: the old base and log stay.
        fail_point::arm();
        assert!(s.clone().compact(&path).is_err());
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &s));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "the temp file was removed");
        // Cut short after the rename, before the old log is deleted: it names the old base, so
        // it is ignored …
        s.clone().compact(&path).unwrap();
        fs::write(&log, &old_log).unwrap();
        let mut back = KnowledgeStore::open(&path).unwrap();
        assert!(same(&back, &s));
        // … and the next save replaces it.
        back.record_access(&[0], 77);
        back.save(&path).unwrap();
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &back));
    }

    #[test]
    fn another_writers_records_are_never_appended_over_and_readers_catch_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        sample_store().save(&path).unwrap();
        let mut a = KnowledgeStore::open(&path).unwrap();
        let mut b = KnowledgeStore::open(&path).unwrap();
        a.remove_source("/a.txt");
        a.save(&path).unwrap();
        // b was loaded before a saved (no lock held): its records assume a store that's gone, so
        // it rewrites the store as it has it (last writer wins, as before format 2).
        b.record_access(&[0], 5);
        b.save(&path).unwrap();
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &b));
        // A reader catches up: appended records, then a compaction, then records again.
        let mut r = KnowledgeStore::open(&path).unwrap();
        assert!(!r.refresh(&path).unwrap());
        b.remove_source("/b.txt");
        b.save(&path).unwrap();
        assert!(r.refresh(&path).unwrap() && same(&r, &b));
        b.compact(&path).unwrap();
        r.refresh(&path).unwrap();
        assert!(same(&r, &b));
        b.record_access(&[0], 6);
        b.save(&path).unwrap();
        assert!(r.refresh(&path).unwrap() && same(&r, &b));
        assert_eq!(r.generation(), b.generation());
        r.record_access(&[0], 7);
        assert!(r.refresh(&path).is_err(), "unsaved changes are never dropped by a refresh");
    }

    #[test]
    fn a_format_1_store_from_sage_0_8_1_reads_and_becomes_format_2_on_its_first_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        // Written by SAGE 0.8.1's store code (see tests/fixtures/store/README.md).
        fs::write(&path, include_bytes!("../../tests/fixtures/store/v1-sage-0.8.1.bin")).unwrap();
        let mut s = KnowledgeStore::open(&path).unwrap();
        assert_eq!((s.len(), s.source_records().len(), s.header().next_id, s.embedder_id()), (7, 3, 9, "test:fixture-v1"));
        assert!(s.source("notes/gamma.md").is_none());
        let delta = s.source("notes/delta.md").unwrap();
        assert_eq!((delta.chunk_ids.as_slice(), delta.content_hash.as_str()), (&[7, 8][..], "hash-delta-2"));
        assert_eq!((s.chunk(0).unwrap().meta.access_count, s.chunk(0).unwrap().meta.last_accessed), (1, Some(1_700_000_020)));
        assert_eq!(s.source_importance("notes/beta.md"), Some(0.9));
        assert_eq!(s.chunk(2).unwrap().text, "Beta one: lighthouses guide ships.");
        assert_eq!(s.header().updated_at, 1_700_000_020);
        let before = s.clone();
        assert!(s.has_unsaved_changes(), "a format-1 store is rewritten by its first save");
        s.save(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap()[6..10], 2u32.to_le_bytes());
        assert!(!log_path_for(&path).exists());
        let mut back = KnowledgeStore::open(&path).unwrap();
        assert!(same(&back, &before));
        back.remove_source("notes/alpha.md");
        back.save(&path).unwrap();
        assert!(log_path_for(&path).exists());
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &back));
    }

    #[test]
    fn a_torn_record_holding_a_frame_lookalike_is_still_a_torn_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let mut s = sample_store();
        s.save(&path).unwrap();
        s.record_access(&[0], 5);
        s.save(&path).unwrap();
        let committed = KnowledgeStore::open(&path).unwrap();
        // Learned text can hold the bytes of a whole frame with a later sequence number (a
        // document crafted to, or quoting a log): plain text, valid UTF-8. Whoever wrote it
        // can't know the store's base id.
        let fake = (0u32..)
            .map(|i| storelog::encode_frame(0x5EED, 9, format!("lookalike {i}").as_bytes()))
            .find(|f| std::str::from_utf8(f).is_ok())
            .unwrap();
        let text = String::from_utf8(fake.clone()).unwrap();
        let (d, c) = doc("/c.txt", "h3", &[&text, "after the lookalike"]);
        s.upsert_document_at(&d, c, vec![unit(4, 2), unit(4, 3)], 300).unwrap();
        s.save(&path).unwrap();
        // A crash cut the append just after the lookalike.
        let bytes = fs::read(&log).unwrap();
        let at = bytes.windows(fake.len()).rposition(|w| w == fake.as_slice()).unwrap();
        fs::write(&log, &bytes[..at + fake.len() + 3]).unwrap();
        let mut back = KnowledgeStore::open(&path).expect("a torn tail, not corruption");
        assert!(same(&back, &committed));
        back.record_access(&[0], 6);
        back.save(&path).unwrap();
        assert!(same(&KnowledgeStore::open(&path).unwrap(), &back));
    }

    #[test]
    fn a_refresh_that_fails_leaves_the_store_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let mut w = sample_store();
        w.save(&path).unwrap();
        w.record_access(&[0], 7);
        w.save(&path).unwrap();
        let mut r = KnowledgeStore::open(&path).unwrap();
        let before = KnowledgeStore::open(&path).unwrap();
        w.remove_source("/b.txt");
        w.save(&path).unwrap();
        let damaged_at = w.disk_state().unwrap().log_bytes as usize;
        w.record_access(&[1], 8);
        w.save(&path).unwrap();
        w.record_access(&[2], 9);
        w.save(&path).unwrap();
        let good = fs::read(&log).unwrap();
        let mut bad = good.clone();
        bad[damaged_at + 26] ^= 0x40; // the record after the removal; a later one is intact
        fs::write(&log, &bad).unwrap();
        assert!(r.refresh(&path).is_err());
        assert!(same(&r, &before), "nothing half-applied");
        r.validate().unwrap();
        fs::write(&log, &good).unwrap();
        assert!(r.refresh(&path).unwrap());
        assert!(same(&r, &w), "each record applied once");
    }

    #[test]
    fn a_refresh_never_takes_a_newer_or_damaged_log_for_a_stale_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let mut w = sample_store();
        w.save(&path).unwrap();
        let mut r = KnowledgeStore::open(&path).unwrap(); // no log yet
        w.record_access(&[0], 7);
        w.save(&path).unwrap(); // starts the log of the same base
        let good = fs::read(&log).unwrap();
        // The same log as a newer SAGE would write it (log_version 2, header checksum fixed).
        let mut newer = good.clone();
        newer[8] = 2;
        let mut sum = Checksum::new();
        sum.update(&newer[..32]);
        newer[32..40].copy_from_slice(&sum.finish().to_le_bytes());
        fs::write(&log, &newer).unwrap();
        let e = r.refresh(&path).unwrap_err();
        assert!(matches!(e, StoreError::UnsupportedVersion { found: 2, .. }), "{e}");
        // A damaged header, to a reader that loaded the base alone (a log shorter than its
        // header holds nothing).
        fs::write(&log, b"").unwrap();
        let mut r = KnowledgeStore::open(&path).unwrap();
        let mut damaged = good.clone();
        damaged[20] ^= 1;
        fs::write(&log, &damaged).unwrap();
        assert!(matches!(r.refresh(&path), Err(StoreError::Corrupt { .. })));
        fs::write(&log, &good).unwrap();
        assert!(r.refresh(&path).unwrap());
        assert!(same(&r, &w));
    }

    #[test]
    fn the_log_sits_next_to_its_base() {
        assert_eq!(log_path_for(Path::new("/d/knowledge.bin")), Path::new("/d/knowledge.log"));
        assert_eq!(log_path_for(Path::new("/d/store")), Path::new("/d/store.log"));
        assert_eq!(log_path_for(Path::new("/d/x.log")), Path::new("/d/x.log.log"));
    }
}
