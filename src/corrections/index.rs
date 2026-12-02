//! `cube.index.bin`, the persisted fast layer (design §4.2): the concept index (`CIDX`), the chunk
//! ids whose online supersession check has run (`COVR`) and the records it found (`SUPP`); with
//! detectors v3 and v4 (format 4) also the write sequence (`WSEQ`), the statement vectors (`SVEC`)
//! and the embedder both the records and the vectors were computed with (`CEMB`).
//!
//! Records and statement vectors are the embedder's: a file whose embedder isn't the store's
//! (the store was moved to another embedder by an earlier SAGE, or with corrections off), or
//! doesn't say (format 3), is out of date ([`IndexFile::out_of_date`]). Search uses none of its
//! records; `sage learn`, `sage dream` and `sage reindex` check the store again from the start
//! (keeping only the write sequence, which doesn't depend on the embedder).
//!
//! The product writes it after every `learn`, `remember` and `forget` with `[memory]
//! corrections` on, and in `sage dream` when it is missing or behind the store, always under the
//! store's write lock and always with a full rebuild of the concept index, so the persisted index
//! equals a rebuild (I11) by construction ([`super::update`]). Searches only read it; nothing
//! builds or writes it on a read-only command. The research build (`--features cube`) also writes
//! it from `learn/remember/forget --cube`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::concepts::{ConceptIndex, EXTRACTOR_VERSION};
use super::correct::{self, Detector, Record};
use super::format::{self, Binding, CorrEmbedder, CubeFileError, Tag, CDET, INDEX_FILE, INDEX_MAGIC};
use super::v3::SentVecs;
use crate::knowledge::KnowledgeStore;

pub const CIDX: Tag = *b"CIDX";
pub const COVR: Tag = *b"COVR";
pub const SUPP: Tag = *b"SUPP";
/// Detectors v3 and v4 (format 3 and later): the write sequence, the chunk-id range `[start, end)`
/// of every write made with corrections on (§21.3).
pub const WSEQ: Tag = *b"WSEQ";
/// Detectors v3 and v4 (format 3 and later): stored statement vectors of the `Confirmed` records
/// (§21.5).
pub const SVEC: Tag = *b"SVEC";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IndexHeader {
    pub binding: Binding,
    pub extractor_version: u32,
    pub params_hash: u64,
    pub n_live: u64,
}

pub struct IndexFile {
    pub header: IndexHeader,
    /// The corrections detector of the file's last writer (`CDET`; detector v1 in a format-1
    /// file). A reconciliation runs this detector (§20.3).
    pub detector: Detector,
    pub supp: Vec<Record>,
    /// Chunk ids the persisted index covers, sorted.
    pub covered: Vec<u64>,
    /// `WSEQ` (empty in files of format 1 and 2).
    pub wseq: Vec<(u64, u64)>,
    /// `SVEC` (empty in files of format 1 and 2).
    pub svec: SentVecs,
    /// The embedder the records and statement vectors were computed with (`None`: unknown, a
    /// format-3 file; see [`format::built_with`]).
    pub embedder: Option<CorrEmbedder>,
    cidx: Vec<u8>,
    path: PathBuf,
    pub bytes: u64,
}

impl IndexFile {
    /// The persisted concept index when it covers exactly the store's chunks, in row order
    /// (`None`: the store has moved on; reconcile by rebuilding).
    pub fn index(&self, store: &KnowledgeStore) -> Option<Result<ConceptIndex, CubeFileError>> {
        if !self.header.binding.covers(&Binding::of(store)) || self.header.extractor_version != EXTRACTOR_VERSION {
            return None;
        }
        let idx: ConceptIndex = match format::dec(&self.path, "CIDX", &self.cidx) {
            Ok(i) => i,
            Err(e) => return Some(Err(e)),
        };
        let same_rows = idx.chunk_ids.len() == store.len() && idx.chunk_ids.iter().zip(store.chunks()).all(|(a, c)| *a == c.id);
        same_rows.then_some(Ok(idx))
    }

    /// Live chunks of the store this file hasn't seen.
    pub fn lag_rows(&self, store: &KnowledgeStore) -> Vec<usize> {
        let cov: HashSet<u64> = self.covered.iter().copied().collect();
        store.chunks().iter().enumerate().filter(|(_, c)| !cov.contains(&c.id)).map(|(r, _)| r).collect()
    }

    /// Why this file's records and statement vectors can't be used with `store`'s embedder (`None`:
    /// they were computed with it). An out-of-date file's records act on no search.
    pub fn out_of_date(&self, store: &KnowledgeStore) -> Option<String> {
        format::embedder_mismatch(self.embedder.as_ref(), store)
    }

    /// Whether the records and statement vectors were computed with `store`'s embedder.
    pub fn embedder_current(&self, store: &KnowledgeStore) -> bool {
        self.out_of_date(store).is_none()
    }

    /// What of an out-of-date file an update keeps: the write sequence only (chunk ids, not
    /// embeddings). Its records, statement vectors and coverage are dropped, so every chunk is
    /// checked again with the store's embedder.
    pub fn without_embedder_state(mut self) -> IndexFile {
        self.supp.clear();
        self.svec = SentVecs::default();
        self.covered.clear();
        self.embedder = None;
        self
    }
}

/// Read `cube.index.bin` (`Ok(None)` when there is none). A file for another store is an error.
pub fn read_index(home: &Path, store: &KnowledgeStore) -> Result<Option<IndexFile>, CubeFileError> {
    let path = home.join(INDEX_FILE);
    let Some(f) = format::read_file::<IndexHeader>(&path, INDEX_MAGIC)? else { return Ok(None) };
    if f.header.binding.store_created_at != store.header().created_at {
        return Err(CubeFileError::Foreign { path });
    }
    let supp: Vec<Record> = match f.section(&SUPP) {
        Some(b) => correct::decode_records(&path, "SUPP", b, f.version)?,
        None => vec![],
    };
    let detector = match f.section(&CDET) {
        Some(b) => {
            let v: u32 = format::dec(&path, "CDET", b)?;
            Detector::from_version(v).ok_or_else(|| CubeFileError::Corrupt { path: path.clone(), reason: format!("detector {v}") })?
        }
        None => Detector::V1,
    };
    let covered: Vec<u64> = match f.section(&COVR) {
        Some(b) => format::dec(&path, "COVR", b)?,
        None => vec![],
    };
    let wseq: Vec<(u64, u64)> = match f.section(&WSEQ) {
        Some(b) => format::dec(&path, "WSEQ", b)?,
        None => vec![],
    };
    let svec: SentVecs = match f.section(&SVEC) {
        Some(b) => format::dec(&path, "SVEC", b)?,
        None => SentVecs::default(),
    };
    let embedder = format::built_with(&path, &f, &f.header.binding)?;
    let cidx = f.section(&CIDX).map(<[u8]>::to_vec).unwrap_or_default();
    Ok(Some(IndexFile { header: f.header, detector, supp, covered, wseq, svec, embedder, cidx, path, bytes: f.bytes }))
}

/// Write `cube.index.bin` for `store`, covering every chunk (the caller holds the store's write
/// lock). `detector` is the writer's: a detector-v1 writer with A3's records only writes A3's
/// format 1, byte for byte.
pub fn write_index(
    home: &Path,
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    supp: &[Record],
    detector: Detector,
) -> Result<u64, CubeFileError> {
    let covered: Vec<u64> = store.chunks().iter().map(|c| c.id).collect();
    write_index_covering(home, store, idx, supp, detector, covered)
}

/// [`write_index`] with the chunk ids whose online check has run (`COVR`); the others stay
/// unchecked for a later `learn` or `sage dream`.
pub fn write_index_covering(
    home: &Path,
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    supp: &[Record],
    detector: Detector,
    mut covered: Vec<u64>,
) -> Result<u64, CubeFileError> {
    covered.sort_unstable();
    covered.dedup();
    let header = IndexHeader {
        binding: Binding::of(store),
        extractor_version: EXTRACTOR_VERSION,
        params_hash: super::params::params_hash(&super::params::REGISTERED_GATE, detector),
        n_live: store.len() as u64,
    };
    let version = correct::records_file_version(detector, supp);
    let mut sections = vec![(CIDX, format::enc(idx)), (COVR, format::enc(&covered)), (SUPP, correct::encode_records(supp, version))];
    if version >= format::FORMAT_V2 {
        sections.push((CDET, format::enc(&detector.version())));
    }
    if version > format::FORMAT_V3 {
        sections.push(format::embedder_section(store));
    }
    let bytes = format::encode_file(INDEX_MAGIC, version, &header, &sections);
    format::save_atomic(&home.join(INDEX_FILE), &bytes)
}

/// Write `cube.index.bin` for detector v3 or v4 (format 4): the concept index, what is covered,
/// the records, the writer's detector, the write sequence, the statement vectors and the store's
/// embedder, which computed the records and vectors (the caller's update runs no other).
#[allow(clippy::too_many_arguments)]
pub fn write_index_v3(
    home: &Path,
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    supp: &[Record],
    mut covered: Vec<u64>,
    wseq: &[(u64, u64)],
    svec: &SentVecs,
    detector: Detector,
) -> Result<u64, CubeFileError> {
    debug_assert!(detector.is_slotted());
    covered.sort_unstable();
    covered.dedup();
    let header = IndexHeader {
        binding: Binding::of(store),
        extractor_version: EXTRACTOR_VERSION,
        params_hash: super::params::params_hash(&super::params::REGISTERED_GATE, detector),
        n_live: store.len() as u64,
    };
    let version = format::FORMAT_VERSION;
    let sections = vec![
        (CIDX, format::enc(idx)),
        (COVR, format::enc(&covered)),
        (SUPP, correct::encode_records(supp, version)),
        (CDET, format::enc(&detector.version())),
        (WSEQ, format::enc(&wseq.to_vec())),
        (SVEC, format::enc(svec)),
        format::embedder_section(store),
    ];
    let bytes = format::encode_file(INDEX_MAGIC, version, &header, &sections);
    format::save_atomic(&home.join(INDEX_FILE), &bytes)
}
