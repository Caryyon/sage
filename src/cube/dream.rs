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
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::bridges::{self, BridgeMemory, Built, GroupRec, Key, KeyLex, Verdict};
use super::concepts::{ConceptIndex, EXTRACTOR_VERSION};
use super::correct::{self, Check, Detector, Record, Status};
use super::format::{self, Binding, CubeFile, CubeFileError, Tag, CDET, CUBE_FILE, CUBE_MAGIC, DREAMS_LOG};
use super::index::{self, IndexFile};
use super::params_hash;
use crate::embed::Embedder;
use crate::inference::InferenceEngine;
use crate::knowledge::lexical::LexicalIndex;
use crate::knowledge::vecmath::l2_normalize;
use crate::knowledge::{KnowledgeStore, WriteLock};

pub const BRDG: Tag = *b"BRDG";
pub const BKEM: Tag = *b"BKEM";
pub const BKLX: Tag = *b"BKLX";
pub const BGRP: Tag = *b"BGRP";
pub const CONT: Tag = *b"CONT";
/// The chunk ids the dream covered (for "new/removed since the last dream").
pub const SEEN: Tag = *b"SEEN";

/// Lines kept in `cube.dreams.jsonl`.
const DREAM_LOG_LINES: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CubeHeader {
    pub binding: Binding,
    pub dreams: u32,
    pub params_hash: u64,
    pub seed: u64,
    pub created_at: u64,
    pub updated_at: u64,
    pub extractor_version: u32,
    pub n_keys: u32,
    pub bridges_enabled: bool,
}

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
    Ok(Some(Cube {
        header: f.header,
        version: f.version,
        detector,
        bridges: BridgeMemory { keys, groups, emb, dim, lex },
        cont,
        seen,
        brdg_bytes,
        bytes: f.bytes,
    }))
}

fn loadavg() -> Value {
    let s = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let v: Vec<f64> = s.split_whitespace().take(3).filter_map(|x| x.parse().ok()).collect();
    if v.len() == 3 {
        json!(v)
    } else {
        Value::Null
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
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
    let digest = json!({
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
    append_log(home, &digest);
    drop(lock);
    Ok(digest)
}

/// Append one line to `cube.dreams.jsonl`, keeping the last 100.
fn append_log(home: &Path, v: &Value) {
    let p = home.join(DREAMS_LOG);
    let mut lines: Vec<String> = fs::read_to_string(&p).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    lines.push(v.to_string());
    if lines.len() > DREAM_LOG_LINES {
        lines.drain(..lines.len() - DREAM_LOG_LINES);
    }
    if let Ok(mut f) = fs::File::create(&p) {
        let _ = f.write_all((lines.join("\n") + "\n").as_bytes());
    }
}
