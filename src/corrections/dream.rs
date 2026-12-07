//! `sage dream`, the product's offline consolidation, and `cube.bin`, the file it writes.
//!
//! A dream (the research dream of design §18.4 without its bridge phase):
//!
//! - **D0**: snapshot the store and read `cube.index.bin` and the previous `cube.bin`;
//! - **D1**: rebuild the concept index and check the persisted one against it (I11). When the
//!   index is missing, behind the store, or has chunks whose online supersession check hasn't
//!   run (a store learned before the index existed, or with corrections off), the caller brings
//!   it up to date first ([`super::update`], under the store's write lock);
//! - **D9**: the store-wide supersession pass through the concept route (A5's D9 with detector v2:
//!   pairs of chunks of different sources that share a non-HUB concept with stored cosine ≥ 0.75;
//!   pairs that already have an online record are skipped);
//! - **D11**: save `cube.bin` and write the digest.
//!
//! It is offline (no network, no LLM; only the store's own embedder, on D9's sentence passages),
//! deterministic (no randomness: the same store gives the same records, byte for byte) and
//! idempotent (a second dream with nothing new finds the same records). It never writes
//! `knowledge.bin`; besides `cube.index.bin` (when it was behind) it writes only `cube.bin`,
//! `cube.bin.lock` and `cube.dreams.jsonl`.
//!
//! A dream does the same work, and writes the same files, whether `[memory] corrections` is on
//! or off ([`Applies`]); only its report differs. With corrections off (`[memory] corrections =
//! false`; on is the default), what it finds are *candidates*: search doesn't use them until
//! corrections are turned on.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::concepts::{ConceptIndex, EXTRACTOR_VERSION};
use super::correct::{self, Check, Detector, Origin, Record, Status};
use super::format::{self, Binding, CorrEmbedder, CubeFile, CubeFileError, Tag, CDET, CUBE_FILE, CUBE_MAGIC, DREAMS_LOG};
use super::index::{IndexFile, SVEC};
use super::params::{detector_params_hash, product_params_hash};
use super::v3::{self, SentVecs};
use crate::embed::Embedder;
use crate::knowledge::{KnowledgeStore, WriteLock};

/// The dream's supersession records (D9).
pub const CONT: Tag = *b"CONT";
/// The chunk ids the dream covered (for "new/removed since the last dream").
pub const SEEN: Tag = *b"SEEN";

/// Lines kept in `cube.dreams.jsonl`.
pub const DREAM_LOG_LINES: usize = 100;

/// `cube.bin`'s header (shared with the research build, whose dreams add bridge sections).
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

/// What the product reads of `cube.bin`: the header, the dream's records and what it covered.
/// Research sections (bridges) are skipped.
pub struct DreamFile {
    pub header: CubeHeader,
    pub version: u32,
    /// The detector of the dream that wrote it (`CDET`, else v1).
    pub detector: Detector,
    pub cont: Vec<Record>,
    pub seen: Vec<u64>,
    /// `SVEC` (detector v3): statement vectors of the dream's `Confirmed` records.
    pub svec: SentVecs,
    /// The embedder the dream's records and statement vectors were computed with (`None`:
    /// unknown, a format-3 file; see [`format::built_with`]).
    pub embedder: Option<CorrEmbedder>,
    pub bytes: u64,
}

impl DreamFile {
    /// Why the dream's records can't be used with `store`'s embedder (`None`: they were found
    /// with it). Search uses none of an out-of-date file's records; the next dream replaces them.
    pub fn out_of_date(&self, store: &KnowledgeStore) -> Option<String> {
        format::embedder_mismatch(self.embedder.as_ref(), store)
    }

    /// Whether the dream's records and statement vectors were computed with `store`'s embedder.
    pub fn embedder_current(&self, store: &KnowledgeStore) -> bool {
        self.out_of_date(store).is_none()
    }
}

/// Read `cube.bin` (`Ok(None)`: no dream yet). A file for another store is an error.
pub fn read_dream_file(home: &Path, store: &KnowledgeStore) -> Result<Option<DreamFile>, CubeFileError> {
    let path = home.join(CUBE_FILE);
    let Some(f): Option<CubeFile<CubeHeader>> = format::read_file(&path, CUBE_MAGIC)? else { return Ok(None) };
    if f.header.binding.store_created_at != store.header().created_at {
        return Err(CubeFileError::Foreign { path });
    }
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
    let svec: SentVecs = match f.section(&SVEC) {
        Some(b) => format::dec(&path, "SVEC", b)?,
        None => SentVecs::default(),
    };
    let embedder = format::built_with(&path, &f, &f.header.binding)?;
    Ok(Some(DreamFile { header: f.header, version: f.version, detector, cont, seen, svec, embedder, bytes: f.bytes }))
}

/// The 1, 5 and 15-minute load average (`null` where `/proc/loadavg` isn't there).
pub fn loadavg() -> Value {
    let s = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let v: Vec<f64> = s.split_whitespace().take(3).filter_map(|x| x.parse().ok()).collect();
    if v.len() == 3 {
        json!(v)
    } else {
        Value::Null
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Append one line to `cube.dreams.jsonl`, keeping the last [`DREAM_LOG_LINES`].
pub fn append_log(home: &Path, v: &Value) {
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

/// The last dream's digest from `cube.dreams.jsonl`, if any.
pub fn last_digest(home: &Path) -> Option<Value> {
    fs::read_to_string(home.join(DREAMS_LOG))
        .ok()
        .and_then(|t| t.lines().rev().find(|l| !l.trim().is_empty()).and_then(|l| serde_json::from_str(l).ok()))
}

#[derive(Debug)]
pub enum DreamError {
    File(CubeFileError),
    Locked(String),
    Embed(String),
    Other(String),
}

impl std::fmt::Display for DreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DreamError::File(e) => write!(f, "{e}"),
            DreamError::Locked(p) => write!(f, "another sage dream is running (lock {p})"),
            DreamError::Embed(e) => write!(f, "{e}"),
            DreamError::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DreamError {}

impl From<CubeFileError> for DreamError {
    fn from(e: CubeFileError) -> Self {
        DreamError::File(e)
    }
}

/// Whether search uses what a dream finds (`[memory] corrections`). The dream's work and files
/// are the same either way; only the report differs.
#[derive(Clone, Copy, Debug)]
pub enum Applies<'a> {
    /// Corrections on: search ranks each newer passage above the one it updates.
    Yes,
    /// Corrections off (`[memory] corrections = false`): the findings are candidates, reported but not
    /// used by search. `config` is the file whose `[memory] corrections = true` turns them on.
    No { config: &'a Path },
}

/// What D1 found and did, for the digest (the caller runs the index update).
#[derive(Clone, Debug, Default)]
pub struct IndexPhase {
    /// I11: the persisted concept index equals a rebuild (`None`: there was no current index to
    /// compare).
    pub equal: Option<bool>,
    /// `cube.index.bin` was (re)written by this dream, and why.
    pub updated: bool,
    pub reason: Option<&'static str>,
    /// Chunks whose online check ran in this dream, and those still unchecked.
    pub checked: usize,
    pub unchecked: usize,
    pub ms: u64,
}

/// D1's check: whether `cube.index.bin` needs an update before D9, and why. `None`: it is
/// current (its records found with the store's embedder, covers exactly the store's chunks,
/// every chunk checked, and equal to a rebuild, whose result is returned in `equal`).
pub fn index_needs_update(prev: Option<&IndexFile>, store: &KnowledgeStore, rebuilt: &ConceptIndex) -> (Option<&'static str>, Option<bool>) {
    index_needs_update_for(prev, store, rebuilt, Detector::V2)
}

/// [`index_needs_update`] for the detector the store's corrections run (`[memory]
/// corrections_detector`): an index written by another detector needs an update.
pub fn index_needs_update_for(
    prev: Option<&IndexFile>,
    store: &KnowledgeStore,
    rebuilt: &ConceptIndex,
    detector: Detector,
) -> (Option<&'static str>, Option<bool>) {
    let Some(f) = prev else { return (Some("missing"), None) };
    if detector.is_slotted() && f.detector != detector {
        // Detectors v3 and v4 check a store whose index another detector wrote again from the
        // start.
        return (Some("another detector"), None);
    }
    if !f.embedder_current(store) {
        // Records and statement vectors of another embedder (or of one the file doesn't name):
        // the store is checked again from the start with its own.
        return (Some(if f.embedder.is_some() { "another embedder" } else { "embedder not recorded" }), None);
    }
    if !f.lag_rows(store).is_empty() {
        return (Some("unchecked chunks"), None);
    }
    if f.detector != detector {
        // A research build's detector-v1 index: the product's records are detector v2's.
        return (Some("another detector"), None);
    }
    match f.index(store) {
        None => (Some("behind the store"), None),
        Some(Err(_)) => (Some("damaged"), None),
        Some(Ok(persisted)) => {
            let equal = &persisted == rebuilt;
            (if equal { None } else { Some("differs from a rebuild") }, Some(equal))
        }
    }
}

/// D9 and D11 over `store`, whose `cube.index.bin` is current (`idx` is its concept index and
/// `supp` its records). Writes `cube.bin` under `cube.bin.lock` and appends the digest to
/// `cube.dreams.jsonl`. Returns the digest object. `applies` changes only the report (the
/// digest's wording and `corrections.enabled`), never the work or the files.
#[allow(clippy::too_many_arguments)]
pub fn dream(
    home: &Path,
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    supp: &[Record],
    embedder: &dyn Embedder,
    index_phase: &IndexPhase,
    started: Instant,
    applies: Applies<'_>,
) -> Result<Value, DreamError> {
    dream_with(home, store, idx, supp, embedder, index_phase, started, applies, Detector::V2, &[])
}

/// [`dream`] with the detector the store's corrections run: v2 (CORR5, unchanged), or v3 (CORR6)
/// or v4 (CORR8): D9 with [`v3::dream_pass`], ordered by the write sequence `wseq` of
/// `cube.index.bin`; the statement vectors of its `Confirmed` records go to `SVEC`, and the
/// store's embedder, which computed them, to `CEMB`; format 4. `embedder` must be the store's.
#[allow(clippy::too_many_arguments)]
pub fn dream_with(
    home: &Path,
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    supp: &[Record],
    embedder: &dyn Embedder,
    index_phase: &IndexPhase,
    started: Instant,
    applies: Applies<'_>,
    detector: Detector,
    wseq: &[(u64, u64)],
) -> Result<Value, DreamError> {
    if embedder.id() != store.embedder_id() || embedder.dim() != store.dim() {
        return Err(DreamError::Embed(format!(
            "the dream runs with the store's embedder {} ({}-dim), not {} ({}-dim)",
            store.embedder_id(),
            store.dim(),
            embedder.id(),
            embedder.dim()
        )));
    }
    let load_avg = loadavg();
    let cube_path = home.join(CUBE_FILE);
    let lock = match WriteLock::try_acquire(&cube_path) {
        Ok(l) => l,
        Err(crate::knowledge::StoreError::Locked { lock_path }) => return Err(DreamError::Locked(lock_path.display().to_string())),
        Err(e) => return Err(DreamError::Other(e.to_string())),
    };
    let t_load = Instant::now();
    // A damaged or foreign cube.bin is derived state: the dream replaces it.
    let prev = match read_dream_file(home, store) {
        Ok(p) => p,
        Err(e @ CubeFileError::Newer { .. }) => return Err(e.into()),
        Err(_) => None,
    };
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
    let load_ms = t_load.elapsed().as_millis() as u64;

    // D9: supersessions through the concept route; pairs with an online record are not repeated.
    let t_corr = Instant::now();
    let known: HashSet<(u64, u64)> = supp.iter().map(|r| (r.old, r.new)).collect();
    let embed_err = |e: crate::embed::EmbedError| DreamError::Embed(format!("could not embed the sentences the supersession pass compares: {e}"));
    let (cont, sentences_embedded, svec) = if detector.is_slotted() {
        let out = v3::dream_pass(store, idx, wseq, &known, detector, embedder).map_err(embed_err)?;
        (out.records, out.sentences_embedded, Some(out.svec))
    } else {
        let (cont, n) = correct::dream_pass(store, idx, &known, Check::V2(embedder)).map_err(embed_err)?;
        (cont, n, None)
    };
    let corr_ms = t_corr.elapsed().as_millis() as u64;

    // D11: save.
    let t_save = Instant::now();
    let version = correct::records_file_version(detector, &cont);
    let mut sections: Vec<(Tag, Vec<u8>)> = vec![
        (CONT, correct::encode_records(&cont, version)),
        (SEEN, format::enc(&seen_now)),
        (CDET, format::enc(&detector.version())),
    ];
    if let Some(sv) = &svec {
        sections.push((SVEC, format::enc(sv)));
    }
    if version > format::FORMAT_V3 {
        sections.push(format::embedder_section(store));
    }
    let now = now_secs();
    let dreams = prev.as_ref().map(|p| p.header.dreams).unwrap_or(0) + 1;
    let ph = if detector.is_slotted() { detector_params_hash(detector) } else { product_params_hash() };
    let header = CubeHeader {
        binding: Binding::of(store),
        dreams,
        params_hash: ph,
        seed: store.header().created_at,
        created_at: prev.as_ref().map(|p| p.header.created_at).unwrap_or(now),
        updated_at: now,
        extractor_version: EXTRACTOR_VERSION,
        n_keys: 0,
        bridges_enabled: false,
    };
    let bytes = format::encode_file(CUBE_MAGIC, version, &header, &sections);
    let cube_bytes = format::save_atomic(&cube_path, &bytes)?;
    let save_ms = t_save.elapsed().as_millis() as u64;

    // Digest.
    let live = |r: &&Record| store.row_of(r.old).is_some() && store.row_of(r.new).is_some();
    let all: Vec<&Record> = supp.iter().chain(cont.iter()).filter(live).collect();
    let confirmed = all.iter().filter(|r| r.status == Status::Confirmed).count();
    let suspect = all.len() - confirmed;
    let prev_cont: BTreeSet<(u64, u64)> = prev.as_ref().map(|p| p.cont.iter().map(|r| (r.old, r.new)).collect()).unwrap_or_default();
    let new_since_last = cont.iter().filter(|r| !prev_cont.contains(&(r.old, r.new))).count();
    let found_confirmed = cont.iter().filter(|r| r.status == Status::Confirmed).count();
    let secs = started.elapsed().as_secs_f64();
    let records: Vec<Value> = all.iter().map(|r| record_json(store, r)).collect();
    let lines =
        digest_lines(store, dreams, secs, new_since, idx, index_phase, &all, confirmed, suspect, found_confirmed, applies);
    let digest = json!({
        "dream": dreams,
        "seconds": secs,
        "load_avg": load_avg,
        "offline": true,
        "timings_ms": {
            "index": index_phase.ms,
            "load": load_ms,
            "corrections": corr_ms,
            "save": save_ms,
            "total": started.elapsed().as_millis() as u64,
        },
        "store": {"chunks": store.len(), "sources": store.sources().len(), "new_since_last": new_since, "removed_since_last": removed_since},
        "index": {
            "extractor_version": EXTRACTOR_VERSION,
            "concepts": idx.concepts.len(),
            "check": {"equal": index_phase.equal},
            "updated": index_phase.updated,
            "reason": index_phase.reason,
            "checked": index_phase.checked,
            "unchecked": index_phase.unchecked,
        },
        "corrections": {
            "enabled": matches!(applies, Applies::Yes),
            "confirmed": confirmed,
            "suspect": suspect,
            "online": supp.iter().filter(live).count(),
            "found_by_dream": cont.len(),
            "new_since_last": new_since_last,
            "detector": detector.version(),
            "sentences_embedded": sentences_embedded,
            "records": records,
        },
        "cube_bytes": cube_bytes,
        "params_hash": format!("{ph:016x}"),
        "digest": lines,
    });
    append_log(home, &without_records(&digest));
    drop(lock);
    Ok(digest)
}

/// The digest as logged: without the record list (the files hold the records).
fn without_records(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(c) = v.get_mut("corrections").and_then(Value::as_object_mut) {
        c.remove("records");
    }
    v
}

/// One record for the digest and `--json`: both chunks with their sources and titles, the two
/// sentences, the value type, the cue and where it was, the cosine, and where the record came
/// from (`online`: found when learning; `dream`: found by a dream).
pub fn record_json(store: &KnowledgeStore, r: &Record) -> Value {
    let side = |id: u64, span: (u32, u32)| -> Value {
        match store.chunk(id) {
            Some(c) => json!({
                "chunk_id": id,
                "source": c.source,
                "title": store.source_title(&c.source).unwrap_or_default(),
                "learned_at": store.source(&c.source).map(|s| s.learned_at),
                "sentence": c.text.get(span.0 as usize..(span.0 + span.1) as usize).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")),
                "span": [span.0, span.1],
            }),
            None => json!({"chunk_id": id}),
        }
    };
    let mut v = json!({
        "status": r.status,
        "origin": r.origin,
        "detector": r.detector,
        "vtype": r.vtype.as_str(),
        "old": side(r.old, r.old_span),
        "new": side(r.new, r.new_span),
        "concept": r.concept,
        "cue": r.cue,
        "cue_pos": r.cue_pos,
        "cosine": r.cosine,
    });
    if r.detector >= 3 {
        // Detectors v3 and v4: the write of the newer chunk and every slot (the fields above are
        // the first slot's).
        let sentence = |id: u64, (a, n): (u32, u32)| -> Option<String> {
            store.chunk(id).and_then(|c| c.text.get(a as usize..(a + n) as usize)).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        };
        let slots: Vec<Value> = r
            .slots
            .iter()
            .map(|sl| {
                json!({
                    "vtype": sl.vtype.as_str(),
                    "old_value": sl.old_value,
                    "new_value": sl.new_value,
                    "old_sentence": sentence(r.old, sl.old_span),
                    "new_sentence": sentence(r.new, sl.new_span),
                    "old_span": [sl.old_span.0, sl.old_span.1],
                    "new_span": [sl.new_span.0, sl.new_span.1],
                    "shared": sl.shared,
                    "cosine": sl.cosine,
                    "cue": sl.cue,
                    "cue_pos": sl.cue_pos,
                    "explicit_old": sl.explicit_old,
                    "old_window": sl.old_window,
                    "rival_windows": sl.rival_windows,
                    "single_statement": sl.single_statement,
                })
            })
            .collect();
        v["new_write"] = json!(r.new_write);
        v["slots"] = json!(slots);
    }
    v
}

fn quote(s: &str, max: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        format!("“{s}”")
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("“{}…”", cut.trim_end())
    }
}

/// A date as `2026-11-30` (local time, as `sage sources` shows learning dates).
pub fn day(secs: u64) -> String {
    jiff::Timestamp::from_second(secs as i64).ok()
        .map(|d| d.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "?".into())
}

#[allow(clippy::too_many_arguments)]
fn digest_lines(
    store: &KnowledgeStore,
    dreams: u32,
    secs: f64,
    new_since: usize,
    idx: &ConceptIndex,
    ip: &IndexPhase,
    all: &[&Record],
    confirmed: usize,
    suspect: usize,
    found_confirmed: usize,
    applies: Applies<'_>,
) -> Vec<String> {
    let mut lines = vec![];
    let sources = store.sources().len();
    lines.push(format!(
        "Dream {dreams}: {secs:.1} s over {} passage{} from {sources} source{} ({new_since} new since the last dream).",
        store.len(),
        if store.len() == 1 { "" } else { "s" },
        if sources == 1 { "" } else { "s" },
    ));
    let index_line = match (ip.updated, ip.reason) {
        (true, Some(reason)) => format!(
            "Concept index: rebuilt ({reason}; {} concepts); checked {} passage{} for corrections now{}.",
            idx.concepts.len(),
            ip.checked,
            if ip.checked == 1 { "" } else { "s" },
            if ip.unchecked > 0 { format!(", {} still unchecked", ip.unchecked) } else { String::new() }
        ),
        _ => format!("Concept index: up to date ({} concepts; every passage checked for corrections).", idx.concepts.len()),
    };
    lines.push(index_line);
    let off = match applies {
        Applies::Yes => None,
        Applies::No { config } => Some(config),
    };
    let found_now = if found_confirmed > 0 { format!(" ({found_confirmed} found by this dream)") } else { String::new() };
    if confirmed == 0 {
        lines.push(match off {
            None => "Corrections: no newer passage updates an older one.".to_string(),
            Some(_) => "SAGE noticed no place where newer information may update older information.".to_string(),
        });
    } else {
        lines.push(match off {
            None => format!(
                "Corrections: {confirmed} newer passage{} {} an older one{found_now}; search ranks {} above the passage it updates and marks the older one.",
                if confirmed == 1 { "" } else { "s" },
                if confirmed == 1 { "updates" } else { "each update" },
                if confirmed == 1 { "it" } else { "each" },
            ),
            Some(_) => format!(
                "SAGE noticed {confirmed} place{} where newer information may update older information{found_now}:",
                if confirmed == 1 { "" } else { "s" },
            ),
        });
        let mut conf: Vec<&&Record> = all.iter().filter(|r| r.status == Status::Confirmed).collect();
        conf.sort_by_key(|r| std::cmp::Reverse((r.new_learned_at, r.new, r.old)));
        let title = |id: u64| store.chunk(id).and_then(|c| store.source_title(&c.source)).map_or_else(|| "?".to_string(), |t| t.into_owned());
        let learned = |id: u64| store.chunk(id).and_then(|c| store.source(&c.source)).map(|s| day(s.learned_at)).unwrap_or_default();
        let sentence = |id: u64, (a, n): (u32, u32)| -> String {
            store.chunk(id).and_then(|c| c.text.get(a as usize..(a + n) as usize)).unwrap_or("").to_string()
        };
        // Off: a candidate "may update" the older passage, which said ("earlier: …") rather than "was".
        let (verb, was) = if off.is_some() { ("may update", "earlier:") } else { ("updates", "was") };
        for r in conf.iter().take(10) {
            lines.push(format!(
                "  - {} (learned {}) {verb} {}: {} ({was} {})",
                title(r.new),
                learned(r.new),
                title(r.old),
                quote(&sentence(r.new, r.new_span), 100),
                quote(&sentence(r.old, r.old_span), 80),
            ));
        }
        if conf.len() > 10 {
            lines.push(format!("  … and {} more (`sage dream --json` lists them all).", conf.len() - 10));
        }
    }
    if suspect > 0 {
        lines.push(format!(
            "{suspect} possible conflict{} without a correction cue (\"now\", \"changed to\", …) {} not used: two values that may both be true.",
            if suspect == 1 { "" } else { "s" },
            if suspect == 1 { "is" } else { "are" },
        ));
    }
    if let Some(config) = off {
        lines.push(format!(
            "Corrections are off: {} search until you set [memory] corrections = true in {}.",
            match confirmed {
                0 => "what a dream notices doesn't affect",
                1 => "this candidate doesn't affect",
                _ => "these candidates don't affect",
            },
            config.display()
        ));
    }
    lines
}

/// Origin of a record, for display.
pub fn origin_str(o: Origin) -> &'static str {
    match o {
        Origin::Online => "online",
        Origin::Dream => "dream",
    }
}
