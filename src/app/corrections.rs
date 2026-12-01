//! Corrections in the application layer (`[memory] corrections`: experimental, default off; see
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

use std::sync::atomic::Ordering;
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use super::{embedder_error, AppError, Sage};
use crate::corrections::concepts::ConceptIndex;
use crate::corrections::dream::{self, IndexPhase};
use crate::corrections::format::{CubeFileError, CUBE_FILE, INDEX_FILE};
use crate::corrections::index;
use crate::corrections::update::{self, CorrectionsReport, Scope, UpdateError, LEARN_BACKLOG_LIMIT};
use crate::corrections::{apply_records, product_params_hash, Record, Status};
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
    /// The hash of the frozen parameters (CORR5's: `f19d411e95325ef6`).
    pub params_hash: String,
    /// A file that can't be read; search then runs without corrections until `sage dream`
    /// rebuilds it.
    pub problem: Option<String>,
}

impl Sage {
    /// `[memory] corrections` (default off: the feature is experimental, opt-in).
    pub fn corrections_enabled(&self) -> bool {
        self.config.memory.corrections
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
        match update::update_index(&self.home, store, embedder.as_deref(), scope) {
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

    /// Every supersession record of this store: the online ones (`cube.index.bin`) and the
    /// dream's (`cube.bin`). Read-only. A file that can't be read is reported once and skipped.
    pub(super) fn correction_records(&self, store: &KnowledgeStore) -> Vec<Record> {
        let mut out = vec![];
        let mut problem: Option<CubeFileError> = None;
        match index::read_index(&self.home, store) {
            Ok(Some(f)) => out.extend(f.supp),
            Ok(None) => {}
            Err(e) => problem = Some(e),
        }
        match dream::read_dream_file(&self.home, store) {
            Ok(Some(f)) => out.extend(f.cont),
            Ok(None) => {}
            Err(e) => {
                problem.get_or_insert(e);
            }
        }
        if let Some(e) = problem {
            if !self.warned_corrections.swap(true, Ordering::Relaxed) {
                self.notice(&format!("warning: {e}; search runs without corrections from that file until then"));
            }
        }
        out
    }

    /// Apply this store's supersession records to a search result (see `crate::corrections::apply`).
    pub(super) fn apply_corrections(&self, store: &KnowledgeStore, result: &mut RetrievalResult) {
        if !self.corrections_enabled() || result.hits.is_empty() {
            return;
        }
        let records = self.correction_records(store);
        if !records.is_empty() {
            apply_records(store, &records, result);
        }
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
            params_hash: format!("{:016x}", product_params_hash()),
            problem: None,
        };
        let Ok(Some(store)) = self.store() else { return st };
        let mut records: Vec<Record> = vec![];
        match index::read_index(&self.home, store) {
            Ok(Some(f)) => {
                st.unchecked = f.lag_rows(store).len();
                st.active = st.enabled;
                records.extend(f.supp);
            }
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
                records.extend(f.cont);
            }
            Ok(None) => {}
            Err(e) => {
                st.problem.get_or_insert(e.to_string());
            }
        }
        let live = |r: &&Record| store.row_of(r.old).is_some() && store.row_of(r.new).is_some();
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
            let (reason, equal) = dream::index_needs_update(prev.as_ref(), store, &rebuilt);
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
            let r = update::update_index(&self.home, &loaded.store, Some(embedder.as_ref()), Scope::All).map_err(|e| match e {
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
        let supp: Vec<Record> = idx_file.map(|f| f.supp).unwrap_or_default();
        let idx = if phase.updated { ConceptIndex::build(store) } else { rebuilt };
        let embedder = self.embedder(store.embedder_id())?;
        dream::dream(&self.home, store, &idx, &supp, embedder.as_ref(), &phase, started, applies).map_err(|e| match e {
            dream::DreamError::Embed(m) => embedder_error(store.embedder_id(), crate::embed::EmbedError::Failed(m)),
            other => AppError::InvalidInput(other.to_string()),
        })
    }
}

/// A date as `2026-11-30` (local time), as `sage sources` shows learning dates.
pub fn learned_date(secs: u64) -> String {
    chrono::DateTime::from_timestamp(secs as i64, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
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
