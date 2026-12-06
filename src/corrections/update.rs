//! Keeping `cube.index.bin` up to date: the concept index rebuild and CORR5's online
//! supersession check for the chunks it hasn't checked yet.
//!
//! This is the research build's `learn --cube --cube-corr a5` (`Sage::cube_index_update` with
//! detector v2), unchanged in what it computes: the same concept index, the same candidates, the
//! same records in the same order, written in the same format with the same `params_hash`. What
//! differs is only how it gets there:
//!
//! - The online check's plain candidate route ("the new chunk's top 10 plain hits for its own
//!   text", A4.14) runs without the cross-encoder. With `top_k` = 10 and the reranker's 10
//!   candidates, the reranker only reorders the same 10 distinct candidates
//!   (`Retriever::run`: the head is chosen before reranking and all of it is returned), and the
//!   check uses them as a set. So the candidates, and every record, are the same; the reranker's
//!   model is not even loaded.
//! - The plain route is skipped for a chunk when no chunk of a strictly older source exists: the
//!   check keeps only candidates of strictly older sources, so it could add none.
//! - It runs inside the write that learned the chunks, on the store in memory, instead of
//!   reading `knowledge.bin` again.
//! - The plain route's retrievals, and the sentence passages' embedding batches, run several at
//!   a time ([`crate::embed::run_pool`]): each is independent and its vectors are bit-identical
//!   however the runs are scheduled.
//! - A sentence pair's V2(a)–(c) test reads each sentence's values and subject terms computed
//!   once per sentence ([`correct::PairPre`]) instead of once per pair: the same result for
//!   every pair (a test checks it pair by pair).
//! - A store that predates the index (or was learned with `[memory] corrections = false`) has a
//!   backlog of unchecked chunks. A `learn` checks the backlog with its own chunks when it is at
//!   most [`LEARN_BACKLOG_LIMIT`] chunks; otherwise it checks only its own chunks and leaves the
//!   backlog to `sage dream`, which checks every unchecked chunk.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rayon::prelude::*;
use serde::Serialize;

use super::concepts::ConceptIndex;
use super::correct::{self, Check, Detector, Record, Status};
use super::format::CubeFileError;
use super::index::{self, IndexFile};
use super::v3;
use crate::embed::{EmbedError, Embedder};
use crate::knowledge::{KnowledgeStore, RetrieveError, RetrieveOptions, Retriever};

/// A `learn` or `remember` checks unchecked chunks that predate it (a store learned before the
/// index existed, or with corrections off) only when there are at most this many; more are left
/// to `sage dream`, so a small learn into a large old store stays quick.
pub const LEARN_BACKLOG_LIMIT: usize = 2_000;

/// What an update did to `cube.index.bin`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CorrectionsReport {
    /// Chunks in the store, and concepts in the rebuilt index.
    pub chunks: usize,
    pub concepts: usize,
    /// Chunks the online check ran for in this update.
    pub checked: usize,
    /// Chunks whose online check hasn't run yet (left for `sage dream`).
    pub unchecked: usize,
    /// Records the check found in this update (and how many of them are supersessions), and
    /// every live record in the file now.
    pub new_records: usize,
    pub new_confirmed: usize,
    pub records: usize,
    pub confirmed: usize,
    /// The detector that ran (2: CORR5's detector v2).
    pub detector: u32,
    pub bytes: u64,
    pub elapsed_ms: u64,
    /// Where the time went, and how much embedding the check needed.
    pub timings_ms: Timings,
    /// Plain candidate retrievals run (chunks with value sentences and an older source), and
    /// sentence passages embedded for V2(d).
    pub plain_routes: usize,
    pub sentences_embedded: usize,
    /// Detector v3: chunks whose candidates were looked for in the concept route and the stored
    /// vectors (no retrieval, no query embedding; `plain_routes` is 0), and the write this update
    /// recorded in `WSEQ` (`[start, end)` chunk ids). Absent for detector v2.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_routes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write: Option<(u64, u64)>,
    /// Why the previous index's records were dropped and the store checked again from the start,
    /// when they were found with another embedder than the store's, or with one the file doesn't
    /// name (format 3). Absent when the previous index was the store's embedder's (or missing).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_date: Option<String>,
}

/// Wall time of an update's phases, in milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Timings {
    /// Reading the previous `cube.index.bin`.
    pub read: u64,
    /// Rebuilding the concept index.
    pub index: u64,
    /// The online check (wall time), and inside it: the plain candidate route (query embedding
    /// and retrieval, the lexical index included; wall time) and the sentence passages'
    /// embedding for V2(d) (summed over its batches, which run several at a time).
    pub check: u64,
    pub plain: u64,
    pub embed_sentences: u64,
    /// Writing `cube.index.bin`.
    pub write: u64,
}

/// The store's embedder, timing the sentence passages it embeds for V2(d) (documents) and the
/// queries of the plain route. Results are the inner embedder's, unchanged.
struct Timed<'a> {
    inner: &'a dyn Embedder,
    doc_nanos: AtomicU64,
    docs: AtomicU64,
}

impl Embedder for Timed<'_> {
    fn id(&self) -> &str {
        self.inner.id()
    }
    fn dim(&self) -> usize {
        self.inner.dim()
    }
    fn max_tokens(&self) -> usize {
        self.inner.max_tokens()
    }
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let t = Instant::now();
        let out = self.inner.embed_documents(texts);
        self.doc_nanos.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
        self.docs.fetch_add(texts.len() as u64, Ordering::Relaxed);
        out
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        self.inner.embed_query(text)
    }
    fn remote_host(&self) -> Option<String> {
        self.inner.remote_host()
    }
}

/// What [`online_check_timed`] measured.
#[derive(Clone, Debug, Default)]
pub struct CheckStats {
    pub plain_routes: usize,
    pub plain_ms: u64,
    pub sentences_embedded: usize,
    pub embed_sentences_ms: u64,
}

/// Which unchecked chunks an update checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// After `learn`/`remember`: chunks with id ≥ `new_from` were added by this write and are
    /// always checked; older unchecked chunks only when there are at most `backlog_limit`.
    Learned { new_from: u64, backlog_limit: usize },
    /// After `forget`: no check (nothing new); records of forgotten chunks are dropped.
    Forgot,
    /// `sage dream`: every unchecked chunk.
    All,
}

#[derive(Debug)]
pub enum UpdateError {
    File(CubeFileError),
    Embed(EmbedError),
    Retrieve(RetrieveError),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateError::File(e) => write!(f, "{e}"),
            UpdateError::Embed(e) => write!(f, "{e}"),
            UpdateError::Retrieve(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<CubeFileError> for UpdateError {
    fn from(e: CubeFileError) -> Self {
        UpdateError::File(e)
    }
}

/// The index file to update from. A missing, damaged or foreign file (a store deleted and
/// rebuilt since) is derived state: start over. A file written by a newer SAGE is an error, so
/// it is not overwritten.
pub fn previous_index(home: &Path, store: &KnowledgeStore) -> Result<Option<IndexFile>, CubeFileError> {
    match index::read_index(home, store) {
        Ok(f) => Ok(f),
        Err(e @ CubeFileError::Newer { .. }) => Err(e),
        Err(e @ CubeFileError::Io { .. }) => Err(e),
        Err(_) => Ok(None),
    }
}

/// An update computes records and statement vectors with the store's embedder only, so that the
/// embedder `CEMB` records is the one they were computed with.
fn check_embedder(store: &KnowledgeStore, embedder: Option<&dyn Embedder>) -> Result<(), UpdateError> {
    match embedder {
        Some(e) if e.id() != store.embedder_id() || e.dim() != store.dim() => Err(UpdateError::Embed(EmbedError::Failed(format!(
            "the corrections check runs with the store's embedder {} ({}-dim), not {} ({}-dim)",
            store.embedder_id(),
            store.dim(),
            e.id(),
            e.dim()
        )))),
        _ => Ok(()),
    }
}

/// Rebuild the concept index, run the online check (detector v2) for the chunks `scope` names,
/// keep the earlier records whose chunks are still live, and save `cube.index.bin` atomically.
/// The caller holds the store's write lock. `embedder` is the store's; it is needed only when a
/// chunk is checked.
pub fn update_index(
    home: &Path,
    store: &KnowledgeStore,
    embedder: Option<&dyn Embedder>,
    scope: Scope,
) -> Result<CorrectionsReport, UpdateError> {
    update_index_with(home, store, embedder, scope, Detector::V2)
}

/// [`update_index`] with the detector `[memory] corrections_detector` selects: v2 (CORR5, the
/// default, unchanged), v3 (CORR6) or v4 (CORR8; both [`update_index_v3`]).
pub fn update_index_with(
    home: &Path,
    store: &KnowledgeStore,
    embedder: Option<&dyn Embedder>,
    scope: Scope,
    detector: Detector,
) -> Result<CorrectionsReport, UpdateError> {
    if detector.is_slotted() {
        return update_index_v3(home, store, embedder, scope, detector);
    }
    check_embedder(store, embedder)?;
    let t = Instant::now();
    let mut tm = Timings::default();
    let lap = |since: &mut Instant| -> u64 {
        let ms = since.elapsed().as_millis() as u64;
        *since = Instant::now();
        ms
    };
    let mut since = Instant::now();
    // A detector-v3 or -v4 file (format 3 or 4, which v0.8 rejects) holds derived state of
    // another detector, and a file of another embedder records found with that embedder: start
    // over.
    let prev = previous_index(home, store)?.filter(|p| !p.detector.is_slotted());
    let out_of_date = prev.as_ref().and_then(|p| p.out_of_date(store));
    let prev = prev.filter(|_| out_of_date.is_none());
    tm.read = lap(&mut since);
    let idx = ConceptIndex::build(store);
    tm.index = lap(&mut since);
    let unchecked: Vec<usize> = match &prev {
        Some(p) => p.lag_rows(store),
        None => (0..store.len()).collect(),
    };
    let rows: Vec<usize> = match scope {
        Scope::All => unchecked.clone(),
        Scope::Forgot => vec![],
        Scope::Learned { new_from, backlog_limit } => {
            let backlog = unchecked.iter().filter(|&&r| store.chunks()[r].id < new_from).count();
            if backlog <= backlog_limit {
                unchecked.clone()
            } else {
                unchecked.iter().copied().filter(|&r| store.chunks()[r].id >= new_from).collect()
            }
        }
    };
    let live = |id: u64| store.row_of(id).is_some();
    let mut supp: Vec<Record> =
        prev.as_ref().map(|p| p.supp.clone()).unwrap_or_default().into_iter().filter(|r| live(r.old) && live(r.new)).collect();
    let mut since = Instant::now();
    let (fresh, stats) = match embedder {
        Some(e) if !rows.is_empty() => online_check_timed(store, &idx, &rows, e)?,
        None if !rows.is_empty() => return Err(UpdateError::Embed(EmbedError::Failed("no embedder to check new chunks with".into()))),
        _ => (vec![], CheckStats::default()),
    };
    tm.check = lap(&mut since);
    tm.plain = stats.plain_ms;
    tm.embed_sentences = stats.embed_sentences_ms;
    let new_records = fresh.len();
    let new_confirmed = fresh.iter().filter(|r| r.status == Status::Confirmed).count();
    for r in fresh {
        if !supp.iter().any(|x| x.old == r.old && x.new == r.new) {
            supp.push(r);
        }
    }
    supp.sort_by_key(|r| (r.new, r.old));
    // Covered: what was covered and is still live, plus what was checked now.
    let checked: HashSet<usize> = rows.iter().copied().collect();
    let unchecked_after: HashSet<usize> = unchecked.iter().copied().filter(|r| !checked.contains(r)).collect();
    let covered: Vec<u64> =
        store.chunks().iter().enumerate().filter(|(r, _)| !unchecked_after.contains(r)).map(|(_, c)| c.id).collect();
    let bytes = index::write_index_covering(home, store, &idx, &supp, Detector::V2, covered)?;
    tm.write = lap(&mut since);
    Ok(CorrectionsReport {
        chunks: store.len(),
        concepts: idx.concepts.len(),
        checked: rows.len(),
        unchecked: unchecked_after.len(),
        new_records,
        new_confirmed,
        records: supp.len(),
        confirmed: supp.iter().filter(|r| r.status == Status::Confirmed).count(),
        detector: Detector::V2.version(),
        bytes,
        elapsed_ms: t.elapsed().as_millis() as u64,
        timings_ms: tm,
        plain_routes: stats.plain_routes,
        sentences_embedded: stats.sentences_embedded,
        stored_routes: None,
        write: None,
        out_of_date,
    })
}

/// The chunks an update checks: every unchecked chunk (`All`), none (`Forgot`), or this write's
/// and, when there are at most `backlog_limit`, the older unchecked ones (`Learned`).
fn rows_to_check(store: &KnowledgeStore, unchecked: &[usize], scope: Scope) -> Vec<usize> {
    match scope {
        Scope::All => unchecked.to_vec(),
        Scope::Forgot => vec![],
        Scope::Learned { new_from, backlog_limit } => {
            let backlog = unchecked.iter().filter(|&&r| store.chunks()[r].id < new_from).count();
            if backlog <= backlog_limit {
                unchecked.to_vec()
            } else {
                unchecked.iter().copied().filter(|&r| store.chunks()[r].id >= new_from).collect()
            }
        }
    }
}

/// [`update_index`] with detector v3 (CORR6, design §21) or v4 (CORR8, §22: the same, with v4's
/// pair tests): the same concept index, scopes and backlog rule, and in addition
///
/// - a `learn` or `remember` (`Scope::Learned`) records its write, the chunk ids it added
///   (`[new_from, next_id)`), in `WSEQ` (§21.3); `forget` and `sage dream` record none;
/// - the online check is [`v3::online_check`]: candidates of earlier writes from the concept route
///   and the stored vectors, nothing embedded as a query, `Confirmed` records only;
/// - `SVEC` keeps the statement vectors of the live `Confirmed` records.
///
/// A file written by another detector holds derived state: it is checked again from the start
/// (its records dropped, every chunk unchecked; it has no `WSEQ`, so earlier chunks are ordered
/// by their `learned_at` seconds). So is a file whose records and statement vectors were computed
/// with another embedder than the store's, or with one it doesn't name (format 3,
/// [`IndexFile::out_of_date`]); its write sequence, which doesn't depend on the embedder, is kept.
pub fn update_index_v3(
    home: &Path,
    store: &KnowledgeStore,
    embedder: Option<&dyn Embedder>,
    scope: Scope,
    detector: Detector,
) -> Result<CorrectionsReport, UpdateError> {
    let t = Instant::now();
    let mut tm = Timings::default();
    let lap = |since: &mut Instant| -> u64 {
        let ms = since.elapsed().as_millis() as u64;
        *since = Instant::now();
        ms
    };
    check_embedder(store, embedder)?;
    let mut since = Instant::now();
    let prev = previous_index(home, store)?.filter(|p| p.detector == detector);
    let out_of_date = prev.as_ref().and_then(|p| p.out_of_date(store));
    let prev = prev.map(|p| if out_of_date.is_some() { p.without_embedder_state() } else { p });
    tm.read = lap(&mut since);
    let idx = ConceptIndex::build(store);
    tm.index = lap(&mut since);
    let mut wseq: Vec<(u64, u64)> = prev.as_ref().map(|p| p.wseq.clone()).unwrap_or_default();
    let mut write = None;
    if let Scope::Learned { new_from, .. } = scope {
        let end = store.header().next_id;
        if end > new_from && !wseq.iter().any(|&(a, _)| a == new_from) {
            wseq.push((new_from, end));
            write = Some((new_from, end));
        }
    }
    wseq.sort_unstable();
    let unchecked: Vec<usize> = match &prev {
        Some(p) => p.lag_rows(store),
        None => (0..store.len()).collect(),
    };
    let rows = rows_to_check(store, &unchecked, scope);
    let live = |id: u64| store.row_of(id).is_some();
    let mut supp: Vec<Record> =
        prev.as_ref().map(|p| p.supp.clone()).unwrap_or_default().into_iter().filter(|r| live(r.old) && live(r.new)).collect();
    let mut since = Instant::now();
    let fresh = match embedder {
        Some(e) if !rows.is_empty() => v3::online_check(store, &idx, &rows, &wseq, detector, e).map_err(UpdateError::Embed)?,
        None if !rows.is_empty() => return Err(UpdateError::Embed(EmbedError::Failed("no embedder to check new chunks with".into()))),
        _ => v3::CheckOut::default(),
    };
    tm.check = lap(&mut since);
    tm.embed_sentences = fresh.embed_ms;
    let new_records = fresh.records.len();
    let new_confirmed = fresh.records.iter().filter(|r| r.status == Status::Confirmed).count();
    for r in &fresh.records {
        if !supp.iter().any(|x| x.old == r.old && x.new == r.new) {
            supp.push(r.clone());
        }
    }
    supp.sort_by_key(|r| (r.new, r.old));
    let empty = v3::SentVecs::default();
    let svec = v3::merge_svec(store, &supp, &[prev.as_ref().map(|p| &p.svec).unwrap_or(&empty), &fresh.svec]);
    let checked: HashSet<usize> = rows.iter().copied().collect();
    let unchecked_after: HashSet<usize> = unchecked.iter().copied().filter(|r| !checked.contains(r)).collect();
    let covered: Vec<u64> =
        store.chunks().iter().enumerate().filter(|(r, _)| !unchecked_after.contains(r)).map(|(_, c)| c.id).collect();
    let bytes = index::write_index_v3(home, store, &idx, &supp, covered, &wseq, &svec, detector)?;
    tm.write = lap(&mut since);
    Ok(CorrectionsReport {
        chunks: store.len(),
        concepts: idx.concepts.len(),
        checked: rows.len(),
        unchecked: unchecked_after.len(),
        new_records,
        new_confirmed,
        records: supp.len(),
        confirmed: supp.iter().filter(|r| r.status == Status::Confirmed).count(),
        detector: detector.version(),
        bytes,
        elapsed_ms: t.elapsed().as_millis() as u64,
        timings_ms: tm,
        plain_routes: 0,
        sentences_embedded: fresh.sentences_embedded,
        stored_routes: Some(fresh.candidate_routes),
        write,
        out_of_date,
    })
}

/// CORR5's online check (detector v2) for `rows`, with the plain candidate route run without the
/// reranker (the same candidate set; see the module docs).
pub fn online_check(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    rows: &[usize],
    embedder: &dyn Embedder,
) -> Result<Vec<Record>, UpdateError> {
    online_check_timed(store, idx, rows, embedder).map(|(r, _)| r)
}

/// [`online_check`], also returning where its time went.
pub fn online_check_timed(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    rows: &[usize],
    embedder: &dyn Embedder,
) -> Result<(Vec<Record>, CheckStats), UpdateError> {
    if rows.is_empty() || store.is_empty() {
        return Ok((vec![], CheckStats::default()));
    }
    let timed = Timed { inner: embedder, doc_nanos: AtomicU64::new(0), docs: AtomicU64::new(0) };
    let mut stats = CheckStats::default();
    // The plain candidate route, for every chunk the check will ask it for (a chunk with value
    // sentences, `correct::online_check`'s condition) and that has a strictly older source to
    // compare with (only those become candidates). Computed up front, several chunks at a time:
    // each retrieval is independent and its result doesn't depend on the others (embeddings
    // are bit-identical however they are scheduled), so the candidates are the same.
    let t0 = Instant::now();
    let oldest: Option<u64> = store.sources().iter().map(|s| s.learned_at).min();
    let need_plain: Vec<usize> = rows
        .iter()
        .copied()
        .filter(|&r| {
            let c = &store.chunks()[r];
            let t_new = store.source(&c.source).map(|s| s.learned_at).unwrap_or(c.meta.learned_at);
            oldest.is_some_and(|o| o < t_new) && !correct::chunk_sentences_for(store, idx, r, Detector::V2).is_empty()
        })
        .collect();
    let mut plain_hits: HashMap<usize, Vec<u64>> = HashMap::with_capacity(need_plain.len());
    if !need_plain.is_empty() {
        let retriever = Retriever::new(store, Some(embedder)).map_err(UpdateError::Retrieve)?;
        let ro = RetrieveOptions { top_k: correct::PLAIN_CANDIDATES, ..RetrieveOptions::default() };
        let results: Vec<(usize, Result<Vec<u64>, RetrieveError>)> = correct::embed_pool().install(|| {
            need_plain
                .par_iter()
                .map(|&r| (r, retriever.retrieve(&store.chunks()[r].text, &ro).map(|res| res.hits.iter().map(|h| h.chunk_id).collect())))
                .collect()
        });
        for (r, res) in results {
            plain_hits.insert(r, res.map_err(UpdateError::Retrieve)?);
        }
    }
    stats.plain_routes = need_plain.len();
    stats.plain_ms = t0.elapsed().as_millis() as u64;
    let mut plain = |row: usize| -> Vec<u64> { plain_hits.get(&row).cloned().unwrap_or_default() };
    let recs = correct::online_check(store, idx, rows, &mut plain, Check::V2(&timed));
    stats.sentences_embedded = timed.docs.load(Ordering::Relaxed) as usize;
    stats.embed_sentences_ms = timed.doc_nanos.load(Ordering::Relaxed) / 1_000_000;
    recs.map(|r| (r, stats)).map_err(UpdateError::Embed)
}

