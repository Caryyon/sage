//! The A3 dream (`sage dream`, §18.4): D0 lock, snapshot and binding; D1 fast-layer rebuild and
//! check; DB bridges; D9 the store-wide supersession pass (concept route); D11 save and digest.
//! With `--cube-corr a5`, D9 runs A5's detector v2 (§20.3, V4) and also embeds its sentence
//! passages; bridge construction is unchanged.
//!
//! Offline (no network; an LLM only with `--llm`), deterministic (no randomness; keys embedded
//! in fixed batches of 32 in key order) and idempotent (the bridge set is a function of the
//! store, not of earlier dreams). It never takes the store's write lock and writes only
//! `cube.bin`, `cube.bin.lock` and `cube.dreams.jsonl`.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::time::Instant;

use serde_json::{json, Value};

use super::bridges::{self, BridgeMemory, Built, GroupRec, Key, KeyLex, Verdict};
use super::concepts::{ConceptIndex, EXTRACTOR_VERSION};
use super::correct::{self, Check, Detector, Record, Status};
use super::format::{self, Binding, CubeFile, CubeFileError, Tag, CDET, CUBE_FILE, CUBE_MAGIC};
use super::index::{self, IndexFile};
use super::infer::{self, DiInputs, Inference, InferenceMemory, PairCache, IFEM, IFLX, INFR, IPRS};
use super::llm::A7Llm;
use super::params_hash;
use crate::embed::{Embedder, Reranker};
use crate::inference::InferenceEngine;
use crate::knowledge::lexical::LexicalIndex;
use crate::knowledge::vecmath::l2_normalize;
use crate::knowledge::{KnowledgeStore, WriteLock};

pub const BRDG: Tag = *b"BRDG";
pub const BKEM: Tag = *b"BKEM";
pub const BKLX: Tag = *b"BKLX";
pub const BGRP: Tag = *b"BGRP";
// `cube.bin`'s header, the dream's records and what it covered are the product's
// (`crate::corrections::dream`); the research dream adds the bridge sections.
pub use crate::corrections::dream::{CubeHeader, CONT, SEEN};
use crate::corrections::dream::{append_log, loadavg, now_secs};

#[derive(Clone, Debug)]
pub struct DreamOptions {
    /// `--no-bridges` turns DB off (the NULL arm).
    pub bridges: bool,
    /// `--llm --bridge-verify llm`: the exploratory LLM arm.
    pub llm_verify: bool,
    pub llm: bool,
    pub llm_calls: usize,
    pub seed: Option<u64>,
    pub budget_secs: Option<f64>,
    /// D9's corrections detector: v1 (A3) or v2 (`--cube-corr a5`).
    pub detector: Detector,
    /// `--infer` (A7 §A7.3): dream phase DI, through the LLM that `--llm` allows.
    pub infer: bool,
    /// False with `--infer-no-store`: DI makes every call and stores nothing (A7's NULL arm).
    pub infer_store: bool,
    /// N_P, generation calls per dream: A7's 800 ([`infer::GEN_BUDGET`]); smaller only in tests.
    pub infer_budget: usize,
}

impl Default for DreamOptions {
    fn default() -> Self {
        DreamOptions {
            bridges: true,
            llm_verify: false,
            llm: false,
            llm_calls: 20,
            seed: None,
            budget_secs: None,
            detector: Detector::V1,
            infer: false,
            infer_store: true,
            infer_budget: infer::GEN_BUDGET,
        }
    }
}

#[derive(Debug)]
pub enum DreamError {
    File(CubeFileError),
    Locked(String),
    Embed(String),
    Llm(String),
    Other(String),
}

impl std::fmt::Display for DreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DreamError::File(e) => write!(f, "{e}"),
            DreamError::Locked(p) => write!(f, "another sage dream is running (lock {p})"),
            DreamError::Embed(e) => write!(f, "could not embed the bridge keys: {e}"),
            DreamError::Llm(e) => write!(f, "{e}"),
            DreamError::Other(e) => write!(f, "{e}"),
        }
    }
}

impl From<CubeFileError> for DreamError {
    fn from(e: CubeFileError) -> Self {
        DreamError::File(e)
    }
}

/// `cube.bin`, decoded.
pub struct Cube {
    pub header: CubeHeader,
    /// The format version (1: A3's records; 2: detector-v2 records) and the detector of the dream
    /// that wrote it (`CDET`, else v1).
    pub version: u32,
    pub detector: Detector,
    pub bridges: BridgeMemory,
    pub cont: Vec<Record>,
    pub seen: Vec<u64>,
    pub brdg_bytes: Vec<u8>,
    pub bytes: u64,
    /// A7's inference memories (`INFR`, `IFEM`, `IFLX`; empty without them) and pair cache (`IPRS`).
    pub inferences: InferenceMemory,
    pub pair_cache: Option<PairCache>,
}

/// What an A7 dream (`--infer`) calls: the LLM, and the store's reranker for the diagnostics.
pub struct A7Dream<'a> {
    pub llm: &'a dyn A7Llm,
    pub reranker: Option<&'a dyn Reranker>,
    /// A9: the prompt set (`--infer-prompts`); `None` is A7's prompts.
    pub prompts: Option<&'a super::prompts::PromptSet>,
}

/// Read `cube.bin` from `home` (`Ok(None)`: no dream yet). A file for another store is an error.
pub fn load_cube(home: &Path, store: &KnowledgeStore) -> Result<Option<Cube>, CubeFileError> {
    let path = home.join(CUBE_FILE);
    let Some(f): Option<CubeFile<CubeHeader>> = format::read_file(&path, CUBE_MAGIC)? else { return Ok(None) };
    if f.header.binding.store_created_at != store.header().created_at {
        return Err(CubeFileError::Foreign { path });
    }
    let empty: &[u8] = &[];
    let keys: Vec<Key> = match f.section(&BRDG) {
        Some(b) => format::dec(&path, "BRDG", b)?,
        None => vec![],
    };
    let groups: Vec<GroupRec> = match f.section(&BGRP) {
        Some(b) => format::dec(&path, "BGRP", b)?,
        None => vec![],
    };
    let lex: KeyLex = match f.section(&BKLX) {
        Some(b) => format::dec(&path, "BKLX", b)?,
        None => KeyLex::default(),
    };
    let emb = format::bytes_to_f32s(&path, f.section(&BKEM).unwrap_or(empty))?;
    let cont: Vec<Record> = match f.section(&CONT) {
        Some(b) => correct::decode_records(&path, "CONT", b, f.version)?,
        None => vec![],
    };
    let detector = match f.section(&CDET) {
        Some(b) => {
            let v: u32 = format::dec(&path, "CDET", b)?;
            Detector::from_version(v).ok_or_else(|| CubeFileError::Corrupt { path: path.clone(), reason: format!("detector {v}") })?
        }
        None => Detector::V1,
    };
    let seen: Vec<u64> = match f.section(&SEEN) {
        Some(b) => format::dec(&path, "SEEN", b)?,
        None => vec![],
    };
    let dim = f.header.binding.dim as usize;
    if emb.len() != keys.len() * dim || lex.key_len.len() != keys.len() || keys.iter().any(|k| k.group as usize >= groups.len()) {
        return Err(CubeFileError::Corrupt { path, reason: "bridge sections disagree".into() });
    }
    let brdg_bytes = f.section(&BRDG).map(<[u8]>::to_vec).unwrap_or_default();
    let mems: Vec<Inference> = match f.section(&INFR) {
        Some(b) => format::dec(&path, "INFR", b)?,
        None => vec![],
    };
    let ilex: KeyLex = match f.section(&IFLX) {
        Some(b) => format::dec(&path, "IFLX", b)?,
        None => KeyLex::default(),
    };
    let iemb = format::bytes_to_f32s(&path, f.section(&IFEM).unwrap_or(empty))?;
    let pair_cache: Option<PairCache> = match f.section(&IPRS) {
        Some(b) => Some(format::dec(&path, "IPRS", b)?),
        None => None,
    };
    let inferences = InferenceMemory { mems, emb: iemb, dim, lex: ilex };
    if !inferences.consistent() {
        return Err(CubeFileError::Corrupt { path, reason: "inference sections disagree".into() });
    }
    Ok(Some(Cube {
        header: f.header,
        version: f.version,
        detector,
        bridges: BridgeMemory { keys, groups, emb, dim, lex },
        cont,
        seen,
        brdg_bytes,
        bytes: f.bytes,
        inferences,
        pair_cache,
    }))
}

/// Parse the exploratory arm's answer: YES/NO first, then quoted words from each passage.
pub fn parse_verdict(answer: &str, a: &str, b: &str) -> Verdict {
    let t = answer.trim_start_matches(|c: char| !c.is_alphanumeric());
    let first: String = t.chars().take_while(|c| c.is_alphabetic()).collect::<String>().to_uppercase();
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    match first.as_str() {
        "NO" => Verdict::Reject,
        "YES" => {
            let mut quotes = vec![];
            let mut cur: Option<String> = None;
            for c in answer.chars() {
                let open = matches!(c, '"' | '“' | '”');
                match (&mut cur, open) {
                    (None, true) => cur = Some(String::new()),
                    (Some(q), true) => {
                        if !q.trim().is_empty() {
                            quotes.push(q.clone());
                        }
                        cur = None;
                    }
                    (Some(q), false) => q.push(c),
                    (None, false) => {}
                }
            }
            let (na, nb) = (norm(a), norm(b));
            let in_a = quotes.iter().any(|q| na.contains(&norm(q)));
            let in_b = quotes.iter().any(|q| nb.contains(&norm(q)));
            if quotes.len() >= 2 && in_a && in_b {
                Verdict::Accept
            } else {
                Verdict::Reject
            }
        }
        _ => Verdict::Unparsed,
    }
}

/// Run one dream over `store` in `home`. Returns the digest object (also appended to
/// `cube.dreams.jsonl`).
pub fn dream(
    home: &Path,
    store: &KnowledgeStore,
    embedder: &dyn Embedder,
    llm: Option<&dyn InferenceEngine>,
    opts: &DreamOptions,
) -> Result<Value, DreamError> {
    dream_with(home, store, embedder, llm, None, opts)
}

/// [`dream`] with A7's LLM (needed with `--infer`; DI runs after DB and before D9).
pub fn dream_with(
    home: &Path,
    store: &KnowledgeStore,
    embedder: &dyn Embedder,
    llm: Option<&dyn InferenceEngine>,
    a7: Option<A7Dream>,
    opts: &DreamOptions,
) -> Result<Value, DreamError> {
    if opts.infer && a7.is_none() {
        return Err(DreamError::Llm("--infer needs an LLM: none is configured or reachable ([llm] in config.toml)".into()));
    }
    let t_all = Instant::now();
    let load_avg = loadavg();
    let mut timings = serde_json::Map::new();
    let mut lap = Instant::now();
    let tick = |name: &str, lap: &mut Instant, timings: &mut serde_json::Map<String, Value>| {
        timings.insert(name.to_string(), json!(lap.elapsed().as_millis() as u64));
        *lap = Instant::now();
    };
    // D0: lock (fail fast), snapshot, binding.
    let cube_path = home.join(CUBE_FILE);
    let lock = match WriteLock::try_acquire(&cube_path) {
        Ok(l) => l,
        Err(crate::knowledge::StoreError::Locked { lock_path }) => return Err(DreamError::Locked(lock_path.display().to_string())),
        Err(e) => return Err(DreamError::Other(e.to_string())),
    };
    let prev = load_cube(home, store)?;
    let idx_file: Option<IndexFile> = index::read_index(home, store)?;
    let binding = Binding::of(store);
    let lex = LexicalIndex::build(store);
    let mut seen_now: Vec<u64> = store.chunks().iter().map(|c| c.id).collect();
    seen_now.sort_unstable();
    let (new_since, removed_since) = match &prev {
        Some(p) => {
            let a: HashSet<u64> = p.seen.iter().copied().collect();
            let b: HashSet<u64> = seen_now.iter().copied().collect();
            (b.difference(&a).count(), a.difference(&b).count())
        }
        None => (seen_now.len(), 0),
    };
    tick("load", &mut lap, &mut timings);
    // D1: rebuild the fast layer and check the persisted one (I11).
    let idx = ConceptIndex::build(store);
    let index_equal: Value = match &idx_file {
        None => Value::Null,
        Some(f) => match f.index(store) {
            Some(Ok(persisted)) => json!(persisted == idx),
            Some(Err(e)) => return Err(e.into()),
            // Behind the store: reconciliation is a rebuild, which is what was just built.
            None => json!(true),
        },
    };
    tick("index", &mut lap, &mut timings);
    // DB: bridges.
    let mut llm_obj = Value::Null;
    let built: Built = if opts.bridges {
        if opts.llm_verify {
            let engine = llm.ok_or_else(|| DreamError::Llm("no LLM is reachable ([llm] in config.toml): the LLM arm isn't run".into()))?;
            let mut f = |_: &Key, a: &str, b: &str, display: &str| -> Verdict {
                let prompt = format!(
                    "Passage A: {a}\nPassage B: {b}\nDo both passages refer to the same {display} (the same person, place, \
                     organisation or thing)? Answer YES or NO, then quote the words in each passage that show it."
                );
                match engine.generate(&prompt, 200) {
                    Ok(ans) => parse_verdict(&ans, a, b),
                    Err(_) => Verdict::Unreachable,
                }
            };
            let b = bridges::build(store, &idx, &lex, Some((&mut f, opts.llm_calls)));
            llm_obj = json!({"calls": b.stats.llm_calls, "accepted": b.stats.llm_accepted, "rejected": b.stats.llm_rejected,
                             "unparsed": b.stats.llm_unparsed, "unreachable": b.stats.llm_unreachable,
                             "budget_bound": b.stats.llm_budget_bound});
            b
        } else {
            bridges::build(store, &idx, &lex, None)
        }
    } else {
        Built { keys: vec![], groups: vec![], texts: vec![], stats: Default::default() }
    };
    // `groups` and `select` are one pass in `bridges::build`; its time is reported under
    // `select`, and `groups` is the eligibility count's share (0 here).
    timings.insert("groups".into(), json!(0));
    tick("select", &mut lap, &mut timings);
    // Embed the keys: document side, batches of 32 in key order.
    let dim = store.dim();
    let mut emb: Vec<f32> = Vec::with_capacity(built.keys.len() * dim);
    let mut stopped_early = false;
    let mut n_embedded = 0usize;
    for batch in built.texts.chunks(bridges::EMBED_BATCH) {
        if let Some(limit) = opts.budget_secs {
            if t_all.elapsed().as_secs_f64() > limit {
                stopped_early = true;
                break;
            }
        }
        let refs: Vec<&str> = batch.iter().map(String::as_str).collect();
        let vs = embedder.embed_documents(&refs).map_err(|e| DreamError::Embed(e.to_string()))?;
        for mut v in vs {
            if v.len() != dim {
                return Err(DreamError::Embed(format!("embedding has {} dimensions, the store {dim}", v.len())));
            }
            l2_normalize(&mut v);
            emb.extend_from_slice(&v);
        }
        n_embedded += batch.len();
    }
    let mut keys = built.keys;
    let mut texts = built.texts;
    keys.truncate(n_embedded);
    texts.truncate(n_embedded);
    tick("embed", &mut lap, &mut timings);
    let klex = bridges::key_lexicon(&texts);
    tick("lexical", &mut lap, &mut timings);
    // DI (A7 §A7.3): inference memories. An LLM or embedding error stops the dream; nothing is saved.
    let di = match (&a7, opts.infer) {
        (Some(a7), true) => {
            let out = infer::run_di(&DiInputs {
                store,
                idx: &idx,
                embedder,
                reranker: a7.reranker,
                llm: a7.llm,
                prev_memory: prev.as_ref().map(|p| &p.inferences),
                prev_cache: prev.as_ref().and_then(|p| p.pair_cache.as_ref()),
                base_hash: params_hash(super::recall::Gate::Registered, opts.detector),
                store_memories: opts.infer_store,
                budget: opts.infer_budget,
                prompts: a7.prompts,
            })
            .map_err(DreamError::Llm)?;
            tick("infer", &mut lap, &mut timings);
            Some(out)
        }
        _ => None,
    };
    // D9: supersessions through the concept route; records already in SUPP are not repeated.
    let supp: Vec<Record> = idx_file.as_ref().map(|f| f.supp.clone()).unwrap_or_default();
    let known: HashSet<(u64, u64)> = supp.iter().map(|r| (r.old, r.new)).collect();
    let check = match opts.detector {
        Detector::V1 => Check::V1,
        Detector::V2 => Check::V2(embedder),
    };
    let (cont, sentences_embedded) =
        correct::dream_pass(store, &idx, &known, check).map_err(|e| DreamError::Other(format!("could not embed D9's sentence passages: {e}")))?;
    tick("corrections", &mut lap, &mut timings);
    // D11: save.
    let brdg = format::enc(&keys);
    let set_hash = format::checksum(&brdg);
    let groups = built.groups;
    let version = correct::records_file_version(opts.detector, &cont);
    let mut sections: Vec<(Tag, Vec<u8>)> = vec![
        (BRDG, brdg.clone()),
        (BKEM, format::f32s_to_bytes(&emb)),
        (BKLX, format::enc(&klex)),
        (BGRP, format::enc(&groups)),
        (CONT, correct::encode_records(&cont, version)),
        (SEEN, format::enc(&seen_now)),
    ];
    if version >= format::FORMAT_VERSION {
        sections.push((CDET, format::enc(&opts.detector.version())));
    }
    if let (Some(d), true) = (&di, opts.infer_store) {
        sections.push((INFR, format::enc(&d.memories)));
        sections.push((IFEM, format::f32s_to_bytes(&d.emb)));
        sections.push((IFLX, format::enc(&d.lex)));
        sections.push((IPRS, format::enc(&d.cache)));
    }
    let now = now_secs();
    let dreams = prev.as_ref().map(|p| p.header.dreams).unwrap_or(0) + 1;
    let seed = opts.seed.unwrap_or(store.header().created_at);
    let ph = params_hash(super::recall::Gate::Registered, opts.detector);
    let header = CubeHeader {
        binding,
        dreams,
        params_hash: ph,
        seed,
        created_at: prev.as_ref().map(|p| p.header.created_at).unwrap_or(now),
        updated_at: now,
        extractor_version: EXTRACTOR_VERSION,
        n_keys: keys.len() as u32,
        bridges_enabled: opts.bridges,
    };
    let bytes = format::encode_file(CUBE_MAGIC, version, &header, &sections);
    let cube_bytes = format::save_atomic(&cube_path, &bytes)?;
    tick("save", &mut lap, &mut timings);
    timings.insert("total".into(), json!(t_all.elapsed().as_millis() as u64));

    // Digest.
    let pair = |k: &Key| (k.a, k.b);
    let prev_pairs: BTreeSet<_> = prev.as_ref().map(|p| p.bridges.keys.iter().map(pair).collect()).unwrap_or_default();
    let cur_pairs: BTreeSet<_> = keys.iter().map(pair).collect();
    let prev_cont: BTreeSet<(u64, u64)> = prev.as_ref().map(|p| p.cont.iter().map(|r| (r.old, r.new)).collect()).unwrap_or_default();
    let st = &built.stats;
    let mut by_kind = serde_json::Map::new();
    for k in ["phrase", "name", "identifier", "acronym"] {
        by_kind.insert(k.into(), json!(st.by_kind.get(k).copied().unwrap_or(0)));
    }
    let mut excluded = serde_json::Map::new();
    for k in ["single_source", "idf", "hub", "stop", "ambiguous", "generic", "number", "not_name_like"] {
        excluded.insert(k.into(), json!(st.excluded.get(k).copied().unwrap_or(0)));
    }
    let all_records: Vec<&Record> = supp.iter().chain(cont.iter()).filter(|r| store.row_of(r.old).is_some() && store.row_of(r.new).is_some()).collect();
    let confirmed = all_records.iter().filter(|r| r.status == Status::Confirmed).count();
    let suspect = all_records.len() - confirmed;
    let sources = store.sources().len();
    let mut lines = vec![];
    let secs = t_all.elapsed().as_secs_f64();
    lines.push(format!("Dream {dreams}: {secs:.1} s over {} memories ({new_since} new since the last dream).", store.len()));
    if opts.bridges {
        let example = keys.first().map(|k| {
            let g = &groups[k.group as usize];
            let title = |id: u64| store.chunk(id).and_then(|c| store.source_title(&c.source)).unwrap_or("?").to_string();
            format!(", e.g. \"{}\": {} ↔ {}", g.display, title(k.a.chunk_id), title(k.b.chunk_id))
        });
        lines.push(format!(
            "Linked {} sentence pairs across documents through {} shared names{}.",
            keys.len(),
            groups.len(),
            example.unwrap_or_default()
        ));
    } else {
        lines.push("Bridges are off (--no-bridges).".to_string());
    }
    lines.push(format!("Corrections: {confirmed} confirmed, {suspect} to review."));
    if stopped_early {
        lines.push("Stopped early: --budget-secs bound (an eval run where this happens is invalid).".into());
    }
    if let Some(d) = &di {
        let g = &d.digest;
        lines.push(format!(
            "Inferred {} statement{} from {} pairs of passages ({} LLM calls, {} cached pairs{}){}.",
            g["memories"]["kept"],
            if g["memories"]["kept"] == json!(1) { "" } else { "s" },
            g["calls"]["pairs_read"],
            g["calls"]["total"],
            g["calls"]["cached_pairs"],
            if g["budget"]["bound"] == json!(true) { format!("; {} pairs left for the next dream", g["budget"]["pairs_left"]) } else { String::new() },
            if opts.infer_store { "" } else { "; nothing stored (--infer-no-store)" },
        ));
    }
    let mut digest = json!({
        "dream": dreams,
        "seconds": secs,
        "load_avg": load_avg,
        "offline": !opts.llm,
        "seed": seed,
        "timings_ms": Value::Object(timings),
        "store": {"chunks": store.len(), "sources": sources, "new_since_last": new_since, "removed_since_last": removed_since},
        "extractor": {"version": EXTRACTOR_VERSION, "concepts": idx.concepts.len(), "shouted_lines": idx.shouted_lines,
                      "index_check": {"equal": index_equal}},
        "bridges": {
            "enabled": opts.bridges,
            "verify": if opts.llm_verify { "llm" } else { "none" },
            "groups": {"eligible": st.eligible, "used": groups.len(), "excluded": Value::Object(excluded)},
            "mentions": st.mentions,
            "sentences_selected": st.sentences_selected,
            "candidate_pairs": st.candidate_pairs,
            "near_duplicate_pairs": st.near_duplicate_pairs,
            "capped_per_group": st.capped_per_group,
            "duplicate_across_groups": st.duplicate_across_groups,
            "capped_total": st.capped_total,
            "made": keys.len(),
            "new": cur_pairs.difference(&prev_pairs).count(),
            "removed": prev_pairs.difference(&cur_pairs).count(),
            "by_kind": Value::Object(by_kind),
            "set_hash": format!("{set_hash:016x}"),
            "llm": llm_obj,
        },
        "corrections": {
            "confirmed": confirmed,
            "suspect": suspect,
            "online": supp.iter().filter(|r| store.row_of(r.old).is_some() && store.row_of(r.new).is_some()).count(),
            "found_by_dream": cont.len(),
            "new_since_last": cont.iter().filter(|r| !prev_cont.contains(&(r.old, r.new))).count(),
            "detector": opts.detector.version(),
            "sentences_embedded": sentences_embedded,
        },
        "budget": {"max_bridges": bridges::MAX_KEYS, "per_group": bridges::KEYS_PER_GROUP,
                   "llm_calls": if opts.llm_verify { Some(opts.llm_calls) } else { None }, "stopped_early": stopped_early},
        "cube_bytes": cube_bytes,
        "params_hash": format!("{ph:016x}"),
        "digest": lines,
    });
    if let Some(d) = di {
        digest["inference"] = d.digest;
        let mut log = String::new();
        for l in &d.log {
            log.push_str(&l.to_string());
            log.push('\n');
        }
        // Diagnostic and derived: a failure to write it is a warning, not a failed dream.
        if let Err(e) = format::save_atomic(&home.join(infer::INFER_LOG), log.as_bytes()) {
            eprintln!("warning: could not write {}: {e}", infer::INFER_LOG);
        }
    }
    append_log(home, &digest);
    drop(lock);
    Ok(digest)
}
