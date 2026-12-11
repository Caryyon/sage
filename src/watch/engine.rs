//! One pass of the watcher, and `sage watch once` / `sage watch run` (WATCH_SPEC §1.4, §1.5,
//! §3, §4, §5).
//!
//! A pass: read the store's view (source → content hash); resolve and walk every scanned root;
//! decide per file (unchanged by the cache and the store's hash, without reading; settling;
//! read once, hash, parse); find deletions (confirmed after `settle`), ignored sources and
//! moves; check due URLs; then prepare (chunk + embed) outside the write lock and commit in
//! batches of at most 200 files or 15 s of work, each batch one commit under the write lock
//! after a refresh and a re-read of `watches.toml`. `state.json` is written after each commit
//! and at the end of the pass.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::defs::{self, Kind, OnDelete, WatchDef, WatchFile};
use super::fetch::{Failure, Fetched, Http, RobotsFetch};
use super::ignore::Rules;
use super::robots::{self, Rule};
use super::scan::{self, Meta, Walk};
use super::state::{FileEntry, HttpState, Problem, RobotsEntry, State, WatchStatus};
use super::{lock_message, now_secs, RunLock, WatchError, WatchPaths};
use crate::app::{AppError, ChangeOutcome, PreparedDoc, Sage, StoreChange};
use crate::ingest::{self, IngestError};
use crate::knowledge::Document;

/// Default `[watch] settle`.
const SETTLE_DEFAULT: Duration = Duration::from_secs(2);
/// Files per commit, and the work (reading, embedding) per commit, at most (§3.9).
const BATCH_FILES: usize = 200;
const BATCH_TIME: Duration = Duration::from_secs(15);
/// `once` waits at most this long for files to settle (§1.5).
const ONCE_SETTLE_BUDGET: Duration = Duration::from_secs(30);
/// robots.txt is cached this long (§4.2).
const ROBOTS_TTL: u64 = 24 * 3600;
/// Backoff and `Retry-After` never push a check further than this (§4.6).
const MAX_BACKOFF: u64 = 7 * 86_400;
/// A URL whose new version couldn't be committed (the store's lock, an embedder failure) is
/// checked again after at most this long.
const URL_RETRY: u64 = 60;
const LOCK_WAIT_MSG: &str = "waiting for the knowledge store's write lock";

fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

// ── Reports ──────────────────────────────────────────────────────────────────────────────────

/// One line of a pass's report (§6.3).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub watch: String,
    pub action: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `sage watch once --json` (§6.3).
#[derive(Clone, Debug, Default, Serialize)]
pub struct OnceReport {
    pub watches: usize,
    pub urls_checked: usize,
    pub added: usize,
    pub replaced: usize,
    pub moved: usize,
    pub forgotten: usize,
    pub kept: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub errors: usize,
    pub ignored: usize,
    pub changes: Vec<Change>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct OnceOptions {
    /// Check every URL now (schedule and backoff ignored; robots.txt still applies).
    pub force: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    /// Log errors only.
    pub quiet: bool,
}

// ── Pass internals ───────────────────────────────────────────────────────────────────────────

/// Why a source is forgotten.
#[derive(Clone, Debug)]
enum Why {
    Deleted,
    Ignored,
    Skipped,
}

#[derive(Clone, Debug)]
enum Plan {
    Learn { doc: Document, watch: String },
    Move { from: String, doc: Document, watch: String },
    Forget { source: String, watch: String, why: Why },
}

impl Plan {
    fn source(&self) -> &str {
        match self {
            Plan::Learn { doc, .. } | Plan::Move { doc, .. } => &doc.source,
            Plan::Forget { source, .. } => source,
        }
    }

    fn watch(&self) -> &str {
        match self {
            Plan::Learn { watch, .. } | Plan::Move { watch, .. } | Plan::Forget { watch, .. } => watch,
        }
    }
}

/// A root's scan in this pass.
struct RootScan {
    error: Option<String>,
    walk: Walk,
    rules: Option<Rules>,
}

/// A URL check that succeeded, applied to the watch's state once its page is committed (or
/// at once when nothing needs committing).
#[derive(Clone, Debug)]
struct UrlSuccess {
    status: u16,
    etag: Option<String>,
    last_modified: Option<String>,
    content_type: Option<String>,
}

/// What one file looks like this pass.
enum Seen {
    Unchanged,
    /// Not settled yet; can be decided at this time.
    Pending(f64),
    Problem(Problem, bool),
    Ready(Document),
}

#[derive(Default)]
struct PassOutput {
    changes: Vec<Change>,
    unchanged: BTreeSet<String>,
    /// Path → problem, this pass (files; roots; URLs).
    problems: BTreeMap<String, Problem>,
    ignored: usize,
    urls_checked: usize,
    /// Files and deletions waiting to settle: path → when they can be decided.
    pending: BTreeMap<String, f64>,
    /// The write lock was busy (`run`) / the store failed: no more commits this pass.
    blocked: Option<WatchError>,
}

pub(super) struct Engine {
    paths: WatchPaths,
    sage: Sage,
    defs: WatchFile,
    state: State,
    settle: f64,
    data_dir: PathBuf,
    http: Http,
    cache: HashMap<(String, String), PreparedDoc>,
    stop: Arc<AtomicBool>,
    /// `run`: log changes to stderr (`Some(quiet)`).
    log: Option<bool>,
    /// URL watches whose changed page is being committed this pass: source → its check.
    pending_urls: HashMap<String, (WatchDef, UrlSuccess)>,
    /// When `state.json` was last written (`run` writes a pass that only moved timestamps at
    /// most every [`IDLE_STATE_WRITE`]).
    last_save: Option<Instant>,
}

/// `run`: a pass that changed nothing but `last_checked` / `next_check` writes `state.json` at
/// most this often (no disk writes every few seconds at idle).
const IDLE_STATE_WRITE: Duration = Duration::from_secs(10);

fn settle_from(sage: &Sage) -> Duration {
    match sage.config().watch.settle.as_deref() {
        None => SETTLE_DEFAULT,
        Some(s) => match defs::parse_duration(s) {
            Ok(d) if d >= Duration::from_millis(500) && d <= Duration::from_secs(60) => d,
            Ok(_) => {
                eprintln!("warning: [watch] settle = {s:?} is out of range (0.5s to 60s); using 2s");
                SETTLE_DEFAULT
            }
            Err(e) => {
                eprintln!("warning: [watch] settle: {e}; using 2s");
                SETTLE_DEFAULT
            }
        },
    }
}

/// The watch that a change to `source` is reported under: the innermost one managing it.
fn owner(defs: &[WatchDef], source: &str) -> Option<String> {
    defs.iter().filter(|w| w.manages(source)).max_by_key(|w| (w.target.len(), std::cmp::Reverse(id_num(&w.id)))).map(|w| w.id.clone())
}

fn id_num(id: &str) -> u64 {
    id.trim_start_matches('w').parse().unwrap_or(u64::MAX)
}

fn rel_to(source: &str, root: &str) -> String {
    source[root.trim_end_matches('/').len()..].trim_start_matches('/').to_string()
}

/// SHA-256 of what a page stores (§4.5): its title, then each section's heading path and text.
pub fn text_hash(doc: &Document) -> String {
    let mut s = String::new();
    s.push_str(&doc.title);
    s.push('\n');
    for sec in &doc.sections {
        s.push_str(&sec.heading_path.join("\u{1f}"));
        s.push('\n');
        s.push_str(&sec.text);
        s.push_str("\n\u{1e}\n");
    }
    ingest::content_hash(s.as_bytes())
}

/// The reader for a fetched page (§4.3): format and charset, or why not.
fn page_format(content_type: Option<&str>, url: &reqwest::Url) -> Result<(&'static str, Option<String>), String> {
    let by_path = || ingest::format_for_path(Path::new(url.path()));
    let Some(ct) = content_type else {
        return by_path().map(|f| (f, None)).ok_or_else(|| "unsupported content type (none given)".to_string());
    };
    let mut parts = ct.split(';');
    let media = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let charset = parts.find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k.trim().eq_ignore_ascii_case("charset")).then(|| v.trim().trim_matches('"').to_string())
    });
    let format = match media.as_str() {
        "text/html" | "application/xhtml+xml" => "html",
        "text/markdown" | "text/x-markdown" => "markdown",
        "text/plain" => match by_path() {
            Some("markdown") => "markdown",
            _ => "text",
        },
        "application/pdf" => "pdf",
        "" => return by_path().map(|f| (f, charset)).ok_or_else(|| "unsupported content type (none given)".to_string()),
        other => return Err(format!("unsupported content type {other}")),
    };
    Ok((format, charset))
}

/// Read the file the walk saw at `path`: opened without following a final symlink (a
/// symlinked file's candidate path is already its canonical target), then checked to be the
/// same inode as the walk saw, so a file swapped for a link or another file between the walk
/// and the read is never learned under this path (`Ok(None)`: look again later). Reads at most
/// [`ingest::MAX_FILE_BYTES`] + 1 bytes.
fn read_verified(path: &str, meta: &Meta) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc_o_nofollow());
    }
    let f = match o.open(path) {
        Ok(f) => f,
        // ELOOP: the path is a symlink now.
        Err(e) if e.raw_os_error() == Some(eloop()) => return Ok(None),
        Err(e) => return Err(e),
    };
    let m = f.metadata()?;
    if !m.is_file() || (cfg!(unix) && Meta::of(&m).ino != meta.ino) {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(meta.size.min(ingest::MAX_FILE_BYTES) as usize);
    f.take(ingest::MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

#[cfg(unix)]
fn libc_o_nofollow() -> i32 {
    libc::O_NOFOLLOW
}
#[cfg(unix)]
fn eloop() -> i32 {
    libc::ELOOP
}
#[cfg(not(unix))]
fn eloop() -> i32 {
    -1
}

/// Is `m` the same file (device and inode) as one of the candidates?
fn same_file_as_candidate(m: &fs::Metadata, by_ino: &HashMap<u64, Vec<&str>>) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        by_ino.get(&m.ino()).is_some_and(|ps| ps.iter().any(|p| fs::metadata(p).is_ok_and(|c| c.dev() == m.dev() && c.ino() == m.ino())))
    }
    #[cfg(not(unix))]
    {
        let _ = (m, by_ino);
        false
    }
}

fn is_skip(e: &IngestError) -> bool {
    matches!(e, IngestError::NoText { .. } | IngestError::Unsupported { .. } | IngestError::TooLarge { .. } | IngestError::Binary { .. })
}

impl Engine {
    fn open(home: &Path, lock_wait: Duration, log: Option<bool>, stop: Arc<AtomicBool>) -> Result<Engine, WatchError> {
        let paths = WatchPaths::new(home);
        let defs = WatchFile::load(&paths.defs)?;
        let sage = Sage::open_at(home).map_err(|e| WatchError::Store(e.to_string()))?.with_lock_wait(lock_wait);
        let settle = settle_from(&sage).as_secs_f64();
        let state = State::load(&paths.state);
        let data_dir = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
        Ok(Engine { paths, sage, defs, state, settle, data_dir, http: Http::new(), cache: HashMap::new(), stop, log, pending_urls: HashMap::new(), last_save: None })
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn log_change(&self, c: &Change) {
        let Some(quiet) = self.log else { return };
        let line = match (c.action.as_str(), &c.from, &c.reason) {
            ("added", _, _) => format!("learned {}", c.source),
            ("moved", Some(f), _) => format!("moved {} -> {}", f, c.source),
            ("forgotten", _, Some(r)) => format!("forgot {} ({r})", c.source),
            ("forgotten", _, None) => format!("forgot {}", c.source),
            ("error", _, Some(r)) => format!("error {}: {r}", c.source),
            (a, _, Some(r)) => format!("{a} {} ({r})", c.source),
            (a, _, None) => format!("{a} {}", c.source),
        };
        if !quiet || c.action == "error" {
            eprintln!("[{}] {}", c.watch, crate::app::terminal_safe(&line));
        }
    }

    fn save_state(&mut self) {
        self.last_save = Some(Instant::now());
        let ids: HashSet<&str> = self.defs.watches.iter().map(|w| w.id.as_str()).collect();
        self.state.watches.retain(|k, _| ids.contains(k.as_str()));
        if let Err(e) = self.state.save(&self.paths.state) {
            eprintln!("warning: {e}");
        }
    }

    /// Read `watches.toml` again (`run`): `Ok(true)` when it changed.
    fn reload_defs(&mut self) -> Result<bool, WatchError> {
        let f = WatchFile::load(&self.paths.defs)?;
        if f == self.defs {
            return Ok(false);
        }
        self.defs = f;
        Ok(true)
    }

    // ── One pass ─────────────────────────────────────────────────────────────────────────

    /// Scan the watches in `scan` (directories and files) and check the URLs in `urls`, commit
    /// what changed.
    fn pass(&mut self, scan_ids: &BTreeSet<String>, url_ids: &BTreeSet<String>) -> PassOutput {
        let now = unix_now();
        let now_u = now as u64;
        let mut out = PassOutput::default();
        self.sage.reload();
        let mut view: HashMap<String, String> = match self.sage.store() {
            Ok(Some(s)) => s.source_records().iter().map(|r| (r.source.clone(), r.content_hash.clone())).collect(),
            Ok(None) => HashMap::new(),
            Err(e) => {
                let msg = format!("knowledge store: {e}");
                for id in scan_ids.iter().chain(url_ids) {
                    let st = self.state.watches.entry(id.clone()).or_default();
                    st.state = "error".into();
                    st.error = Some(msg.clone());
                }
                out.blocked = Some(WatchError::Store(msg));
                return out;
            }
        };
        let defs = self.defs.watches.clone();
        let statuses_before = self.state.watches.clone();
        let robots_before = self.state.robots.len();

        // Roots.
        let mut roots: BTreeMap<String, RootScan> = BTreeMap::new();
        let user_home = crate::paths::user_home_dir().and_then(|h| fs::canonicalize(h).ok());
        for w in defs.iter().filter(|w| w.kind != Kind::Url && scan_ids.contains(&w.id)) {
            // What `add` refuses, a hand edit of watches.toml can't sneak in (§1.1).
            let target = Path::new(&w.target);
            let refused = if user_home.as_deref() == Some(target) {
                Some("refusing to watch the home directory itself (choose the folders you mean)".to_string())
            } else if target.starts_with(&self.data_dir) {
                Some("refusing to watch SAGE's data directory or a path inside it".to_string())
            } else {
                None
            };
            let rs = match refused.map_or_else(|| scan::resolve_root(w), Err) {
                Err(e) => RootScan { error: Some(e), walk: Walk::default(), rules: None },
                Ok(meta) => match w.kind {
                    Kind::Dir => {
                        let rules = Rules::load(Path::new(&w.target), &w.exclude, &self.data_dir);
                        let walk = scan::walk_dir(Path::new(&w.target), &rules);
                        RootScan { error: None, walk, rules: Some(rules) }
                    }
                    _ => {
                        let mut walk = Walk::default();
                        if let Some(m) = meta {
                            walk.files.push((w.target.clone(), m));
                        }
                        RootScan { error: None, walk, rules: None }
                    }
                },
            };
            out.ignored += rs.walk.ignored;
            roots.insert(w.id.clone(), rs);
        }
        let healthy = |id: &str| roots.get(id).is_some_and(|r| r.error.is_none());

        // Candidates: every file some scanned watch includes.
        let mut candidates: BTreeMap<String, Meta> = BTreeMap::new();
        for rs in roots.values() {
            for (p, m) in &rs.walk.files {
                candidates.insert(p.clone(), *m);
            }
        }

        let old_files = std::mem::take(&mut self.state.files);
        let files_before = old_files.clone();
        // Entries of files no healthy scanned watch covers this pass are kept as they are.
        let scanned_covers = |p: &str| defs.iter().any(|w| w.kind != Kind::Url && healthy(&w.id) && w.manages(p));
        let mut files: BTreeMap<String, FileEntry> =
            old_files.iter().filter(|(p, _)| !scanned_covers(p)).map(|(p, e)| (p.clone(), e.clone())).collect();
        let mut ready: Vec<(Document, bool)> = Vec::new();
        let mut forgets: Vec<(String, Why)> = Vec::new();
        for (path, meta) in &candidates {
            if self.stopped() {
                break;
            }
            let store_hash = view.get(path).map(String::as_str);
            let (entry, seen) = self.examine(path, *meta, old_files.get(path), store_hash, now);
            match seen {
                Seen::Unchanged => {
                    out.unchanged.insert(path.clone());
                }
                Seen::Pending(at) => {
                    out.pending.insert(path.clone(), at);
                }
                Seen::Problem(p, forget) => {
                    if forget {
                        forgets.push((path.clone(), Why::Skipped));
                    }
                    out.problems.insert(path.clone(), p);
                }
                Seen::Ready(doc) => ready.push((doc, store_hash.is_some())),
            }
            files.insert(path.clone(), entry);
        }
        if self.stopped() {
            // Stopping: nothing decided from a partial look; the cache stays as it was.
            self.state.files = old_files;
            return out;
        }

        let mut cand_inodes: HashMap<u64, Vec<&str>> = HashMap::new();
        for (p, m) in &candidates {
            if m.ino != 0 {
                cand_inodes.entry(m.ino).or_default().push(p.as_str());
            }
        }
        // Sources the scanned watches manage that no watch includes any more.
        let mut deleted: Vec<(String, String)> = Vec::new(); // confirmed: (source, hash)
        let mut missing_hashes: HashMap<String, f64> = HashMap::new(); // unconfirmed: hash -> decidable at
        let mut managed_missing: Vec<&String> = view.keys().filter(|s| !candidates.contains_key(*s)).collect();
        managed_missing.sort();
        for src in managed_missing {
            let managers: Vec<&WatchDef> = defs.iter().filter(|w| w.kind != Kind::Url && w.manages(src)).collect();
            if managers.is_empty() {
                continue;
            }
            let carry = |files: &mut BTreeMap<String, FileEntry>| {
                if let Some(e) = old_files.get(src.as_str()) {
                    files.insert(src.clone(), e.clone());
                }
            };
            // A manager not scanned this pass, or in a root error: nothing is decided (§3.7, §3.8).
            if managers.iter().any(|w| !healthy(&w.id)) {
                carry(&mut files);
                continue;
            }
            // Below a directory that can't be listed: kept.
            if managers.iter().any(|w| roots[&w.id].walk.protected.iter().any(|d| defs::is_under(src, d))) {
                carry(&mut files);
                continue;
            }
            let ignored_by_all = managers.iter().all(|w| {
                w.kind == Kind::Dir && roots[&w.id].rules.as_ref().is_some_and(|r| r.path_ignored(&rel_to(src, &w.target)).is_some())
            });
            if ignored_by_all {
                forgets.push((src.clone(), Why::Ignored));
                continue;
            }
            if let Ok(m) = fs::symlink_metadata(src) {
                // Still there under this name, but no walk included it: kept. Unless it is
                // the same file as one a walk included under another spelling (a case-only
                // rename on a case-insensitive file system, macOS): then the old spelling is
                // gone, and the pair becomes a move.
                if m.is_file() && !same_file_as_candidate(&m, &cand_inodes) {
                    carry(&mut files);
                    continue;
                }
            }
            let mut e = old_files.get(src.as_str()).cloned().unwrap_or_else(|| Meta { size: 0, mtime_ns: 0, ctime_ns: 0, ino: 0 }.entry(now));
            let since = *e.missing_since.get_or_insert(now);
            let keep = managers.iter().any(|w| w.on_delete() == OnDelete::Keep);
            if now - since < self.settle {
                out.pending.insert(src.clone(), since + self.settle);
                if !keep {
                    missing_hashes.insert(view[src].clone(), since + self.settle);
                }
                files.insert(src.clone(), e);
                continue;
            }
            if keep {
                if !e.kept {
                    e.kept = true;
                    let watch = managers.iter().find(|w| w.on_delete() == OnDelete::Keep).map(|w| w.id.clone()).unwrap_or_default();
                    let c = Change { watch, action: "kept".into(), source: src.clone(), from: None, reason: Some("deleted; kept by --on-delete keep".into()) };
                    self.log_change(&c);
                    out.changes.push(c);
                }
                files.insert(src.clone(), e);
                continue;
            }
            files.insert(src.clone(), e);
            deleted.push((src.clone(), view[src].clone()));
        }

        // Moves: a new file with the content of a confirmed deletion replaces it in one commit;
        // one whose twin's deletion isn't confirmed yet waits for it (§3.5).
        let mut plans: Vec<Plan> = Vec::new();
        let mut by_hash: HashMap<String, Vec<String>> = HashMap::new();
        for (s, h) in &deleted {
            if !h.is_empty() {
                by_hash.entry(h.clone()).or_default().push(s.clone());
            }
        }
        let mut moved_from: HashSet<String> = HashSet::new();
        for (doc, prior) in ready {
            let watch = owner(&defs, &doc.source).unwrap_or_default();
            if !prior {
                if let Some(from) = by_hash.get_mut(&doc.content_hash).and_then(|v| v.pop()) {
                    moved_from.insert(from.clone());
                    plans.push(Plan::Move { from, doc, watch });
                    continue;
                }
                if let Some(at) = missing_hashes.get(&doc.content_hash) {
                    out.pending.insert(doc.source.clone(), *at);
                    continue;
                }
            }
            plans.push(Plan::Learn { doc, watch });
        }
        for (s, _) in deleted {
            if !moved_from.contains(&s) {
                forgets.push((s, Why::Deleted));
            }
        }
        for (s, why) in forgets {
            let watch = owner(&defs, &s).unwrap_or_default();
            plans.push(Plan::Forget { source: s, watch, why });
        }

        // URLs.
        let mut robots_pass: HashMap<String, Result<Vec<Rule>, Failure>> = HashMap::new();
        self.pending_urls.clear();
        for w in defs.iter().filter(|w| w.kind == Kind::Url && url_ids.contains(&w.id)) {
            if self.stopped() {
                break;
            }
            out.urls_checked += 1;
            match self.check_url(w, now_u, &view, &mut robots_pass) {
                Ok((success, Some(doc))) => {
                    self.pending_urls.insert(w.target.clone(), (w.clone(), success));
                    plans.push(Plan::Learn { doc, watch: w.id.clone() });
                }
                Ok((success, None)) => self.url_succeeded(w, now_u, success, view.contains_key(&w.target)),
                Err((failure, robots_state)) => {
                    out.problems.insert(w.target.clone(), Problem::error(&w.target, failure.reason.clone()));
                    self.url_failed(w, now_u, failure, robots_state);
                }
            }
        }

        // Commit.
        self.state.files = files;
        let mut waiting: HashMap<String, String> = HashMap::new();
        if !plans.is_empty() {
            self.commit_all(plans, now_u, &mut view, &mut out, &mut waiting);
        }
        // URLs whose new page wasn't committed: checked again soon, their validators not
        // stored (a 304 must not hide a page that was never learned).
        for (_, (w, _)) in std::mem::take(&mut self.pending_urls) {
            let st = self.state.watches.entry(w.id.clone()).or_default();
            st.state = "error".into();
            st.error = Some(waiting.get(&w.id).cloned().unwrap_or_else(|| "the page's new version couldn't be stored; retried soon".into()));
            st.last_checked = Some(now_u);
            st.next_check = Some(now_u + URL_RETRY.min(w.every().as_secs()));
        }

        // Statuses of the scanned watches.
        for w in defs.iter().filter(|w| w.kind != Kind::Url && scan_ids.contains(&w.id)) {
            let rs = &roots[&w.id];
            let st = self.state.watches.entry(w.id.clone()).or_default();
            st.last_checked = Some(now_u);
            let every = w.every().as_secs_f64();
            let mut next = now + every;
            for (p, at) in &out.pending {
                if w.manages(p) {
                    next = next.min(*at);
                }
            }
            st.next_check = Some(next.ceil() as u64);
            st.sources = view.keys().filter(|s| w.manages(s)).count();
            if let Some(e) = &rs.error {
                st.state = "error".into();
                st.error = Some(e.clone());
                out.problems.insert(w.target.clone(), Problem::error(&w.target, e.clone()));
                st.set_problems(Vec::new());
                continue;
            }
            let mut problems = rs.walk.problems.clone();
            for p in &rs.walk.problems {
                out.problems.entry(p.path.clone()).or_insert_with(|| p.clone());
            }
            problems.extend(out.problems.iter().filter(|(path, _)| w.manages(path)).map(|(_, p)| p.clone()));
            st.set_problems(problems);
            if let Some(msg) = waiting.get(&w.id) {
                st.state = "error".into();
                st.error = Some(msg.clone());
            } else {
                st.state = "ok".into();
                st.error = None;
            }
        }
        for w in defs.iter().filter(|w| w.kind == Kind::Url) {
            if let Some(st) = self.state.watches.get_mut(&w.id) {
                st.sources = usize::from(view.contains_key(&w.target));
            }
        }
        // Forget cache entries no watch covers any more.
        let covered = |p: &str| defs.iter().any(|w| w.kind != Kind::Url && w.manages(p));
        self.state.files.retain(|p, _| covered(p));
        let timestamps_only = |a: &WatchStatus, b: &WatchStatus| {
            WatchStatus { last_checked: None, next_check: None, ..a.clone() } == WatchStatus { last_checked: None, next_check: None, ..b.clone() }
        };
        let idle = out.changes.is_empty()
            && self.state.robots.len() == robots_before
            && self.state.files == files_before
            && self.state.watches.len() == statuses_before.len()
            && self.state.watches.iter().all(|(k, v)| statuses_before.get(k).is_some_and(|b| timestamps_only(v, b)));
        let recently = self.last_save.is_some_and(|t| t.elapsed() < IDLE_STATE_WRITE);
        if !(idle && recently && self.log.is_some()) {
            self.save_state();
        }
        out
    }

    /// Decide one included file (§3.4, §3.5). Returns its new cache entry.
    fn examine(&self, path: &str, meta: Meta, old: Option<&FileEntry>, store_hash: Option<&str>, now: f64) -> (FileEntry, Seen) {
        let same = old.is_some_and(|e| Meta::of_entry(e) == meta);
        let mut e = match old {
            Some(o) if same => FileEntry { missing_since: None, kept: false, ..o.clone() },
            _ => meta.entry(now),
        };
        if same {
            if e.hash.is_some() && e.hash.as_deref() == store_hash {
                return (e, Seen::Unchanged);
            }
            if let Some(p) = e.problem.clone().filter(|p| !p.is_error()) {
                if store_hash.is_none() {
                    return (e, Seen::Problem(p, false));
                }
            }
        } else if let Some(sh) = store_hash {
            // A touched file: same content needs no settling (and no embedding).
            if meta.size <= ingest::MAX_FILE_BYTES {
                match read_verified(path, &meta) {
                    Ok(None) => return (meta.entry(now), Seen::Pending(now + self.settle)),
                    Ok(Some(bytes)) => {
                        let h = ingest::content_hash(&bytes);
                        let equal = h == sh;
                        e.hash = Some(h);
                        if equal {
                            return (e, Seen::Unchanged);
                        }
                    }
                    Err(err) => {
                        let p = Problem::error(path, format!("can't be read: {err}; its memories are kept"));
                        e.problem = Some(p.clone());
                        return (e, Seen::Problem(p, false));
                    }
                }
            }
        }
        if !same || now - e.seen < self.settle {
            let at = e.seen + self.settle;
            return (e, Seen::Pending(at));
        }
        // Settled: read it once.
        let had = store_hash.is_some();
        if meta.size > ingest::MAX_FILE_BYTES {
            let p = Problem::skipped(path, format!("too large ({:.1} MB; limit {} MB)", meta.size as f64 / 1_048_576.0, ingest::MAX_FILE_BYTES / 1_048_576));
            e.problem = Some(p.clone());
            return (e, Seen::Problem(p, had));
        }
        let bytes = match read_verified(path, &meta) {
            Ok(Some(b)) => b,
            // Replaced since it was looked at (another file, or a symlink swapped in).
            Ok(None) => return (meta.entry(now), Seen::Pending(now + self.settle)),
            Err(err) => {
                let p = Problem::error(path, format!("can't be read: {err}{}", if had { "; its memories are kept" } else { "" }));
                e.problem = Some(p.clone());
                return (e, Seen::Problem(p, false));
            }
        };
        // Changed while it was read: not settled after all.
        match fs::metadata(path).map(|m| Meta::of(&m)) {
            Ok(m2) if m2.size == meta.size && m2.mtime_ns == meta.mtime_ns && bytes.len() as u64 == meta.size => {}
            Ok(m2) => {
                let e = m2.entry(now);
                let at = now + self.settle;
                return (e, Seen::Pending(at));
            }
            Err(_) => return (e, Seen::Pending(now + self.settle)),
        }
        let h = ingest::content_hash(&bytes);
        e.hash = Some(h.clone());
        e.problem = None;
        if Some(h.as_str()) == store_hash {
            return (e, Seen::Unchanged);
        }
        let format = ingest::format_for_path(Path::new(path)).unwrap_or("text");
        let stem = Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match ingest::document_from_bytes(&bytes, format, path, &stem, None) {
            Ok(doc) => (e, Seen::Ready(doc)),
            Err(err) if is_skip(&err) => {
                let p = Problem::skipped(path, err.reason());
                e.problem = Some(p.clone());
                (e, Seen::Problem(p, had))
            }
            Err(err) => {
                let p = Problem::error(path, format!("{}{}", err.reason(), if had { "; its memories are kept" } else { "" }));
                e.problem = Some(p.clone());
                (e, Seen::Problem(p, false))
            }
        }
    }

    // ── URLs ─────────────────────────────────────────────────────────────────────────────

    /// robots.txt rules for `origin` (§4.2): cached 24 h, fetched at most once per pass.
    fn robots_rules(&mut self, origin: &reqwest::Url, now: u64, pass: &mut HashMap<String, Result<Vec<Rule>, Failure>>) -> Result<Vec<Rule>, Failure> {
        let key = origin.as_str().trim_end_matches('/').to_string();
        if let Some(r) = pass.get(&key) {
            return r.clone();
        }
        if let Some(c) = self.state.robots.get(&key).filter(|c| now.saturating_sub(c.fetched_at) < ROBOTS_TTL && c.fetched_at <= now) {
            return Ok(c.rules.clone());
        }
        let r = match self.http.robots(origin) {
            Ok(RobotsFetch::Rules(text)) => Ok(robots::parse(&text)),
            Ok(RobotsFetch::AllowAll) => Ok(Vec::new()),
            Err(f) => Err(f),
        };
        if let Ok(rules) = &r {
            self.state.robots.insert(key.clone(), RobotsEntry { fetched_at: now, rules: rules.clone() });
        }
        pass.insert(key, r.clone());
        r
    }

    /// Check one URL: robots.txt, then a conditional GET. A page whose text changed comes back
    /// as a document to learn.
    #[allow(clippy::type_complexity)]
    fn check_url(
        &mut self,
        w: &WatchDef,
        now: u64,
        view: &HashMap<String, String>,
        robots_pass: &mut HashMap<String, Result<Vec<Rule>, Failure>>,
    ) -> Result<(UrlSuccess, Option<Document>), (Failure, &'static str)> {
        let url = reqwest::Url::parse(&w.target).map_err(|e| (Failure { reason: format!("invalid URL: {e}"), status: None, retry_after: None }, "unknown"))?;
        let mut origin = url.clone();
        origin.set_path("/");
        origin.set_query(None);
        let rules = self.robots_rules(&origin, now, robots_pass).map_err(|f| (f, "unknown"))?;
        let path = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        if !robots::allowed(&rules, &path) {
            return Err((Failure { reason: "disallowed by robots.txt".into(), status: None, retry_after: None }, "disallowed"));
        }
        let prev = self.state.watches.get(&w.id).and_then(|s| s.http.clone()).unwrap_or_default();
        // Validators only while the store holds the page (else a 304 would never let it be learned).
        let stored = view.get(&w.target);
        let (etag, lm) = if stored.is_some() { (prev.etag.as_deref(), prev.last_modified.as_deref()) } else { (None, None) };
        match self.http.fetch(&url, etag, lm).map_err(|f| (f, "allowed"))? {
            Fetched::NotModified { etag } => Ok((
                UrlSuccess { status: 304, etag: etag.or(prev.etag), last_modified: prev.last_modified, content_type: prev.content_type },
                None,
            )),
            Fetched::Body { bytes, content_type, etag, last_modified } => {
                let fail = |reason: String| (Failure { reason, status: Some(200), retry_after: None }, "allowed");
                let (format, charset) = page_format(content_type.as_deref(), &url).map_err(fail)?;
                let mut doc = ingest::document_from_bytes(&bytes, format, &w.target, &w.target, charset.as_deref()).map_err(|e| fail(e.reason()))?;
                doc.content_hash = text_hash(&doc);
                let media = content_type.as_deref().map(|c| c.split(';').next().unwrap_or("").trim().to_ascii_lowercase());
                let success = UrlSuccess { status: 200, etag, last_modified, content_type: media };
                if stored.is_some_and(|h| *h == doc.content_hash) {
                    Ok((success, None))
                } else {
                    Ok((success, Some(doc)))
                }
            }
        }
    }

    fn url_succeeded(&mut self, w: &WatchDef, now: u64, s: UrlSuccess, stored: bool) {
        let st = self.state.watches.entry(w.id.clone()).or_default();
        let h = st.http.get_or_insert_with(HttpState::default);
        h.status = Some(s.status);
        h.etag = s.etag;
        h.last_modified = s.last_modified;
        h.content_type = s.content_type;
        h.failures = 0;
        h.robots = "allowed".into();
        st.state = "ok".into();
        st.error = None;
        st.last_checked = Some(now);
        st.next_check = Some(now + w.every().as_secs());
        st.sources = usize::from(stored);
        st.set_problems(Vec::new());
    }

    fn url_failed(&mut self, w: &WatchDef, now: u64, f: Failure, robots_state: &str) {
        let st = self.state.watches.entry(w.id.clone()).or_default();
        let h = st.http.get_or_insert_with(HttpState::default);
        h.failures = h.failures.saturating_add(1);
        if f.status.is_some() {
            h.status = f.status;
        }
        h.robots = robots_state.into();
        let every = w.every().as_secs();
        let mut wait = every.saturating_mul(1u64 << h.failures.min(5)).min(MAX_BACKOFF);
        if let Some(ra) = f.retry_after {
            wait = wait.max(ra.min(MAX_BACKOFF));
        }
        st.state = "error".into();
        st.error = Some(f.reason.clone());
        st.last_checked = Some(now);
        st.next_check = Some(now + wait);
        st.set_problems(Vec::new());
        if self.log.is_some() {
            eprintln!("[{}] {}", w.id, crate::app::terminal_safe(&format!("error {}: {}", w.target, f.reason)));
        }
    }

    // ── Commits ──────────────────────────────────────────────────────────────────────────

    fn prepare(&mut self, doc: &Document) -> Result<PreparedDoc, AppError> {
        let key = (doc.source.clone(), doc.content_hash.clone());
        if let Some(p) = self.cache.get(&key) {
            return Ok(p.clone());
        }
        let p = self.sage.prepare_document(doc.clone())?;
        if self.cache.len() > 1000 {
            self.cache.clear();
        }
        self.cache.insert(key, p.clone());
        Ok(p)
    }

    /// Prepare and commit `plans` in batches. Stops at the first batch that can't be committed
    /// (the write lock is busy, a store error, a stop was requested): the rest waits for the
    /// next pass, and the watches it belongs to say why in `waiting`.
    fn commit_all(&mut self, plans: Vec<Plan>, now: u64, view: &mut HashMap<String, String>, out: &mut PassOutput, waiting: &mut HashMap<String, String>) {
        let mut batch: Vec<(Plan, Option<PreparedDoc>)> = Vec::new();
        let mut started = Instant::now();
        let mut plans = plans.into_iter().peekable();
        let mut left: Vec<Plan> = Vec::new();
        while let Some(plan) = plans.next() {
            if self.stopped() {
                return;
            }
            let prepared = match &plan {
                Plan::Learn { doc, .. } | Plan::Move { doc, .. } => match self.prepare(doc) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        let reason = format!("could not embed it: {e}");
                        out.problems.insert(plan.source().to_string(), Problem::error(plan.source(), reason.clone()));
                        let c = Change { watch: plan.watch().into(), action: "error".into(), source: plan.source().into(), from: None, reason: Some(reason) };
                        self.log_change(&c);
                        out.changes.push(c);
                        None
                    }
                },
                Plan::Forget { .. } => None,
            };
            let needs = matches!(plan, Plan::Learn { .. } | Plan::Move { .. });
            if !needs || prepared.is_some() {
                batch.push((plan, prepared));
            }
            let last = plans.peek().is_none();
            if !batch.is_empty() && (batch.len() >= BATCH_FILES || started.elapsed() >= BATCH_TIME || last) {
                if self.stopped() {
                    return;
                }
                if let Err(rest) = self.commit_batch(std::mem::take(&mut batch), now, view, out) {
                    left.extend(rest);
                    left.extend(plans.by_ref());
                    break;
                }
                started = Instant::now();
            }
        }
        if left.is_empty() {
            return;
        }
        let msg = match &out.blocked {
            Some(WatchError::Store(m)) => m.clone(),
            Some(e) => e.to_string(),
            None => return,
        };
        for p in &left {
            waiting.insert(p.watch().to_string(), msg.clone());
            for w in self.defs.watches.iter().filter(|w| w.manages(p.source())) {
                waiting.insert(w.id.clone(), msg.clone());
            }
        }
    }

    /// One commit. On failure, the batch's plans come back (and `out.blocked` says why).
    fn commit_batch(&mut self, items: Vec<(Plan, Option<PreparedDoc>)>, now: u64, view: &mut HashMap<String, String>, out: &mut PassOutput) -> Result<(), Vec<Plan>> {
        // Each store change, with the index of the plan it belongs to.
        let mut changes: Vec<StoreChange> = Vec::new();
        let mut owners: Vec<usize> = Vec::new();
        for (i, (plan, prepared)) in items.iter().enumerate() {
            if let Plan::Move { from, .. } | Plan::Forget { source: from, .. } = plan {
                changes.push(StoreChange::Remove(from.clone()));
                owners.push(i);
            }
            if let Some(p) = prepared {
                changes.push(StoreChange::Upsert(p.clone()));
                owners.push(i);
            }
        }
        let defs_path = self.paths.defs.clone();
        let fallback = self.defs.clone();
        let mut kept: Vec<bool> = Vec::new();
        let result = self.sage.apply_changes(|_store| {
            // Under the lock: a watch removed meanwhile takes its changes with it (§5).
            let current = WatchFile::load(&defs_path).unwrap_or(fallback);
            kept = changes.iter().map(|c| current.watches.iter().any(|w| w.manages(c.source()))).collect();
            changes.into_iter().zip(&kept).filter(|(_, k)| **k).map(|(c, _)| c).collect()
        });
        let outcomes = match result {
            Ok(o) => o,
            Err(e) => {
                let msg = if e.is_locked() && self.log.is_some() {
                    LOCK_WAIT_MSG.to_string()
                } else {
                    lock_message(&e)
                };
                out.blocked = Some(WatchError::Store(msg));
                return Err(items.into_iter().map(|(p, _)| p).collect());
            }
        };
        let mut per_plan: Vec<Vec<ChangeOutcome>> = vec![Vec::new(); items.len()];
        let mut it = outcomes.into_iter();
        for (i, k) in owners.iter().zip(&kept) {
            if *k {
                if let Some((_, o)) = it.next() {
                    per_plan[*i].push(o);
                }
            }
        }
        for ((plan, _), outs) in items.into_iter().zip(per_plan) {
            self.record(plan, outs, now, view, out);
        }
        self.save_state();
        Ok(())
    }

    /// Book one committed plan: the report, totals, the view of the store, the caches.
    fn record(&mut self, plan: Plan, outs: Vec<ChangeOutcome>, now: u64, view: &mut HashMap<String, String>, out: &mut PassOutput) {
        let failed = outs.iter().find_map(|o| match o {
            ChangeOutcome::Failed { reason } => Some(reason.clone()),
            _ => None,
        });
        let stored = outs.iter().any(|o| matches!(o, ChangeOutcome::Added { .. } | ChangeOutcome::Replaced { .. }));
        let mk = |action: &str, source: &str, from: Option<String>, reason: Option<String>| Change {
            watch: plan.watch().to_string(),
            action: action.into(),
            source: source.into(),
            from,
            reason,
        };
        let change = match &plan {
            _ if failed.is_some() => {
                let r = failed.clone().unwrap_or_default();
                out.problems.insert(plan.source().to_string(), Problem::error(plan.source(), r.clone()));
                Some(mk("error", plan.source(), None, Some(r)))
            }
            Plan::Learn { doc, .. } => {
                let unchanged = outs.first() == Some(&ChangeOutcome::Unchanged);
                if stored || unchanged {
                    view.insert(doc.source.clone(), doc.content_hash.clone());
                    self.cache.remove(&(doc.source.clone(), doc.content_hash.clone()));
                    if let Some((w, success)) = self.pending_urls.remove(&doc.source) {
                        self.url_succeeded(&w, now, success, true);
                    }
                }
                match outs.first() {
                    Some(ChangeOutcome::Added { .. }) => Some(mk("added", &doc.source, None, None)),
                    Some(ChangeOutcome::Replaced { .. }) => Some(mk("replaced", &doc.source, None, None)),
                    Some(ChangeOutcome::Unchanged) => {
                        out.unchanged.insert(doc.source.clone());
                        None
                    }
                    _ => None,
                }
            }
            Plan::Move { from, doc, .. } if stored => {
                view.remove(from);
                view.insert(doc.source.clone(), doc.content_hash.clone());
                self.state.files.remove(from);
                self.cache.remove(&(doc.source.clone(), doc.content_hash.clone()));
                Some(mk("moved", &doc.source, Some(from.clone()), None))
            }
            Plan::Move { .. } => None,
            Plan::Forget { source, why, .. } => match outs.first() {
                Some(ChangeOutcome::Removed { .. }) => {
                    view.remove(source);
                    if !matches!(why, Why::Skipped) {
                        self.state.files.remove(source);
                    }
                    let reason = match why {
                        Why::Deleted => None,
                        Why::Ignored => Some("ignored".to_string()),
                        Why::Skipped => out.problems.get(source).map(|p| p.reason.clone()),
                    };
                    Some(mk("forgotten", source, None, reason))
                }
                _ => None,
            },
        };
        let Some(c) = change else { return };
        if c.action != "error" {
            let st = self.state.watches.entry(c.watch.clone()).or_default();
            match c.action.as_str() {
                "added" => st.totals.added += 1,
                "replaced" => st.totals.replaced += 1,
                "moved" => st.totals.moved += 1,
                "forgotten" => st.totals.forgotten += 1,
                _ => {}
            }
            let touched: Vec<&str> = [Some(c.source.as_str()), c.from.as_deref()].into_iter().flatten().collect();
            for w in &self.defs.watches {
                if touched.iter().any(|s| w.manages(s)) {
                    self.state.watches.entry(w.id.clone()).or_default().last_changed = Some(now);
                }
            }
        }
        self.log_change(&c);
        out.changes.push(c);
    }
}

#[cfg(test)]
impl Engine {
    pub(super) fn open_for_test(home: &Path) -> Engine {
        Engine::open(home, Duration::ZERO, None, Arc::new(AtomicBool::new(false))).unwrap()
    }

    /// One pass over everything; the store error if a commit couldn't be made.
    pub(super) fn pass_all(&mut self) -> Result<(), WatchError> {
        let ids = dir_file_ids(&self.defs);
        let urls = due_urls(&self.defs, &self.state, now_secs(), true);
        match self.pass(&ids, &urls).blocked {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub(super) fn http_built(&self) -> bool {
        self.http.is_built()
    }
}

#[cfg(test)]
pub(super) fn read_verified_for_test(path: &str, meta: &Meta) -> std::io::Result<Option<Vec<u8>>> {
    read_verified(path, meta)
}

#[cfg(test)]
pub(super) fn page_format_for_test(ct: Option<&str>, url: &reqwest::Url) -> Result<(&'static str, Option<String>), String> {
    page_format(ct, url)
}

// ── once / run ───────────────────────────────────────────────────────────────────────────────

fn dir_file_ids(defs: &WatchFile) -> BTreeSet<String> {
    defs.watches.iter().filter(|w| w.kind != Kind::Url).map(|w| w.id.clone()).collect()
}

/// URL watches due now (a new one at once), or all of them with `force`.
fn due_urls(defs: &WatchFile, state: &State, now: u64, force: bool) -> BTreeSet<String> {
    defs.watches
        .iter()
        .filter(|w| w.kind == Kind::Url)
        .filter(|w| force || state.watches.get(&w.id).and_then(|s| s.next_check).is_none_or(|n| now >= n))
        .map(|w| w.id.clone())
        .collect()
}

/// `sage watch once` (§1.5): one pass over every watch, waiting (at most 30 s) for files that
/// are still being written to settle.
pub fn once(home: &Path, opts: &OnceOptions) -> Result<OnceReport, WatchError> {
    let start = Instant::now();
    let paths = WatchPaths::new(home);
    let _lock = RunLock::acquire(&paths)?;
    let mut e = Engine::open(home, Duration::from_secs(30), None, Arc::new(AtomicBool::new(false)))?;
    let scan_ids = dir_file_ids(&e.defs);
    let url_ids = due_urls(&e.defs, &e.state, now_secs(), opts.force);
    let mut changes: Vec<Change> = Vec::new();
    let mut urls_checked = 0;
    let mut first = true;
    let mut last;
    let none = BTreeSet::new();
    loop {
        last = e.pass(&scan_ids, if first { &url_ids } else { &none });
        first = false;
        urls_checked += last.urls_checked;
        changes.append(&mut last.changes);
        if let Some(err) = last.blocked.take() {
            return Err(err);
        }
        let Some(at) = last.pending.values().cloned().reduce(f64::min) else { break };
        let left = ONCE_SETTLE_BUDGET.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        let wait = Duration::from_secs_f64((at - unix_now()).max(0.0) + 0.02).min(left);
        std::thread::sleep(wait);
    }
    // Still changing after the budget: reported, left for the next pass.
    if !last.pending.is_empty() {
        for p in last.pending.keys() {
            last.problems.insert(p.clone(), Problem::skipped(p, "still changing"));
        }
        for w in e.defs.watches.clone() {
            let extra: Vec<Problem> = last.pending.keys().filter(|p| w.manages(p)).map(|p| Problem::skipped(p, "still changing")).collect();
            if let (false, Some(st)) = (extra.is_empty(), e.state.watches.get_mut(&w.id)) {
                let mut all = st.problems.clone();
                all.extend(extra);
                st.set_problems(all);
            }
        }
        e.save_state();
    }
    let changed: HashSet<&str> = changes.iter().filter(|c| c.action != "error").map(|c| c.source.as_str()).collect();
    let mut report = OnceReport { watches: e.defs.watches.len(), urls_checked, ignored: last.ignored, ..Default::default() };
    report.unchanged = last.unchanged.iter().filter(|p| !changed.contains(p.as_str())).count();
    let reported: HashSet<String> = changes.iter().filter(|c| c.action == "error").map(|c| c.source.clone()).collect();
    for (path, p) in &last.problems {
        if p.is_error() {
            report.errors += 1;
        } else {
            report.skipped += 1;
        }
        if !reported.contains(path) {
            let watch = owner(&e.defs.watches, path).unwrap_or_default();
            changes.push(Change { watch, action: p.kind.clone(), source: path.clone(), from: None, reason: Some(p.reason.clone()) });
        }
    }
    for c in &changes {
        match c.action.as_str() {
            "added" => report.added += 1,
            "replaced" => report.replaced += 1,
            "moved" => report.moved += 1,
            "forgotten" => report.forgotten += 1,
            "kept" => report.kept += 1,
            _ => {}
        }
    }
    report.changes = changes;
    report.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(report)
}

/// `sage watch run` (§1.4): passes until SIGINT / SIGTERM; `watches.toml` is re-read when it
/// changes. Errors never stop it.
pub fn run(home: &Path, opts: &RunOptions) -> Result<(), WatchError> {
    let paths = WatchPaths::new(home);
    let _lock = RunLock::acquire(&paths)?;
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = Arc::clone(&stop);
        ctrlc::set_handler(move || stop.store(true, Ordering::SeqCst))
            .map_err(|e| WatchError::Io(format!("could not install the signal handler: {e}")))?;
    }
    let mut e = Engine::open(home, Duration::ZERO, Some(opts.quiet), Arc::clone(&stop))?;
    if !opts.quiet {
        eprintln!("sage watch: {} watch(es); stop with Ctrl-C", e.defs.watches.len());
    }
    // When each directory / file watch is scanned next (in memory; URLs use their state).
    let mut due: HashMap<String, f64> = HashMap::new();
    let mut defs_error: Option<String> = None;
    let mut store_error: Option<String> = None;
    let mut last_defs_check = Instant::now();
    while !e.stopped() {
        if last_defs_check.elapsed() >= Duration::from_secs(1) {
            last_defs_check = Instant::now();
            match e.reload_defs() {
                Ok(_) => defs_error = None,
                Err(err) => {
                    // A running watcher keeps the last good definitions (§6.2).
                    if defs_error.as_deref() != Some(&err.to_string()) {
                        eprintln!("error: {err}; keeping the last good watches");
                        defs_error = Some(err.to_string());
                    }
                }
            }
            due.retain(|id, _| e.defs.get(id).is_some());
        }
        let now = unix_now();
        let scan_ids: BTreeSet<String> = e
            .defs
            .watches
            .iter()
            .filter(|w| w.kind != Kind::Url && due.get(&w.id).is_none_or(|t| now >= *t))
            .map(|w| w.id.clone())
            .collect();
        let url_ids = due_urls(&e.defs, &e.state, now as u64, false);
        if !scan_ids.is_empty() || !url_ids.is_empty() {
            let out = e.pass(&scan_ids, &url_ids);
            let after = unix_now();
            for id in &scan_ids {
                let Some(w) = e.defs.get(id) else { continue };
                let mut next = after + w.every().as_secs_f64();
                for (p, at) in &out.pending {
                    if w.manages(p) {
                        next = next.min(at.max(after));
                    }
                }
                due.insert(id.clone(), next);
            }
            // A store problem is logged when it starts or changes, not on every pass.
            let now_err = match &out.blocked {
                Some(WatchError::Store(m)) if m != LOCK_WAIT_MSG => Some(m.clone()),
                _ => None,
            };
            if now_err.is_some() && now_err != store_error {
                eprintln!("error: {}; retried on every pass", now_err.as_deref().unwrap_or_default());
            } else if now_err.is_none() && store_error.is_some() {
                eprintln!("sage watch: the knowledge store is readable again");
            }
            store_error = now_err;
        }
        // Sleep until something is due (checking for a stop every 100 ms, and for edits to
        // watches.toml every second).
        let next_url = e
            .defs
            .watches
            .iter()
            .filter(|w| w.kind == Kind::Url)
            .filter_map(|w| e.state.watches.get(&w.id).and_then(|s| s.next_check))
            .map(|n| n as f64)
            .fold(f64::INFINITY, f64::min);
        let next = due.values().cloned().fold(next_url, f64::min);
        let until = Instant::now() + Duration::from_secs_f64((next - unix_now()).clamp(0.05, 1.0));
        while Instant::now() < until && !e.stopped() {
            std::thread::sleep(Duration::from_millis(50).min(until.saturating_duration_since(Instant::now())));
        }
    }
    e.save_state();
    if !opts.quiet {
        eprintln!("sage watch: stopped");
    }
    Ok(())
}
