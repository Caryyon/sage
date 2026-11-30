//! `cube.index.bin`, the persisted fast layer (§4.2): the concept index (`CIDX`), the chunk ids
//! it covers (`COVR`) and the online supersession records (`SUPP`).
//!
//! It is written only by `learn/remember/forget --cube`, under the store's write lock, by a
//! full rebuild of the concept index (so it always equals a rebuild, I11). The dream and
//! `--cube` queries only read it. When the store has moved on since (chunks learned without
//! `--cube`), the in-memory fast layer is rebuilt and the online check runs for at most 20 of
//! the chunks it hasn't seen (reconciliation, §5.2–5.3); nothing is written then.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::concepts::{ConceptIndex, EXTRACTOR_VERSION};
use super::correct::Record;
use super::format::{self, Binding, CubeFileError, Tag, INDEX_FILE, INDEX_MAGIC};
use crate::knowledge::KnowledgeStore;

pub const CIDX: Tag = *b"CIDX";
pub const COVR: Tag = *b"COVR";
pub const SUPP: Tag = *b"SUPP";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IndexHeader {
    pub binding: Binding,
    pub extractor_version: u32,
    pub params_hash: u64,
    pub n_live: u64,
}

pub struct IndexFile {
    pub header: IndexHeader,
    pub supp: Vec<Record>,
    /// Chunk ids the persisted index covers, sorted.
    pub covered: Vec<u64>,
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
}

/// Read `cube.index.bin` (`Ok(None)` when there is none). A file for another store is an error.
pub fn read_index(home: &Path, store: &KnowledgeStore) -> Result<Option<IndexFile>, CubeFileError> {
    let path = home.join(INDEX_FILE);
    let Some(f) = format::read_file::<IndexHeader>(&path, INDEX_MAGIC)? else { return Ok(None) };
    if f.header.binding.store_created_at != store.header().created_at {
        return Err(CubeFileError::Foreign { path });
    }
    let supp: Vec<Record> = match f.section(&SUPP) {
        Some(b) => format::dec(&path, "SUPP", b)?,
        None => vec![],
    };
    let covered: Vec<u64> = match f.section(&COVR) {
        Some(b) => format::dec(&path, "COVR", b)?,
        None => vec![],
    };
    let cidx = f.section(&CIDX).map(<[u8]>::to_vec).unwrap_or_default();
    Ok(Some(IndexFile { header: f.header, supp, covered, cidx, path, bytes: f.bytes }))
}

/// Write `cube.index.bin` for `store` (the caller holds the store's write lock).
pub fn write_index(home: &Path, store: &KnowledgeStore, idx: &ConceptIndex, supp: &[Record]) -> Result<u64, CubeFileError> {
    let mut covered: Vec<u64> = store.chunks().iter().map(|c| c.id).collect();
    covered.sort_unstable();
    let header = IndexHeader {
        binding: Binding::of(store),
        extractor_version: EXTRACTOR_VERSION,
        params_hash: super::params_hash(super::recall::Gate::Registered),
        n_live: store.len() as u64,
    };
    let sections = vec![(CIDX, format::enc(idx)), (COVR, format::enc(&covered)), (SUPP, format::enc(&supp.to_vec()))];
    let bytes = format::encode_file(INDEX_MAGIC, &header, &sections);
    format::save_atomic(&home.join(INDEX_FILE), &bytes)
}
