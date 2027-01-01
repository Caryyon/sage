//! The application layer every SAGE front end goes through (the CLI today; chat, MCP and
//! specialists next), so they all learn, search, answer and forget the same way.
//! See docs/v0.7-learning-design.md.
//!
//! ```no_run
//! use sage::app::{AskOptions, LearnOptions, Sage, SearchOptions};
//! # fn main() -> Result<(), sage::app::AppError> {
//! let mut sage = Sage::open()?;
//! let report = sage.learn(&["notes/".into()], &LearnOptions { recursive: true, ..Default::default() })?;
//! println!("{} files added", report.added);
//! let hits = sage.search("staging port", &SearchOptions::default())?;
//! let (answer, _retrieval) = sage.ask("Which port does staging use?", &AskOptions::default())?;
//! println!("{} ({} hits)", answer.text, hits.hits.len());
//! # Ok(()) }
//! ```
//!
//! # Data
//!
//! Everything lives in one data directory (`paths::sage_home()` for [`Sage::open`]):
//! - `knowledge.bin`: the [`KnowledgeStore`]. Opened lazily on first use.
//! - `hdc_store.bin`: a v0.6 store. When `knowledge.bin` doesn't exist yet it is imported in
//!   memory, **read-only**, and keeps its embedder (`fastembed:all-minilm-l6-v2` or
//!   `ollama:nomic-embed-text`). The first write (learn, remember, forget, reindex) saves
//!   `knowledge.bin` and prints "Upgraded N memories from the v0.6 store; hdc_store.bin kept
//!   as a backup" once. `sage reindex` moves such a store to the default embedder.
//! - `knowledge.access.jsonl`: append-only record of which chunks answers cited (one JSON
//!   line per non-abstained `ask`). It is folded into the store's `MemoryMeta`
//!   (`access_count`, `last_accessed`) the next time the store is written anyway, so an ask
//!   never rewrites a large store. Lines carry the store's `created_at`, so records for a
//!   store that was deleted and rebuilt are ignored. v0.7 never ranks by these fields.
//! - `config.toml`: `[llm]` decides the answer engine ([`crate::answer::select_engine`]).
//!
//! # Writes
//!
//! Every write takes the store's [`WriteLock`] without waiting (a second writer gets "another
//! sage process is writing ..."), re-reads the store under the lock so no concurrent update is
//! lost, and saves atomically once at the end. A store that can't be read is an error and is
//! never replaced. A failure on one file during `learn` is reported for that file and never
//! loses the others' work.
//!
//! # Importance
//!
//! Explicit user signals are recorded in `MemoryMeta::importance` (design doc, "where the
//! affect signals come from"): a `remember`ed note gets [`IMPORTANCE_REMEMBERED`], anything
//! marked `--important` gets [`IMPORTANCE_MARKED`], and re-learning a changed file keeps the
//! importance its old version had. Recorded only; v0.7 ranking ignores it.

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use crate::answer::{self, Answer, AnswerError, AnswerOptions};
use crate::config::{self, LlmProvider, SageConfig};
use crate::corrections::update::{Scope as CorrectionScope, LEARN_BACKLOG_LIMIT};
use crate::embed::{self, EmbedError, Embedder, Reranker};
use crate::ingest::{self, SkipReason};
use crate::knowledge::chunk::{embed_text_for, estimate_tokens};
use crate::knowledge::lexical;
use crate::knowledge::retrieve::SearchIndex;
use crate::knowledge::store::{CompactReport, CompactionPolicy, DiskState, SourceInfo, StoreStats, NOTE_FORMAT, NOTE_TITLE};
use crate::knowledge::{
    chunk_document, Confidence, Document, KnowledgeStore, Origin, RetrievalResult, RetrieveError, RetrieveOptions,
    Retriever, Section, StoreError, UpsertOutcome, WriteLock,
};
use crate::paths;

/// `MemoryMeta::importance` of a note stored with `sage remember` (an explicit user signal).
pub const IMPORTANCE_REMEMBERED: f32 = 0.75;
/// `MemoryMeta::importance` of anything marked `--important`.
pub const IMPORTANCE_MARKED: f32 = 1.0;

/// File name of the knowledge store inside the data directory.
pub const KNOWLEDGE_FILE: &str = "knowledge.bin";
/// File name of the v0.6 store inside the data directory.
pub const LEGACY_FILE: &str = "hdc_store.bin";
/// File name of the append-only access log inside the data directory.
pub const ACCESS_LOG_FILE: &str = "knowledge.access.jsonl";
/// Where an access log goes while it is being folded into the store.
const ACCESS_FOLDING_FILE: &str = "knowledge.access.jsonl.folding";
/// Serialises appends to the access log with folding it.
const ACCESS_LOCK_FILE: &str = "knowledge.access.lock";

/// Chunks embedded per call (one progress-bar step).
const EMBED_BATCH: usize = 64;

/// Prefix of the sources `sage remember` creates.
pub const NOTE_PREFIX: &str = "note:";

// ── Errors ───────────────────────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub enum AppError {
    /// The knowledge store couldn't be read, written or locked.
    Store(StoreError),
    /// An embedder couldn't be loaded or failed.
    Embedder { id: String, error: EmbedError, hint: Option<String> },
    /// Retrieval failed.
    Retrieve(RetrieveError),
    /// The LLM couldn't be selected or failed while answering.
    Answer(AnswerError),
    /// `--embedder` doesn't match the store's embedder.
    EmbedderConflict { store: String, requested: String },
    /// `forget` / `resolve_sources`: nothing matches.
    UnknownSource(String),
    /// More than one source matches where one was required.
    AmbiguousSource { query: String, matches: Vec<String> },
    /// There is no knowledge store yet.
    NothingLearned,
    /// Bad arguments.
    InvalidInput(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Store(e) => write!(f, "{e}"),
            AppError::Embedder { error, hint, .. } => {
                write!(f, "{error}")?;
                if let Some(h) = hint {
                    write!(f, "\n  {h}")?;
                }
                Ok(())
            }
            AppError::Retrieve(e) => write!(f, "{e}"),
            AppError::Answer(e) => write!(f, "{e}"),
            AppError::EmbedderConflict { store, requested } => write!(
                f,
                "this knowledge store was built with embedder '{store}', so --embedder {requested} can't be used \
                 for new documents (vectors from different embedders can't be compared). Learn without \
                 --embedder to keep using '{store}', or move the whole store with `sage reindex --embedder {requested}`"
            ),
            AppError::UnknownSource(q) => {
                write!(f, "nothing learned matches '{q}'. `sage sources` lists what SAGE has learned")
            }
            AppError::AmbiguousSource { query, matches } => {
                write!(f, "'{query}' matches {} sources; be more specific: {}", matches.len(), matches.join(", "))
            }
            AppError::NothingLearned => write!(f, "nothing learned yet: feed SAGE documents with `sage learn <files>`"),
            AppError::InvalidInput(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<StoreError> for AppError {
    fn from(e: StoreError) -> Self {
        AppError::Store(e)
    }
}

impl From<RetrieveError> for AppError {
    fn from(e: RetrieveError) -> Self {
        match e {
            RetrieveError::Embed(error) => AppError::Embedder {
                id: String::new(),
                error,
                hint: Some("Search without the embedder with --lexical-only.".into()),
            },
            other => AppError::Retrieve(other),
        }
    }
}

impl From<AnswerError> for AppError {
    fn from(e: AnswerError) -> Self {
        AppError::Answer(e)
    }
}

impl AppError {
    /// True when another process holds the store's write lock.
    pub fn is_locked(&self) -> bool {
        matches!(self, AppError::Store(StoreError::Locked { .. }))
    }
}

/// `StoreError` holds an `io::Error`, which isn't `Clone`; the lazily loaded store keeps its
/// error and hands out equivalent copies.
fn copy_store_error(e: &StoreError) -> StoreError {
    match e {
        StoreError::NotFound { path } => StoreError::NotFound { path: path.clone() },
        StoreError::Io { path, action, source } => StoreError::Io {
            path: path.clone(),
            action,
            source: std::io::Error::new(source.kind(), source.to_string()),
        },
        StoreError::NotAStore { path, reason } => StoreError::NotAStore { path: path.clone(), reason: reason.clone() },
        StoreError::UnsupportedVersion { path, found, supported } => {
            StoreError::UnsupportedVersion { path: path.clone(), found: *found, supported: *supported }
        }
        StoreError::Corrupt { path, reason } => StoreError::Corrupt { path: path.clone(), reason: reason.clone() },
        StoreError::Locked { lock_path } => StoreError::Locked { lock_path: lock_path.clone() },
        StoreError::DimMismatch { expected, found } => StoreError::DimMismatch { expected: *expected, found: *found },
        StoreError::InvalidInput(m) => StoreError::InvalidInput(m.clone()),
        StoreError::Legacy { path, reason } => StoreError::Legacy { path: path.clone(), reason: reason.clone() },
    }
}

// ── Options and reports ──────────────────────────────────────────────────────────────────────

/// A predicate on canonical file paths ([`LearnOptions::allow`]).
#[derive(Clone)]
pub struct PathFilter(pub Arc<dyn Fn(&Path) -> bool + Send + Sync>);

impl PathFilter {
    pub fn new(f: impl Fn(&Path) -> bool + Send + Sync + 'static) -> Self {
        PathFilter(Arc::new(f))
    }

    fn allows(&self, p: &Path) -> bool {
        (self.0)(p)
    }
}

impl fmt::Debug for PathFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PathFilter(..)")
    }
}

/// Why [`Sage::learn`] refused a file its [`LearnOptions::allow`] filter rejected.
pub const REFUSED_BY_FILTER: &str = "resolved outside the allowed directories; nothing from it was stored";

/// What [`Sage::learn`] is doing right now, for front ends that show learning as it happens
/// ([`LearnOptions::on_progress`]; the Observatory animates it). Called on the learning
/// thread, inside the locked write: keep it quick.
#[derive(Debug)]
pub enum LearnProgress<'a> {
    /// A file was read and chunked and is about to be embedded.
    FileStarted { source: &'a str, title: &'a str, chunks: usize },
    /// One embedding batch of that file is done. `ids[i]` is the chunk id `vectors[i]`'s chunk
    /// gets when the file is stored (the store hands out ids in ordinal order, never reused);
    /// `vectors` are as the embedder returned them (not normalised). `done` / `total` count
    /// the file's chunks.
    Embedded { source: &'a str, ids: &'a [u64], vectors: &'a [Vec<f32>], done: usize, total: usize },
    /// The file is in the store (saved when `learn` returns), or failed.
    FileFinished { source: &'a str, outcome: &'a FileOutcome },
}

/// A callback for [`LearnProgress`] ([`LearnOptions::on_progress`]).
#[derive(Clone)]
pub struct ProgressSink(pub Arc<dyn Fn(&LearnProgress<'_>) + Send + Sync>);

impl ProgressSink {
    pub fn new(f: impl Fn(&LearnProgress<'_>) + Send + Sync + 'static) -> Self {
        ProgressSink(Arc::new(f))
    }

    fn emit(&self, p: &LearnProgress<'_>) {
        (self.0)(p)
    }
}

impl fmt::Debug for ProgressSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProgressSink(..)")
    }
}

/// The ids [`KnowledgeStore::upsert_document`] gives `chunks` when the store's next id is
/// `next_id`: consecutive, in ordinal order (a stable sort, as the store does it).
fn ids_on_store(chunks: &[crate::knowledge::Chunk], next_id: u64) -> Vec<u64> {
    let mut order: Vec<usize> = (0..chunks.len()).collect();
    order.sort_by_key(|&i| chunks[i].ordinal);
    let mut ids = vec![0u64; chunks.len()];
    for (rank, i) in order.into_iter().enumerate() {
        ids[i] = next_id + rank as u64;
    }
    ids
}

#[derive(Clone, Debug, Default)]
pub struct LearnOptions {
    /// Descend into subdirectories of directory arguments.
    pub recursive: bool,
    /// Embedder for a **new** store (default [`embed::DEFAULT_EMBEDDER`]). For an existing,
    /// non-empty store it must match the store's embedder (else
    /// [`AppError::EmbedderConflict`]); `sage reindex` changes a store's embedder.
    pub embedder: Option<String>,
    /// Mark everything learned in this call as important ([`IMPORTANCE_MARKED`]).
    pub important: bool,
    /// Show progress bars on stderr (hidden automatically when stderr isn't a terminal).
    pub progress: bool,
    /// Only learn files this accepts (canonical paths), checked inside the locked write both
    /// on what discovery found and on the path the file was read through, so a file swapped
    /// for a symlink meanwhile is refused ([`REFUSED_BY_FILTER`]) and never stored. The MCP
    /// `learn` tool passes its `learn_roots` check here.
    pub allow: Option<PathFilter>,
    /// Told what is being learned as it happens ([`LearnProgress`]).
    pub on_progress: Option<ProgressSink>,
}

/// What happened to one file.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "lowercase")]
pub enum FileOutcome {
    Added { chunks: usize },
    Replaced { removed: usize, chunks: usize },
    /// Same content hash as the stored version: nothing to do.
    Unchanged,
    /// Not learned by policy (unsupported type, too large, binary, ...) or because there is
    /// nothing to learn in it (an empty file, an HTML page that is all script, a scanned PDF
    /// with no text layer).
    Skipped { reason: String },
    /// Not learned because something went wrong (not found, unreadable, parse or embed error).
    Failed { reason: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileReport {
    /// The canonical path (the store's `source`) when known, else the path as given.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(flatten)]
    pub outcome: FileOutcome,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StoreSummary {
    pub sources: usize,
    pub chunks: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LearnReport {
    pub embedder: String,
    /// Every file that was considered, except entries skipped while walking a directory for
    /// unremarkable reasons (hidden, ignored directories, unsupported types, ...), which are
    /// only counted in `ignored`.
    pub files: Vec<FileReport>,
    pub added: usize,
    pub replaced: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub failed: usize,
    pub ignored: usize,
    pub chunks_added: usize,
    pub chunks_removed: usize,
    pub store: StoreSummary,
    /// Set when this call upgraded a v0.6 store to `knowledge.bin`: how many memories.
    pub upgraded_legacy: Option<usize>,
    /// Whether `knowledge.bin` was written.
    pub saved: bool,
    /// What the corrections check did (`[memory] corrections` on, and the store was written or
    /// had no concept index yet).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrections: Option<CorrectionsReport>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RememberReport {
    /// `note:<first 12 hex digits of the text's SHA-256>`.
    pub source: String,
    pub title: String,
    /// "added", or "unchanged" when the same text was remembered before.
    pub outcome: String,
    pub chunks: usize,
    pub importance: f32,
    pub upgraded_legacy: Option<usize>,
    /// What the corrections check did (`[memory] corrections` on and the note was added).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrections: Option<CorrectionsReport>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForgetReport {
    /// Each forgotten source and how many chunks it had.
    pub sources: Vec<(String, usize)>,
    pub removed: usize,
    pub upgraded_legacy: Option<usize>,
    /// What the corrections update did (records of forgotten passages are dropped).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrections: Option<CorrectionsReport>,
}

/// A document chunked and embedded ahead of the write ([`Sage::prepare_document`]).
#[derive(Clone, Debug)]
pub struct PreparedDoc {
    pub doc: Document,
    chunks: Vec<crate::knowledge::Chunk>,
    vectors: Vec<Vec<f32>>,
    embedder_id: String,
}

impl PreparedDoc {
    /// Chunks it will be stored as.
    pub fn chunks(&self) -> usize {
        self.chunks.len()
    }
}

/// One change for [`Sage::apply_changes`].
#[derive(Clone, Debug)]
pub enum StoreChange {
    /// Store this version of the document's source (replacing any earlier version).
    Upsert(PreparedDoc),
    /// Forget this source.
    Remove(String),
}

impl StoreChange {
    pub fn source(&self) -> &str {
        match self {
            StoreChange::Upsert(p) => &p.doc.source,
            StoreChange::Remove(s) => s,
        }
    }
}

/// What [`Sage::apply_changes`] did with one [`StoreChange`].
#[derive(Clone, Debug, PartialEq)]
pub enum ChangeOutcome {
    Added { chunks: usize },
    Replaced { removed: usize, chunks: usize },
    /// The store already holds this version.
    Unchanged,
    Removed { chunks: usize },
    /// A `Remove` of a source the store doesn't have.
    NotStored,
    Failed { reason: String },
}

#[derive(Clone, Debug, Default)]
pub struct ReindexOptions {
    pub progress: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReindexReport {
    pub from: String,
    pub to: String,
    /// Chunks re-embedded (with `already`: the chunks in the store).
    pub chunks: usize,
    /// The store already used `to` and had no note embedded with its date: nothing was
    /// re-embedded (an out-of-date corrections index is still rebuilt, `corrections`).
    pub already: bool,
    /// Notes whose date was taken out of their embedding (remembered before 0.8.0). When `from`
    /// equals `to`, only their chunks were re-embedded.
    pub notes_undated: usize,
    /// Chunks whose embed text is longer than the new embedder's window (they are truncated
    /// by the model; re-learning their files re-chunks them).
    pub over_window: usize,
    pub upgraded_legacy: Option<usize>,
    /// With corrections on and a corrections index, the index rebuilt inside the same write with
    /// the new embedder (every passage checked again; records and statement vectors of the old
    /// embedder dropped).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrections: Option<CorrectionsReport>,
    /// The dream run after the write to find the last dream's records again with the new embedder
    /// (its number), when `cube.bin` held records of the old one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dream: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchOptions {
    /// Hits to return.
    pub limit: usize,
    /// BM25 only: no embedder is loaded.
    pub lexical_only: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions { limit: 5, lexical_only: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AskOptions {
    /// Never use an LLM: extractive answers or abstentions.
    pub no_llm: bool,
    /// Passages retrieved (and at most this many become sources).
    pub top_k: usize,
    /// BM25 only: no embedder is loaded.
    pub lexical_only: bool,
    /// Append the cited chunks to the access log (CLI `ask`; off for tests and tools).
    pub record_access: bool,
}

impl Default for AskOptions {
    fn default() -> Self {
        AskOptions { no_llm: false, top_k: 5, lexical_only: false, record_access: false }
    }
}

// ── Status ───────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum StoreState {
    /// Nothing learned yet.
    Empty,
    /// `knowledge.bin`.
    Ready { stats: StoreStats, file_bytes: u64 },
    /// A v0.6 `hdc_store.bin`, imported in memory; upgraded on the next write.
    Legacy { stats: StoreStats, legacy_path: PathBuf, entries: usize },
    /// The store exists but can't be read.
    Error { message: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EmbedderStatus {
    pub id: String,
    pub dim: Option<usize>,
    pub max_tokens: Option<usize>,
    /// Bundled, cached, or (Ollama) served right now. Checked without downloading anything.
    pub available_offline: bool,
    /// For `ollama:*`: the server that embeds (texts go there, and it must be reachable).
    pub served_by: Option<String>,
    /// Set when the embedder sends texts to another machine.
    pub remote_notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LlmStatus {
    /// `[llm] provider`.
    pub provider: String,
    /// What `ask` would use: an engine name, "none", or why the configured one is unavailable.
    pub description: String,
    /// Whether `ask` would use an LLM at all.
    pub engine: Option<String>,
    /// Set when passages would leave this machine.
    pub remote_notice: Option<String>,
}

/// The cross-encoder search reranks its best candidates with ([`embed::DEFAULT_RERANKER`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RerankerStatus {
    pub id: String,
    /// Compiled into this binary.
    pub bundled: bool,
    /// Bundled or already downloaded (checked without downloading anything).
    pub available_offline: bool,
    /// Whether hybrid search uses it: available offline and not turned off
    /// ([`Sage::with_reranking`]). Lexical-only search never does.
    pub active: bool,
    /// One line for people: what search does without it, or what it does.
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Status {
    pub version: &'static str,
    pub home: PathBuf,
    pub knowledge_path: PathBuf,
    pub store: StoreState,
    /// The store's embedder (or, with no store, the one `learn` would use).
    pub embedder: EmbedderStatus,
    pub reranker: RerankerStatus,
    pub llm: LlmStatus,
    /// `hdc_store.bin` next to an upgraded `knowledge.bin` (kept as a backup).
    pub legacy_backup: Option<PathBuf>,
    /// v0.6 data under `$SAGE_HOME/.sage` that v0.7 doesn't read (see [`old_layout_dir`]).
    pub old_layout: Option<PathBuf>,
    /// Access records waiting to be folded into the store.
    pub pending_access_records: usize,
    /// Corrections: whether they are on and active, and how many supersessions are recorded.
    pub corrections: CorrectionsStatus,
}

// ── Sage ─────────────────────────────────────────────────────────────────────────────────────

struct Loaded {
    store: KnowledgeStore,
    origin: Origin,
    /// The store's search indexes (BM25, int8 embeddings), built once (on first search or
    /// [`Sage::preload`]) rather than per search. Every change to the store makes a new
    /// `Loaded`, so they are never stale.
    index: OnceLock<Arc<SearchIndex>>,
}

impl Loaded {
    fn new(store: KnowledgeStore, origin: Origin) -> Self {
        Loaded { store, origin, index: OnceLock::new() }
    }

    fn index(&self) -> Arc<SearchIndex> {
        Arc::clone(self.index.get_or_init(|| Arc::new(SearchIndex::build(&self.store))))
    }
}

type NoticeSink = Arc<dyn Fn(&str) + Send + Sync>;

/// One SAGE data directory: its knowledge store, config and (lazily) embedder.
pub struct Sage {
    home: PathBuf,
    config: SageConfig,
    /// Loaded on first use. `Ok(None)`: nothing learned yet.
    store: OnceLock<Result<Option<Loaded>, StoreError>>,
    embedder: Mutex<Option<Arc<dyn Embedder>>>,
    /// The reranker, loaded on first hybrid search; `None` inside: not available offline.
    reranker: OnceLock<Option<Arc<dyn Reranker>>>,
    /// Rerank hybrid searches when the reranker is available (default true).
    rerank: bool,
    /// Retrieval options and calibration for every search (see [`Sage::with_search_profile`]).
    search_base: RetrieveOptions,
    calibration: crate::knowledge::Calibration,
    notice: NoticeSink,
    /// The old-layout warning goes out once, on first use (after the notice sink is set).
    warned_layout: std::sync::atomic::AtomicBool,
    /// How long a write waits for another writer's lock (default: not at all).
    lock_wait: std::time::Duration,
    /// The remote-embedder notice goes out once.
    warned_embedder: std::sync::atomic::AtomicBool,
    /// The "a corrections file can't be read" notice goes out once.
    warned_corrections: std::sync::atomic::AtomicBool,
    /// When saves fold the log into a new base (`None`: the store's default).
    compaction: Option<CompactionPolicy>,
}

impl fmt::Debug for Sage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sage").field("home", &self.home).finish_non_exhaustive()
    }
}

impl Sage {
    /// The data directory [`paths::sage_home`] with its `config.toml`.
    pub fn open() -> Result<Self, AppError> {
        Self::open_at(paths::sage_home())
    }

    /// The data directory `home` (e.g. a specialist's knowledge pack), configured from
    /// `home/config.toml` if present (override with [`Sage::with_config`]). Models are still
    /// cached under [`paths::models_dir`]. Doesn't read the store yet. On first use, warns
    /// (see [`Sage::with_notice_sink`]) about v0.6 data left in `home/.sage`.
    pub fn open_at(home: impl Into<PathBuf>) -> Result<Self, AppError> {
        let home = home.into();
        let config = config::load_config_from(&home.join("config.toml").to_string_lossy());
        let search_base = RetrieveOptions { rerank_candidates: config.search.rerank_candidates, ..RetrieveOptions::default() };
        let sage = Sage {
            home,
            config,
            store: OnceLock::new(),
            embedder: Mutex::new(None),
            reranker: OnceLock::new(),
            rerank: true,
            search_base,
            calibration: crate::knowledge::Calibration::default(),
            notice: Arc::new(|m: &str| eprintln!("{m}")),
            warned_layout: std::sync::atomic::AtomicBool::new(false),
            lock_wait: std::time::Duration::ZERO,
            warned_embedder: std::sync::atomic::AtomicBool::new(false),
            warned_corrections: std::sync::atomic::AtomicBool::new(false),
            compaction: None,
        };
        Ok(sage)
    }

    /// Let writes wait up to `wait` for another sage process that holds the write lock (with
    /// a notice once), instead of failing at once with [`AppError::is_locked`]. The CLI waits;
    /// the library default is not to.
    pub fn with_lock_wait(mut self, wait: std::time::Duration) -> Self {
        self.lock_wait = wait;
        self
    }

    /// Save with `policy` (e.g. [`CompactionPolicy::manual`] in a long-running process that
    /// compacts at a quiet time with [`Sage::compact`]) instead of the store's default.
    pub fn with_compaction_policy(mut self, policy: CompactionPolicy) -> Self {
        self.compaction = Some(policy);
        self
    }

    /// Use this configuration instead of the data directory's `config.toml`.
    pub fn with_config(mut self, config: SageConfig) -> Self {
        self.search_base.rerank_candidates = config.search.rerank_candidates;
        self.config = config;
        self
    }

    /// Where one-line notices go (default: stderr). Front ends that own stdout or stderr (MCP)
    /// route them to their log instead.
    pub fn with_notice_sink(mut self, sink: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.notice = Arc::new(sink);
        self
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn config(&self) -> &SageConfig {
        &self.config
    }

    pub fn knowledge_path(&self) -> PathBuf {
        self.home.join(KNOWLEDGE_FILE)
    }

    pub fn legacy_path(&self) -> PathBuf {
        self.home.join(LEGACY_FILE)
    }

    /// The knowledge store's append-only log (next to the file `knowledge.bin` points to).
    pub fn knowledge_log_path(&self) -> PathBuf {
        let path = self.knowledge_path();
        let target = fs::canonicalize(&path).unwrap_or(path);
        crate::knowledge::store::log_path_for(&target)
    }

    pub fn access_log_path(&self) -> PathBuf {
        self.home.join(ACCESS_LOG_FILE)
    }

    fn notice(&self, msg: &str) {
        (self.notice)(msg)
    }

    fn warn_old_layout_once(&self) {
        if self.warned_layout.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if let Some(dir) = old_layout_dir(&self.home) {
            self.notice(&old_layout_warning(&dir, &self.home));
        }
    }

    // ── Store access ─────────────────────────────────────────────────────────────────────

    fn load_from_disk(&self) -> Result<Option<Loaded>, StoreError> {
        self.warn_old_layout_once();
        Ok(KnowledgeStore::open_or_migrate(&self.knowledge_path(), &self.legacy_path())?
            .map(|(store, origin)| Loaded::new(store, origin)))
    }

    fn loaded(&self) -> Result<Option<&Loaded>, AppError> {
        match self.store.get_or_init(|| self.load_from_disk()) {
            Ok(l) => Ok(l.as_ref()),
            Err(e) => Err(AppError::Store(copy_store_error(e))),
        }
    }

    /// The knowledge store, read on first use (`None`: nothing learned yet). An unreadable
    /// store is an error, every time it is asked for.
    pub fn store(&self) -> Result<Option<&KnowledgeStore>, AppError> {
        Ok(self.loaded()?.map(|l| &l.store))
    }

    /// Where the store came from (`None`: nothing learned yet).
    pub fn origin(&self) -> Result<Option<&Origin>, AppError> {
        Ok(self.loaded()?.map(|l| &l.origin))
    }

    /// The store's embedder id (`None`: nothing learned yet).
    pub fn embedder_id(&self) -> Result<Option<&str>, AppError> {
        Ok(self.store()?.map(|s| s.embedder_id()))
    }

    /// Use `embedder` for its id from now on (learning, searching) instead of loading the
    /// process-wide model, e.g. a private copy from [`embed::private_embedder_for_id`].
    pub fn use_embedder(&self, embedder: Arc<dyn Embedder>) {
        *self.embedder.lock().unwrap_or_else(|p| p.into_inner()) = Some(embedder);
    }

    /// The embedder `id`, loaded once per `Sage` (fastembed models are also shared per process).
    fn embedder(&self, id: &str) -> Result<Arc<dyn Embedder>, AppError> {
        let mut slot = self.embedder.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = slot.as_ref().filter(|e| e.id() == id) {
            return Ok(Arc::clone(e));
        }
        let e: Arc<dyn Embedder> = Arc::from(embed::embedder_for_id(id).map_err(|error| embedder_error(id, error))?);
        if let Some(host) = e.remote_host() {
            if !self.warned_embedder.swap(true, std::sync::atomic::Ordering::Relaxed) {
                self.notice(&embedder_remote_notice(&host));
            }
        }
        *slot = Some(Arc::clone(&e));
        Ok(e)
    }

    // ── Writing ──────────────────────────────────────────────────────────────────────────

    /// Take the write lock (waiting up to [`Sage::with_lock_wait`] if another writer holds
    /// it) and read the store under it.
    fn begin_write(&mut self) -> Result<(WriteLock, Option<Loaded>), AppError> {
        let path = self.knowledge_path();
        let start = Instant::now();
        let mut told = false;
        let lock = loop {
            match WriteLock::try_acquire(&path) {
                Err(StoreError::Locked { .. }) if start.elapsed() < self.lock_wait => {
                    if !told {
                        self.notice("Waiting for another sage process to finish writing the knowledge store…");
                        told = true;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                other => break other?,
            }
        };
        // Whatever happens next, the cached view may be stale: catch it up with the files under
        // the lock (cheap: only the log records saved since it was read), or read them again.
        let loaded = match self.take_refreshed() {
            Some(l) => Some(l),
            None => self.load_from_disk()?,
        };
        Ok((lock, loaded))
    }

    /// The cached view, brought up to date with the store's files ([`KnowledgeStore::refresh`])
    /// with fresh search indexes; `None` (and no cached view) when there was none to refresh
    /// or it couldn't be: then read the store again.
    fn take_refreshed(&mut self) -> Option<Loaded> {
        let path = self.knowledge_path();
        match std::mem::take(&mut self.store).into_inner() {
            Some(Ok(Some(l))) if matches!(l.origin, Origin::Opened) => {
                let mut store = l.store;
                store.refresh(&path).ok().map(|_| Loaded::new(store, Origin::Opened))
            }
            _ => None,
        }
    }

    /// Fold pending access records in, save, and make `loaded` the current view. Returns the
    /// number of legacy memories upgraded by this save, if it was the upgrade.
    fn commit(&mut self, lock: WriteLock, loaded: Loaded) -> Result<Option<usize>, AppError> {
        self.commit_with(lock, loaded, None).map(|(u, _)| u)
    }

    /// [`Sage::commit`], then (with `[memory] corrections` on and `corrections` given) bring
    /// `cube.index.bin` up to date for the saved store while the lock is still held.
    fn commit_with(
        &mut self,
        lock: WriteLock,
        mut loaded: Loaded,
        corrections: Option<CorrectionScope>,
    ) -> Result<(Option<usize>, Option<CorrectionsReport>), AppError> {
        let folding = self.take_access_log();
        if let Some(text) = &folding {
            fold_access_log(&mut loaded.store, text);
        }
        // A save that was killed (kill -9, Ctrl-C) left its store-sized temp file behind;
        // free that space before writing a new one.
        KnowledgeStore::remove_stale_temp_files(&self.knowledge_path(), &lock);
        if let Some(policy) = self.compaction {
            loaded.store.set_compaction_policy(policy);
        }
        loaded.store.save(&self.knowledge_path())?;
        if folding.is_some() {
            // Saved: the folded records are in the store now.
            let _ = fs::remove_file(self.home.join(ACCESS_FOLDING_FILE));
        }
        let upgraded = match &loaded.origin {
            Origin::Migrated { entries, .. } => {
                self.notice(&format!(
                    "Upgraded {entries} memories from the v0.6 store; {LEGACY_FILE} kept as a backup"
                ));
                Some(*entries)
            }
            Origin::Opened => None,
        };
        loaded.origin = Origin::Opened;
        let report = corrections.and_then(|scope| self.update_corrections(&loaded.store, scope));
        self.store = OnceLock::from(Ok(Some(loaded)));
        drop(lock);
        Ok((upgraded, report))
    }

    /// Move the access log aside for folding and return everything pending (including a
    /// leftover from an interrupted fold). `None` when there is nothing.
    fn take_access_log(&self) -> Option<String> {
        let pending = self.access_log_path();
        let folding = self.home.join(ACCESS_FOLDING_FILE);
        // Exclusive against `record_access`'s shared lock: no answer appends to the log
        // between its read and its removal (or after it was renamed away).
        let _guard = if pending.exists() { self.access_lock(true) } else { None };
        if pending.exists() {
            if folding.exists() {
                if let Ok(extra) = fs::read_to_string(&pending) {
                    let ok = OpenOptions::new().append(true).open(&folding).and_then(|mut f| f.write_all(extra.as_bytes()));
                    if ok.is_ok() {
                        let _ = fs::remove_file(&pending);
                    }
                }
            } else if let Err(e) = fs::rename(&pending, &folding) {
                self.notice(&format!("warning: could not fold {}: {e}", pending.display()));
                return None;
            }
        }
        fs::read_to_string(&folding).ok().filter(|t| !t.trim().is_empty())
    }

    // ── learn ────────────────────────────────────────────────────────────────────────────

    /// Learn files and directories: discover → read → skip unchanged → chunk → embed → upsert,
    /// then save once. See [`LearnOptions`] and [`LearnReport`].
    ///
    /// With `[memory] corrections` on (the default), the same write then checks
    /// what was learned for corrections of older memories and updates `cube.index.bin`
    /// ([`LearnReport::corrections`]). Off, it does no corrections work at all.
    pub fn learn(&mut self, paths: &[PathBuf], opts: &LearnOptions) -> Result<LearnReport, AppError> {
        let corrections = self.corrections_enabled();
        self.learn_with(paths, opts, corrections)
    }

    /// [`Sage::learn`], with or without the corrections update.
    fn learn_with(&mut self, paths: &[PathBuf], opts: &LearnOptions, corrections: bool) -> Result<LearnReport, AppError> {
        let start = Instant::now();
        if paths.is_empty() {
            return Err(AppError::InvalidInput("nothing to learn: give one or more files or directories".into()));
        }
        if let Some(id) = &opts.embedder {
            check_embedder_id(id)?;
        }
        let found = ingest::discover_with_skips(paths, opts.recursive);
        let mut files: Vec<FileReport> = Vec::new();
        let mut ignored = 0usize;
        for s in &found.skipped {
            let explicit = paths.iter().any(|p| p == &s.path);
            let (failed, quiet) = match &s.reason {
                SkipReason::NotFound | SkipReason::Unreadable(_) => (true, false),
                SkipReason::TooLarge { .. } | SkipReason::Binary | SkipReason::NotAFile | SkipReason::NonUtf8Path => {
                    (false, false)
                }
                SkipReason::Unsupported => (false, !explicit),
                SkipReason::Hidden
                | SkipReason::IgnoredDirectory
                | SkipReason::SymlinkedDirectory
                | SkipReason::NotRecursive => (false, !explicit),
            };
            let path = s.path.display().to_string();
            let reason = s.reason.to_string();
            if failed {
                files.push(FileReport { path, title: None, outcome: FileOutcome::Failed { reason } });
            } else if quiet {
                ignored += 1;
            } else {
                files.push(FileReport { path, title: None, outcome: FileOutcome::Skipped { reason } });
            }
        }

        let (lock, loaded) = self.begin_write()?;
        let from_disk = loaded.is_some();
        let mut loaded = match loaded {
            Some(mut l) => {
                if let Some(req) = &opts.embedder {
                    if req != l.store.embedder_id() {
                        if !l.store.is_empty() {
                            return Err(AppError::EmbedderConflict {
                                store: l.store.embedder_id().to_string(),
                                requested: req.clone(),
                            });
                        }
                        // Nothing stored: start over with the requested embedder.
                        let e = self.embedder(req)?;
                        l.store = KnowledgeStore::new(e.id(), e.dim());
                    }
                }
                l
            }
            None => {
                let id = opts.embedder.as_deref().unwrap_or(embed::DEFAULT_EMBEDDER);
                let e = self.embedder(id)?;
                Loaded::new(KnowledgeStore::new(e.id(), e.dim()), Origin::Opened)
            }
        };
        let embedder_id = loaded.store.embedder_id().to_string();
        // Chunks with ids from here on are this call's (the corrections check always covers them).
        let new_from = loaded.store.header().next_id;
        let mut dirty = false;

        // Read what changed. Unchanged files are recognised by their bytes' hash, unparsed.
        struct Pending {
            doc: Document,
            chunks: Vec<crate::knowledge::Chunk>,
            report: usize,
        }
        let mut pending: Vec<Pending> = Vec::new();
        let mut embedder: Option<Arc<dyn Embedder>> = None;
        let read_bar = progress_bar(found.files.len() as u64, "Reading", "files", opts.progress && found.files.len() > 1);
        let refused = |files: &mut Vec<FileReport>, path: &str| {
            files.push(FileReport {
                path: path.to_string(),
                title: None,
                outcome: FileOutcome::Skipped { reason: REFUSED_BY_FILTER.to_string() },
            });
        };
        for path in &found.files {
            read_bar.inc(1);
            if opts.allow.as_ref().is_some_and(|a| !a.allows(path)) {
                refused(&mut files, &path.display().to_string());
                continue;
            }
            let Some(source) = path.to_str().map(str::to_string) else {
                // `discover` already skips these; never key a source by a lossy path.
                let reason = SkipReason::NonUtf8Path.to_string();
                files.push(FileReport { path: path.display().to_string(), title: None, outcome: FileOutcome::Skipped { reason } });
                continue;
            };
            let unchanged = fs::read(path)
                .map(|bytes| loaded.store.is_unchanged(&source, &ingest::content_hash(&bytes)))
                .unwrap_or(false);
            if unchanged {
                if opts.important
                    && loaded.store.set_source_importance(&source, Some(IMPORTANCE_MARKED)) > 0
                {
                    dirty = true;
                }
                let title = loaded.store.source_title(&source).map(|t| t.into_owned());
                files.push(FileReport { path: source, title, outcome: FileOutcome::Unchanged });
                continue;
            }
            let doc = match ingest::load_document(path) {
                Ok(d) => d,
                Err(e) => {
                    // No text to learn is a skip, like the policy skips `discover` makes, so one
                    // empty file doesn't fail every `learn` of its directory. Errors fail.
                    let reason = e.reason();
                    let outcome = match e {
                        ingest::IngestError::NoText { .. }
                        | ingest::IngestError::Unsupported { .. }
                        | ingest::IngestError::TooLarge { .. }
                        | ingest::IngestError::Binary { .. } => FileOutcome::Skipped { reason },
                        ingest::IngestError::Encoding { .. }
                        | ingest::IngestError::Parse { .. }
                        | ingest::IngestError::Io { .. } => FileOutcome::Failed { reason },
                    };
                    files.push(FileReport { path: source, title: None, outcome });
                    continue;
                }
            };
            // The path as it resolved while reading (a symlink swapped in since discovery).
            if opts.allow.as_ref().is_some_and(|a| !a.allows(Path::new(&doc.source))) {
                refused(&mut files, &doc.source);
                continue;
            }
            if loaded.store.is_unchanged(&doc.source, &doc.content_hash) {
                files.push(FileReport { path: doc.source.clone(), title: Some(doc.title.clone()), outcome: FileOutcome::Unchanged });
                continue;
            }
            if embedder.is_none() {
                embedder = Some(self.embedder(&embedder_id)?);
            }
            let max_tokens = embedder.as_ref().expect("loaded above").max_tokens();
            let chunks = chunk_document(&doc, max_tokens);
            files.push(FileReport { path: doc.source.clone(), title: Some(doc.title.clone()), outcome: FileOutcome::Unchanged });
            pending.push(Pending { report: files.len() - 1, doc, chunks });
        }
        read_bar.finish_and_clear();

        // Embed and store, file by file, so one failure only costs that file.
        let total: usize = pending.iter().map(|p| p.chunks.len()).sum();
        let bar = progress_bar(total as u64, "Embedding", "chunks", opts.progress);
        for p in pending {
            let e = embedder.as_ref().expect("an embedder is loaded whenever a file is pending");
            let texts: Vec<&str> = p.chunks.iter().map(|c| c.embed_text.as_str()).collect();
            let mut vectors: Vec<Vec<f32>> = Vec::with_capacity(texts.len());
            let mut failure = None;
            // Only worked out for a watcher: the ids these chunks get when stored.
            let ids = opts.on_progress.as_ref().map(|_| ids_on_store(&p.chunks, loaded.store.header().next_id));
            if let Some(sink) = &opts.on_progress {
                sink.emit(&LearnProgress::FileStarted { source: &p.doc.source, title: &p.doc.title, chunks: texts.len() });
            }
            for batch in texts.chunks(EMBED_BATCH) {
                match e.embed_documents(batch) {
                    Ok(v) => {
                        let start = vectors.len();
                        vectors.extend(v);
                        if let (Some(sink), Some(ids)) = (&opts.on_progress, &ids) {
                            let end = vectors.len().min(ids.len());
                            sink.emit(&LearnProgress::Embedded {
                                source: &p.doc.source,
                                ids: &ids[start.min(end)..end],
                                vectors: &vectors[start.min(end)..end],
                                done: end,
                                total: texts.len(),
                            });
                        }
                    }
                    Err(err) => {
                        failure = Some(err.to_string());
                        break;
                    }
                }
                bar.inc(batch.len() as u64);
            }
            let outcome = match failure {
                Some(reason) => FileOutcome::Failed { reason },
                None => {
                    let previous = loaded.store.source_importance(&p.doc.source);
                    match loaded.store.upsert_document(&p.doc, p.chunks, vectors) {
                        Ok(out) => {
                            dirty = true;
                            let importance = match (previous, opts.important) {
                                (_, true) => Some(IMPORTANCE_MARKED),
                                (prev, false) => prev,
                            };
                            if importance.is_some() {
                                loaded.store.set_source_importance(&p.doc.source, importance);
                            }
                            match out {
                                UpsertOutcome::Added { added } => FileOutcome::Added { chunks: added },
                                UpsertOutcome::Replaced { removed, added } => FileOutcome::Replaced { removed, chunks: added },
                                UpsertOutcome::Unchanged => FileOutcome::Unchanged,
                            }
                        }
                        Err(err) => FileOutcome::Failed { reason: err.to_string() },
                    }
                }
            };
            if let Some(sink) = &opts.on_progress {
                sink.emit(&LearnProgress::FileFinished { source: &p.doc.source, outcome: &outcome });
            }
            files[p.report].outcome = outcome;
        }
        bar.finish_and_clear();

        let store = StoreSummary { sources: loaded.store.sources().len(), chunks: loaded.store.len() };
        if let Some(e) = embedder {
            // Keep the loaded model for searches through this Sage (and the corrections check).
            *self.embedder.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
        }
        let scope = corrections.then_some(CorrectionScope::Learned { new_from, backlog_limit: LEARN_BACKLOG_LIMIT });
        let (saved, upgraded_legacy, corrections) = if dirty {
            let (upgraded, report) = self.commit_with(lock, loaded, scope)?;
            (true, upgraded, report)
        } else {
            // Nothing changed. A store from before corrections gets its index on this learn, and
            // an index of another embedder (or of an unrecorded one) is rebuilt with the store's.
            let report = match scope {
                Some(scope)
                    if from_disk
                        && !loaded.store.is_empty()
                        && (!self.home.join(crate::corrections::format::INDEX_FILE).exists()
                            || self.corrections_index_out_of_date(&loaded.store)) =>
                {
                    self.update_corrections(&loaded.store, scope)
                }
                _ => None,
            };
            drop(lock);
            // Keep what was read; a store that exists only in memory (nothing could be
            // learned into a new one) is not kept: there is still nothing on disk.
            if from_disk {
                self.store = OnceLock::from(Ok(Some(loaded)));
            }
            (false, None, report)
        };

        let count = |f: fn(&FileOutcome) -> bool| files.iter().filter(|r| f(&r.outcome)).count();
        Ok(LearnReport {
            embedder: embedder_id,
            added: count(|o| matches!(o, FileOutcome::Added { .. })),
            replaced: count(|o| matches!(o, FileOutcome::Replaced { .. })),
            unchanged: count(|o| matches!(o, FileOutcome::Unchanged)),
            skipped: count(|o| matches!(o, FileOutcome::Skipped { .. })),
            failed: count(|o| matches!(o, FileOutcome::Failed { .. })),
            chunks_added: files
                .iter()
                .map(|r| match r.outcome {
                    FileOutcome::Added { chunks } | FileOutcome::Replaced { chunks, .. } => chunks,
                    _ => 0,
                })
                .sum(),
            chunks_removed: files
                .iter()
                .map(|r| match r.outcome {
                    FileOutcome::Replaced { removed, .. } => removed,
                    _ => 0,
                })
                .sum(),
            files,
            ignored,
            store,
            upgraded_legacy,
            saved,
            corrections,
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    }

    // ── remember ─────────────────────────────────────────────────────────────────────────

    /// Store `text` as a note of its own (`note:<sha256 prefix>`, shown as "Note from <date>").
    /// The date is not part of what is embedded or indexed: the stored title is "Note", and the
    /// date comes from when it was learned. Remembering the same text again is a no-op (except
    /// that `important` still marks it).
    ///
    /// The text gets the same character cleanup as learned files: control characters other
    /// than newlines and tabs (terminal escape sequences an MCP client could send) are dropped.
    pub fn remember(&mut self, text: &str, important: bool) -> Result<RememberReport, AppError> {
        self.remember_from(text, important, None)
    }

    /// [`Sage::remember`] for a note someone other than the user wrote: `origin` ("via MCP,
    /// written by claude-code") goes into the note's title, so `sage sources` and every search
    /// hit show where it came from.
    pub fn remember_from(&mut self, text: &str, important: bool, origin: Option<&str>) -> Result<RememberReport, AppError> {
        let corrections = self.corrections_enabled();
        self.remember_with(text, important, origin, corrections)
    }

    /// [`Sage::remember_from`], with or without the corrections update.
    fn remember_with(
        &mut self,
        text: &str,
        important: bool,
        origin: Option<&str>,
        corrections: bool,
    ) -> Result<RememberReport, AppError> {
        let cleaned = ingest::clean_chars(text);
        let text = cleaned.trim();
        if text.is_empty() {
            return Err(AppError::InvalidInput("nothing to remember: the text is empty".into()));
        }
        let hash = ingest::content_hash(text.as_bytes());
        let source = format!("{NOTE_PREFIX}{}", &hash[..12]);
        let importance = if important { IMPORTANCE_MARKED } else { IMPORTANCE_REMEMBERED };

        let (lock, loaded) = self.begin_write()?;
        let mut loaded = match loaded {
            Some(l) => l,
            None => {
                let e = self.embedder(embed::DEFAULT_EMBEDDER)?;
                Loaded::new(KnowledgeStore::new(e.id(), e.dim()), Origin::Opened)
            }
        };
        if loaded.store.is_unchanged(&source, &hash) {
            let title = loaded.store.source_title(&source).unwrap_or_default().to_string();
            let chunks = loaded.store.source(&source).map(|s| s.chunk_ids.len()).unwrap_or(0);
            let current = loaded.store.source_importance(&source).unwrap_or(0.0);
            let importance = current.max(importance);
            let changed = loaded.store.set_source_importance(&source, Some(importance)) > 0;
            let upgraded_legacy = if changed {
                self.commit(lock, loaded)?
            } else {
                drop(lock);
                self.store = OnceLock::from(Ok(Some(loaded)));
                None
            };
            return Ok(RememberReport {
                source,
                title,
                outcome: "unchanged".into(),
                chunks,
                importance,
                upgraded_legacy,
                corrections: None,
            });
        }
        let new_from = loaded.store.header().next_id;
        let e = self.embedder(loaded.store.embedder_id())?;
        // The stored (and embedded) title has no date, so that search doesn't depend on the day
        // a note was remembered; the date is shown from `learned_at` ("Note from 2026-12-01").
        let stored_title = match origin.map(crate::ingest::clean_chars).filter(|o| !o.trim().is_empty()) {
            Some(o) => format!("{NOTE_TITLE} ({})", o.trim()),
            None => NOTE_TITLE.to_string(),
        };
        let doc = Document {
            source: source.clone(),
            title: stored_title,
            format: NOTE_FORMAT.into(),
            sections: vec![Section { heading_path: Vec::new(), text: text.to_string() }],
            content_hash: hash,
        };
        let chunks = chunk_document(&doc, e.max_tokens());
        let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
        let vectors = e.embed_documents(&texts).map_err(|error| embedder_error(e.id(), error))?;
        let n = chunks.len();
        loaded.store.upsert_document(&doc, chunks, vectors)?;
        loaded.store.set_source_importance(&source, Some(importance));
        let title = loaded.store.source_title(&source).unwrap_or_default().into_owned();
        let scope = corrections.then_some(CorrectionScope::Learned { new_from, backlog_limit: LEARN_BACKLOG_LIMIT });
        let (upgraded_legacy, corrections) = self.commit_with(lock, loaded, scope)?;
        Ok(RememberReport { source, title, outcome: "added".into(), chunks: n, importance, upgraded_legacy, corrections })
    }

    // ── search / ask ─────────────────────────────────────────────────────────────────────

    /// Hybrid retrieval over the knowledge store (BM25 only with `lexical_only`). With nothing
    /// learned, an empty result with `Confidence::None`. Never consults the NCA grid. With
    /// `[memory] corrections` on, a returned passage that a newer returned passage corrects ranks
    /// below it and carries [`crate::knowledge::Hit::superseded_by`].
    pub fn search(&self, query: &str, opts: &SearchOptions) -> Result<RetrievalResult, AppError> {
        if opts.limit == 0 {
            return Err(AppError::InvalidInput("the number of passages to return must be at least 1".into()));
        }
        let Some(loaded) = self.loaded()? else {
            return Ok(RetrievalResult { query: query.to_string(), hits: Vec::new(), confidence: Confidence::None, elapsed_ms: 0 });
        };
        let store = &loaded.store;
        let embedder = if opts.lexical_only || store.is_empty() { None } else { Some(self.embedder(store.embedder_id())?) };
        let reranker = if embedder.is_some() { self.reranker() } else { None };
        let ro = RetrieveOptions { top_k: opts.limit, ..self.search_base.clone() };
        self.retrieve_traced(loaded, embedder.as_deref(), reranker.as_deref(), query, &ro).map(|t| t.result)
    }

    /// [`Self::search`] over the passages of the sources `keep` accepts only (one shelf, or all
    /// but one). Nothing accepted: no hits. `keep` is called once per run of a source's chunks.
    pub fn search_filtered(&self, query: &str, opts: &SearchOptions, keep: &dyn Fn(&str) -> bool) -> Result<RetrievalResult, AppError> {
        if opts.limit == 0 {
            return Err(AppError::InvalidInput("the number of passages to return must be at least 1".into()));
        }
        let none = || RetrievalResult { query: query.to_string(), hits: Vec::new(), confidence: Confidence::None, elapsed_ms: 0 };
        let Some(loaded) = self.loaded()? else { return Ok(none()) };
        let store = &loaded.store;
        let (mut kept, mut dropped) = (Vec::new(), Vec::new());
        let mut last: Option<(&str, bool)> = None;
        for (row, c) in store.chunks().iter().enumerate() {
            let k = match last {
                Some((s, k)) if s == c.source => k,
                _ => {
                    let k = keep(&c.source);
                    last = Some((c.source.as_str(), k));
                    k
                }
            };
            if k { kept.push(row) } else { dropped.push(row) }
        }
        if kept.is_empty() {
            return Ok(none());
        }
        let rows = match (dropped.is_empty(), kept.len() <= dropped.len()) {
            (true, _) => None,
            (false, true) => Some(crate::knowledge::RowFilter { rows: std::sync::Arc::new(kept), keep: true }),
            (false, false) => Some(crate::knowledge::RowFilter { rows: std::sync::Arc::new(dropped), keep: false }),
        };
        let embedder = if opts.lexical_only { None } else { Some(self.embedder(store.embedder_id())?) };
        let reranker = if embedder.is_some() { self.reranker() } else { None };
        let ro = RetrieveOptions { top_k: opts.limit, rows, ..self.search_base.clone() };
        self.retrieve_traced(loaded, embedder.as_deref(), reranker.as_deref(), query, &ro).map(|t| t.result)
    }

    /// Retrieval with explicit options and every fused candidate's features (evaluations).
    /// The calibration is this instance's ([`Sage::with_search_profile`]).
    pub fn search_traced(&self, query: &str, ro: &RetrieveOptions) -> Result<Option<crate::knowledge::RetrievalTrace>, AppError> {
        let Some(loaded) = self.loaded()? else { return Ok(None) };
        let embedder = if loaded.store.is_empty() { None } else { Some(self.embedder(loaded.store.embedder_id())?) };
        let reranker = if embedder.is_some() { self.reranker() } else { None };
        self.retrieve_traced(loaded, embedder.as_deref(), reranker.as_deref(), query, ro).map(Some)
    }

    fn retrieve_traced(&self, loaded: &Loaded, embedder: Option<&dyn Embedder>, reranker: Option<&dyn Reranker>, query: &str, ro: &RetrieveOptions) -> Result<crate::knowledge::RetrievalTrace, AppError> {
        let store = &loaded.store;
        let t = std::time::Instant::now();
        let mut retriever = Retriever::with_index(store, embedder, loaded.index())?.with_calibration(self.calibration.clone());
        crate::knowledge::timing::mark("retriever_new", t);
        if let Some(r) = reranker {
            retriever = retriever.with_reranker(r);
        }
        let map_err = |e| match e {
            RetrieveError::Embed(error) => embedder_error(store.embedder_id(), error),
            other => AppError::Retrieve(other),
        };
        // Detector v3's query-aware corrections read the query's dense vector as this retrieval
        // computed it (the same retrieval; the query is embedded once).
        let (mut trace, qvec) = if self.corrections_need_query_vector() {
            retriever.retrieve_traced_with_query_vector(query, ro).map_err(map_err)?
        } else {
            (retriever.retrieve_with_features(query, ro).map_err(map_err)?, None)
        };
        // Corrections: reorder inside the returned hits and mark superseded ones (the set of
        // hits and the confidence stay the plain ones; the candidates' features are untouched).
        self.apply_corrections(store, &mut trace.result, qvec.as_deref());
        Ok(trace)
    }

    /// Retrieve, then answer: with the LLM `[llm]` selects (unless `no_llm`), else
    /// extractively; abstains when retrieval finds nothing relevant (no LLM call then). An
    /// LLM failure is an error, never a silent switch to extractive answers.
    pub fn ask(&self, question: &str, opts: &AskOptions) -> Result<(Answer, RetrievalResult), AppError> {
        if opts.top_k == 0 {
            return Err(AppError::InvalidInput("the number of passages to answer from must be at least 1".into()));
        }
        let retrieval = self.search(question, &SearchOptions { limit: opts.top_k, lexical_only: opts.lexical_only })?;
        let answerable = retrieval.confidence != Confidence::None && !retrieval.hits.is_empty();
        let engine = if opts.no_llm || !answerable { None } else { answer::select_engine(&self.config.llm)? };
        if let Some(e) = engine.as_deref() {
            if let Some(n) = answer::remote_notice_for(&self.config.llm, e) {
                self.notice(&n);
            }
        }
        let mut aopts = AnswerOptions::from_llm_config(&self.config.llm);
        aopts.max_sources = opts.top_k.max(1);
        let t = std::time::Instant::now();
        let a = answer::answer(question, &retrieval, engine.as_deref(), &aopts)?;
        crate::knowledge::timing::mark("answer", t);
        if opts.record_access && !a.is_abstained() && !a.citations.is_empty() {
            if let Err(e) = self.record_access(&a) {
                self.notice(&format!("warning: could not record which passages were used: {e}"));
            }
        }
        Ok((a, retrieval))
    }

    /// Append the chunks `a` cites to the access log.
    fn record_access(&self, a: &Answer) -> Result<(), AppError> {
        let Some(store) = self.store()? else { return Ok(()) };
        let mut ids: Vec<u64> = a.citations.iter().map(|c| c.chunk_id).collect();
        ids.sort_unstable();
        ids.dedup();
        let line = json!({ "store_created": store.header().created_at, "at": now_secs(), "ids": ids });
        let path = self.access_log_path();
        fs::create_dir_all(&self.home).map_err(|e| AppError::InvalidInput(format!("{}: {e}", self.home.display())))?;
        // Shared: answers append concurrently; a writer folding the log waits for them.
        let _guard = self.access_lock(false);
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()))
            .map_err(|e| AppError::InvalidInput(format!("{}: {e}", path.display())))
    }

    /// The access log's sidecar lock (`knowledge.access.lock`): shared while appending,
    /// exclusive while folding. A lock on the log itself wouldn't do: an appender that opened
    /// the log before a rename would lock the renamed file. `None` if it can't be taken (the
    /// log is best-effort history; nothing waits on a broken lock).
    fn access_lock(&self, exclusive: bool) -> Option<fs::File> {
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.home.join(ACCESS_LOCK_FILE))
            .ok()?;
        let locked = if exclusive { f.lock() } else { f.lock_shared() };
        locked.ok().map(|_| f)
    }

    // ── prepared changes (sage watch) ────────────────────────────────────────────────────

    /// The embedder learning uses now: the store's, or the default for a store not created yet.
    pub fn learning_embedder_id(&self) -> Result<String, AppError> {
        Ok(self.embedder_id()?.unwrap_or(embed::DEFAULT_EMBEDDER).to_string())
    }

    /// Chunk and embed `doc` with the store's embedder ([`Self::learning_embedder_id`]), without
    /// the write lock, for [`Self::apply_changes`]. Same chunking and embedding as `learn`.
    pub fn prepare_document(&self, doc: Document) -> Result<PreparedDoc, AppError> {
        let id = self.learning_embedder_id()?;
        let e = self.embedder(&id)?;
        let chunks = chunk_document(&doc, e.max_tokens());
        let mut vectors = Vec::with_capacity(chunks.len());
        let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
        for batch in texts.chunks(EMBED_BATCH) {
            vectors.extend(e.embed_documents(batch).map_err(|error| embedder_error(e.id(), error))?);
        }
        Ok(PreparedDoc { doc, chunks, vectors, embedder_id: e.id().to_string() })
    }

    /// Apply prepared changes in **one** commit (one log frame): take the write lock (waiting
    /// up to [`Self::with_lock_wait`]), bring the store up to date under it, ask `plan` (given
    /// that store, `None` if nothing is learned yet) for the changes, apply them and save once.
    /// An `Upsert` replaces the source's earlier version in the same record and keeps its
    /// importance, as `learn` does; an `Upsert` whose content hash the store already has is
    /// `Unchanged`; a `Remove` forgets a source. A store that doesn't exist yet is created with
    /// the first upsert's embedder. Nothing is written when nothing changed. Outcomes are in
    /// the order of the changes `plan` returned.
    pub fn apply_changes(
        &mut self,
        plan: impl FnOnce(Option<&KnowledgeStore>) -> Vec<StoreChange>,
    ) -> Result<Vec<(String, ChangeOutcome)>, AppError> {
        let (lock, loaded) = self.begin_write()?;
        let changes = plan(loaded.as_ref().map(|l| &l.store));
        let from_disk = loaded.is_some();
        let mut loaded = match loaded {
            Some(l) => l,
            None => {
                let Some(first) = changes.iter().find_map(|c| match c {
                    StoreChange::Upsert(p) => Some(p),
                    StoreChange::Remove(_) => None,
                }) else {
                    drop(lock);
                    return Ok(changes.into_iter().map(|c| (c.source().to_string(), ChangeOutcome::NotStored)).collect());
                };
                let e = self.embedder(&first.embedder_id)?;
                Loaded::new(KnowledgeStore::new(e.id(), e.dim()), Origin::Opened)
            }
        };
        let new_from = loaded.store.header().next_id;
        let mut dirty = false;
        let mut learned = false;
        let mut out = Vec::with_capacity(changes.len());
        for change in changes {
            let source = change.source().to_string();
            let outcome = match change {
                StoreChange::Remove(source) if loaded.store.source(&source).is_none() => ChangeOutcome::NotStored,
                StoreChange::Remove(source) => {
                    dirty = true;
                    ChangeOutcome::Removed { chunks: loaded.store.remove_source(&source) }
                }
                StoreChange::Upsert(p) if p.embedder_id != loaded.store.embedder_id() => ChangeOutcome::Failed {
                    reason: format!(
                        "embedded with {} but the knowledge store uses {}; it is read again on the next pass",
                        p.embedder_id,
                        loaded.store.embedder_id()
                    ),
                },
                StoreChange::Upsert(p) => {
                    let previous = loaded.store.source_importance(&p.doc.source);
                    match loaded.store.upsert_document(&p.doc, p.chunks, p.vectors) {
                        Ok(UpsertOutcome::Unchanged) => ChangeOutcome::Unchanged,
                        Ok(o) => {
                            dirty = true;
                            learned = true;
                            if previous.is_some() {
                                loaded.store.set_source_importance(&p.doc.source, previous);
                            }
                            match o {
                                UpsertOutcome::Added { added } => ChangeOutcome::Added { chunks: added },
                                UpsertOutcome::Replaced { removed, added } => ChangeOutcome::Replaced { removed, chunks: added },
                                UpsertOutcome::Unchanged => ChangeOutcome::Unchanged,
                            }
                        }
                        Err(e) => ChangeOutcome::Failed { reason: e.to_string() },
                    }
                }
            };
            out.push((source, outcome));
        }
        if dirty {
            let scope = self.corrections_enabled().then_some(if learned {
                CorrectionScope::Learned { new_from, backlog_limit: LEARN_BACKLOG_LIMIT }
            } else {
                CorrectionScope::Forgot
            });
            self.commit_with(lock, loaded, scope)?;
        } else {
            drop(lock);
            if from_disk {
                self.store = OnceLock::from(Ok(Some(loaded)));
            }
        }
        Ok(out)
    }

    // ── sources / forget / reindex ───────────────────────────────────────────────────────

    /// Everything learned, in learning order.
    pub fn sources(&self) -> Result<Vec<SourceInfo>, AppError> {
        Ok(self.store()?.map(|s| s.sources()).unwrap_or_default())
    }

    /// The sources `arg` names: an exact source (`/abs/path`, `note:…`, `legacy:…`), a file
    /// path (relative or `~`; resolved even if the file is gone), every source under a
    /// directory path, a unique `note:` prefix, or a unique title (case-insensitive).
    pub fn resolve_sources(&self, arg: &str) -> Result<Vec<SourceInfo>, AppError> {
        let all = self.sources()?;
        let arg = arg.trim();
        if arg.is_empty() {
            return Err(AppError::InvalidInput("which source? (see `sage sources`)".into()));
        }
        if let Some(s) = all.iter().find(|s| s.source == arg) {
            return Ok(vec![s.clone()]);
        }
        if arg.starts_with(NOTE_PREFIX) {
            let m: Vec<SourceInfo> = all.iter().filter(|s| s.source.starts_with(arg)).cloned().collect();
            return match m.len() {
                0 => Err(AppError::UnknownSource(arg.to_string())),
                1 => Ok(m),
                _ => Err(AppError::AmbiguousSource { query: arg.into(), matches: m.into_iter().map(|s| s.source).collect() }),
            };
        }
        let path = absolute_lexical(&paths::expand_tilde(arg));
        // A deleted file can't be canonicalized, but its directory may be a symlink: resolve
        // the longest part of the path that still exists and put the rest back on.
        let canonical = canonical_best_effort(&path);
        for p in [&canonical, &path] {
            let key = p.to_string_lossy();
            if let Some(s) = all.iter().find(|s| s.source == key) {
                return Ok(vec![s.clone()]);
            }
        }
        for p in [&canonical, &path] {
            let mut prefix = p.to_string_lossy().into_owned();
            if !prefix.ends_with(std::path::MAIN_SEPARATOR) {
                prefix.push(std::path::MAIN_SEPARATOR);
            }
            let under: Vec<SourceInfo> = all.iter().filter(|s| s.source.starts_with(&prefix)).cloned().collect();
            if !under.is_empty() {
                return Ok(under);
            }
        }
        let by_title: Vec<SourceInfo> = all.iter().filter(|s| s.title.eq_ignore_ascii_case(arg)).cloned().collect();
        match by_title.len() {
            0 => Err(AppError::UnknownSource(arg.to_string())),
            1 => Ok(by_title),
            _ => Err(AppError::AmbiguousSource { query: arg.into(), matches: by_title.into_iter().map(|s| s.source).collect() }),
        }
    }

    /// Forget what [`Sage::resolve_sources`] finds for `arg`. Returns the chunks removed.
    pub fn forget(&mut self, arg: &str) -> Result<ForgetReport, AppError> {
        let corrections = self.corrections_enabled();
        self.forget_with(arg, corrections)
    }

    /// [`Sage::forget`], with or without the corrections update.
    fn forget_with(&mut self, arg: &str, corrections: bool) -> Result<ForgetReport, AppError> {
        let targets: Vec<String> = self.resolve_sources(arg)?.into_iter().map(|s| s.source).collect();
        let (lock, loaded) = self.begin_write()?;
        let Some(mut loaded) = loaded else { return Err(AppError::UnknownSource(arg.to_string())) };
        let mut sources = Vec::new();
        for t in targets {
            if loaded.store.source(&t).is_some() {
                let n = loaded.store.remove_source(&t);
                sources.push((t, n));
            }
        }
        if sources.is_empty() {
            return Err(AppError::UnknownSource(arg.to_string()));
        }
        let removed = sources.iter().map(|(_, n)| n).sum();
        let scope = corrections.then_some(CorrectionScope::Forgot);
        let (upgraded_legacy, corrections) = self.commit_with(lock, loaded, scope)?;
        Ok(ForgetReport { sources, removed, upgraded_legacy, corrections })
    }

    /// Forget exactly these sources (as the store names them), saving once: the chunks removed.
    /// Sources the store doesn't hold are passed over; nothing to forget saves nothing.
    pub fn forget_sources(&mut self, sources: &[String]) -> Result<usize, AppError> {
        let (lock, loaded) = self.begin_write()?;
        let Some(mut loaded) = loaded else { return Ok(0) };
        let mut removed = 0;
        for s in sources {
            if loaded.store.source(s).is_some() {
                removed += loaded.store.remove_source(s);
            }
        }
        if removed == 0 {
            drop(lock);
            self.store = OnceLock::from(Ok(Some(loaded)));
            return Ok(0);
        }
        self.commit(lock, loaded)?;
        Ok(removed)
    }

    /// Re-embed every chunk with `embedder_id` (index title and headings in front, as when
    /// learned) and save the store atomically under the new embedder. Ids, text and metadata are
    /// kept. When the store already uses `embedder_id`, only the notes still embedded with their
    /// date (remembered before 0.8.0, [`StoreStats::notes_embedded_with_date`]) are re-embedded,
    /// without it; with none, nothing is re-embedded (`already`).
    ///
    /// With `[memory] corrections` on and a corrections index (`cube.index.bin`), a move to
    /// another embedder rebuilds the index inside the same write, under the same lock: every
    /// passage is checked again with the new embedder, and the old embedder's records and
    /// statement vectors are dropped (as is an index that doesn't say which embedder found its
    /// records). So does a reindex to the store's own embedder when the index is out of date (a
    /// store moved by an earlier SAGE, or with corrections off), even with nothing to re-embed. A
    /// `cube.bin` of the old embedder is then replaced by a dream (`sage dream`), so that every
    /// corrections file is the new embedder's. A failure there never fails the reindex: it is a
    /// notice, and the files stay out of date (unused) until `sage dream`.
    pub fn reindex(&mut self, embedder_id: &str, opts: &ReindexOptions) -> Result<ReindexReport, AppError> {
        check_embedder_id(embedder_id)?;
        let (lock, loaded) = self.begin_write()?;
        let Some(mut loaded) = loaded else { return Err(AppError::NothingLearned) };
        let from = loaded.store.embedder_id().to_string();
        let same = from == embedder_id;
        let index_exists = self.home.join(crate::corrections::format::INDEX_FILE).exists();
        let rebuild_corrections =
            self.corrections_enabled() && index_exists && (!same || self.corrections_index_out_of_date(&loaded.store));
        let rows: Vec<usize> = if same { loaded.store.dated_note_rows() } else { (0..loaded.store.len()).collect() };
        let notes_undated = loaded.store.stats().notes_embedded_with_date;
        if rows.is_empty() {
            let chunks = loaded.store.len();
            // Nothing to re-embed. An out-of-date corrections index (its records found with another
            // embedder than the store's, or with one it doesn't name) is still rebuilt with the
            // store's, under the same lock, as the next `sage learn` would.
            let corrections =
                if rebuild_corrections { self.update_corrections(&loaded.store, CorrectionScope::All) } else { None };
            drop(lock);
            self.store = OnceLock::from(Ok(Some(loaded)));
            let dream = if rebuild_corrections { self.redream_out_of_date() } else { None };
            return Ok(ReindexReport {
                from,
                to: embedder_id.into(),
                chunks,
                already: true,
                over_window: 0,
                upgraded_legacy: None,
                notes_undated: 0,
                corrections,
                dream,
            });
        }
        let e = self.embedder(embedder_id)?;
        let store = &loaded.store;
        let texts: Vec<String> = rows
            .iter()
            .map(|&r| {
                let c = &store.chunks()[r];
                embed_text_for(&store.source_index_title(&c.source).unwrap_or_default(), &c.heading_path, &c.text)
            })
            .collect();
        let over_window = texts.iter().filter(|t| estimate_tokens(t) > e.max_tokens()).count();
        let bar = progress_bar(texts.len() as u64, "Re-embedding", "chunks", opts.progress);
        let mut vectors = Vec::with_capacity(texts.len());
        for batch in texts.chunks(EMBED_BATCH) {
            let refs: Vec<&str> = batch.iter().map(String::as_str).collect();
            vectors.extend(e.embed_documents(&refs).map_err(|error| embedder_error(e.id(), error))?);
            bar.inc(batch.len() as u64);
        }
        bar.finish_and_clear();
        if same {
            loaded.store.reembed_dated_notes(vectors)?;
        } else {
            loaded.store = loaded.store.reembedded(e.id(), e.dim(), vectors)?;
        }
        // The corrections index, rebuilt with the new embedder while the lock is still held.
        let scope = rebuild_corrections.then_some(CorrectionScope::All);
        let (upgraded_legacy, corrections) = self.commit_with(lock, loaded, scope)?;
        let dream = if rebuild_corrections { self.redream_out_of_date() } else { None };
        Ok(ReindexReport {
            from,
            to: embedder_id.into(),
            chunks: rows.len(),
            already: false,
            over_window,
            upgraded_legacy,
            notes_undated,
            corrections,
            dream,
        })
    }

    /// After a reindex rebuilt the corrections index: when `cube.bin` holds records of another
    /// embedder, run a dream to find them again with the store's (its number). A failure is a
    /// notice: the old records stay unused until `sage dream`.
    fn redream_out_of_date(&mut self) -> Option<u64> {
        let stale = match self.store() {
            Ok(Some(store)) => self.dream_file_out_of_date(store),
            _ => false,
        };
        if !stale {
            return None;
        }
        match self.dream() {
            Ok(d) => d["dream"].as_u64(),
            Err(e) => {
                self.notice(&format!(
                    "warning: the last dream's corrections were not found again with the new embedder ({e}); they are \
                     unused until `sage dream` finds them again"
                ));
                None
            }
        }
    }

    // ── status ───────────────────────────────────────────────────────────────────────────

    /// Store, embedder, LLM and housekeeping state. Never downloads anything (an Ollama
    /// configuration is probed over HTTP to name the model `ask` would use).
    pub fn status(&self) -> Status {
        let (store, embedder_id) = match self.loaded() {
            Ok(None) => (StoreState::Empty, embed::DEFAULT_EMBEDDER.to_string()),
            Ok(Some(l)) => {
                let stats = l.store.stats();
                let id = stats.embedder_id.clone();
                let state = match &l.origin {
                    Origin::Opened => StoreState::Ready {
                        stats,
                        file_bytes: fs::metadata(self.knowledge_path()).map(|m| m.len()).unwrap_or(0),
                    },
                    Origin::Migrated { legacy_path, entries } => {
                        StoreState::Legacy { stats, legacy_path: legacy_path.clone(), entries: *entries }
                    }
                };
                (state, id)
            }
            Err(e) => (StoreState::Error { message: e.to_string() }, String::new()),
        };
        let info = embed::available_embedders().into_iter().find(|i| i.id == embedder_id);
        let (served_by, remote_notice) = if embedder_id.starts_with("ollama:") {
            let (url, remote) = embed::ollama_embedder_target();
            (Some(crate::inference::openai_compat::display_url(&url)), remote.map(|h| embedder_remote_notice(&h)))
        } else {
            (None, None)
        };
        let embedder = EmbedderStatus {
            available_offline: !embedder_id.is_empty() && embed::is_model_available_offline(&embedder_id),
            dim: info.as_ref().map(|i| i.dim),
            max_tokens: info.as_ref().map(|i| i.max_tokens),
            id: embedder_id,
            served_by,
            remote_notice,
        };
        let legacy_backup = (matches!(store, StoreState::Ready { .. }) && self.legacy_path().exists()).then(|| self.legacy_path());
        Status {
            version: env!("CARGO_PKG_VERSION"),
            home: self.home.clone(),
            knowledge_path: self.knowledge_path(),
            store,
            embedder,
            reranker: self.reranker_status(),
            llm: llm_status(&self.config.llm),
            legacy_backup,
            old_layout: old_layout_dir(&self.home),
            pending_access_records: [self.access_log_path(), self.home.join(ACCESS_FOLDING_FILE)]
                .iter()
                .filter_map(|p| fs::read_to_string(p).ok())
                .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
                .sum(),
            corrections: self.corrections_status(),
        }
    }

    // ── reranker ─────────────────────────────────────────────────────────────────────────

    /// Turn reranking of hybrid searches on (the default, when the reranker is available
    /// offline) or off.
    /// Search with these retrieval options (`top_k` comes from each search) and this
    /// calibration instead of the defaults (the Observatory's profile, evaluations).
    pub fn with_search_profile(mut self, base: RetrieveOptions, calibration: crate::knowledge::Calibration) -> Self {
        self.search_base = base;
        self.calibration = calibration;
        self
    }

    pub fn with_reranking(mut self, on: bool) -> Self {
        self.rerank = on;
        self
    }

    /// The reranker, if reranking is on and its model is bundled or downloaded. Never
    /// downloads. Files that are there but can't be loaded are reported once.
    fn reranker(&self) -> Option<Arc<dyn Reranker>> {
        if !self.rerank {
            return None;
        }
        self.reranker
            .get_or_init(|| {
                let opts = embed::rerank::RerankOptions {
                    max_tokens: self.config.search.rerank_max_tokens,
                    batch: self.config.search.rerank_batch,
                };
                match embed::rerank::load_offline_with(embed::DEFAULT_RERANKER, opts) {
                None => None,
                Some(Ok(r)) => Some(Arc::new(r) as Arc<dyn Reranker>),
                Some(Err(e)) => {
                    self.notice(&format!("warning: {e}; search ranks without the reranker"));
                    None
                }
            }})
            .clone()
    }

    /// Download the reranker's model (~39 MB, once) so search uses it from then on. A no-op
    /// when it is bundled or already downloaded.
    pub fn fetch_reranker(&self) -> Result<(), AppError> {
        embed::rerank::download(embed::DEFAULT_RERANKER).map_err(|error| AppError::Embedder {
            id: embed::DEFAULT_RERANKER.to_string(),
            error,
            hint: None,
        })
    }

    fn reranker_status(&self) -> RerankerStatus {
        let id = embed::DEFAULT_RERANKER;
        let bundled = embed::rerank::is_reranker_bundled(id);
        let available_offline = embed::rerank::is_available_offline(id);
        let active = self.rerank && available_offline;
        let note = if active {
            format!("reranks the best {} hybrid search candidates", self.search_base.rerank_candidates)
        } else if !self.rerank {
            "turned off: search ranks by fused dense + lexical scores only".to_string()
        } else {
            "not bundled in this build and not downloaded: search ranks by fused dense + lexical scores only \
             (less accurate)"
                .to_string()
        };
        RerankerStatus { id: id.to_string(), bundled, available_offline, active, note }
    }

    /// Record the chunks `a` cites in the access log, as [`Sage::ask`] does with
    /// `record_access`, for front ends that answer with [`answer::answer_streaming`] themselves
    /// (chat). Abstentions and answers without citations record nothing; a failure is a notice.
    pub fn record_answer_access(&self, a: &Answer) {
        if !a.is_abstained() && !a.citations.is_empty() {
            if let Err(e) = self.record_access(a) {
                self.notice(&format!("warning: could not record which passages were used: {e}"));
            }
        }
    }

    // ── Long-lived front ends (MCP) ──────────────────────────────────────────────────────

    /// Drop the cached view of the store so the next use reads it from disk again (call it
    /// when another process changed `knowledge.bin`). The loaded embedder is kept.
    pub fn reload(&mut self) {
        if let Some(l) = self.take_refreshed() {
            self.store = OnceLock::from(Ok(Some(l)));
        }
    }

    /// Fold the knowledge store's log into a new base file (`sage compact`), under the write
    /// lock. `Ok(None)`: nothing learned yet.
    pub fn compact(&mut self) -> Result<Option<CompactReport>, AppError> {
        let (lock, loaded) = self.begin_write()?;
        let Some(mut loaded) = loaded else { return Ok(None) };
        if !matches!(loaded.origin, Origin::Opened) {
            drop(lock);
            return Ok(None); // a v0.6 store: the first save converts it
        }
        KnowledgeStore::remove_stale_temp_files(&self.knowledge_path(), &lock);
        let report = loaded.store.compact(&self.knowledge_path())?;
        self.store = OnceLock::from(Ok(Some(Loaded::new(loaded.store, Origin::Opened))));
        drop(lock);
        Ok(Some(report))
    }

    /// The cached view's store files, as of when it was read or last saved (`None`: not read
    /// yet, or nothing learned). Doesn't read the store.
    pub fn disk_state(&self) -> Option<DiskState> {
        self.cached().and_then(|l| l.store.disk_state())
    }

    /// Whether the cached view's log has grown past the compaction policy's limits (time to
    /// [`Sage::compact`]). Doesn't read the store.
    pub fn compaction_due(&self) -> bool {
        self.cached().is_some_and(|l| l.store.log_over_limit())
    }

    /// Take `other`'s view of the same store, caught up with the files: a copy of its store with
    /// the log records saved since replayed ([`KnowledgeStore::refresh`]), so a long-lived
    /// reader picks up a write without reading the whole store again. Returns whether it did;
    /// `false` (nothing taken) when `other` has not read the store, read a v0.6 store, or its
    /// base file was replaced since (a compaction or a rewrite): this `Sage` then reads the
    /// store on first use, as a new one does. Search indexes are built anew for the copy.
    pub fn refresh_from(&mut self, other: &Sage) -> Result<bool, AppError> {
        let path = self.knowledge_path();
        let Some(l) = other.cached().filter(|l| matches!(l.origin, Origin::Opened)) else { return Ok(false) };
        if !l.store.base_is_current(&path) || l.store.has_unsaved_changes() {
            return Ok(false);
        }
        let mut store = l.store.clone();
        store.refresh(&path)?;
        self.store = OnceLock::from(Ok(Some(Loaded::new(store, Origin::Opened))));
        Ok(true)
    }

    /// The cached view, without reading the store.
    fn cached(&self) -> Option<&Loaded> {
        self.store.get().and_then(|r| r.as_ref().ok()).and_then(Option::as_ref)
    }

    /// Read the store, load its embedder and index it for search now rather than on first
    /// use. With nothing learned, loads nothing.
    pub fn preload(&self) -> Result<(), AppError> {
        if let Some(loaded) = self.loaded()?.filter(|l| !l.store.is_empty()) {
            self.embedder(loaded.store.embedder_id())?;
            loaded.index();
        }
        Ok(())
    }

    // ── derived stores ───────────────────────────────────────────────────────────────────

    /// Make this store hold exactly `doc`, as the chunks the caller made of it (`embed_text`
    /// set; e.g. one curated fact per chunk), embedded with `embedder_id`. A no-op
    /// ([`UpsertOutcome::Unchanged`]) when it already does (same source, content hash and
    /// embedder); otherwise the store is rebuilt and saved atomically under the write lock.
    /// For stores SAGE derives from data it ships (specialist knowledge packs,
    /// [`crate::specialist`]); a user's own documents go through [`Sage::learn`].
    pub fn rebuild_with_document(
        &mut self,
        doc: &Document,
        chunks: Vec<crate::knowledge::Chunk>,
        embedder_id: &str,
    ) -> Result<UpsertOutcome, AppError> {
        check_embedder_id(embedder_id)?;
        let (lock, loaded) = self.begin_write()?;
        let previous = loaded.as_ref().map(|l| l.store.len());
        if let Some(l) = loaded {
            let same = l.store.embedder_id() == embedder_id
                && l.store.sources().len() == 1
                && l.store.is_unchanged(&doc.source, &doc.content_hash);
            if same {
                drop(lock);
                self.store = OnceLock::from(Ok(Some(l)));
                return Ok(UpsertOutcome::Unchanged);
            }
        }
        let e = self.embedder(embedder_id)?;
        let mut vectors = Vec::with_capacity(chunks.len());
        for batch in chunks.chunks(EMBED_BATCH) {
            let texts: Vec<&str> = batch.iter().map(|c| c.embed_text.as_str()).collect();
            vectors.extend(e.embed_documents(&texts).map_err(|error| embedder_error(e.id(), error))?);
        }
        let mut store = KnowledgeStore::new(e.id(), e.dim());
        let added = match store.upsert_document(doc, chunks, vectors)? {
            UpsertOutcome::Added { added } | UpsertOutcome::Replaced { added, .. } => added,
            UpsertOutcome::Unchanged => 0,
        };
        self.commit(lock, Loaded::new(store, Origin::Opened))?;
        Ok(match previous {
            Some(removed) => UpsertOutcome::Replaced { removed, added },
            None => UpsertOutcome::Added { added },
        })
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────────────────────

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn check_embedder_id(id: &str) -> Result<(), AppError> {
    #[cfg(test)]
    if id == embed::HASH_PERMUTED {
        return Ok(());
    }
    if embed::available_embedders().iter().any(|i| i.id == id) {
        Ok(())
    } else {
        Err(embedder_error(id, EmbedError::UnknownEmbedder(id.to_string())))
    }
}

fn embedder_error(id: &str, error: EmbedError) -> AppError {
    let hint = match &error {
        EmbedError::UnknownEmbedder(_) => None,
        // The default model itself is what failed: moving to it can't help.
        _ if id == embed::DEFAULT_EMBEDDER => Some(format!(
            "Check the network connection and try again (or build with --features bundled-models, which has the \
             model built in). Learning without any model: --embedder {}. On an existing store, search and ask \
             also work with --lexical-only.",
            embed::HASH_V1
        )),
        _ => Some(format!(
            "Search and ask can run without it with --lexical-only; `sage reindex --embedder {}` moves the store \
             to another embedder (learning without any model: --embedder {}).",
            embed::DEFAULT_EMBEDDER,
            embed::HASH_V1
        )),
    };
    AppError::Embedder { id: id.to_string(), error, hint }
}

impl AppError {
    /// Replace the hint of an [`AppError::Embedder`] (front ends whose options differ, like
    /// `sage specialist hire`).
    pub fn with_embedder_hint(self, hint: impl Into<String>) -> AppError {
        match self {
            AppError::Embedder { id, error, hint: _ } => AppError::Embedder { id, error, hint: Some(hint.into()) },
            other => other,
        }
    }
}

/// Apply access-log lines to `store` (only those recorded for this store). Returns how many
/// lines were applied.
fn fold_access_log(store: &mut KnowledgeStore, text: &str) -> usize {
    let created = store.header().created_at;
    let mut applied = 0;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v["store_created"].as_u64() != Some(created) {
            continue;
        }
        let (Some(at), Some(ids)) = (v["at"].as_u64(), v["ids"].as_array()) else { continue };
        let ids: Vec<u64> = ids.iter().filter_map(Value::as_u64).collect();
        store.record_access(&ids, at);
        applied += 1;
    }
    applied
}

fn embedder_remote_notice(host: &str) -> String {
    format!("Note: your documents and questions are sent to {host} to embed them (this store uses an Ollama embedder).")
}

fn llm_status(cfg: &config::LlmConfig) -> LlmStatus {
    let provider = cfg.provider.as_str().to_string();
    let mut remote_notice = None;
    let (description, engine) = match answer::select_engine(cfg) {
        Ok(Some(e)) => {
            remote_notice = answer::remote_notice_for(cfg, e.as_ref());
            (format!("{} writes cited answers ([llm] provider = \"{provider}\")", e.name()), Some(e.name().to_string()))
        }
        Ok(None) if cfg.provider == LlmProvider::None => {
            ("extractive, no LLM ([llm] provider = \"none\")".to_string(), None)
        }
        Ok(None) => match answer::ignored_ollama_host(cfg) {
            Some(host) => (
                format!(
                    "extractive, no LLM (no local Ollama chat model found; $OLLAMA_HOST points at {host}, which \
                     \"auto\" doesn't use: set [llm] provider = \"ollama\" to send passages there)"
                ),
                None,
            ),
            None => (
                "extractive, no LLM (no local Ollama chat model found; set [llm] in config.toml to use one)".to_string(),
                None,
            ),
        },
        Err(e) => (format!("UNAVAILABLE: {e} ([llm] provider = \"{provider}\"); `sage ask` will fail until this is fixed, or use --no-llm"), None),
    };
    LlmStatus { provider, description, engine, remote_notice }
}

/// `path` made absolute against the current directory, with `.` and `..` resolved lexically
/// (the file may no longer exist).
fn absolute_lexical(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `fs::canonicalize(p)`, or for a path that no longer exists, its longest existing ancestor
/// canonicalized with the missing components appended (`p` itself if nothing resolves).
fn canonical_best_effort(p: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(p) {
        return c;
    }
    let mut tail = Vec::new();
    let mut cur = p;
    while let Some(parent) = cur.parent() {
        match cur.file_name() {
            Some(name) => tail.push(name.to_owned()),
            None => break,
        }
        if let Ok(mut c) = fs::canonicalize(parent) {
            for n in tail.iter().rev() {
                c.push(n);
            }
            return c;
        }
        cur = parent;
    }
    p.to_path_buf()
}

/// Files that mark a directory as holding SAGE data.
const DATA_MARKERS: [&str; 3] = [LEGACY_FILE, "brain.bin", KNOWLEDGE_FILE];

/// v0.6 kept its data in `$SAGE_HOME/.sage` when `SAGE_HOME` was set; v0.7 uses `SAGE_HOME`
/// itself. Returns `home/.sage` when it holds SAGE data and isn't just a link back to `home`.
pub fn old_layout_dir(home: &Path) -> Option<PathBuf> {
    let dir = home.join(".sage");
    if !dir.is_dir() {
        return None;
    }
    if let (Ok(a), Ok(b)) = (fs::canonicalize(&dir), fs::canonicalize(home)) {
        if a == b {
            return None;
        }
    }
    DATA_MARKERS.iter().any(|m| dir.join(m).exists()).then_some(dir)
}

fn shell_quote(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', r"'\''"))
}

/// The warning for [`old_layout_dir`], with the command that moves the data.
pub fn old_layout_warning(old: &Path, home: &Path) -> String {
    let found: Vec<&str> = DATA_MARKERS.iter().copied().filter(|m| old.join(m).exists()).collect();
    format!(
        "warning: SAGE data found in {} ({}), which this version does not read. SAGE v0.6 kept its data there \
         when SAGE_HOME was set; v0.7 uses SAGE_HOME ({}) directly. Nothing was moved. To move it (mv -n never \
         overwrites a file that already exists in {}):\n    mv -n {}/* {}/ && rmdir {}",
        old.display(),
        found.join(", "),
        home.display(),
        home.display(),
        shell_quote(old),
        shell_quote(home),
        shell_quote(old),
    )
}

fn progress_bar(len: u64, label: &str, unit: &str, enabled: bool) -> indicatif::ProgressBar {
    if !enabled || len == 0 {
        return indicatif::ProgressBar::hidden();
    }
    let bar = indicatif::ProgressBar::with_draw_target(Some(len), indicatif::ProgressDrawTarget::stderr());
    let template = format!("{label:>12} [{{bar:30}}] {{pos}}/{{len}} {unit} ({{eta}})");
    if let Ok(style) = indicatif::ProgressStyle::with_template(&template) {
        bar.set_style(style.progress_chars("=> "));
    }
    bar
}

// ── Presentation shared by front ends ────────────────────────────────────────────────────────

/// `s` without C0/C1 control characters other than `\n` and `\t`, for printing stored text
/// (passages, titles, LLM answers) to a terminal: an escape sequence in a note or a model's
/// reply can't rewrite the clipboard (OSC 52), the title or the screen.
pub fn terminal_safe(s: &str) -> std::borrow::Cow<'_, str> {
    let unsafe_char = |c: char| c.is_control() && c != '\n' && c != '\t';
    if s.chars().any(unsafe_char) {
        std::borrow::Cow::Owned(s.chars().filter(|&c| !unsafe_char(c)).collect())
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// `"Title › Heading › Subheading"` (just the title when there are no headings).
pub fn display_title(title: &str, heading_path: &[String]) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(heading_path.len() + 1);
    if !title.is_empty() {
        parts.push(title);
    }
    parts.extend(heading_path.iter().map(String::as_str).filter(|h| !h.is_empty() && *h != title));
    parts.join(" › ")
}

/// The `sage search --json` object (eval/README.md, "CLI contracts", v0.7):
/// `{query, confidence, hits: [{rank, source, title, heading_path, text, score, relevance}],
/// elapsed_ms}`. `rank` is 1-based; `text` is the whole chunk. Since v0.8 every hit also has its
/// `chunk_id`, and a hit a newer passage corrects has `superseded_by` ([`superseded_json`]).
pub fn search_json(r: &RetrievalResult) -> Value {
    let hits: Vec<Value> = r
        .hits
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let mut v = json!({
                "rank": i + 1,
                "chunk_id": h.chunk_id,
                "source": h.source,
                "title": h.title,
                "heading_path": h.heading_path,
                "text": h.text,
                "score": h.score,
                "relevance": h.relevance,
            });
            if let Some(s) = superseded_json(r, i) {
                v["superseded_by"] = s;
            }
            v
        })
        .collect();
    json!({ "query": r.query, "confidence": r.confidence, "hits": hits, "elapsed_ms": r.elapsed_ms })
}

/// The `sage ask --json` object (eval/README.md, "CLI contracts", v0.7):
/// `{question, answer, mode, citations: [{n, source, title}], retrieval: <search json>, engine}`.
pub fn ask_json(question: &str, a: &Answer, r: &RetrievalResult) -> Value {
    let citations: Vec<Value> =
        a.citations.iter().map(|c| json!({ "n": c.n, "source": c.source, "title": c.title })).collect();
    json!({
        "question": question,
        "answer": a.text,
        "mode": a.mode,
        "citations": citations,
        "retrieval": search_json(r),
        "engine": a.engine,
    })
}

/// Words of `text` with their byte ranges.
fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                out.push((s, i));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push((s, text.len()));
    }
    out
}

/// Plural-insensitive form of an index term ("freezers" ≈ "freezer").
fn stem(t: &str) -> &str {
    if t.len() > 3 && t.ends_with('s') && !t.ends_with("ss") {
        &t[..t.len() - 1]
    } else {
        t
    }
}

/// Up to `max_chars` of `text` around the query's terms: the stretch with the most distinct
/// query terms, centred on them, with "…" where text was cut. Whitespace is collapsed. With no
/// query term in the text, its beginning.
pub fn snippet(text: &str, query: &str, max_chars: usize) -> String {
    let max_chars = max_chars.max(20);
    let qterms: Vec<String> = {
        let mut seen = HashSet::new();
        lexical::tokenize(query).into_iter().map(|t| stem(&t).to_string()).filter(|t| seen.insert(t.clone())).collect()
    };
    let words = word_spans(text);
    if words.is_empty() {
        return String::new();
    }
    let lens: Vec<usize> = words.iter().map(|&(s, e)| text[s..e].chars().count()).collect();
    // For each word, the query terms it contains (as indexes into `qterms`).
    let hits: Vec<Vec<usize>> = words
        .iter()
        .map(|&(s, e)| {
            let mut v: Vec<usize> = lexical::tokenize(&text[s..e])
                .iter()
                .filter_map(|t| qterms.iter().position(|q| q == stem(t)))
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        })
        .collect();
    let n = words.len();

    // Best window (most distinct terms, then most matching words), earliest on ties.
    let mut best: Option<(usize, usize, usize, usize)> = None; // (distinct, matches, start, end)
    if hits.iter().any(|h| !h.is_empty()) {
        for i in 0..n {
            if hits[i].is_empty() {
                continue;
            }
            let mut seen = vec![false; qterms.len()];
            let (mut distinct, mut matches, mut chars, mut j) = (0, 0, 0, i);
            while j < n {
                let add = lens[j] + usize::from(j > i);
                if chars + add > max_chars && j > i {
                    break;
                }
                chars += add;
                if !hits[j].is_empty() {
                    matches += 1;
                    for &t in &hits[j] {
                        if !seen[t] {
                            seen[t] = true;
                            distinct += 1;
                        }
                    }
                }
                j += 1;
            }
            if best.is_none_or(|(d, m, _, _)| (distinct, matches) > (d, m)) {
                best = Some((distinct, matches, i, j));
            }
        }
    }
    // Centre on the matched words of the best window, then grow both ways.
    let (mut s, mut e) = match best {
        Some((_, _, i, j)) => {
            let last = (i..j).rev().find(|&k| !hits[k].is_empty()).unwrap_or(i);
            (i, last + 1)
        }
        None => (0, 1),
    };
    let mut chars: usize = (s..e).map(|k| lens[k]).sum::<usize>() + (e - s - 1);
    loop {
        let mut grew = false;
        if s > 0 && chars + lens[s - 1] < max_chars {
            s -= 1;
            chars += lens[s] + 1;
            grew = true;
        }
        if e < n && chars + lens[e] < max_chars {
            chars += lens[e] + 1;
            e += 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    let mut body = words[s..e].iter().map(|&(a, b)| &text[a..b]).collect::<Vec<_>>().join(" ");
    if body.chars().count() > max_chars {
        body = body.chars().take(max_chars).collect();
    }
    let mut out = String::new();
    if s > 0 {
        out.push_str("… ");
    }
    out.push_str(&body);
    if e < n {
        out.push_str(" …");
    }
    out
}

#[cfg(test)]
mod tests;

// Memory Cube research build (`--features cube`, docs/research/memory-cube-design.md §18).
mod corrections;
pub use crate::corrections::update::CorrectionsReport;
pub use corrections::{cited_superseded_note, learned_date, superseded_json, superseded_note, CorrectionsStatus};

#[cfg(feature = "cube")]
mod cube;
#[cfg(feature = "cube")]
pub use cube::{cube_ask_json, cube_search_json, Arm, CubeOptions, CubeRetrieval, Detector, DreamOptions, Gate, IndexReport};

#[cfg(test)]
mod reranker_tests {
    use super::*;

    #[test]
    fn without_its_model_the_reranker_is_skipped_and_status_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let _home = paths::HomeGuard::new(dir.path().join("data"));
        let doc = dir.path().join("heron.md");
        fs::write(&doc, "# Heron Guide\n\n## Staging\n\nStaging listens on port 7311.\n").unwrap();
        let no_llm = || SageConfig { llm: config::LlmConfig::none(), ..SageConfig::default() };
        let mut sage = Sage::open().unwrap().with_config(no_llm());
        let learn = LearnOptions { embedder: Some(embed::HASH_V1.into()), ..LearnOptions::default() };
        sage.learn(&[doc], &learn).unwrap();
        let st = sage.status();
        assert_eq!(st.reranker.id, embed::DEFAULT_RERANKER);
        assert_eq!(serde_json::to_value(&st).unwrap()["reranker"]["active"], st.reranker.active);
        if !embed::rerank::is_reranker_bundled(embed::DEFAULT_RERANKER) {
            // A fresh data dir has no downloaded reranker: search ranks without it, and says so.
            assert!(!st.reranker.available_offline && !st.reranker.active, "{:?}", st.reranker);
            assert!(st.reranker.note.contains("not bundled"), "{}", st.reranker.note);
            let r = sage.search("staging port", &SearchOptions::default()).unwrap();
            assert!(r.hits[0].text.contains("7311"));
            assert!(r.hits.iter().all(|h| h.rerank_score.is_none()));
            assert!(!paths::fastembed_cache_dir().exists(), "nothing was downloaded");
        }
        let off = Sage::open().unwrap().with_config(no_llm()).with_reranking(false);
        let st = off.status();
        assert!(!st.reranker.active && st.reranker.note.starts_with("turned off"), "{:?}", st.reranker);
    }
}
