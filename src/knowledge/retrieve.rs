//! Hybrid retrieval: dense + lexical candidates → score fusion → (optional) cross-encoder
//! reranking of the head → near-duplicate suppression → top-k (+ optional neighbour context)
//! → calibrated confidence.
//!
//! - **Dense**: brute-force cosine of the query embedding against every stored row (the store's
//!   contiguous matrix, parallel over rows), top `dense_candidates`.
//! - **Lexical**: BM25 ([`super::lexical`]), top `lexical_candidates` with a positive score.
//! - **Fusion** ([`Fusion::Linear`], the default): a convex combination of min-max-normalised
//!   scores, `score = w · cos' + (1 − w) · bm25'`, where `x' = (x − min) / (max − min)` over the
//!   fused candidates and `w` = [`RetrieveOptions::dense_weight`] (0.7). It uses the scores
//!   themselves, so a passage that is far ahead in one list stays ahead, which rank fusion
//!   forgets. [`Fusion::Rrf`] (reciprocal-rank fusion, `Σ 1 / (rrf_k + rank)`) is kept as an
//!   option. Tuned on the dev eval split (eval/results/tuning-v0.7.md): linear fusion with
//!   w = 0.7 raised answerable hit@1 from 0.710 to 0.790 and MRR from 0.790 to 0.864 (5-fold
//!   CV over dev questions: MRR 0.844, hit@1 0.768). Ties: higher cosine, then higher BM25,
//!   then storage order.
//! - **Reranking** (with [`Retriever::with_reranker`]): the best `max(rerank_candidates, top_k)`
//!   distinct fused candidates (default 10) are scored by a cross-encoder ([`crate::embed::Reranker`])
//!   from their context header and text, and reordered by that score; the rest keep fused
//!   order after them. A hit's `score` is then the reranker's relevance probability (sigmoid
//!   of its logit; 0 for a hit it didn't judge) and `rerank_score` the logit. On the dev split
//!   this raised answerable hit@1 from 0.790 to 0.887. A reranker failure is an error.
//! - **Near duplicates**: walking the fused list, before reranking, a candidate is dropped if
//!   its token-set Jaccard with an already kept candidate is > 0.85, or > 0.6 with a stored
//!   embedding cosine > 0.97. (Cosine alone is not evidence: BGE-small embeds templated facts,
//!   "Version 2.2 was released on 17 June", and the chunks of one table that close.) The walk
//!   stops once the head (the reranker's candidates, or `top_k`) is full, so copies of one
//!   passage can't fill the reranked head and leave returned hits unjudged. Of a group of near
//!   duplicates from different sources, the one from the most recently learned source is
//!   returned (later `learned_at`, then later learned chunk), in the place of the group's best
//!   ranked member: a newer edition of a document, which repeats most of the older one, isn't
//!   hidden behind it. Within one source the best ranked member is kept. Which candidates are
//!   duplicates doesn't depend on this choice: each is compared with the group's first member.
//! - **Confidence**: per hit from [`Calibration`]; overall = the best hit's relevance.
//!   `Confidence::None` means the caller should abstain.
//!
//! Without an embedder (`Retriever::new(&store, None)`) retrieval is lexical-only: no model is
//! loaded, and confidence rests on query-term coverage.
//!
//! Retrieval never modifies the store (it only borrows it): access statistics are recorded only
//! when a caller explicitly calls [`KnowledgeStore::record_access`].

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;
use serde::Serialize;

use crate::embed::{EmbedError, Embedder, Reranker};

use super::dense::DenseIndex;
use super::calibration::{Calibration, Evidence, Thresholds};
use super::chunk::embed_text_for;
use super::key_terms::PassageTerms;
use super::lexical::{for_each_term, LexicalIndex};
use super::store::KnowledgeStore;
use super::types::{Confidence, Hit, RetrievalResult};
use super::vecmath::{dot, l2_normalize};

/// How the dense and lexical candidate lists are combined into one ranking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fusion {
    /// `dense_weight · cos' + (1 − dense_weight) · bm25'` with both scores min-max-normalised
    /// over the candidates (the default).
    Linear,
    /// Reciprocal-rank fusion: `Σ 1 / (rrf_k + rank)` over the lists a candidate is in.
    Rrf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RetrieveOptions {
    /// Hits to return.
    pub top_k: usize,
    /// Dense candidates entering fusion.
    pub dense_candidates: usize,
    /// Lexical candidates entering fusion.
    pub lexical_candidates: usize,
    /// How the two candidate lists are combined.
    pub fusion: Fusion,
    /// Weight of the normalised dense score in [`Fusion::Linear`] (the lexical score gets the
    /// rest). Ignored without an embedder.
    pub dense_weight: f32,
    /// Reciprocal-rank-fusion constant ([`Fusion::Rrf`]).
    pub rrf_k: f32,
    /// With a reranker ([`Retriever::with_reranker`]): how many of the best fused candidates it
    /// reorders (at least `top_k`). 0 turns reranking off. Default 5 (was 10 up to v0.9.0):
    /// same dev recall and abstention, search p95 at 500k 391 -> 257 ms on 4 threads
    /// (eval/perf/rerank-RESULTS.md, config C2).
    pub rerank_candidates: usize,
    /// Stored-embedding cosine above which a candidate duplicates a kept hit, provided their
    /// texts also overlap by more than [`RetrieveOptions::dup_cosine_jaccard`].
    pub dup_cosine: f32,
    /// The token-set Jaccard a pair over `dup_cosine` must also exceed. Cosine alone is not
    /// enough: templated facts ("Version 2.2 was released on 17 June", "Version 2.3 was
    /// released on 22 September") and chunks of one table embed above 0.97 with BGE-small.
    pub dup_cosine_jaccard: f32,
    /// Token-set Jaccard above which a candidate duplicates a kept hit (whatever its cosine).
    pub dup_jaccard: f32,
    /// Neighbouring chunks (each side, same section) joined into `Hit::context`; 0 = none.
    pub context_window: usize,
    /// Only some rows: see [`RowFilter`]. `None`: every row.
    pub rows: Option<RowFilter>,
}

/// Rows a retrieval may return (e.g. one shelf's passages, or all but one shelf's): the rows
/// listed (`keep`), or all but them (`!keep`). `rows` is sorted.
#[derive(Clone, Debug, PartialEq)]
pub struct RowFilter {
    pub rows: std::sync::Arc<Vec<usize>>,
    pub keep: bool,
}

impl RowFilter {
    pub fn allows(&self, row: usize) -> bool {
        self.rows.binary_search(&row).is_ok() == self.keep
    }
}

impl Default for RetrieveOptions {
    fn default() -> Self {
        RetrieveOptions {
            top_k: 5,
            dense_candidates: 50,
            lexical_candidates: 50,
            fusion: Fusion::Linear,
            dense_weight: 0.7,
            rrf_k: 60.0,
            rerank_candidates: 5,
            dup_cosine: 0.97,
            dup_cosine_jaccard: 0.6,
            dup_jaccard: 0.85,
            context_window: 0,
            rows: None,
        }
    }
}

#[derive(Debug)]
pub enum RetrieveError {
    /// The query couldn't be embedded.
    Embed(EmbedError),
    /// The embedder isn't the one the store was built with.
    EmbedderMismatch { store: String, embedder: String },
    /// The query embedding has the wrong dimensionality.
    DimMismatch { store: usize, query: usize },
}

impl fmt::Display for RetrieveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RetrieveError::Embed(e) => write!(f, "could not embed the query: {e}"),
            RetrieveError::EmbedderMismatch { store, embedder } => write!(
                f,
                "this knowledge store was built with embedder '{store}', but the query embedder is '{embedder}'; \
                 vectors from different embedders can't be compared. Query with '{store}', use lexical-only \
                 search, or rebuild the store with `sage reindex --embedder {embedder}`"
            ),
            RetrieveError::DimMismatch { store, query } => {
                write!(f, "query embedding has {query} dimensions but the knowledge store uses {store}")
            }
        }
    }
}

impl std::error::Error for RetrieveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RetrieveError::Embed(e) => Some(e),
            _ => None,
        }
    }
}

impl From<EmbedError> for RetrieveError {
    fn from(e: EmbedError) -> Self {
        RetrieveError::Embed(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RetrievalMode {
    Hybrid,
    LexicalOnly,
}

/// Everything known about one fused candidate, for tuning [`Calibration`] on the dev eval.
#[derive(Clone, Debug, Serialize)]
pub struct CandidateFeatures {
    pub chunk_id: u64,
    pub source: String,
    /// Cosine of the query with the chunk (any chunk, when dense retrieval ran).
    pub dense_cosine: Option<f32>,
    /// 1-based rank in the dense candidate list (`None` if outside it).
    pub dense_rank: Option<usize>,
    pub bm25: Option<f32>,
    /// 1-based rank in the lexical candidate list (`None` if outside it).
    pub bm25_rank: Option<usize>,
    /// IDF-weighted query-term coverage (`None` if the query has no index terms).
    pub coverage: Option<f32>,
    /// The fusion score ([`RetrieveOptions::fusion`]).
    pub fused_score: f32,
    /// 1-based position in the fused list (before reranking).
    pub fused_rank: usize,
    /// The reranker's score, for the candidates it judged.
    pub rerank_score: Option<f32>,
    pub relevance: Confidence,
    /// The kept candidate this one was suppressed as a near duplicate of (its group's member
    /// from the most recently learned source). Candidates after the head is full are not
    /// checked (`None`).
    pub duplicate_of: Option<u64>,
    /// Whether the candidate is one of the returned hits.
    pub returned: bool,
    /// For a returned hit: the question's key terms it lacks ([`super::key_terms`]), and the
    /// asked detail (`"(a phone number)"`, ...) if it has none. A hit that lacks any has
    /// relevance `None` (unless [`Calibration::key_terms`] is off).
    pub missing_key_terms: Vec<String>,
}

/// A retrieval with per-candidate features.
#[derive(Clone, Debug, Serialize)]
pub struct RetrievalTrace {
    pub result: RetrievalResult,
    pub mode: RetrievalMode,
    /// The query's unique index terms.
    pub query_terms: Vec<String>,
    /// Query terms that occur nowhere in the store.
    pub unknown_query_terms: Vec<String>,
    /// The question's key terms ([`super::key_terms::key_terms`]): names, codes and numbers a
    /// relevant passage must contain.
    pub key_terms: Vec<String>,
    /// All fused candidates, in final order (fused order, with the reranked head first).
    pub candidates: Vec<CandidateFeatures>,
}

/// Retrieval over one borrowed store. Building it indexes the store lexically (in memory).
pub struct Retriever<'a> {
    store: &'a KnowledgeStore,
    embedder: Option<&'a dyn Embedder>,
    reranker: Option<&'a dyn Reranker>,
    index: Arc<SearchIndex>,
    calibration: Calibration,
}

/// What a [`Retriever`] searches besides the store itself, built once per store (each is
/// O(store) to build) and shared by every search of it.
pub struct SearchIndex {
    /// BM25 over chunk text, title and heading path.
    pub lexical: LexicalIndex,
    /// The embeddings in int8, for an exact dense top-k that reads a quarter of the memory;
    /// `None`: every search scans the f32 matrix.
    pub dense: Option<DenseIndex>,
}

impl SearchIndex {
    /// Both indexes of `store`.
    pub fn build(store: &KnowledgeStore) -> Self {
        let (lexical, dense) = rayon::join(|| LexicalIndex::build(store), || DenseIndex::build(store.embedding_matrix(), store.dim()));
        SearchIndex { lexical, dense: Some(dense) }
    }

    /// Only the lexical index of `store` (for a store searched once).
    pub fn lexical_only(store: &KnowledgeStore) -> Self {
        SearchIndex { lexical: LexicalIndex::build(store), dense: None }
    }
}

struct Cand {
    row: usize,
    dense_rank: Option<usize>,
    bm25_rank: Option<usize>,
    fused: f32,
}

/// Near-duplicate candidates (indices in the fused list), as one distinct candidate of the head.
struct DupGroup {
    /// The candidate that opened the group; later candidates are compared with it.
    first: usize,
    /// `first`'s index terms.
    tokens: HashSet<String>,
    /// The member returned for the group.
    kept: usize,
    /// Every member, `first` included, in fused order.
    members: Vec<usize>,
}

/// Whether the chunk at `row` comes from another source than the chunk at `other`, learned more
/// recently: its source's `learned_at` is later, or the same second and the chunk was stored
/// after the other one (chunk ids are handed out in learning order and never reused).
fn learned_later(store: &KnowledgeStore, row: usize, other: usize) -> bool {
    let (a, b) = (&store.chunks()[row], &store.chunks()[other]);
    if a.source == b.source {
        return false;
    }
    let learned = |c: &super::store::StoredChunk| store.source(&c.source).map_or(c.meta.learned_at, |s| s.learned_at);
    (learned(a), a.id) > (learned(b), b.id)
}

impl<'a> Retriever<'a> {
    /// `embedder = None` → lexical-only. With an embedder, it must be the store's embedder.
    /// Indexes the whole store for BM25 (O(store)): to search one store more than once, build
    /// a [`SearchIndex`] once and use [`Retriever::with_index`].
    pub fn new(store: &'a KnowledgeStore, embedder: Option<&'a dyn Embedder>) -> Result<Self, RetrieveError> {
        Self::with_index(store, embedder, Arc::new(SearchIndex::lexical_only(store)))
    }

    /// [`Retriever::new`] with `index`, built from this very store (unchanged since).
    pub fn with_index(
        store: &'a KnowledgeStore,
        embedder: Option<&'a dyn Embedder>,
        index: Arc<SearchIndex>,
    ) -> Result<Self, RetrieveError> {
        debug_assert_eq!(index.lexical.len(), store.len(), "the search index is of another store");
        debug_assert!(index.dense.as_ref().is_none_or(|d| d.len() == store.len()), "the dense index is of another store");
        if let Some(e) = embedder {
            if e.id() != store.embedder_id() {
                return Err(RetrieveError::EmbedderMismatch {
                    store: store.embedder_id().to_string(),
                    embedder: e.id().to_string(),
                });
            }
            if e.dim() != store.dim() {
                return Err(RetrieveError::DimMismatch { store: store.dim(), query: e.dim() });
            }
        }
        Ok(Retriever {
            store,
            embedder,
            reranker: None,
            index,
            calibration: Calibration::default(),
        })
    }

    pub fn with_calibration(mut self, calibration: Calibration) -> Self {
        self.calibration = calibration;
        self
    }

    /// Reorder the best [`RetrieveOptions::rerank_candidates`] fused candidates with this
    /// cross-encoder; its scores then also decide those hits' relevance (see
    /// [`Calibration::rerank`]).
    pub fn with_reranker(mut self, reranker: &'a dyn Reranker) -> Self {
        self.reranker = Some(reranker);
        self
    }

    /// The reranker's id, if one is attached.
    pub fn reranker_id(&self) -> Option<&str> {
        self.reranker.map(|r| r.id())
    }

    pub fn calibration(&self) -> &Calibration {
        &self.calibration
    }

    pub fn store(&self) -> &KnowledgeStore {
        self.store
    }

    pub fn lexical_index(&self) -> &LexicalIndex {
        &self.index.lexical
    }

    pub fn mode(&self) -> RetrievalMode {
        if self.embedder.is_some() {
            RetrievalMode::Hybrid
        } else {
            RetrievalMode::LexicalOnly
        }
    }

    /// Retrieve the best chunks for `query`.
    pub fn retrieve(&self, query: &str, opts: &RetrieveOptions) -> Result<RetrievalResult, RetrieveError> {
        self.retrieve_with_features(query, opts).map(|t| t.result)
    }

    /// [`Self::retrieve`], also returning every fused candidate's raw features.
    pub fn retrieve_with_features(&self, query: &str, opts: &RetrieveOptions) -> Result<RetrievalTrace, RetrieveError> {
        let start = Instant::now();
        let qemb = match self.embedder {
            Some(e) if !query.trim().is_empty() => Some(e.embed_query(query)?),
            _ => None,
        };
        super::timing::mark("embed_query", start);
        self.run(query, qemb.as_deref(), opts, start)
    }

    /// [`Self::retrieve`], also returning the query's dense vector as this retrieval computed
    /// and used it (`None` when it ran lexical-only): the same result, from the same code path.
    /// Corrections' query-aware application (detector v3) compares it with stored statement
    /// vectors, so the query is not embedded twice.
    pub fn retrieve_with_query_vector(
        &self,
        query: &str,
        opts: &RetrieveOptions,
    ) -> Result<(RetrievalResult, Option<Vec<f32>>), RetrieveError> {
        self.retrieve_traced_with_query_vector(query, opts).map(|(t, q)| (t.result, q))
    }

    /// [`Self::retrieve_with_features`] and [`Self::retrieve_with_query_vector`] in one: the
    /// trace plus the query's dense vector (`None` when it ran lexical-only).
    pub fn retrieve_traced_with_query_vector(
        &self,
        query: &str,
        opts: &RetrieveOptions,
    ) -> Result<(RetrievalTrace, Option<Vec<f32>>), RetrieveError> {
        let start = Instant::now();
        let qemb = match self.embedder {
            Some(e) if !query.trim().is_empty() => Some(e.embed_query(query)?),
            _ => None,
        };
        super::timing::mark("embed_query", start);
        let t = self.run(query, qemb.as_deref(), opts, start)?;
        Ok((t, qemb))
    }

    /// Retrieve with a query embedding computed by the caller (from the store's embedder's
    /// `embed_query`), e.g. to batch query embedding. `None` = lexical only.
    pub fn retrieve_embedded(
        &self,
        query: &str,
        query_embedding: Option<&[f32]>,
        opts: &RetrieveOptions,
    ) -> Result<RetrievalTrace, RetrieveError> {
        self.run(query, query_embedding, opts, Instant::now())
    }

    fn run(
        &self,
        query: &str,
        qemb: Option<&[f32]>,
        opts: &RetrieveOptions,
        start: Instant,
    ) -> Result<RetrievalTrace, RetrieveError> {
        let store = self.store;
        let dim = store.dim();
        let mode = if qemb.is_some() { RetrievalMode::Hybrid } else { RetrievalMode::LexicalOnly };
        let qt = self.index.lexical.query_terms(query);
        let query_terms: Vec<String> = qt.terms.iter().map(|t| t.term.clone()).collect();
        let unknown_query_terms: Vec<String> = qt.terms.iter().filter(|t| t.df == 0).map(|t| t.term.clone()).collect();
        let (key_terms, asked_detail) = if self.calibration.key_terms {
            (super::key_terms::key_terms(query), super::key_terms::asked_detail(query))
        } else {
            (Vec::new(), None)
        };
        let empty = |start: Instant| RetrievalTrace {
            result: RetrievalResult {
                query: query.to_string(),
                hits: Vec::new(),
                confidence: Confidence::None,
                elapsed_ms: start.elapsed().as_millis() as u64,
            },
            mode,
            query_terms: query_terms.clone(),
            unknown_query_terms: unknown_query_terms.clone(),
            key_terms: key_terms.clone(),
            candidates: Vec::new(),
        };
        if query.trim().is_empty() || store.is_empty() || opts.top_k == 0 {
            return Ok(empty(start));
        }

        let t0 = std::time::Instant::now();
        // Dense: the rows with the highest cosine (an exact top-k; the int8 index only decides
        // which rows need their f32 cosine).
        let qn: Option<Vec<f32>> = match qemb {
            Some(q) => {
                if q.len() != dim {
                    return Err(RetrieveError::DimMismatch { store: dim, query: q.len() });
                }
                let mut q = q.to_vec();
                l2_normalize(&mut q);
                Some(q)
            }
            None => None,
        };
        let dense_top: Vec<usize> = match (&qn, &self.index.dense, &opts.rows) {
            // Only a few rows: their cosines, exactly.
            (Some(q), _, Some(f)) if f.keep => {
                let mut scored: Vec<(usize, f32)> = f.rows.iter().filter(|&&r| r < store.len()).map(|&r| (r, dot(store.embedding_row(r), q))).collect();
                scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                scored.into_iter().take(opts.dense_candidates).map(|(row, _)| row).collect()
            }
            // All but a few rows: as many more candidates as there are rows left out.
            (Some(q), Some(di), Some(f)) => di
                .top_k(store.embedding_matrix(), q, opts.dense_candidates + f.rows.len())
                .into_iter()
                .map(|(row, _)| row)
                .filter(|&r| f.allows(r))
                .take(opts.dense_candidates)
                .collect(),
            (Some(q), Some(di), None) => di.top_k(store.embedding_matrix(), q, opts.dense_candidates).into_iter().map(|(row, _)| row).collect(),
            (Some(q), None, f) => {
                let mut all: Vec<f32> = store.embedding_matrix().par_chunks(dim).with_min_len(256).map(|row| dot(row, q)).collect();
                if let Some(f) = f {
                    for (r, v) in all.iter_mut().enumerate() {
                        if !f.allows(r) {
                            *v = f32::NEG_INFINITY;
                        }
                    }
                }
                top_n(&all, opts.dense_candidates).into_iter().filter(|&r| f.as_ref().is_none_or(|f| f.allows(r))).collect()
            }
            (None, _, _) => Vec::new(),
        };
        let t = super::timing::mark("dense_scan", t0);

        // Lexical.
        let lex = self.index.lexical.score(&qt);
        let lex_top: Vec<usize> = lex.ranked.iter().map(|&(row, _)| row).filter(|&r| opts.rows.as_ref().is_none_or(|f| f.allows(r))).take(opts.lexical_candidates).collect();
        let t = super::timing::mark("bm25", t);

        // Candidates: the union of both lists.
        let mut cands: Vec<Cand> = Vec::with_capacity(dense_top.len() + lex_top.len());
        let mut pos: HashMap<usize, usize> = HashMap::with_capacity(cands.capacity());
        for (list, is_dense) in [(&dense_top, true), (&lex_top, false)] {
            for (i, &row) in list.iter().enumerate() {
                let rank = i + 1;
                let ci = *pos.entry(row).or_insert_with(|| {
                    cands.push(Cand { row, dense_rank: None, bm25_rank: None, fused: 0.0 });
                    cands.len() - 1
                });
                let c = &mut cands[ci];
                if is_dense {
                    c.dense_rank = Some(rank);
                } else {
                    c.bm25_rank = Some(rank);
                }
            }
        }
        // The same f32 cosine the scan computed, for the few rows that need it.
        let cos = |row: usize| qn.as_ref().map(|q| dot(store.embedding_row(row), q));
        match opts.fusion {
            Fusion::Rrf => {
                for c in &mut cands {
                    c.fused = [c.dense_rank, c.bm25_rank].iter().flatten().map(|&r| 1.0 / (opts.rrf_k + r as f32)).sum();
                }
            }
            Fusion::Linear => {
                let dense_norm = qn.as_ref().map(|_| MinMax::of(cands.iter().filter_map(|c| cos(c.row))));
                let lex_norm = MinMax::of(cands.iter().map(|c| lex.bm25[c.row]));
                let w = if dense_norm.is_some() { opts.dense_weight.clamp(0.0, 1.0) } else { 0.0 };
                for c in &mut cands {
                    let d = match (&dense_norm, cos(c.row)) {
                        (Some(n), Some(x)) => n.dense(x),
                        _ => 0.0,
                    };
                    c.fused = w * d + (1.0 - w) * lex_norm.lexical(lex.bm25[c.row]);
                }
            }
        }
        cands.sort_by(|a, b| {
            b.fused
                .total_cmp(&a.fused)
                .then_with(|| cos(b.row).unwrap_or(0.0).total_cmp(&cos(a.row).unwrap_or(0.0)))
                .then_with(|| lex.bm25[b.row].total_cmp(&lex.bm25[a.row]))
                .then_with(|| a.row.cmp(&b.row))
        });

        let chunks = store.chunks();

        // Near-duplicate suppression, over the fused order, until there are enough distinct
        // candidates for the head (the reranker's, or top_k): exact copies tie in fusion and
        // would otherwise fill the head and leave the returned hits unjudged.
        let reranker = self.reranker.filter(|_| opts.rerank_candidates > 0);
        let head_len = match reranker {
            Some(_) => opts.rerank_candidates.max(opts.top_k),
            None => opts.top_k,
        };
        //
        // A candidate that duplicates no group opens one; the group's later candidates are judged
        // against it (its text and embedding), as before. Which member a group returns: the one
        // from the most recently learned source ([`learned_later`]: a newer edition of a document
        // must not be hidden behind the older one), the first in fused order among several from
        // that source. The group keeps the place of the candidate that opened it.
        let mut groups: Vec<DupGroup> = Vec::new();
        for (ci, c) in cands.iter().enumerate() {
            if groups.len() >= head_len {
                break;
            }
            let tokens = token_set(&chunks[c.row].text);
            let dup = groups.iter_mut().find(|g| {
                let j = jaccard(&tokens, &g.tokens);
                j > opts.dup_jaccard
                    || (j > opts.dup_cosine_jaccard
                        && dot(store.embedding_row(c.row), store.embedding_row(cands[g.first].row)) > opts.dup_cosine)
            });
            match dup {
                Some(g) => {
                    g.members.push(ci);
                    if learned_later(store, c.row, cands[g.kept].row) {
                        g.kept = ci;
                    }
                }
                None => groups.push(DupGroup { first: ci, tokens, kept: ci, members: vec![ci] }),
            }
        }
        let mut dup_of: Vec<Option<u64>> = vec![None; cands.len()];
        for g in &groups {
            let kept_id = chunks[cands[g.kept].row].id;
            for &m in g.members.iter().filter(|&&m| m != g.kept) {
                dup_of[m] = Some(kept_id);
            }
        }
        let head: Vec<usize> = groups.iter().map(|g| g.kept).collect();

        // Rerank the head: the distinct candidates are reordered by the cross-encoder's score
        // (ties keep fused order); every other candidate follows in fused order.
        let mut rerank: Vec<Option<f32>> = vec![None; cands.len()];
        let mut head_order = head.clone();
        if let Some(rr) = reranker.filter(|_| !head.is_empty()) {
            let n = head.len();
            let texts: Vec<String> = head
                .iter()
                .map(|&ci| {
                    let sc = &chunks[cands[ci].row];
                    embed_text_for(&store.source_index_title(&sc.source).unwrap_or_default(), &sc.heading_path, &sc.text)
                })
                .collect();
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            let t = super::timing::mark("fuse_dedup", t);
            let scores = rr.score(query, &refs).map_err(|e| match e {
                EmbedError::Failed(m) => RetrieveError::Embed(EmbedError::Failed(format!("reranking: {m}"))),
                other => RetrieveError::Embed(other),
            })?;
            if scores.len() != n {
                return Err(RetrieveError::Embed(EmbedError::Failed(format!(
                    "reranker {} returned {} scores for {n} passages",
                    rr.id(),
                    scores.len()
                ))));
            }
            for (&ci, s) in head.iter().zip(scores) {
                rerank[ci] = Some(s);
            }
            head_order.sort_by(|&a, &b| rerank[b].unwrap_or(0.0).total_cmp(&rerank[a].unwrap_or(0.0)).then(a.cmp(&b)));
            super::timing::mark("rerank", t);
        }
        let in_head: HashSet<usize> = head.iter().copied().collect();
        let order: Vec<usize> = head_order.iter().copied().chain((0..cands.len()).filter(|ci| !in_head.contains(ci))).collect();

        // Features and relevance for every candidate, in final order.
        let thresholds: Option<&Thresholds> = self.calibration.dense_for(store.embedder_id());
        let rerank_thresholds: Option<&Thresholds> = reranker.and_then(|r| self.calibration.rerank_for(r.id()));
        let mut features: Vec<CandidateFeatures> = order
            .iter()
            .map(|&i| {
                let c = &cands[i];
                let ev = Evidence {
                    dense_cosine: cos(c.row),
                    dense_rank: c.dense_rank,
                    bm25: Some(lex.bm25[c.row]),
                    bm25_rank: c.bm25_rank,
                    coverage: lex.coverage(c.row),
                    rerank: rerank[i],
                };
                CandidateFeatures {
                    chunk_id: chunks[c.row].id,
                    source: chunks[c.row].source.clone(),
                    dense_cosine: ev.dense_cosine,
                    dense_rank: ev.dense_rank,
                    bm25: ev.bm25,
                    bm25_rank: ev.bm25_rank,
                    coverage: ev.coverage,
                    fused_score: c.fused,
                    fused_rank: i + 1,
                    rerank_score: ev.rerank,
                    relevance: self.calibration.relevance(thresholds, rerank_thresholds, &ev),
                    duplicate_of: dup_of[i],
                    returned: false,
                    missing_key_terms: Vec::new(),
                }
            })
            .collect();

        // The best top_k of the (reranked) distinct head are returned.
        let kept: Vec<usize> = (0..head_order.len().min(opts.top_k)).collect(); // positions in `order`
        for &pos in &kept {
            features[pos].returned = true;
        }

        let hits: Vec<Hit> = kept
            .iter()
            .map(|&pos| {
                let ci = order[pos];
                let c = &cands[ci];
                let sc = &chunks[c.row];
                let title = store.source_title(&sc.source).unwrap_or_default().to_string();
                // Key-entity coverage: a passage without one of the question's names, codes or
                // numbers is about something else (a sibling service, another person, an
                // undocumented version), however well it scores. See super::key_terms.
                // Likewise a passage without the asked detail (a phone number, an email address,
                // a price) can't answer a question that asks for one.
                if !key_terms.is_empty() || asked_detail.is_some() {
                    let passage = PassageTerms::new(
                        std::iter::once(title.as_str())
                            .chain(sc.heading_path.iter().map(String::as_str))
                            .chain(std::iter::once(sc.text.as_str())),
                    );
                    let mut missing = passage.missing(&key_terms);
                    if let Some(d) = asked_detail.filter(|d| !d.found_in(&sc.text)) {
                        missing.push(d.label().to_string());
                    }
                    if !missing.is_empty() {
                        features[pos].relevance = Confidence::None;
                        features[pos].missing_key_terms = missing;
                    }
                }
                Hit {
                    chunk_id: sc.id,
                    source: sc.source.clone(),
                    title,
                    heading_path: sc.heading_path.clone(),
                    text: sc.text.clone(),
                    context: (opts.context_window > 0).then(|| self.context_for(sc.id, opts.context_window)),
                    dense_score: cos(c.row),
                    lexical_score: Some(lex.bm25[c.row]),
                    rerank_score: rerank[ci],
                    // Reranked: the reranker's relevance probability, and 0 for a hit it didn't
                    // judge (it ranks after every judged one). Else the fusion score.
                    score: match reranker {
                        Some(_) => rerank[ci].map(sigmoid).unwrap_or(0.0),
                        None => c.fused,
                    },
                    relevance: features[pos].relevance,
                    superseded_by: None,
                }
            })
            .collect();
        let confidence = hits.iter().map(|h| h.relevance).max().unwrap_or(Confidence::None);
        super::timing::mark("retrieve_after_embed", t0);
        Ok(RetrievalTrace {
            result: RetrievalResult {
                query: query.to_string(),
                hits,
                confidence,
                elapsed_ms: start.elapsed().as_millis() as u64,
            },
            mode,
            query_terms,
            unknown_query_terms,
            key_terms,
            candidates: features,
        })
    }

    /// The chunk joined with up to `window` neighbours on each side (same section), with the
    /// chunker's one-sentence overlaps removed.
    fn context_for(&self, id: u64, window: usize) -> String {
        let Some(me) = self.store.chunk(id) else { return String::new() };
        let mut before = Vec::new();
        let mut cur = id;
        for _ in 0..window {
            match self.store.neighbors(cur).prev {
                Some(p) => {
                    before.push(p.text.as_str());
                    cur = p.id;
                }
                None => break,
            }
        }
        let mut after = Vec::new();
        cur = id;
        for _ in 0..window {
            match self.store.neighbors(cur).next {
                Some(n) => {
                    after.push(n.text.as_str());
                    cur = n.id;
                }
                None => break,
            }
        }
        let mut out = String::new();
        for t in before.iter().rev().copied().chain(std::iter::once(me.text.as_str())).chain(after) {
            out = if out.is_empty() { t.to_string() } else { join_overlapping(&out, t) };
        }
        out
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// Min-max normalisation over one result's candidates.
struct MinMax {
    lo: f32,
    hi: f32,
}

impl MinMax {
    fn of(xs: impl Iterator<Item = f32>) -> Self {
        let (lo, hi) = xs.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
        MinMax { lo, hi }
    }

    /// `(x − min) / (max − min)`; when every candidate scores the same, 1 (nothing to tell them
    /// apart by, and dense similarity is always evidence of some kind).
    fn dense(&self, x: f32) -> f32 {
        if self.hi > self.lo {
            (x - self.lo) / (self.hi - self.lo)
        } else {
            1.0
        }
    }

    /// As [`MinMax::dense`], except that a BM25 of 0 (no query term at all) is never evidence.
    fn lexical(&self, x: f32) -> f32 {
        if self.hi > self.lo {
            (x - self.lo) / (self.hi - self.lo)
        } else if x > 0.0 {
            1.0
        } else {
            0.0
        }
    }
}

/// Indices of the `n` largest scores, best first (ties by index).
fn top_n(scores: &[f32], n: usize) -> Vec<usize> {
    let cmp = |a: &usize, b: &usize| scores[*b].total_cmp(&scores[*a]).then(a.cmp(b));
    let mut idx: Vec<usize> = (0..scores.len()).collect();
    if n == 0 {
        return Vec::new();
    }
    if idx.len() > n {
        idx.select_nth_unstable_by(n - 1, cmp);
        idx.truncate(n);
    }
    idx.sort_unstable_by(cmp);
    idx
}

fn token_set(text: &str) -> HashSet<String> {
    let mut s = HashSet::new();
    for_each_term(text, |t| {
        if !s.contains(t) {
            s.insert(t.to_string());
        }
    });
    s
}

fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let inter = a.iter().filter(|t| b.contains(*t)).count();
    inter as f32 / (a.len() + b.len() - inter) as f32
}

/// `a` followed by `b`, dropping the longest prefix of `b` (ending at a word boundary) that `a`
/// already ends with — the chunker's overlap sentence.
fn join_overlapping(a: &str, b: &str) -> String {
    let ends: Vec<usize> = b
        .char_indices()
        .filter(|&(_, c)| c.is_whitespace())
        .map(|(i, _)| i)
        .chain(std::iter::once(b.len()))
        .collect();
    for &k in ends.iter().rev() {
        if k == 0 || k > a.len() {
            continue;
        }
        let head = &b[..k];
        if a.ends_with(head) && a[..a.len() - k].chars().next_back().is_none_or(char::is_whitespace) {
            return format!("{a}{}", &b[k..]);
        }
    }
    format!("{a}\n\n{b}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::chunk::chunk_document;
    use crate::knowledge::testing::{build_store, doc, test_calibration, BowEmbedder, ScriptedEmbedder};
    use crate::knowledge::types::Chunk;

    fn corpus() -> Vec<crate::knowledge::Document> {
        vec![
            doc(
                "/notes/kestrel.md",
                "Project Kestrel",
                &[
                    (&["Project Kestrel", "Deployment"][..], "Kestrel deploys every Friday at 16:00 UTC. The gateway listens on port 8443/tcp. Rollbacks use the blue-green switch."),
                    (&["Project Kestrel", "Incidents"][..], "Ticket KST-409 tracked the TLS certificate expiry outage. The fix renewed certificates automatically every sixty days."),
                ],
            ),
            doc("/notes/garden.md", "Elm Hollow Garden Policies", &[(&[][..], "Plots are assigned each March. Watering is allowed before nine in the morning. Compost bins are shared by all members.")]),
            doc("/notes/recipes.md", "Varga Family Recipes", &[(&[][..], "The goulash simmers for three hours with sweet paprika. Serve the dumplings with sour cream.")]),
        ]
    }

    #[test]
    fn a_hit_without_the_questions_key_terms_is_not_relevant() {
        let emb = BowEmbedder::new(1024);
        let store = build_store(&emb, &corpus());
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_calibration(test_calibration());
        let opts = RetrieveOptions::default();
        // The documented ticket and service: relevant, nothing missing.
        let t = r.retrieve_with_features("Which outage did ticket KST-409 track for Kestrel?", &opts).unwrap();
        assert_eq!(t.key_terms, ["kst-409", "kestrel"]);
        assert!(t.result.confidence >= Confidence::Medium, "{:?}", t.result.confidence);
        // A sibling ticket and service: the same passage, but it isn't about them.
        let t = r.retrieve_with_features("Which outage did ticket KST-418 track for Kestrel?", &opts).unwrap();
        assert_eq!(t.result.confidence, Confidence::None);
        assert!(t.result.hits.iter().all(|h| h.relevance == Confidence::None));
        let top = t.candidates.iter().find(|c| c.returned).unwrap();
        assert!(top.missing_key_terms.contains(&"kst-418".to_string()), "{:?}", top.missing_key_terms);
        let t = r.retrieve_with_features("What port does the Falcon gateway listen on?", &opts).unwrap();
        assert_eq!(t.result.confidence, Confidence::None);
        // An asked-for detail the passages don't have.
        let t = r.retrieve_with_features("How much does a garden plot cost?", &opts).unwrap();
        assert_eq!(t.result.confidence, Confidence::None);
        // Switched off: the scores decide again.
        let off = Calibration { key_terms: false, ..test_calibration() };
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_calibration(off);
        let t = r.retrieve_with_features("Which outage did ticket KST-418 track for Kestrel?", &opts).unwrap();
        assert!(t.key_terms.is_empty() && t.result.confidence > Confidence::None);
    }

    #[test]
    fn hybrid_retrieval_finds_identifiers_and_reports_confidence() {
        let emb = BowEmbedder::new(1024);
        let store = build_store(&emb, &corpus());
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_calibration(test_calibration());
        assert_eq!(r.mode(), RetrievalMode::Hybrid);
        let res = r.retrieve("What was ticket KST-409 about?", &RetrieveOptions::default()).unwrap();
        let top = &res.hits[0];
        assert!(top.text.contains("KST-409"), "{:?}", top.text);
        assert_eq!(top.source, "/notes/kestrel.md");
        assert_eq!(top.title, "Project Kestrel");
        assert_eq!(top.heading_path, vec!["Project Kestrel", "Incidents"]);
        assert!(top.dense_score.unwrap() > 0.2 && top.lexical_score.unwrap() > 0.0);
        assert!(top.relevance >= Confidence::Medium, "{:?}", top.relevance);
        assert!(res.confidence >= Confidence::Medium);
        assert!(res.hits.windows(2).all(|w| w[0].score >= w[1].score));

        let res = r.retrieve("which port does the gateway listen on", &RetrieveOptions::default()).unwrap();
        assert!(res.hits[0].text.contains("8443/tcp"));
    }

    #[test]
    fn lexical_only_mode_needs_no_embedder() {
        let emb = BowEmbedder::new(1024);
        let store = build_store(&emb, &corpus());
        let r = Retriever::new(&store, None).unwrap();
        assert_eq!(r.mode(), RetrievalMode::LexicalOnly);
        let t = r.retrieve_with_features("port 8443", &RetrieveOptions::default()).unwrap();
        assert_eq!(t.mode, RetrievalMode::LexicalOnly);
        let res = &t.result;
        assert_eq!(res.hits.len(), 1, "only chunks with a matching term");
        assert!(res.hits[0].text.contains("8443/tcp"));
        assert_eq!(res.hits[0].dense_score, None);
        assert!(res.hits[0].lexical_score.unwrap() > 0.0);
        assert!(res.confidence >= Confidence::Medium, "{:?}", res.confidence);
        assert_eq!(t.query_terms, vec!["port", "8443"]);
        assert!(t.unknown_query_terms.is_empty());
        assert!(t.candidates.iter().all(|c| c.dense_cosine.is_none() && c.dense_rank.is_none()));
    }

    #[test]
    fn abstains_on_unrelated_queries() {
        let emb = BowEmbedder::new(1024);
        let store = build_store(&emb, &corpus());
        let hybrid = Retriever::new(&store, Some(&emb)).unwrap().with_calibration(test_calibration());
        let lexical = Retriever::new(&store, None).unwrap();
        let t = lexical.retrieve_with_features("What is the capital of Mongolia?", &RetrieveOptions::default()).unwrap();
        assert_eq!(t.unknown_query_terms, vec!["capital", "mongolia"]);
        for q in ["How do I replace a bicycle tire tube?", "What is the capital of Mongolia?", "Explain quantum entanglement simply"] {
            let res = hybrid.retrieve(q, &RetrieveOptions::default()).unwrap();
            assert_eq!(res.confidence, Confidence::None, "{q}: {:?}", res.hits.first().map(|h| (&h.text, h.dense_score)));
            assert!(!res.hits.is_empty(), "dense retrieval still returns (low-relevance) hits");
            assert!(res.hits.iter().all(|h| h.relevance == Confidence::None));
            let res = lexical.retrieve(q, &RetrieveOptions::default()).unwrap();
            assert_eq!(res.confidence, Confidence::None, "{q} (lexical)");
        }
        // Empty and stopword-only queries.
        assert!(hybrid.retrieve("   ", &RetrieveOptions::default()).unwrap().hits.is_empty());
        assert_eq!(lexical.retrieve("what is the", &RetrieveOptions::default()).unwrap().confidence, Confidence::None);
    }

    #[test]
    fn embedder_must_match_the_store() {
        let emb = BowEmbedder::new(64);
        let store = build_store(&emb, &corpus());
        let other = BowEmbedder::with_id("test:other", 64);
        let e = Retriever::new(&store, Some(&other)).err().expect("mismatch must be rejected");
        let msg = e.to_string();
        assert!(msg.contains("'test:bow'") && msg.contains("'test:other'"), "{msg}");
        let wrong_dim = BowEmbedder::new(32);
        assert!(matches!(Retriever::new(&store, Some(&wrong_dim)), Err(RetrieveError::DimMismatch { store: 64, query: 32 })));
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        assert!(matches!(
            r.retrieve_embedded("x", Some(&[1.0; 3]), &RetrieveOptions::default()),
            Err(RetrieveError::DimMismatch { .. })
        ));
    }

    /// A 4-dim store with hand-picked vectors: A is the dense #1 but has no query term, B is the
    /// lexical #1 but dense #3, C is #2 in both, D is dense-only #4.
    fn fusion_fixture() -> (KnowledgeStore, ScriptedEmbedder) {
        let mut store = KnowledgeStore::new("test:scripted", 4);
        let rows: [(&str, &str, [f32; 4]); 4] = [
            ("/a", "alpha content about something else", [1.0, 0.0, 0.0, 0.0]),
            ("/b", "zebra quokka sighting zebra quokka", [0.0, 1.0, 0.0, 0.0]),
            ("/c", "a lone zebra grazing", [0.0, 0.0, 1.0, 0.0]),
            ("/d", "delta unrelated words", [0.0, 0.0, 0.0, 1.0]),
        ];
        for (src, text, v) in rows {
            let d = doc(src, src, &[(&[][..], text)]);
            let chunks = vec![Chunk { heading_path: vec![], text: text.into(), embed_text: text.into(), ordinal: 0 }];
            store.upsert_document(&d, chunks, vec![v.to_vec()]).unwrap();
        }
        let emb = ScriptedEmbedder::new("test:scripted", 4).with_query("zebra quokka", vec![0.8, 0.2, 0.5, 0.0]);
        (store, emb)
    }

    #[test]
    fn rrf_fusion_is_reciprocal_rank() {
        let (store, emb) = fusion_fixture();
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        let rrf = RetrieveOptions { top_k: 4, fusion: Fusion::Rrf, ..Default::default() };
        let t = r.retrieve_with_features("zebra quokka", &rrf).unwrap();
        let order: Vec<&str> = t.candidates.iter().map(|c| c.source.as_str()).collect();
        assert_eq!(order, vec!["/b", "/c", "/a", "/d"]);
        let rank = |s: &str| t.candidates.iter().find(|c| c.source == s).unwrap();
        assert_eq!((rank("/a").dense_rank, rank("/a").bm25_rank), (Some(1), None));
        assert_eq!((rank("/b").dense_rank, rank("/b").bm25_rank), (Some(3), Some(1)));
        assert_eq!((rank("/c").dense_rank, rank("/c").bm25_rank), (Some(2), Some(2)));
        for c in &t.candidates {
            let expect: f32 = [c.dense_rank, c.bm25_rank].iter().flatten().map(|&r| 1.0 / (60.0 + r as f32)).sum();
            assert!((c.fused_score - expect).abs() < 1e-7);
        }
        // Agreement (#2 in both) beats a single list's #1.
        assert!(rank("/c").fused_score > rank("/a").fused_score);
        assert_eq!(t.result.hits.iter().map(|h| h.source.as_str()).collect::<Vec<_>>(), order);
        assert_eq!(t.candidates.iter().map(|c| c.fused_rank).collect::<Vec<_>>(), vec![1, 2, 3, 4]);
        // Smaller candidate lists cut what enters fusion.
        let t = r
            .retrieve_with_features("zebra quokka", &RetrieveOptions { dense_candidates: 1, lexical_candidates: 1, ..rrf })
            .unwrap();
        assert_eq!(t.candidates.iter().map(|c| c.source.as_str()).collect::<Vec<_>>(), vec!["/a", "/b"]);
    }

    #[test]
    fn linear_fusion_combines_normalised_scores() {
        let (store, emb) = fusion_fixture();
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        assert_eq!(RetrieveOptions::default().fusion, Fusion::Linear);
        let order = |w: f32| {
            let t = r
                .retrieve_with_features("zebra quokka", &RetrieveOptions { top_k: 4, dense_weight: w, ..Default::default() })
                .unwrap();
            // fused = w·cos' + (1 − w)·bm25', min-max over the four candidates.
            let (clo, chi) = t.candidates.iter().map(|c| c.dense_cosine.unwrap()).fold((9f32, -9f32), |(a, b), x| (a.min(x), b.max(x)));
            let bhi = t.candidates.iter().map(|c| c.bm25.unwrap()).fold(0f32, f32::max);
            for c in &t.candidates {
                let expect = w * (c.dense_cosine.unwrap() - clo) / (chi - clo) + (1.0 - w) * c.bm25.unwrap() / bhi;
                assert!((c.fused_score - expect).abs() < 1e-6, "{}: {} vs {expect}", c.source, c.fused_score);
            }
            assert!(t.candidates.windows(2).all(|p| p[0].fused_score >= p[1].fused_score));
            t.candidates.iter().map(|c| c.source.clone()).collect::<Vec<_>>()
        };
        // Mostly dense: /a, far ahead in cosine but without a query term, wins; agreement (/c,
        // #2 in both) still beats the lexical #1 that is dense #3.
        assert_eq!(order(0.7), vec!["/a", "/c", "/b", "/d"]);
        // Mostly lexical: /b leads.
        assert_eq!(order(0.3), vec!["/b", "/c", "/a", "/d"]);
        // Lexical only: ties without any query term are broken by cosine.
        assert_eq!(order(0.0), vec!["/b", "/c", "/a", "/d"]);

        // Without an embedder the dense weight is ignored: plain normalised BM25.
        let lexical = Retriever::new(&store, None).unwrap();
        let t = lexical.retrieve_with_features("zebra quokka", &RetrieveOptions::default()).unwrap();
        assert_eq!(t.candidates.iter().map(|c| c.source.as_str()).collect::<Vec<_>>(), vec!["/b", "/c"]);
        assert_eq!((t.candidates[0].fused_score, t.candidates[1].fused_score), (1.0, 0.0));
    }

    /// Scores a passage by the first listed word it contains (else -5); records what it saw.
    struct KeywordReranker {
        scores: Vec<(&'static str, f32)>,
        seen: std::sync::Mutex<Vec<String>>,
        fail: bool,
    }

    impl KeywordReranker {
        fn new(scores: &[(&'static str, f32)]) -> Self {
            KeywordReranker { scores: scores.to_vec(), seen: Default::default(), fail: false }
        }
    }

    impl Reranker for KeywordReranker {
        fn id(&self) -> &str {
            "test:keyword-reranker"
        }
        fn score(&self, _query: &str, passages: &[&str]) -> Result<Vec<f32>, EmbedError> {
            if self.fail {
                return Err(EmbedError::Failed("model exploded".into()));
            }
            self.seen.lock().unwrap().extend(passages.iter().map(|p| p.to_string()));
            Ok(passages
                .iter()
                .map(|p| self.scores.iter().find(|(w, _)| p.contains(w)).map(|&(_, s)| s).unwrap_or(-5.0))
                .collect())
        }
    }

    #[test]
    fn reranker_reorders_the_head_and_judges_relevance() {
        let (store, emb) = fusion_fixture();
        // Fused (linear) order: /a, /c, /b, /d. The reranker prefers /d, then /b.
        let rr = KeywordReranker::new(&[("delta", 3.0), ("sighting", 1.0), ("grazing", -1.0)]);
        let mut cal = Calibration::default();
        cal.rerank.insert("test:".into(), Thresholds { high: 2.0, medium: 0.0, low: -2.0 });
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_calibration(cal.clone()).with_reranker(&rr);
        assert_eq!(r.reranker_id(), Some("test:keyword-reranker"));
        let t = r.retrieve_with_features("zebra quokka", &RetrieveOptions { top_k: 4, ..Default::default() }).unwrap();
        let order: Vec<&str> = t.result.hits.iter().map(|h| h.source.as_str()).collect();
        assert_eq!(order, vec!["/d", "/b", "/c", "/a"]);
        let h = &t.result.hits;
        assert_eq!(h.iter().map(|h| h.rerank_score).collect::<Vec<_>>(), vec![Some(3.0), Some(1.0), Some(-1.0), Some(-5.0)]);
        // score = the reranker's probability, so it still orders the hits.
        assert!((h[0].score - 1.0 / (1.0 + (-3.0f32).exp())).abs() < 1e-6);
        assert!(h.windows(2).all(|w| w[0].score > w[1].score));
        // Relevance comes from the reranker's thresholds alone: /a, the dense #1, is rejected.
        let rel: Vec<Confidence> = h.iter().map(|h| h.relevance).collect();
        assert_eq!(rel, vec![Confidence::High, Confidence::Medium, Confidence::Low, Confidence::None]);
        assert_eq!(t.result.confidence, Confidence::High);
        // Features keep the fused rank and add the rerank score.
        let a = t.candidates.iter().find(|c| c.source == "/a").unwrap();
        assert_eq!((a.fused_rank, a.rerank_score), (1, Some(-5.0)));
        // The reranker reads each passage with its context header (the title here).
        let seen = rr.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 4);
        assert!(seen.iter().any(|p| p.starts_with("/b\n\nzebra quokka sighting")), "{seen:?}");

        // Only the head is reranked: with 2 candidates (and top_k 1) the reranker sees /a and
        // /c, the tail keeps fused order with no rerank score.
        let rr2 = KeywordReranker::new(&[("grazing", 1.0)]);
        let r2 = Retriever::new(&store, Some(&emb)).unwrap().with_calibration(cal.clone()).with_reranker(&rr2);
        let t = r2
            .retrieve_with_features("zebra quokka", &RetrieveOptions { top_k: 1, rerank_candidates: 2, ..Default::default() })
            .unwrap();
        assert_eq!(rr2.seen.lock().unwrap().len(), 2);
        assert_eq!(t.result.hits.iter().map(|h| h.source.as_str()).collect::<Vec<_>>(), vec!["/c"]);
        let final_order: Vec<(&str, Option<f32>)> = t.candidates.iter().map(|c| (c.source.as_str(), c.rerank_score)).collect();
        assert_eq!(final_order, vec![("/c", Some(1.0)), ("/a", Some(-5.0)), ("/b", None), ("/d", None)]);

        // rerank_candidates = 0 turns it off: fusion order and fusion scores.
        let t = r.retrieve_with_features("zebra quokka", &RetrieveOptions { top_k: 4, rerank_candidates: 0, ..Default::default() }).unwrap();
        assert_eq!(t.result.hits.iter().map(|h| h.source.as_str()).collect::<Vec<_>>(), vec!["/a", "/c", "/b", "/d"]);
        assert!(t.result.hits.iter().all(|h| h.rerank_score.is_none()));

        // Without thresholds for this reranker, relevance falls back to dense/lexical evidence.
        let r3 = Retriever::new(&store, Some(&emb)).unwrap().with_reranker(&rr);
        let t = r3.retrieve("zebra quokka", &RetrieveOptions { top_k: 4, ..Default::default() }).unwrap();
        let no_rr = Retriever::new(&store, Some(&emb)).unwrap().retrieve("zebra quokka", &RetrieveOptions { top_k: 4, ..Default::default() }).unwrap();
        let rel_of = |res: &RetrievalResult, s: &str| res.hits.iter().find(|h| h.source == s).unwrap().relevance;
        for s in ["/a", "/b", "/c", "/d"] {
            assert_eq!(rel_of(&t, s), rel_of(&no_rr, s), "{s}");
        }
    }

    #[test]
    fn reranker_failure_is_an_error() {
        let (store, emb) = fusion_fixture();
        let mut rr = KeywordReranker::new(&[]);
        rr.fail = true;
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_reranker(&rr);
        match r.retrieve("zebra quokka", &RetrieveOptions::default()) {
            Err(RetrieveError::Embed(EmbedError::Failed(m))) => assert!(m.contains("reranking") && m.contains("exploded"), "{m}"),
            other => panic!("expected a reranking error, got {other:?}"),
        }
    }

    #[test]
    fn min_max_degenerate_cases() {
        let one = MinMax::of([0.4f32].into_iter());
        assert_eq!((one.dense(0.4), one.lexical(0.4)), (1.0, 1.0));
        let zero = MinMax::of([0.0f32, 0.0].into_iter());
        assert_eq!((zero.dense(0.0), zero.lexical(0.0)), (1.0, 0.0));
        let span = MinMax::of([0.2f32, 0.6, 1.0].into_iter());
        assert!((span.dense(0.6) - 0.5).abs() < 1e-6 && (span.lexical(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn near_duplicates_are_suppressed() {
        let mut store = KnowledgeStore::new("test:scripted", 4);
        // 15 index terms each, 14 shared: Jaccard 14/16 = 0.875.
        let text = "The nightly backup job runs at 02:00 UTC and keeps fourteen compressed encrypted copies in the offsite vault.";
        let near = "The nightly backup job runs at 02:00 UTC and keeps fourteen compressed encrypted copies in the onsite vault.";
        // Same vector, overlapping text (Jaccard between 0.6 and 0.85): a duplicate.
        let edited = "The nightly backup job runs at 02:00 UTC and keeps twelve compressed encrypted copies in the vault.";
        let rows: [(&str, &str, [f32; 4]); 6] = [
            ("/orig", text, [1.0, 0.0, 0.0, 0.0]),
            ("/copy", text, [1.0, 0.0, 0.0, 0.0]),                 // same text, same vector
            ("/reworded", near, [0.0, 1.0, 0.0, 0.0]),             // near-identical text, orthogonal vector
            ("/edited", edited, [0.999, 0.04, 0.0, 0.0]),          // cosine 0.999, overlapping text
            ("/samevec", "backup schedule notes", [0.99, 0.1, 0.0, 0.0]), // cosine 0.995, different text: kept
            ("/other", "backup restore drills happen quarterly", [0.0, 0.0, 1.0, 0.0]),
        ];
        for (src, t, v) in rows {
            let d = doc(src, src, &[(&[][..], t)]);
            store
                .upsert_document(&d, vec![Chunk { heading_path: vec![], text: t.into(), embed_text: t.into(), ordinal: 0 }], vec![v.to_vec()])
                .unwrap();
        }
        let a = token_set(text);
        let b = token_set(near);
        let j = jaccard(&a, &b);
        assert!(j > 0.85, "fixture: jaccard {j}");
        let je = jaccard(&a, &token_set(edited));
        assert!(je > 0.6 && je < 0.85, "fixture: jaccard {je}");
        assert!(jaccard(&a, &token_set("backup restore drills happen quarterly")) < 0.2);

        let emb = ScriptedEmbedder::new("test:scripted", 4).with_query("backup", vec![1.0, 0.0, 0.3, 0.0]);
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        // Rank fusion puts /orig and /copy first (dense #1/#2 and lexical hits), so the
        // duplicates are judged against them. Of the four duplicates (different sources) the
        // one learned last, /edited, is returned, in the group's place.
        let t = r
            .retrieve_with_features("backup", &RetrieveOptions { top_k: 5, fusion: Fusion::Rrf, ..Default::default() })
            .unwrap();
        let returned: HashSet<&str> = t.result.hits.iter().map(|h| h.source.as_str()).collect();
        assert_eq!(returned, ["/edited", "/samevec", "/other"].into_iter().collect::<HashSet<_>>(), "{returned:?}");
        assert_eq!(t.result.hits[0].source, "/edited", "the group keeps its first member's place");
        let kept_id = store.source("/edited").unwrap().chunk_ids[0];
        for s in ["/orig", "/copy", "/reworded"] {
            let c = t.candidates.iter().find(|c| c.source == s).unwrap();
            assert_eq!((c.returned, c.duplicate_of), (false, Some(kept_id)), "{s}");
        }
        // Thresholds are options: with suppression off, all six come back.
        let all = r
            .retrieve("backup", &RetrieveOptions { top_k: 6, dup_cosine: 2.0, dup_jaccard: 2.0, ..Default::default() })
            .unwrap();
        assert_eq!(all.hits.len(), 6);
    }

    /// A store with one chunk per `(source, text, vector, learned_at)`, learned in this order.
    fn store_of(rows: &[(&str, &str, [f32; 4], u64)]) -> KnowledgeStore {
        let mut store = KnowledgeStore::new("test:scripted", 4);
        for &(src, t, v, at) in rows {
            let d = doc(src, src, &[(&[][..], t)]);
            let chunk = Chunk { heading_path: vec![], text: t.into(), embed_text: t.into(), ordinal: 0 };
            store.upsert_document_at(&d, vec![chunk], vec![v.to_vec()], at).unwrap();
        }
        store
    }

    // Two editions of a price list: one price changed, everything else repeated word for word.
    const PRICES_2026: &str = "Flourish bakery price list. Sourdough loaf 4.20 pounds. Rye loaf 4.80 pounds. Cinnamon bun \
        2.90 pounds. Seeded batch loaf 3.70 pounds. Almond croissant 2.60 pounds. Orders open every weekday morning.";
    const PRICES_2027: &str = "Flourish bakery price list. Sourdough loaf 4.60 pounds. Rye loaf 4.80 pounds. Cinnamon bun \
        2.90 pounds. Seeded batch loaf 3.70 pounds. Almond croissant 2.60 pounds. Orders open every weekday morning.";

    fn sources_of(t: &RetrievalTrace) -> Vec<&str> {
        t.result.hits.iter().map(|h| h.source.as_str()).collect()
    }

    #[test]
    fn a_newer_edition_is_not_hidden_behind_the_older_one() {
        let j = jaccard(&token_set(PRICES_2026), &token_set(PRICES_2027));
        assert!(j > 0.85, "fixture: the editions are near duplicates (jaccard {j})");
        // The old edition matches the query a little better, so it leads the fused list; the
        // newer edition, learned later, is returned in its place.
        let store = store_of(&[
            ("/docs/prices-2026.md", PRICES_2026, [1.0, 0.0, 0.0, 0.0], 1_000),
            ("/docs/garden.md", "Plots are assigned each March.", [0.0, 0.0, 0.0, 1.0], 1_000),
            ("/later/prices-2027.md", PRICES_2027, [0.995, 0.1, 0.0, 0.0], 2_000),
        ]);
        let emb = ScriptedEmbedder::new("test:scripted", 4).with_query("sourdough loaf price", vec![1.0, 0.0, 0.1, 0.1]);
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        let t = r.retrieve_with_features("sourdough loaf price", &RetrieveOptions::default()).unwrap();
        let old = t.candidates.iter().find(|c| c.source == "/docs/prices-2026.md").unwrap();
        let new = t.candidates.iter().find(|c| c.source == "/later/prices-2027.md").unwrap();
        assert!(old.fused_rank < new.fused_rank, "fixture: the old edition ranks first in fusion");
        assert_eq!(sources_of(&t), vec!["/later/prices-2027.md", "/docs/garden.md"]);
        assert!(t.result.hits[0].text.contains("4.60"));
        assert_eq!((old.returned, old.duplicate_of), (false, Some(new.chunk_id)));
        assert_eq!((new.returned, new.duplicate_of), (true, None));

        // With a reranker the newer edition is the one judged and returned.
        let rr = KeywordReranker::new(&[("sourdough", 2.0)]);
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_reranker(&rr);
        let t = r.retrieve_with_features("sourdough loaf price", &RetrieveOptions::default()).unwrap();
        assert_eq!(t.result.hits[0].source, "/later/prices-2027.md");
        assert!(t.result.hits[0].rerank_score.is_some());
        let seen = rr.seen.lock().unwrap();
        assert!(seen.iter().any(|p| p.contains("4.60")) && !seen.iter().any(|p| p.contains("4.20")), "{seen:?}");
    }

    #[test]
    fn near_duplicates_learned_in_the_same_second_keep_the_one_learned_last() {
        let emb = ScriptedEmbedder::new("test:scripted", 4).with_query("sourdough loaf price", vec![1.0, 0.0, 0.1, 0.1]);
        let rows = [
            ("/a/prices.md", PRICES_2026, [1.0, 0.0, 0.0, 0.0], 1_000),
            ("/b/prices.md", PRICES_2027, [0.995, 0.1, 0.0, 0.0], 1_000),
        ];
        let store = store_of(&rows);
        let t = Retriever::new(&store, Some(&emb)).unwrap().retrieve_with_features("sourdough loaf price", &RetrieveOptions::default()).unwrap();
        assert_eq!(sources_of(&t), vec!["/b/prices.md"]);
        // Learning order decides, not what the text says: learned the other way round, the 2026
        // edition is the newer memory and is the one returned.
        let store = store_of(&[rows[1], rows[0]]);
        let t = Retriever::new(&store, Some(&emb)).unwrap().retrieve_with_features("sourdough loaf price", &RetrieveOptions::default()).unwrap();
        assert_eq!(sources_of(&t), vec!["/a/prices.md"]);
    }

    #[test]
    fn near_duplicates_within_one_source_keep_the_best_ranked() {
        // One document that repeats a paragraph: its chunks tie, and the first one (the lower
        // chunk id) stays, as before.
        let mut store = KnowledgeStore::new("test:scripted", 4);
        let d = doc("/runbook.md", "Runbook", &[(&[][..], PRICES_2026)]);
        let chunk = |ordinal| Chunk { heading_path: vec![], text: PRICES_2026.into(), embed_text: PRICES_2026.into(), ordinal };
        store.upsert_document_at(&d, vec![chunk(0), chunk(1)], vec![vec![1.0, 0.0, 0.0, 0.0]; 2], 1_000).unwrap();
        let ids = store.source("/runbook.md").unwrap().chunk_ids.clone();
        let emb = ScriptedEmbedder::new("test:scripted", 4).with_query("sourdough loaf price", vec![1.0, 0.0, 0.1, 0.1]);
        let t = Retriever::new(&store, Some(&emb)).unwrap().retrieve_with_features("sourdough loaf price", &RetrieveOptions::default()).unwrap();
        assert_eq!(t.result.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>(), vec![ids[0]]);
        let second = t.candidates.iter().find(|c| c.chunk_id == ids[1]).unwrap();
        assert_eq!(second.duplicate_of, Some(ids[0]));
    }

    #[test]
    fn a_short_cjk_query_finds_the_sentence_that_contains_it() {
        let filler = "服务器每天晚上自动备份到外部硬盘";
        let mut text: Vec<String> = (0..150).map(|i| format!("{filler}第{i}次")).collect();
        text.push("备用钥匙放在书房的保险柜里面密码是四位数".into());
        let d = doc("/zh.md", "家庭笔记", &[(&[][..], &(text.join("。") + "。"))]);
        let emb = BowEmbedder::new(256);
        let store = build_store(&emb, &[d]);
        assert!(store.len() > 1, "the note is chunked");
        let r = Retriever::new(&store, None).unwrap();
        let res = r.retrieve("保险柜", &RetrieveOptions::default()).unwrap();
        assert!(res.confidence > Confidence::None, "{res:?}");
        assert!(res.hits[0].text.contains("保险柜"), "{:?}", res.hits[0].text);
    }

    #[test]
    fn templated_facts_with_near_identical_embeddings_are_not_duplicates() {
        // One section per version, as in a changelog: BGE embeds these above 0.97 cosine,
        // but each is a different fact.
        let mut store = KnowledgeStore::new("test:scripted", 4);
        let facts = [
            ("/v21", "Version 2.1 was released on 4 March 2025."),
            ("/v22", "Version 2.2 was released on 17 June 2025."),
            ("/v23", "Version 2.3 was released on 22 September 2025."),
            ("/v24", "Version 2.4 was released on 1 December 2025."),
        ];
        for (i, (src, t)) in facts.iter().enumerate() {
            let d = doc(src, "Kestrel changelog", &[(&[][..], t)]);
            let v = vec![1.0, 0.01 * i as f32, 0.0, 0.0];
            store.upsert_document(&d, vec![Chunk { heading_path: vec![], text: (*t).into(), embed_text: (*t).into(), ordinal: 0 }], vec![v]).unwrap();
        }
        let emb = ScriptedEmbedder::new("test:scripted", 4).with_query("When was each version released?", vec![1.0, 0.0, 0.0, 0.0]);
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        let res = r.retrieve("When was each version released?", &RetrieveOptions { top_k: 7, ..Default::default() }).unwrap();
        let mut got: Vec<&str> = res.hits.iter().map(|h| h.source.as_str()).collect();
        got.sort();
        assert_eq!(got, vec!["/v21", "/v22", "/v23", "/v24"]);
    }

    #[test]
    fn copies_never_crowd_distinct_passages_out_of_the_reranked_head() {
        // Ten copies of one passage (backups, "runbook (copy).md") tie in fusion. The reranker
        // must still judge every returned hit.
        let mut store = KnowledgeStore::new("test:scripted", 4);
        let copy = "Kestrel nightly jobs run at 02:00 UTC for seven days.";
        for i in 0..10 {
            let src = format!("/backup{i}/runbook.md");
            let d = doc(&src, "Runbook", &[(&[][..], copy)]);
            store.upsert_document(&d, vec![Chunk { heading_path: vec![], text: copy.into(), embed_text: copy.into(), ordinal: 0 }], vec![vec![1.0, 0.0, 0.0, 0.0]]).unwrap();
        }
        for (src, t, v) in [
            ("/deploys.md", "Kestrel deploys happen on Fridays.", [0.8, 0.6, 0.0, 0.0]),
            ("/alerts.md", "Kestrel gateway alerts page the on-call after thirty minutes.", [0.7, 0.0, 0.7, 0.0]),
            ("/garden.md", "Plots are assigned each March.", [0.0, 0.0, 0.0, 1.0]),
        ] {
            let d = doc(src, src, &[(&[][..], t)]);
            store.upsert_document(&d, vec![Chunk { heading_path: vec![], text: t.into(), embed_text: t.into(), ordinal: 0 }], vec![v.to_vec()]).unwrap();
        }
        let emb = ScriptedEmbedder::new("test:scripted", 4).with_query("kestrel nightly", vec![1.0, 0.1, 0.1, 0.0]);
        let rr = KeywordReranker::new(&[("nightly", 2.0), ("deploys", 1.0), ("alerts", 0.5)]);
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_reranker(&rr);
        let t = r.retrieve_with_features("kestrel nightly", &RetrieveOptions::default()).unwrap();
        let hits = &t.result.hits;
        assert_eq!(hits.len(), 4, "{hits:?}");
        assert!(hits.iter().all(|h| h.rerank_score.is_some()), "every returned hit was judged: {hits:?}");
        assert_eq!(hits.iter().filter(|h| h.text == copy).count(), 1);
        assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));
        assert_eq!(t.candidates.iter().filter(|c| c.duplicate_of.is_some()).count(), 9);
    }

    #[test]
    fn neighbour_context_joins_without_repeating_overlap() {
        let emb = BowEmbedder::new(256);
        let sentences: Vec<String> = (0..30).map(|i| format!("Fact number {i} concerns the lighthouse keeper named Ilona.")).collect();
        let d = doc("/story.txt", "Story", &[(&[][..], &sentences.join(" "))]);
        let store = build_store_with_max(&emb, &[d], 64);
        assert!(store.len() >= 4);
        let r = Retriever::new(&store, Some(&emb)).unwrap().with_calibration(test_calibration());
        let opts = RetrieveOptions { top_k: 1, context_window: 1, ..Default::default() };
        let res = r.retrieve("Fact number 14", &opts).unwrap();
        let hit = &res.hits[0];
        let ctx = hit.context.as_deref().unwrap();
        assert!(ctx.contains(&hit.text));
        let n = store.neighbors(hit.chunk_id);
        for nb in [n.prev, n.next].into_iter().flatten() {
            assert!(ctx.contains(&nb.text), "context lacks neighbour {:?}", nb.text);
        }
        // Each sentence appears once in the context.
        for s in &sentences {
            assert!(ctx.matches(s.as_str()).count() <= 1, "duplicated: {s}");
        }
        assert!(r.retrieve("Fact number 14", &RetrieveOptions { top_k: 1, ..Default::default() }).unwrap().hits[0].context.is_none());
    }

    fn build_store_with_max(emb: &BowEmbedder, docs: &[crate::knowledge::Document], max: usize) -> KnowledgeStore {
        let mut store = KnowledgeStore::new(emb.id(), emb.dim());
        for d in docs {
            let chunks = chunk_document(d, max);
            let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
            let embs = emb.embed_documents(&texts).unwrap();
            store.upsert_document(d, chunks, embs).unwrap();
        }
        store
    }

    #[test]
    fn retrieval_never_touches_access_metadata() {
        let emb = BowEmbedder::new(256);
        let store = build_store(&emb, &corpus());
        let before: Vec<_> = store.chunks().iter().map(|c| c.meta.clone()).collect();
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        for _ in 0..3 {
            r.retrieve("Kestrel gateway port", &RetrieveOptions::default()).unwrap();
        }
        let after: Vec<_> = store.chunks().iter().map(|c| c.meta.clone()).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn empty_store_and_zero_k() {
        let emb = BowEmbedder::new(64);
        let store = KnowledgeStore::new("test:bow", 64);
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        let res = r.retrieve("anything at all", &RetrieveOptions::default()).unwrap();
        assert!(res.hits.is_empty() && res.confidence == Confidence::None);
        let store = build_store(&emb, &corpus());
        let r = Retriever::new(&store, Some(&emb)).unwrap();
        assert!(r.retrieve("kestrel", &RetrieveOptions { top_k: 0, ..Default::default() }).unwrap().hits.is_empty());
    }

    #[test]
    fn helpers() {
        assert_eq!(top_n(&[0.1, 0.9, 0.5, 0.9], 3), vec![1, 3, 2]);
        assert_eq!(top_n(&[0.1, 0.2], 5), vec![1, 0]);
        assert!(top_n(&[0.1], 0).is_empty());
        assert_eq!(join_overlapping("One. Two three.", "Two three. Four."), "One. Two three. Four.");
        assert_eq!(join_overlapping("One.", "Two."), "One.\n\nTwo.");
        // Overlap must start at a word boundary in `a`.
        assert_eq!(join_overlapping("Xtwo three.", "two three. Four."), "Xtwo three.\n\ntwo three. Four.");
    }
}
