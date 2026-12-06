//! Corrections in the application layer (`[memory] corrections`: on by default, detector v4; see
//! `crate::corrections`).
//!
//! With corrections on:
//!
//! - `learn`, `remember` and `forget` keep `cube.index.bin` up to date inside the same write
//!   (under the store's write lock, after `knowledge.bin` is saved). A failure there never fails
//!   the write: it is a notice, and the next `learn` or `sage dream` catches up.
//! - `search` (and so `ask`, chat, MCP `search` and `recall`) applies the records: a newer passage
//!   that corrects a returned older one moves directly above it, and the older one carries
//!   `superseded_by`. Read-only commands never build or write the index.
//!
//! With corrections off (the default), `learn`, `remember` and `forget` do no corrections work
//! at all and `search` applies nothing: v0.7's plain path.
//!
//! Either way, `sage dream` ([`Sage::dream`]) brings the index up to date when it is missing or
//! behind (a store from before v0.8, or learned with corrections off), then runs the store-wide
//! supersession pass; with corrections off it reports what it found as candidates, which search
//! uses only once corrections are on. `status` says whether corrections are on and, when they
//! are, how many supersessions are recorded.
//!
//! Records and statement vectors belong to the embedder they were computed with, which both
//! files record (format 4). A file of another embedder (a store moved by an earlier SAGE's
//! `sage reindex`, or with corrections off) or of an unrecorded one (format 3) is out of date:
//! search uses none of its records, `status` says so, and `sage learn` (the index) and `sage
//! dream` (both files) rebuild it. With corrections on, `sage reindex` rebuilds the index inside
//! its own write, and runs a dream when there is an out-of-date `cube.bin`.

use std::sync::atomic::Ordering;
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use super::{embedder_error, AppError, Sage};
use crate::config::{CorrectionsApplication, CorrectionsDetector};
use crate::corrections::concepts::ConceptIndex;
use crate::corrections::dream::{self, IndexPhase};
use crate::corrections::format::{CubeFileError, CUBE_FILE, INDEX_FILE};
use crate::corrections::index;
use crate::corrections::params::detector_params_hash;
use crate::corrections::target::{apply_records_v3, Application};
use crate::corrections::update::{self, CorrectionsReport, Scope, UpdateError, LEARN_BACKLOG_LIMIT};
use crate::corrections::v3::SentVecs;
use crate::corrections::{apply_records, Detector, Record, Status};
use crate::knowledge::{KnowledgeStore, RetrievalResult};

/// `sage status`'s view of corrections (read-only: it reads the two files, never writes them).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CorrectionsStatus {
    /// `[memory] corrections` in config.toml.
    pub enabled: bool,
    /// Whether search applies corrections now: enabled, and the store has a concept index.
    pub active: bool,
    /// Supersessions recorded (live `Confirmed` records): newer passages search ranks above the
    /// older passages they update.
    pub supersessions: usize,
    /// Possible conflicts without a correction cue (live `Suspect` records). Never used.
    pub possible_conflicts: usize,
    /// Passages whose correction check hasn't run yet (`sage dream` checks them). Every passage
    /// when there is no index yet.
    pub unchecked: usize,
    /// Dreams run on this store, and when the last one ran (Unix seconds).
    pub dreams: u32,
    pub last_dream_at: Option<u64>,
    /// Sizes of `cube.index.bin` and `cube.bin`, when present.
    pub index_bytes: Option<u64>,
    pub dream_bytes: Option<u64>,
    /// The hash of the frozen parameters of the detector in use (CORR5's: `f19d411e95325ef6`).
    pub params_hash: String,
    /// The detector in use (`[memory] corrections_detector`: 2, CORR5, the default; 3, CORR6;
    /// or 4, CORR8), and how its records act on a search (`static`: every record, as v0.8;
    /// `query-aware`: the default of detectors v3 and v4).
    pub detector: u32,
    pub application: &'static str,
    /// A file that can't be read; search then runs without corrections until `sage dream`
    /// rebuilds it.
    pub problem: Option<String>,
    /// Why `cube.index.bin` is out of date, when it is: its records and statement vectors were
    /// found with another embedder than the store's (a store moved by an earlier SAGE's `sage
    /// reindex`, or with corrections off), or with one the file doesn't name (written before SAGE
    /// recorded it). Search uses none of them (`active` is false) until `sage dream` or the next
    /// `sage learn` rebuilds the index.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_date: Option<String>,
    /// The same for `cube.bin`: the last dream's records are unused until the next `sage dream`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dream_out_of_date: Option<String>,
}

impl Sage {
    /// `[memory] corrections` (default on, since amendment A8 passed its sealed test).
    pub fn corrections_enabled(&self) -> bool {
        self.config.memory.corrections
    }

    /// `[memory] corrections_detector`: detector v4 (CORR8, the default), v3 (CORR6) or v2
    /// (CORR5, v0.8's opt-in detector).
    pub fn corrections_detector(&self) -> Detector {
        match self.config.memory.corrections_detector {
            CorrectionsDetector::V2 => Detector::V2,
            CorrectionsDetector::V3 => Detector::V3,
            CorrectionsDetector::V4 => Detector::V4,
        }
    }

    /// How detector-v3 and -v4 records act on a search (`[memory] corrections_application`;
    /// query-aware unless `static`). Detector v2 always applies statically.
    pub fn corrections_application(&self) -> Application {
        match (self.corrections_detector(), self.config.memory.corrections_application) {
            (Detector::V3 | Detector::V4, Some(CorrectionsApplication::Static)) | (Detector::V1 | Detector::V2, _) => Application::Static,
            (Detector::V3 | Detector::V4, _) => Application::QueryAware,
        }
    }

    /// Whether a record belongs to the detector in use: detectors v3 and v4 use only their own
    /// records; detector v2 uses every record but v3's and v4's (as v0.8, which also read A3's
    /// research records).
    fn record_in_use(&self, r: &Record) -> bool {
        let d = self.corrections_detector();
        if d.is_slotted() {
            r.detector == d.version()
        } else {
            r.detector < 3
        }
    }

    /// After a write that saved `store` (the caller still holds the write lock): bring
    /// `cube.index.bin` up to date. Never fails the write: a problem is a notice.
    pub(super) fn update_corrections(&self, store: &KnowledgeStore, scope: Scope) -> Option<CorrectionsReport> {
        if !self.corrections_enabled() {
            return None;
        }
        let embedder = match scope {
            Scope::Forgot => None,
            _ if store.is_empty() => None,
            _ => match self.embedder(store.embedder_id()) {
                Ok(e) => Some(e),
                Err(e) => {
                    self.notice(&format!(
                        "warning: corrections were not checked ({e}); the next `sage learn` or `sage dream` checks them"
                    ));
                    return None;
                }
            },
        };
        match update::update_index_with(&self.home, store, embedder.as_deref(), scope, self.corrections_detector()) {
            Ok(r) => {
                if r.unchecked > 0 && matches!(scope, Scope::Learned { .. }) {
                    self.notice(&format!(
                        "note: {} earlier passage{} {} not been checked for corrections yet (more than {LEARN_BACKLOG_LIMIT} learned \
                         before corrections were on); `sage dream` checks them, offline",
                        r.unchecked,
                        if r.unchecked == 1 { "" } else { "s" },
                        if r.unchecked == 1 { "has" } else { "have" },
                    ));
                }
                Some(r)
            }
            Err(e) => {
                self.notice(&format!(
                    "warning: the corrections check failed ({e}); what was learned is saved, and the next `sage learn` or \
                     `sage dream` checks it again"
                ));
                None
            }
        }
    }

    /// Whether `cube.index.bin` exists and its records and statement vectors were found with
    /// another embedder than `store`'s, or with one it doesn't name (read-only; a file that can't
    /// be read is left to `sage dream`, as before).
    pub(super) fn corrections_index_out_of_date(&self, store: &KnowledgeStore) -> bool {
        matches!(index::read_index(&self.home, store), Ok(Some(f)) if !f.embedder_current(store))
    }

    /// Whether `cube.bin` exists and holds records of another embedder than `store`'s, or of one it
    /// doesn't name (read-only).
    pub(super) fn dream_file_out_of_date(&self, store: &KnowledgeStore) -> bool {
        matches!(dream::read_dream_file(&self.home, store), Ok(Some(f)) if !f.embedder_current(store))
    }

    /// Every supersession record of this store that the detector in use applies, the online ones
    /// (`cube.index.bin`) and the dream's (`cube.bin`), and the statement vectors stored with them
    /// (each file's `SVEC`, detector v3; none otherwise). Read-only. A file that can't be read is reported
    /// once and skipped. A file whose records were found with another embedder than the store's,
    /// or with one it doesn't name, is skipped too (`status` says it is out of date): its
    /// statement vectors can't be compared with this store's query vectors, even of the same
    /// dimension.
    pub(super) fn correction_state(&self, store: &KnowledgeStore) -> (Vec<Record>, Vec<SentVecs>) {
        let mut out = vec![];
        let mut vecs: Vec<SentVecs> = vec![];
        let mut problem: Option<CubeFileError> = None;
        match index::read_index(&self.home, store) {
            Ok(Some(f)) if f.embedder_current(store) => {
                out.extend(f.supp);
                vecs.push(f.svec);
            }
            Ok(_) => {}
            Err(e) => problem = Some(e),
        }
        match dream::read_dream_file(&self.home, store) {
            Ok(Some(f)) if f.embedder_current(store) => {
                out.extend(f.cont);
                vecs.push(f.svec);
            }
            Ok(_) => {}
            Err(e) => {
                problem.get_or_insert(e);
            }
        }
        if let Some(e) = problem {
            if !self.warned_corrections.swap(true, Ordering::Relaxed) {
                self.notice(&format!("warning: {e}; search runs without corrections from that file until then"));
            }
        }
        out.retain(|r| self.record_in_use(r));
        if !self.corrections_detector().is_slotted() {
            vecs.clear();
        }
        (out, vecs)
    }

    /// Apply this store's supersession records to a search result (see `crate::corrections::apply`;
    /// detector v3: `crate::corrections::target`, which reads the query's dense vector `qvec` as the
    /// search computed it, `None` for a lexical-only search).
    pub(super) fn apply_corrections(&self, store: &KnowledgeStore, result: &mut RetrievalResult, qvec: Option<&[f32]>) {
        if !self.corrections_enabled() || result.hits.is_empty() {
            return;
        }
        let (records, svec) = self.correction_state(store);
        if records.is_empty() {
            return;
        }
        if self.corrections_detector().is_slotted() {
            apply_records_v3(store, &records, &svec, result, qvec, self.corrections_application());
        } else {
            apply_records(store, &records, result);
        }
    }

    /// Whether a search needs the query's dense vector for the corrections step (detector v3 or
    /// v4, query-aware, corrections on).
    pub(super) fn corrections_need_query_vector(&self) -> bool {
        self.corrections_enabled()
            && self.corrections_detector().is_slotted()
            && self.corrections_application() == Application::QueryAware
    }

    /// Every record in this store's corrections files, of any detector, as `sage dream --list`
    /// prints them (read-only: reads `cube.index.bin` and `cube.bin`, writes nothing, takes no
    /// lock). A file that can't be read is an error.
    pub fn list_corrections(&self) -> Result<Value, AppError> {
        let Some(store) = self.store()? else { return Ok(json!({"records": [], "files": {}})) };
        let err = |e: CubeFileError| AppError::InvalidInput(e.to_string());
        let idx = index::read_index(&self.home, store).map_err(err)?;
        let cube = dream::read_dream_file(&self.home, store).map_err(err)?;
        let live = |r: &Record| store.row_of(r.old).is_some() && store.row_of(r.new).is_some();
        let mut records = vec![];
        for (file, recs) in [(INDEX_FILE, idx.as_ref().map(|f| &f.supp)), (CUBE_FILE, cube.as_ref().map(|f| &f.cont))] {
            for r in recs.into_iter().flatten() {
                let mut v = dream::record_json(store, r);
                v["file"] = json!(file);
                v["live"] = json!(live(r));
                records.push(v);
            }
        }
        let file = |detector: Option<Detector>, ph: Option<u64>, bytes: Option<u64>, extra: Value| {
            json!({"detector": detector.map(Detector::version), "params_hash": ph.map(|h| format!("{h:016x}")), "bytes": bytes, "extra": extra})
        };
        let mut files = json!({
            INDEX_FILE: file(idx.as_ref().map(|f| f.detector), idx.as_ref().map(|f| f.header.params_hash), idx.as_ref().map(|f| f.bytes),
                json!({"unchecked": idx.as_ref().map(|f| f.lag_rows(store).len()), "wseq": idx.as_ref().map(|f| f.wseq.clone()),
                       "statement_vectors": idx.as_ref().map(|f| f.svec.len())})),
            CUBE_FILE: file(cube.as_ref().map(|f| f.detector), cube.as_ref().map(|f| f.header.params_hash), cube.as_ref().map(|f| f.bytes),
                json!({"dreams": cube.as_ref().map(|f| f.header.dreams), "statement_vectors": cube.as_ref().map(|f| f.svec.len())})),
        });
        // The embedder each file's records were found with (null: not recorded), and why search
        // doesn't use them when it isn't the store's.
        files[INDEX_FILE]["embedder"] = json!(idx.as_ref().and_then(|f| f.embedder.as_ref()).map(|e| &e.id));
        files[INDEX_FILE]["out_of_date"] = json!(idx.as_ref().and_then(|f| f.out_of_date(store)));
        files[CUBE_FILE]["embedder"] = json!(cube.as_ref().and_then(|f| f.embedder.as_ref()).map(|e| &e.id));
        files[CUBE_FILE]["out_of_date"] = json!(cube.as_ref().and_then(|f| f.out_of_date(store)));
        Ok(json!({
            "detector_in_use": self.corrections_detector().version(),
            "application": self.corrections_application().as_str(),
            "enabled": self.corrections_enabled(),
            "files": files,
            "records": records,
        }))
    }

    /// Corrections in `sage status`. Reads `cube.index.bin` and `cube.bin`; writes nothing.
    pub fn corrections_status(&self) -> CorrectionsStatus {
        let size = |n: &str| std::fs::metadata(self.home.join(n)).map(|m| m.len()).ok();
        let mut st = CorrectionsStatus {
            enabled: self.corrections_enabled(),
            active: false,
            supersessions: 0,
            possible_conflicts: 0,
            unchecked: 0,
            dreams: 0,
            last_dream_at: None,
            index_bytes: size(INDEX_FILE),
            dream_bytes: size(CUBE_FILE),
            params_hash: format!("{:016x}", detector_params_hash(self.corrections_detector())),
            detector: self.corrections_detector().version(),
            application: self.corrections_application().as_str(),
            problem: None,
            out_of_date: None,
            dream_out_of_date: None,
        };
        let Ok(Some(store)) = self.store() else { return st };
        let mut records: Vec<Record> = vec![];
        match index::read_index(&self.home, store) {
            Ok(Some(f)) => match f.out_of_date(store) {
                None => {
                    st.unchecked = f.lag_rows(store).len();
                    st.active = st.enabled;
                    records.extend(f.supp);
                }
                Some(why) => {
                    st.unchecked = store.len();
                    st.out_of_date = Some(why);
                }
            },
            Ok(None) => st.unchecked = store.len(),
            Err(e) => {
                st.unchecked = store.len();
                st.problem = Some(e.to_string());
            }
        }
        match dream::read_dream_file(&self.home, store) {
            Ok(Some(f)) => {
                st.dreams = f.header.dreams;
                st.last_dream_at = Some(f.header.updated_at);
                match f.out_of_date(store) {
                    None => records.extend(f.cont),
                    Some(why) => st.dream_out_of_date = Some(why),
                }
            }
            Ok(None) => {}
            Err(e) => {
                st.problem.get_or_insert(e.to_string());
            }
        }
        let live = |r: &&Record| store.row_of(r.old).is_some() && store.row_of(r.new).is_some() && self.record_in_use(r);
        let live: Vec<&Record> = records.iter().filter(live).collect();
        st.supersessions = live.iter().filter(|r| r.status == Status::Confirmed).count();
        st.possible_conflicts = live.len() - st.supersessions;
        st
    }

    /// `sage dream`: offline consolidation (`crate::corrections::dream`). Brings the concept index
    /// up to date when it is missing, behind the store or has unchecked passages (under the
    /// store's write lock, never writing `knowledge.bin`), then runs the store-wide supersession
    /// pass and writes `cube.bin` and the digest. Deterministic and idempotent. With nothing
    /// learned there is nothing to do.
    ///
    /// It does the same work and writes the same files whether `[memory] corrections` is on or
    /// off. Off (the default), the digest reports what it found as candidates and says that search
    /// doesn't use them until corrections are on (`corrections.enabled` is `false` in the JSON);
    /// search itself is unchanged.
    pub fn dream(&mut self) -> Result<Value, AppError> {
        let started = Instant::now();
        let config = self.home.join("config.toml");
        let applies = if self.corrections_enabled() { dream::Applies::Yes } else { dream::Applies::No { config: &config } };
        let empty = |n: usize| {
            json!({"dream": null, "store": {"chunks": 0, "sources": n}, "digest": ["Nothing learned yet: nothing to dream about."]})
        };
        // D1: rebuild the concept index and compare it with the persisted one.
        let t_index = Instant::now();
        let (reason, equal, rebuilt) = {
            let Some(store) = self.store()? else { return Ok(empty(0)) };
            if store.is_empty() {
                return Ok(empty(store.sources().len()));
            }
            let prev = update::previous_index(&self.home, store).map_err(|e| AppError::InvalidInput(e.to_string()))?;
            let rebuilt = ConceptIndex::build(store);
            let (reason, equal) = dream::index_needs_update_for(prev.as_ref(), store, &rebuilt, self.corrections_detector());
            // `previous_index` reads a damaged or foreign file as no file: say which it was.
            let reason = if prev.is_none() && self.home.join(INDEX_FILE).exists() { Some("unreadable") } else { reason };
            (reason, equal, rebuilt)
        };
        let mut phase = IndexPhase { equal, ..IndexPhase::default() };
        if let Some(reason) = reason {
            // Bring the index up to date under the store's write lock, on the store as it is now.
            let (lock, loaded) = self.begin_write()?;
            let Some(loaded) = loaded else {
                drop(lock);
                return Ok(empty(0));
            };
            let embedder = self.embedder(loaded.store.embedder_id())?;
            let r = update::update_index_with(&self.home, &loaded.store, Some(embedder.as_ref()), Scope::All, self.corrections_detector())
                .map_err(|e| match e {
                UpdateError::Embed(error) => embedder_error(loaded.store.embedder_id(), error),
                other => AppError::InvalidInput(other.to_string()),
            });
            self.store = std::sync::OnceLock::from(Ok(Some(loaded)));
            drop(lock);
            let r = r?;
            phase.updated = true;
            phase.reason = Some(reason);
            phase.checked = r.checked;
            phase.unchecked = r.unchecked;
        }
        phase.ms = t_index.elapsed().as_millis() as u64;
        let store = self.store()?.expect("the store was read above");
        let idx_file = index::read_index(&self.home, store).map_err(|e| AppError::InvalidInput(e.to_string()))?;
        let wseq: Vec<(u64, u64)> = idx_file.as_ref().map(|f| f.wseq.clone()).unwrap_or_default();
        let supp: Vec<Record> = idx_file.map(|f| f.supp).unwrap_or_default();
        let idx = if phase.updated { ConceptIndex::build(store) } else { rebuilt };
        let embedder = self.embedder(store.embedder_id())?;
        let detector = self.corrections_detector();
        dream::dream_with(&self.home, store, &idx, &supp, embedder.as_ref(), &phase, started, applies, detector, &wseq).map_err(|e| match e {
            dream::DreamError::Embed(m) => embedder_error(store.embedder_id(), crate::embed::EmbedError::Failed(m)),
            other => AppError::InvalidInput(other.to_string()),
        })
    }
}

/// A date as `2026-11-30` (local time), as `sage sources` shows learning dates.
pub fn learned_date(secs: u64) -> String {
    jiff::Timestamp::from_second(secs as i64).ok()
        .map(|d| d.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "?".into())
}

/// `s`, whitespace collapsed, cut to at most `max` characters at a word end, in quotes.
fn quoted(s: &str, max: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return format!("“{s}”");
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > max / 2 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("“{}…”", cut.trim_end())
}

/// The human line for a superseded hit (search, ask, chat), when the passage that supersedes it
/// is among the same results: which one it is, when it was learned, and its sentence, e.g.
/// `newer information in [1] Console port, learned 2026-11-30, updates this: “Console access is
/// now on port 7643.”`. The older passage is still shown; this only says which statement
/// changed. `None` for a hit nothing supersedes, and for one whose newer passage the search
/// didn't return: a supersession marks a whole passage, so the changed statement may have
/// nothing to do with the question, and a wrong supersession (see the README's caveats) would
/// otherwise be shown out of context. JSON still carries `superseded_by` (with `rank` null).
pub fn superseded_note(result: &RetrievalResult, i: usize) -> Option<String> {
    let s = result.hits.get(i)?.superseded_by.as_ref()?;
    let n = crate::corrections::apply::newer_rank(result, i)?;
    let title = if s.title.trim().is_empty() { s.source.as_str() } else { s.title.trim() };
    Some(format!(
        "newer information in [{n}] {title}, learned {}, updates this: {}",
        learned_date(s.learned_at),
        quoted(&s.statement, 140)
    ))
}

/// [`superseded_note`] for a cited passage of an answer (ask, chat), when the newer passage was
/// retrieved too: numbered as a citation when the answer cites it, else named by title
/// ("retrieved, not cited").
pub fn cited_superseded_note(answer: &crate::answer::Answer, retrieval: &RetrievalResult, chunk_id: u64) -> Option<String> {
    let h = retrieval.hits.iter().find(|h| h.chunk_id == chunk_id)?;
    let s = h.superseded_by.as_ref()?;
    if !retrieval.hits.iter().any(|x| x.chunk_id == s.chunk_id) {
        return None;
    }
    let title = if s.title.trim().is_empty() { s.source.as_str() } else { s.title.trim() };
    let place = match answer.citations.iter().find(|c| c.chunk_id == s.chunk_id) {
        Some(c) => format!("[{}] {title}", c.n),
        None => format!("{title} (retrieved, not cited)"),
    };
    Some(format!(
        "newer information in {place}, learned {}, updates this: {}",
        learned_date(s.learned_at),
        quoted(&s.statement, 140)
    ))
}

/// `"superseded_by"` of a hit in `sage search --json` and `ask --json`: the newer passage
/// (`chunk_id`, `source`, `title`, `learned_at` in Unix seconds), its 1-based `rank` when it is
/// returned too (else `null`), its sentence that states the change (`statement`) and the hit's
/// sentence it updates (`updates`).
pub fn superseded_json(result: &RetrievalResult, i: usize) -> Option<Value> {
    let s = result.hits.get(i)?.superseded_by.as_ref()?;
    Some(json!({
        "chunk_id": s.chunk_id,
        "source": s.source,
        "title": s.title,
        "learned_at": s.learned_at,
        "rank": crate::corrections::apply::newer_rank(result, i),
        "statement": s.statement,
        "updates": s.updates,
    }))
}

#[cfg(test)]
mod tests;
