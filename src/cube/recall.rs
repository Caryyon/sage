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
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

use regex::Regex;
use serde_json::{json, Value};

use super::bridges::{key_text, BridgeMemory, Key};
use super::concepts::ConceptIndex;
use super::correct::{Record, Status};
use super::text::{jaccard, term_set};
use crate::embed::Reranker;
use crate::knowledge::calibration::{Calibration, Thresholds};
use crate::knowledge::lexical::LexicalIndex;
use crate::knowledge::vecmath::dot;
use crate::knowledge::{Confidence, Hit, KnowledgeStore, RetrievalResult, RetrieveOptions};

/// Seeds for `slot()` (§6.2): the top 3 hits with logit ≥ the calibrated `low` boundary.
pub const N_SEEDS: usize = 3;
pub const L_SEED: f32 = -1.6;
/// GB2–GB5.
pub const N_JUDGED: usize = 4;
pub const FLOOR: f32 = -1.6;
pub const DELTA_B: f32 = 0.5;
/// K13's single tightening step (registered in A3).
pub const TIGHT_FLOOR: f32 = 0.0;
pub const TIGHT_DELTA_B: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    Corr,
    Bridge,
    BridgeCorr,
}

impl Arm {
    pub fn as_str(self) -> &'static str {
        match self {
            Arm::Corr => "corr",
            Arm::Bridge => "bridge",
            Arm::BridgeCorr => "bridge-corr",
        }
    }
    pub fn corrections(self) -> bool {
        matches!(self, Arm::Corr | Arm::BridgeCorr)
    }
    pub fn bridges(self) -> bool {
        matches!(self, Arm::Bridge | Arm::BridgeCorr)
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

/// Confirmed records in application order (new chunk's `learned_at`, then its id).
pub fn confirmed(records: &[Record]) -> Vec<&Record> {
    let mut v: Vec<&Record> = records.iter().filter(|r| r.status == Status::Confirmed).collect();
    v.sort_by_key(|r| (r.new_learned_at, r.new, r.old));
    v
}

/// Run the arm on a plain result.
pub fn recall(inp: &Inputs, plain: RetrievalResult, opts: &CubeOptions) -> Recalled {
    let t0 = Instant::now();
    let conf = plain.confidence;
    let mut hits: Vec<(Hit, HitCube)> = plain.hits.iter().cloned().map(|h| (h, HitCube::default())).collect();
    let mut info = json!({"arm": opts.arm.as_str(), "gate": opts.gate.as_str()});
    let store = inp.store;
    let live = |id: u64| store.row_of(id).is_some();
    let conf_records: Vec<&Record> = confirmed(inp.records).into_iter().filter(|r| live(r.old) && live(r.new)).collect();

    // 1. Corrections (§18.3): only with corrections on and confidence other than `none`.
    if opts.arm.corrections() {
        let mut applied = vec![];
        let mut superseded = vec![];
        if conf != Confidence::None {
            for (h, c) in hits.iter_mut() {
                if let Some(r) = conf_records.iter().find(|r| r.old == h.chunk_id) {
                    c.superseded_by = Some(r.new);
                    superseded.push(json!({"chunk_id": h.chunk_id, "by": r.new}));
                }
            }
            for r in &conf_records {
                let po = hits.iter().position(|(h, _)| h.chunk_id == r.old);
                let pn = hits.iter().position(|(h, _)| h.chunk_id == r.new);
                if let (Some(po), Some(pn)) = (po, pn) {
                    if pn > po {
                        let x = hits.remove(pn);
                        hits.insert(po, x);
                        applied.push(json!({"old": r.old, "new": r.new, "from_rank": pn + 1, "to_rank": po + 1}));
                    }
                }
            }
        }
        info["corrections"] = json!({
            "records": conf_records.len(),
            "applied": applied,
            "superseded": superseded,
        });
    }

    // 2. Bridges (§18.6).
    if opts.arm.bridges() {
        let superseded_ids: HashSet<u64> =
            if opts.arm.corrections() { conf_records.iter().map(|r| r.old).collect() } else { HashSet::new() };
        let b = bridge_step(inp, &mut hits, conf, opts, &superseded_ids);
        info["bridge"] = b.0;
        info["associations"] = b.1;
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
    let store = inp.store;
    let missing: Vec<u64> = [key.a.chunk_id, key.b.chunk_id].into_iter().filter(|id| !returned.contains(id)).collect();
    let present: Option<u64> = [key.a.chunk_id, key.b.chunk_id].into_iter().find(|id| returned.contains(id));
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
    let store = inp.store;
    let key = &mem.keys[bkey as usize];
    let group = &mem.groups[key.group as usize];
    let level = rerank_thresholds(rr).level(r).min(conf);
    let lex = inp.lexical.score(&inp.lexical.query_terms(inp.query));
    let mut inserted = vec![];
    for &id in &p.missing {
        let Some(row) = store.row_of(id) else { continue };
        let c = &store.chunks()[row];
        let above = p.working.last().map(|(h, _)| h.score).unwrap_or(1.0);
        let partner = if id == key.a.chunk_id { key.b.chunk_id } else { key.a.chunk_id };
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
        };
        let via = json!({"kind": "bridge", "key": bkey, "concept": group.display, "partner": partner, "key_logit": r});
        p.working.push((hit, HitCube { via: Some(via), superseded_by: None }));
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
