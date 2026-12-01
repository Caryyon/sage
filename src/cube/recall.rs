//! Recall with the cube (A3 arms `corr`, `bridge`, `bridge-corr`; §18.3 and §18.6; A5's gate
//! GB5′, §20.2).
//!
//! Plain retrieval runs unchanged first. Then, only when its confidence isn't `none` (I4):
//! corrections reorder returned hits (a `Confirmed` record's new chunk moves directly above its
//! old one; nothing is inserted or deleted), and a bridge may add its missing chunk(s) at the
//! end, displacing only unprotected redundant-source hits. Confidence is always copied (I3).
//!
//! The gate: A3's (`registered`, `tight`) judges the keys, takes the best one (b*) and checks
//! GB4, GB5 against the best returned hit, then the slot. A5's (`a5`, `a5-tight`) tries the
//! judged keys in decreasing r: GB4, then the slot, then GB5′ against the best hit the insertion
//! would remove (−∞ for a free place); the first key that passes is inserted.

use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

use regex::Regex;
use serde_json::{json, Value};

use super::bridges::{key_text, BridgeMemory, Key};
use super::infer::{self, FollowUp, InferenceMemory, N_I};
use super::llm::A7Llm;
use super::concepts::ConceptIndex;
use super::correct::Record;
use super::text::{jaccard, term_set};
use crate::corrections::apply::{apply_records, confirmed_live};
use crate::answer::AnswerOptions;
use crate::embed::Reranker;
use crate::knowledge::calibration::{Calibration, Thresholds};
use crate::knowledge::lexical::LexicalIndex;
use crate::knowledge::vecmath::dot;
use crate::knowledge::{Confidence, Hit, KnowledgeStore, RetrievalResult, RetrieveOptions};

// The registered gate parameters (A3 §18.6, A5 §20.2) live with the other registered
// parameters, which the product records in `params_hash`.
pub use crate::corrections::params::{DELTA_B, FLOOR, L_SEED, N_JUDGED, N_SEEDS, TIGHT_DELTA_B, TIGHT_FLOOR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    Corr,
    Bridge,
    BridgeCorr,
    /// A7 §A7.4: inference memories (DREAM-LLM).
    Infer,
    /// A7 §A7.5: one LLM follow-up query (LLMQ).
    Llmq,
    /// A7 §A7.6: the inference step, then LLMQ when no memory acted (BOTH).
    InferLlmq,
}

impl Arm {
    pub fn as_str(self) -> &'static str {
        match self {
            Arm::Corr => "corr",
            Arm::Bridge => "bridge",
            Arm::BridgeCorr => "bridge-corr",
            Arm::Infer => "infer",
            Arm::Llmq => "llmq",
            Arm::InferLlmq => "infer-llmq",
        }
    }
    pub fn corrections(self) -> bool {
        matches!(self, Arm::Corr | Arm::BridgeCorr)
    }
    pub fn bridges(self) -> bool {
        matches!(self, Arm::Bridge | Arm::BridgeCorr)
    }
    /// The inference step (§A7.4) runs.
    pub fn infer(self) -> bool {
        matches!(self, Arm::Infer | Arm::InferLlmq)
    }
    /// LLMQ (§A7.5) may run.
    pub fn llmq(self) -> bool {
        matches!(self, Arm::Llmq | Arm::InferLlmq)
    }
    /// An amendment-A7 arm.
    pub fn is_a7(self) -> bool {
        self.infer() || self.llmq()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// A3: GB4 floor −1.6, GB5 r* ≥ ℓ_max + 0.5 (ℓ_max: the best returned hit), b* only.
    Registered,
    /// A3's K13 tightening: δ_B = 1.5, floor 0.0.
    Tight,
    /// A5's GB5′ (§20.2): floor −1.6, r_b ≥ ℓ_ref + 0.5 (ℓ_ref: the best hit removed), keys
    /// tried in decreasing r.
    A5,
    /// A5's K13 tightening (`a5-tight`): GB5′ with δ_B = 1.5, floor 0.0.
    A5Tight,
}

impl Gate {
    pub fn as_str(self) -> &'static str {
        match self {
            Gate::Registered => "registered",
            Gate::Tight => "tight",
            Gate::A5 => "a5",
            Gate::A5Tight => "a5-tight",
        }
    }
    /// (GB4 floor, δ_B).
    pub fn values(self) -> (f32, f32) {
        match self {
            Gate::Registered | Gate::A5 => (FLOOR, DELTA_B),
            Gate::Tight | Gate::A5Tight => (TIGHT_FLOOR, TIGHT_DELTA_B),
        }
    }
    /// GB5′ (A5) rather than GB5 (A3).
    pub fn is_a5(self) -> bool {
        matches!(self, Gate::A5 | Gate::A5Tight)
    }
    /// What `params_hash` records of the gate.
    pub fn params(self) -> crate::corrections::params::GateParams {
        let (floor, delta) = self.values();
        crate::corrections::params::GateParams { name: self.as_str(), floor, delta, a5: self.is_a5() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CubeOptions {
    pub arm: Arm,
    pub gate: Gate,
    /// `--cube-trace`: every fused key's rank, cosine and BM25.
    pub trace: bool,
}

impl Default for CubeOptions {
    fn default() -> Self {
        CubeOptions { arm: Arm::BridgeCorr, gate: Gate::Registered, trace: false }
    }
}

/// Per-hit cube annotations, parallel to `RetrievalResult::hits`.
#[derive(Clone, Debug, Default)]
pub struct HitCube {
    pub via: Option<Value>,
    pub superseded_by: Option<u64>,
}

/// The fast layer, loaded or built only when `slot()` needs it.
pub struct LazyIndex<'a> {
    cell: OnceCell<ConceptIndex>,
    build: Box<dyn Fn() -> ConceptIndex + 'a>,
    pub ms: Cell<u64>,
}

impl<'a> LazyIndex<'a> {
    pub fn new(build: impl Fn() -> ConceptIndex + 'a) -> Self {
        LazyIndex { cell: OnceCell::new(), build: Box::new(build), ms: Cell::new(0) }
    }
    pub fn ready(idx: ConceptIndex) -> LazyIndex<'static> {
        let cell = OnceCell::new();
        let _ = cell.set(idx);
        LazyIndex { cell, build: Box::new(|| unreachable!("already built")), ms: Cell::new(0) }
    }
    pub fn get(&self) -> &ConceptIndex {
        self.cell.get_or_init(|| {
            let t = Instant::now();
            let x = (self.build)();
            self.ms.set(t.elapsed().as_millis() as u64);
            x
        })
    }
    pub fn was_loaded(&self) -> bool {
        self.cell.get().is_some()
    }
}

/// What recall reads besides the query.
pub struct Inputs<'a> {
    pub store: &'a KnowledgeStore,
    pub lexical: &'a LexicalIndex,
    pub reranker: Option<&'a dyn Reranker>,
    pub query: &'a str,
    /// The L2-normalised query embedding (`None`: lexical only).
    pub qn: Option<&'a [f32]>,
    pub k: usize,
    /// `Confirmed` and `Suspect` records of `SUPP` ∪ `CONT`.
    pub records: &'a [Record],
    pub bridges: Option<&'a BridgeMemory>,
    pub index: &'a LazyIndex<'a>,
}

/// What the A7 arms read besides [`Inputs`]: the inference memories (`cube.bin`) and, for
/// LLMQ, the LLM (made on first use, so a gated query makes no LLM call and no LLM request) and
/// a plain retrieval for the follow-up query (same k, the unchanged retriever).
#[derive(Default)]
pub struct A7Inputs<'a> {
    pub inferences: Option<&'a InferenceMemory>,
    pub llmq: Option<Llmq<'a>>,
}

/// LLMQ's LLM and second retrieval.
pub struct Llmq<'a> {
    /// `Ok(None)`: no LLM is configured.
    pub llm: &'a dyn Fn() -> Result<Option<Box<dyn A7Llm>>, String>,
    pub retrieve: &'a dyn Fn(&str) -> Result<RetrievalResult, String>,
    /// A9: the prompt set (`--cube-prompts`); `None` is A7's prompt and parsing.
    pub prompts: Option<&'a super::prompts::PromptSet>,
}

pub struct Recalled {
    pub result: RetrievalResult,
    pub hit_info: Vec<HitCube>,
    /// The `cube` object, without the load fields the caller adds.
    pub info: Value,
}

fn topic_intent(q: &str) -> bool {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    let res = RE.get_or_init(|| {
        [
            r"(?i)^(what|everything) do (you|i) know about (.+?)\??$",
            r"(?i)^tell me (everything )?about (.+)$",
            r"(?i)^(summari[sz]e|overview of|give me an overview of|recap) (.+)$",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    });
    let q = q.trim();
    res.iter().any(|r| r.is_match(q))
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// The reranker's calibrated thresholds, else jina-reranker-v1-turbo-en's.
fn rerank_thresholds(rr: &dyn Reranker) -> Thresholds {
    let c = Calibration::default();
    c.rerank_for(rr.id())
        .or_else(|| c.rerank_for(crate::embed::DEFAULT_RERANKER))
        .copied()
        .unwrap_or(Thresholds { high: 2.0, medium: 0.0, low: -1.6 })
}

/// Run the arm on a plain result.
pub fn recall(inp: &Inputs, plain: RetrievalResult, opts: &CubeOptions) -> Recalled {
    recall_with(inp, &A7Inputs::default(), plain, opts)
}

/// [`recall`] with what the A7 arms read.
pub fn recall_with(inp: &Inputs, a7: &A7Inputs, plain: RetrievalResult, opts: &CubeOptions) -> Recalled {
    let t0 = Instant::now();
    let conf = plain.confidence;
    let mut info = json!({"arm": opts.arm.as_str(), "gate": opts.gate.as_str()});
    let store = inp.store;
    let conf_records: Vec<&Record> = confirmed_live(store, inp.records);

    // 1. Corrections (§18.3): only with corrections on and confidence other than `none`. Since
    // v0.8 this is the product's step (`crate::corrections::apply`), unchanged.
    let mut plain = plain;
    if opts.arm.corrections() {
        let a = apply_records(store, inp.records, &mut plain);
        info["corrections"] = json!({
            "records": a.records,
            "applied": a.moved.iter().map(|&(old, new, from, to)| json!({"old": old, "new": new, "from_rank": from, "to_rank": to})).collect::<Vec<_>>(),
            "superseded": a.superseded.iter().map(|&(id, by)| json!({"chunk_id": id, "by": by})).collect::<Vec<_>>(),
        });
    }
    let mut hits: Vec<(Hit, HitCube)> = plain
        .hits
        .iter()
        .cloned()
        .map(|h| {
            let by = h.superseded_by.as_ref().map(|s| s.chunk_id);
            (h, HitCube { via: None, superseded_by: by })
        })
        .collect();

    // 2. Bridges (§18.6).
    if opts.arm.bridges() {
        let superseded_ids: HashSet<u64> =
            if opts.arm.corrections() { conf_records.iter().map(|r| r.old).collect() } else { HashSet::new() };
        let b = bridge_step(inp, &mut hits, conf, opts, &superseded_ids);
        info["bridge"] = b.0;
        info["associations"] = b.1;
    }

    // 3. A7 (§A7.4–§A7.6): at most one insertion or note per query.
    if opts.arm.infer() {
        info["inference"] = infer_step(inp, a7.inferences, &mut hits, conf, opts);
    }
    if opts.arm.llmq() {
        let acted = info["inference"]["decision"].as_str().is_some_and(|d| d == "inserted" || d == "noted");
        info["llmq"] = if acted {
            json!({"decision": "skipped", "reason": "an inference memory acted"})
        } else {
            llmq_step(inp, a7.llmq.as_ref(), &mut hits, conf, opts)
        };
    }

    let mut result = plain.clone();
    result.hits = hits.iter().map(|(h, _)| h.clone()).collect();
    result.confidence = conf; // I3
    let hit_info = hits.into_iter().map(|(_, c)| c).collect();
    info["judge"] = json!(if inp.reranker.is_some() && inp.qn.is_some() { "reranker" } else { "none" });
    info["cube_ms"] = json!(t0.elapsed().as_millis() as u64);
    Recalled { result, hit_info, info }
}

/// §6.4's `slot()` (read as A1.15): the lowest-ranked hit, below rank 1, whose source already
/// appears higher, that is below `medium`, not a seed's chain partner, and not `protect`.
fn slot(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    hits: &[(Hit, HitCube)],
    seeds: &[(usize, Vec<u32>)],
    protect: Option<u64>,
) -> Option<usize> {
    for i in (1..hits.len()).rev() {
        let h = &hits[i].0;
        if !hits[..i].iter().any(|(x, _)| x.source == h.source) {
            continue;
        }
        if h.relevance >= Confidence::Medium {
            continue;
        }
        if Some(h.chunk_id) == protect {
            continue;
        }
        let Some(hr) = store.row_of(h.chunk_id) else { continue };
        let partner = seeds.iter().any(|(s, cs)| {
            store.chunks()[*s].source != h.source && cs.iter().any(|&c| idx.matches(c).iter().any(|&r| r as usize == hr))
        });
        if partner {
            continue;
        }
        return Some(i);
    }
    None
}

fn bridge_step(
    inp: &Inputs,
    hits: &mut Vec<(Hit, HitCube)>,
    conf: Confidence,
    opts: &CubeOptions,
    superseded: &HashSet<u64>,
) -> (Value, Value) {
    let (floor, delta) = opts.gate.values();
    let mut out = json!({"floor": floor, "delta_b": delta});
    let decide = |mut out: Value, d: &str| -> (Value, Value) {
        out["decision"] = json!(d);
        (out, json!([]))
    };
    if conf == Confidence::None || topic_intent(inp.query) {
        return decide(out, "gated");
    }
    let (Some(rr), Some(qn)) = (inp.reranker, inp.qn) else { return decide(out, "gated") };
    let Some(mem) = inp.bridges.filter(|m| !m.is_empty()) else { return decide(out, "none_eligible") };
    let store = inp.store;
    let fused = mem.fused(inp.query, qn);
    if opts.trace {
        out["fused"] = json!(fused
            .iter()
            .enumerate()
            .map(|(i, f)| json!({"rank": i + 1, "key": f.key, "cos": f.cos, "bm25": f.bm25, "fused": f.fused}))
            .collect::<Vec<_>>());
    }
    let returned: HashSet<u64> = hits.iter().map(|(h, _)| h.chunk_id).collect();
    let hit_rows: Vec<usize> = hits.iter().filter_map(|(h, _)| store.row_of(h.chunk_id)).collect();
    let hit_terms: Vec<HashSet<String>> = hit_rows.iter().map(|&r| term_set(&store.chunks()[r].text)).collect();
    let weakest = hit_rows.iter().map(|&r| dot(qn, store.embedding_row(r))).fold(f32::INFINITY, f32::min);
    let ro = RetrieveOptions::default();
    let near_dup = |row: usize| -> bool {
        let t = term_set(&store.chunks()[row].text);
        hit_rows.iter().zip(&hit_terms).any(|(&h, ht)| {
            let j = jaccard(&t, ht);
            j > ro.dup_jaccard || (j > ro.dup_cosine_jaccard && dot(store.embedding_row(row), store.embedding_row(h)) > ro.dup_cosine)
        })
    };
    let mut judged: Vec<(usize, u32, String)> = vec![]; // (fused rank, key, text)
    let mut skipped: HashMap<&str, usize> = HashMap::new();
    for (rank, f) in fused.iter().enumerate() {
        if judged.len() >= N_JUDGED {
            break;
        }
        let k = &mem.keys[f.key as usize];
        let (ra, rb) = (store.row_of(k.a.chunk_id), store.row_of(k.b.chunk_id));
        let (Some(ra), Some(rb)) = (ra, rb) else {
            *skipped.entry("not_live").or_default() += 1;
            continue;
        };
        let (ina, inb) = (returned.contains(&k.a.chunk_id), returned.contains(&k.b.chunk_id));
        if ina && inb {
            *skipped.entry("both_returned").or_default() += 1;
            continue;
        }
        let adds: Vec<usize> = [(ina, ra), (inb, rb)].iter().filter(|(i, _)| !i).map(|&(_, r)| r).collect();
        if adds.iter().any(|&r| near_dup(r)) {
            *skipped.entry("near_duplicate").or_default() += 1;
            continue;
        }
        if superseded.contains(&k.a.chunk_id) || superseded.contains(&k.b.chunk_id) {
            *skipped.entry("superseded").or_default() += 1;
            continue;
        }
        if f.cos < weakest {
            *skipped.entry("gb3").or_default() += 1;
            continue;
        }
        let Some(text) = key_text(store, k) else {
            *skipped.entry("not_live").or_default() += 1;
            continue;
        };
        judged.push((rank, f.key, text));
    }
    out["skipped"] = json!(skipped);
    if judged.is_empty() {
        return decide(out, "none_eligible");
    }
    let texts: Vec<&str> = judged.iter().map(|(_, _, t)| t.as_str()).collect();
    let scores = match rr.score(inp.query, &texts) {
        Ok(s) if s.len() == texts.len() => s,
        Ok(_) | Err(_) => {
            out["error"] = json!("the reranker failed on the bridge keys");
            return decide(out, "gated");
        }
    };
    let mut best = 0;
    for i in 1..scores.len() {
        if scores[i] > scores[best] {
            best = i;
        }
    }
    let (_, bkey, _) = judged[best];
    let r_star = scores[best];
    let l_max = hits.iter().filter_map(|(h, _)| h.rerank_score).fold(f32::NEG_INFINITY, f32::max);
    let key = &mem.keys[bkey as usize];
    let group = &mem.groups[key.group as usize];
    out["judged"] = json!(judged
        .iter()
        .zip(&scores)
        .map(|((rank, k, _), s)| {
            let f = fused.iter().find(|f| f.key == *k);
            json!({"key": k, "fused_rank": rank + 1, "cos": f.map(|f| f.cos), "bm25": f.map(|f| f.bm25), "r": s,
                   "a": mem.keys[*k as usize].a.chunk_id, "b": mem.keys[*k as usize].b.chunk_id})
        })
        .collect::<Vec<_>>());
    out["key"] = json!(bkey);
    out["r_star"] = json!(r_star);
    out["l_max"] = json!(if l_max.is_finite() { Some(l_max) } else { None });
    if opts.gate.is_a5() {
        return gate_a5(inp, hits, conf, rr, qn, mem, &judged, &scores, &returned, out, floor, delta);
    }
    if r_star < floor {
        return decide(out, "below_floor");
    }
    if l_max.is_finite() && r_star < l_max + delta {
        return decide(out, "below_margin");
    }
    // Slot policy.
    let qterms = query_term_set(inp);
    let mut seeds: Option<Vec<(usize, Vec<u32>)>> = None;
    let mut p = match place(inp, hits, key, &returned, &qterms, &mut seeds) {
        Ok(p) => p,
        Err(partial) => {
            out["removed"] = removed_json(&partial);
            let mut o = out;
            o["decision"] = json!("no_slot");
            let assoc = json!([{"key": bkey, "chunks": [key.a.chunk_id, key.b.chunk_id], "concept": group.display, "key_logit": r_star}]);
            return (o, assoc);
        }
    };
    // Insert the missing chunk(s) at the end, in key order.
    let inserted = insert(inp, rr, qn, mem, bkey, r_star, conf, &mut p);
    out["removed"] = removed_json(&p.removed);
    out["inserted"] = json!(inserted);
    out["two_slots"] = json!(p.removed.len() == 2);
    *hits = p.working;
    let mut o = out;
    o["decision"] = json!("inserted");
    (o, json!([]))
}

fn query_term_set(inp: &Inputs) -> HashSet<String> {
    inp.lexical.query_terms(inp.query).terms.into_iter().map(|t| t.term).collect()
}

/// `slot()`'s seeds (§6.2, A4.25): the top 3 of `list` with logit ≥ −1.6, with their bridge
/// concepts.
fn seeds_of(store: &KnowledgeStore, idx: &ConceptIndex, list: &[(Hit, HitCube)], qterms: &HashSet<String>) -> Vec<(usize, Vec<u32>)> {
    list.iter()
        .take(N_SEEDS)
        .filter(|(h, _)| h.rerank_score.map(|l| l >= L_SEED).unwrap_or(false))
        .filter_map(|(h, _)| store.row_of(h.chunk_id))
        .filter(|&r| r < idx.n_rows() && idx.chunk_ids[r] == store.chunks()[r].id)
        .map(|r| (r, idx.bridge_concepts(r, qterms)))
        .collect()
}

/// A key's missing chunks placed on a copy of the current list (§18.6 step 6): the copy with
/// the removed hits gone, the removed hits (1-based rank at removal, hit), the missing ids in key
/// order.
struct Placement {
    working: Vec<(Hit, HitCube)>,
    removed: Vec<(usize, Hit)>,
    missing: Vec<u64>,
}

/// §18.6 step 6 on a copy of `hits`: each missing chunk of `key`, in key order, takes a free place
/// while fewer than k hits are returned, else removes `slot()`'s hit (the key's returned chunk
/// protected). The seeds are computed once, from the current list, when a slot is first needed.
/// `Err` carries the hits removed before a needed slot was missing.
fn place(
    inp: &Inputs,
    hits: &[(Hit, HitCube)],
    key: &Key,
    returned: &HashSet<u64>,
    qterms: &HashSet<String>,
    seeds: &mut Option<Vec<(usize, Vec<u32>)>>,
) -> Result<Placement, Vec<(usize, Hit)>> {
    place_ids(inp, hits, &[key.a.chunk_id, key.b.chunk_id], returned, qterms, seeds)
}

/// [`place`] for the chunk ids `ids`, in this order (a key's two chunks, an inference memory's
/// two chunks in chunk-id order, or LLMQ's one chunk): the first returned one is protected.
fn place_ids(
    inp: &Inputs,
    hits: &[(Hit, HitCube)],
    ids: &[u64],
    returned: &HashSet<u64>,
    qterms: &HashSet<String>,
    seeds: &mut Option<Vec<(usize, Vec<u32>)>>,
) -> Result<Placement, Vec<(usize, Hit)>> {
    let store = inp.store;
    let missing: Vec<u64> = ids.iter().copied().filter(|id| !returned.contains(id)).collect();
    let present: Option<u64> = ids.iter().copied().find(|id| returned.contains(id));
    let mut working: Vec<(Hit, HitCube)> = hits.to_vec();
    let mut free = inp.k.saturating_sub(working.len());
    let mut removed = vec![];
    for _ in &missing {
        if free > 0 {
            free -= 1;
            continue;
        }
        let idx = inp.index.get();
        let seeds = seeds.get_or_insert_with(|| seeds_of(store, idx, hits, qterms));
        match slot(store, idx, &working, seeds, present) {
            Some(d) => {
                let (h, _) = working.remove(d);
                removed.push((d + 1, h));
            }
            None => return Err(removed),
        }
    }
    Ok(Placement { working, removed, missing })
}

fn removed_json(removed: &[(usize, Hit)]) -> Value {
    json!(removed.iter().map(|(rank, h)| json!({"rank": rank, "chunk_id": h.chunk_id, "logit": h.rerank_score})).collect::<Vec<_>>())
}

/// A logit bound in JSON: a number, or "-inf" / "+inf".
fn bound_json(x: f32) -> Value {
    if x.is_finite() {
        json!(x)
    } else if x > 0.0 {
        json!("+inf")
    } else {
        json!("-inf")
    }
}

/// §18.6 step 7: append the placement's missing chunks at the end, in key order, as inserted hits
/// of key `bkey` judged `r`. Returns their chunk ids.
#[allow(clippy::too_many_arguments)]
fn insert(inp: &Inputs, rr: &dyn Reranker, qn: &[f32], mem: &BridgeMemory, bkey: u32, r: f32, conf: Confidence, p: &mut Placement) -> Vec<u64> {
    let key = &mem.keys[bkey as usize];
    let group = &mem.groups[key.group as usize];
    insert_hits(inp, rr, qn, r, conf, p, |id| {
        let partner = if id == key.a.chunk_id { key.b.chunk_id } else { key.a.chunk_id };
        json!({"kind": "bridge", "key": bkey, "concept": group.display, "partner": partner, "key_logit": r})
    })
}

/// §18.6 step 7 for any mechanism: append the placement's missing chunks at the end, in order, as
/// inserted hits judged `r` (`rerank_score` none, `score = min(σ(r), score above)`, `relevance =
/// min(level(r), conf)`), each with `via(chunk id)`. Returns their chunk ids.
#[allow(clippy::too_many_arguments)]
fn insert_hits(
    inp: &Inputs,
    rr: &dyn Reranker,
    qn: &[f32],
    r: f32,
    conf: Confidence,
    p: &mut Placement,
    via: impl Fn(u64) -> Value,
) -> Vec<u64> {
    let store = inp.store;
    let level = rerank_thresholds(rr).level(r).min(conf);
    let lex = inp.lexical.score(&inp.lexical.query_terms(inp.query));
    let mut inserted = vec![];
    for &id in &p.missing {
        let Some(row) = store.row_of(id) else { continue };
        let c = &store.chunks()[row];
        let above = p.working.last().map(|(h, _)| h.score).unwrap_or(1.0);
        let hit = Hit {
            chunk_id: id,
            source: c.source.clone(),
            title: store.source_title(&c.source).unwrap_or_default().to_string(),
            heading_path: c.heading_path.clone(),
            text: c.text.clone(),
            context: None,
            dense_score: Some(dot(qn, store.embedding_row(row))),
            lexical_score: Some(lex.bm25.get(row).copied().unwrap_or(0.0)),
            rerank_score: None,
            score: sigmoid(r).min(above),
            relevance: level,
            superseded_by: None,
        };
        p.working.push((hit, HitCube { via: Some(via(id)), superseded_by: None }));
        inserted.push(id);
    }
    inserted
}

/// A5's gate (§20.2, steps 4′–6′): the judged keys in decreasing r (ties: fused order); for each,
/// GB4 (the first key below the floor ends the trial), then the slot, then GB5′: r_b ≥ ℓ_ref + δ_B,
/// ℓ_ref the highest logit among the hits the insertion would remove (−∞ when it only fills free
/// places, +∞ for a removed hit without a logit). The first key that passes is inserted; at most
/// one bridge per query.
#[allow(clippy::too_many_arguments)]
fn gate_a5(
    inp: &Inputs,
    hits: &mut Vec<(Hit, HitCube)>,
    conf: Confidence,
    rr: &dyn Reranker,
    qn: &[f32],
    mem: &BridgeMemory,
    judged: &[(usize, u32, String)],
    scores: &[f32],
    returned: &HashSet<u64>,
    mut out: Value,
    floor: f32,
    delta: f32,
) -> (Value, Value) {
    let mut order: Vec<usize> = (0..judged.len()).collect();
    // Stable: equal r keeps the fused order, so order[0] is A3's b*.
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let qterms = query_term_set(inp);
    let mut seeds: Option<Vec<(usize, Vec<u32>)>> = None;
    let mut tried: Vec<Value> = vec![];
    let mut unslotted: Vec<Value> = vec![];
    let (mut past_floor, mut had_slot) = (false, false);
    for (pos, &j) in order.iter().enumerate() {
        let (_, bkey, _) = judged[j];
        let r = scores[j];
        let key = &mem.keys[bkey as usize];
        if r < floor {
            tried.push(json!({"key": bkey, "r": r, "reason": "below_floor"}));
            break;
        }
        past_floor = true;
        match place(inp, hits, key, returned, &qterms, &mut seeds) {
            Err(partial) => {
                tried.push(json!({"key": bkey, "r": r, "removed": removed_json(&partial), "reason": "no_slot"}));
                let display = &mem.groups[key.group as usize].display;
                unslotted.push(json!({"key": bkey, "chunks": [key.a.chunk_id, key.b.chunk_id], "concept": display, "key_logit": r}));
            }
            Ok(mut p) => {
                had_slot = true;
                let l_ref = p.removed.iter().map(|(_, h)| h.rerank_score.unwrap_or(f32::INFINITY)).fold(f32::NEG_INFINITY, f32::max);
                let pass = r >= l_ref + delta;
                tried.push(json!({"key": bkey, "r": r, "removed": removed_json(&p.removed), "l_ref": bound_json(l_ref),
                                  "reason": if pass { "inserted" } else { "below_margin" }}));
                if pass {
                    let inserted = insert(inp, rr, qn, mem, bkey, r, conf, &mut p);
                    out["tried"] = json!(tried);
                    out["key_rank"] = json!(pos + 1);
                    out["inserted_key"] = json!(bkey);
                    out["l_ref"] = bound_json(l_ref);
                    out["removed"] = removed_json(&p.removed);
                    out["inserted"] = json!(inserted);
                    out["two_slots"] = json!(p.removed.len() == 2);
                    *hits = p.working;
                    out["decision"] = json!("inserted");
                    return (out, json!([]));
                }
            }
        }
    }
    out["tried"] = json!(tried);
    out["key_rank"] = Value::Null;
    let d = if !past_floor {
        "below_floor"
    } else if !had_slot {
        "no_slot"
    } else {
        "below_margin"
    };
    out["decision"] = json!(d);
    (out, json!(unslotted))
}

// ── Amendment A7 (§A7.4, §A7.5) ─────────────────────────────────────────────────────────────

/// The returned hits as A7's filters read them: their ids, the retriever's near-duplicate rule
/// against them, and the lowest cos(q, e_h) among them (GI3).
struct Returned<'a> {
    store: &'a KnowledgeStore,
    ids: HashSet<u64>,
    rows: Vec<usize>,
    terms: Vec<HashSet<String>>,
    weakest: f32,
}

impl<'a> Returned<'a> {
    fn of(store: &'a KnowledgeStore, hits: &[(Hit, HitCube)], qn: &[f32]) -> Self {
        let rows: Vec<usize> = hits.iter().filter_map(|(h, _)| store.row_of(h.chunk_id)).collect();
        Returned {
            store,
            ids: hits.iter().map(|(h, _)| h.chunk_id).collect(),
            terms: rows.iter().map(|&r| term_set(&store.chunks()[r].text)).collect(),
            weakest: rows.iter().map(|&r| dot(qn, store.embedding_row(r))).fold(f32::INFINITY, f32::min),
            rows,
        }
    }

    fn near_dup(&self, row: usize) -> bool {
        let ro = RetrieveOptions::default();
        let t = term_set(&self.store.chunks()[row].text);
        self.rows.iter().zip(&self.terms).any(|(&h, ht)| {
            let j = jaccard(&t, ht);
            j > ro.dup_jaccard
                || (j > ro.dup_cosine_jaccard && dot(self.store.embedding_row(row), self.store.embedding_row(h)) > ro.dup_cosine)
        })
    }
}

fn decided(mut out: Value, d: &str) -> Value {
    out["decision"] = json!(d);
    out
}

/// The highest logit among the removed hits: −∞ for none, +∞ for a removed hit without a logit.
fn l_ref_of(p: &Placement) -> f32 {
    p.removed.iter().map(|(_, h)| h.rerank_score.unwrap_or(f32::INFINITY)).fold(f32::NEG_INFINITY, f32::max)
}

/// §A7.4: the inference step. Returns the `cube.inference` object; `acted` holds the memory that
/// was inserted or noted (with its statement, for the answer note).
fn infer_step(
    inp: &Inputs,
    mem: Option<&InferenceMemory>,
    hits: &mut Vec<(Hit, HitCube)>,
    conf: Confidence,
    opts: &CubeOptions,
) -> Value {
    let (floor, delta) = opts.gate.values();
    let out = json!({"floor": floor, "delta": delta, "memories": mem.map(|m| m.mems.len()).unwrap_or(0)});
    // 1. Preconditions: GI0 (I4), GI1, a reranker, memories.
    if conf == Confidence::None || topic_intent(inp.query) {
        return decided(out, "gated");
    }
    let (Some(rr), Some(qn)) = (inp.reranker, inp.qn) else { return decided(out, "gated") };
    let Some(mem) = mem.filter(|m| !m.is_empty()) else { return decided(out, "none_eligible") };
    let mut out = out;
    let store = inp.store;
    // 2. Memory retrieval.
    let fused = mem.fused(inp.query, qn);
    if opts.trace {
        out["fused"] = json!(fused
            .iter()
            .enumerate()
            .map(|(i, f)| json!({"rank": i + 1, "memory": f.key, "cos": f.cos, "bm25": f.bm25, "fused": f.fused}))
            .collect::<Vec<_>>());
    }
    // 3. Filter, walking the fused order; keep the first N_I.
    let ret = Returned::of(store, hits, qn);
    let mut judged: Vec<(usize, u32)> = vec![]; // (fused rank, memory)
    let mut skipped: BTreeMap<&str, usize> = BTreeMap::new();
    for (rank, f) in fused.iter().enumerate() {
        if judged.len() >= N_I {
            break;
        }
        let m = &mem.mems[f.key as usize];
        let (Some(ra), Some(rb)) = (store.row_of(m.a), store.row_of(m.b)) else {
            *skipped.entry("not_live").or_default() += 1;
            continue;
        };
        let adds: Vec<usize> = [(m.a, ra), (m.b, rb)].into_iter().filter(|(id, _)| !ret.ids.contains(id)).map(|(_, r)| r).collect();
        if adds.iter().any(|&r| ret.near_dup(r)) {
            *skipped.entry("near_duplicate").or_default() += 1;
            continue;
        }
        if f.cos < ret.weakest {
            *skipped.entry("gi3").or_default() += 1;
            continue;
        }
        judged.push((rank, f.key));
    }
    out["skipped"] = json!(skipped);
    if judged.is_empty() {
        return decided(out, "none_eligible");
    }
    // 4. Judge: one reranker call.
    let texts: Vec<&str> = judged.iter().map(|&(_, i)| mem.mems[i as usize].statement.as_str()).collect();
    let scores = match rr.score(inp.query, &texts) {
        Ok(s) if s.len() == texts.len() => s,
        Ok(_) | Err(_) => {
            out["error"] = json!("the reranker failed on the inference statements");
            return decided(out, "gated");
        }
    };
    out["judged"] = json!(judged
        .iter()
        .zip(&scores)
        .map(|(&(rank, i), r)| {
            let (f, m) = (&fused[rank], &mem.mems[i as usize]);
            json!({"memory": i, "fused_rank": rank + 1, "cos": f.cos, "bm25": f.bm25, "r": r, "a": m.a, "b": m.b})
        })
        .collect::<Vec<_>>());
    // 5. Trial in decreasing r (stable: ties keep the fused order).
    let mut order: Vec<usize> = (0..judged.len()).collect();
    order.sort_by(|&x, &y| scores[y].total_cmp(&scores[x]));
    let qterms = query_term_set(inp);
    let mut seeds: Option<Vec<(usize, Vec<u32>)>> = None;
    let mut tried: Vec<Value> = vec![];
    let (mut past_floor, mut had_slot) = (false, false);
    for (pos, &j) in order.iter().enumerate() {
        let (_, i) = judged[j];
        let r = scores[j];
        let m = &mem.mems[i as usize];
        if r < floor {
            tried.push(json!({"memory": i, "r": r, "reason": "below_floor"}));
            break;
        }
        past_floor = true;
        if ret.ids.contains(&m.a) && ret.ids.contains(&m.b) {
            tried.push(json!({"memory": i, "r": r, "reason": "noted"}));
            out["tried"] = json!(tried);
            out["key_rank"] = json!(pos + 1);
            out["acted"] = json!({"memory": i, "a": m.a, "b": m.b, "statement": m.statement, "r": r, "decision": "noted"});
            return decided(out, "noted");
        }
        match place_ids(inp, hits, &[m.a, m.b], &ret.ids, &qterms, &mut seeds) {
            Err(partial) => tried.push(json!({"memory": i, "r": r, "removed": removed_json(&partial), "reason": "no_slot"})),
            Ok(mut p) => {
                had_slot = true;
                let l_ref = l_ref_of(&p);
                let pass = r >= l_ref + delta;
                tried.push(json!({"memory": i, "r": r, "removed": removed_json(&p.removed), "l_ref": bound_json(l_ref),
                                  "reason": if pass { "inserted" } else { "below_margin" }}));
                if pass {
                    let inserted = insert_hits(inp, rr, qn, r, conf, &mut p, |id| {
                        let partner = if id == m.a { m.b } else { m.a };
                        json!({"kind": "inference", "memory": i, "statement": m.statement, "partner": partner, "key_logit": r})
                    });
                    out["tried"] = json!(tried);
                    out["key_rank"] = json!(pos + 1);
                    out["l_ref"] = bound_json(l_ref);
                    out["removed"] = removed_json(&p.removed);
                    out["inserted"] = json!(inserted);
                    out["two_slots"] = json!(p.removed.len() == 2);
                    out["acted"] = json!({"memory": i, "a": m.a, "b": m.b, "statement": m.statement, "r": r, "decision": "inserted"});
                    *hits = p.working;
                    return decided(out, "inserted");
                }
            }
        }
    }
    out["tried"] = json!(tried);
    out["key_rank"] = Value::Null;
    let d = if !past_floor {
        "below_floor"
    } else if !had_slot {
        "no_slot"
    } else {
        "below_margin"
    };
    decided(out, d)
}

/// §A7.5: one LLM follow-up query; its best new hit may take one slot. Returns `cube.llmq`.
fn llmq_step(inp: &Inputs, lq: Option<&Llmq>, hits: &mut Vec<(Hit, HitCube)>, conf: Confidence, opts: &CubeOptions) -> Value {
    let (floor, delta) = opts.gate.values();
    let mut out = json!({"floor": floor, "delta": delta});
    // 1. Preconditions: GI0 (no LLM call otherwise), GI1, a reranker and an LLM.
    if conf == Confidence::None || topic_intent(inp.query) {
        return decided(out, "gated");
    }
    let (Some(rr), Some(qn)) = (inp.reranker, inp.qn) else { return decided(out, "gated") };
    let Some(lq) = lq else {
        out["reason"] = json!("no LLM");
        return decided(out, "gated");
    };
    let llm = match (lq.llm)() {
        Ok(Some(l)) => l,
        Ok(None) => {
            out["reason"] = json!("no LLM is configured ([llm])");
            return decided(out, "gated");
        }
        Err(e) => {
            out["q2"] = json!("llm_error");
            out["error"] = json!(e);
            return decided(out, "llm_error");
        }
    };
    out["model"] = json!(llm.model());
    // 2. The prompt: the current list's hits as the answer prompt renders them (≤ 5, 6,000 chars).
    let current = RetrievalResult {
        query: inp.query.to_string(),
        hits: hits.iter().map(|(h, _)| h.clone()).collect(),
        confidence: conf,
        elapsed_ms: 0,
    };
    let aopts = AnswerOptions { max_sources: infer::LLMQ_MAX_SOURCES, max_context_chars: infer::LLMQ_MAX_CHARS, ..AnswerOptions::default() };
    let (sources, source_ids) = crate::answer::rendered_sources(&current, &aopts);
    let call = match lq.prompts {
        None => llm.call(infer::LLMQ_SYSTEM, &infer::llmq_prompt(inp.query, &sources), infer::NUM_PREDICT_LLMQ),
        // A9 (§A9.4): the set's example turns and schema; `{q}` is the question, trimmed.
        Some(set) => infer::call_kind(llm.as_ref(), &set.llmq, &[("q", inp.query.trim()), ("sources", &sources)]),
    };
    let reply = match call {
        Ok(r) => r,
        Err(e) => {
            out["q2"] = json!("llm_error");
            out["error"] = json!(e);
            return decided(out, "llm_error");
        }
    };
    out["call"] = json!({"ms": reply.ms, "prompt_tokens": reply.prompt_tokens, "generated_tokens": reply.generated_tokens,
                         "request_sha256": reply.request_sha256, "reply": reply.text, "sources": source_ids});
    // 3. Parsing.
    let parsed = match lq.prompts {
        None => infer::parse_follow_up(&reply.text, inp.query),
        Some(set) => {
            out["prompt_set"] = json!({"id": set.id, "sha256": set.sha256});
            let (p, f) = super::prompts::parse_follow_up(&set.llmq, &reply.text, inp.query);
            out["call"]["fields"] = json!(f);
            p
        }
    };
    let q2 = match parsed {
        FollowUp::None => {
            out["q2"] = json!("none");
            return decided(out, "none");
        }
        FollowUp::Unparsed => {
            out["q2"] = json!("unparsed");
            return decided(out, "unparsed");
        }
        FollowUp::Query(q) => q,
    };
    out["q2"] = json!(q2);
    // 4. The second retrieval: plain, same k.
    let second = match (lq.retrieve)(&q2) {
        Ok(r) => r,
        Err(e) => {
            out["error"] = json!(e);
            return decided(out, "q2_error");
        }
    };
    out["q2_confidence"] = json!(second.confidence);
    if second.confidence == Confidence::None {
        return decided(out, "q2_none");
    }
    // 5. Candidates: q2's hits, in q2's order, not returned and not a near duplicate of a returned hit.
    let store = inp.store;
    let ret = Returned::of(store, hits, qn);
    let mut cands: Vec<(usize, u64, Option<f32>)> = vec![]; // (q2 rank, chunk id, r2)
    let mut skipped: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, h) in second.hits.iter().enumerate() {
        if cands.len() >= N_I {
            break;
        }
        if ret.ids.contains(&h.chunk_id) {
            *skipped.entry("returned").or_default() += 1;
            continue;
        }
        let Some(row) = store.row_of(h.chunk_id) else {
            *skipped.entry("not_live").or_default() += 1;
            continue;
        };
        if ret.near_dup(row) {
            *skipped.entry("near_duplicate").or_default() += 1;
            continue;
        }
        cands.push((i, h.chunk_id, h.rerank_score));
    }
    out["skipped"] = json!(skipped);
    out["candidates"] =
        json!(cands.iter().map(|&(i, id, r2)| json!({"q2_rank": i + 1, "chunk_id": id, "r2": r2})).collect::<Vec<_>>());
    if cands.is_empty() {
        return decided(out, "no_new_hits");
    }
    // 6. Trial in q2's order: GQ4, the slot, GQ5.
    let qterms = query_term_set(inp);
    let mut seeds: Option<Vec<(usize, Vec<u32>)>> = None;
    let mut tried: Vec<Value> = vec![];
    let (mut past_floor, mut had_slot) = (false, false);
    for &(i, id, r2) in &cands {
        let r = r2.unwrap_or(f32::NEG_INFINITY);
        if r < floor {
            tried.push(json!({"chunk_id": id, "q2_rank": i + 1, "r2": r2, "reason": "below_floor"}));
            break;
        }
        past_floor = true;
        match place_ids(inp, hits, &[id], &ret.ids, &qterms, &mut seeds) {
            Err(partial) => {
                tried.push(json!({"chunk_id": id, "q2_rank": i + 1, "r2": r, "removed": removed_json(&partial), "reason": "no_slot"}))
            }
            Ok(mut p) => {
                had_slot = true;
                let l_ref = l_ref_of(&p);
                let pass = r >= l_ref + delta;
                tried.push(json!({"chunk_id": id, "q2_rank": i + 1, "r2": r, "removed": removed_json(&p.removed),
                                  "l_ref": bound_json(l_ref), "reason": if pass { "inserted" } else { "below_margin" }}));
                if pass {
                    let inserted = insert_hits(inp, rr, qn, r, conf, &mut p, |_| json!({"kind": "llmq", "query": q2, "logit2": r}));
                    out["tried"] = json!(tried);
                    out["l_ref"] = bound_json(l_ref);
                    out["removed"] = removed_json(&p.removed);
                    out["inserted"] = json!(inserted);
                    *hits = p.working;
                    return decided(out, "inserted");
                }
            }
        }
    }
    out["tried"] = json!(tried);
    let d = if !past_floor {
        "below_floor"
    } else if !had_slot {
        "no_slot"
    } else {
        "below_margin"
    };
    decided(out, d)
}
