//! `sage watch`: keep memory in step with watched folders, files and web pages
//! (docs/WATCH_SPEC.md). What is added is learned, what changes is re-learned (the old version
//! replaced in the same commit), what is deleted is forgotten, and nothing unchanged is
//! re-learned.
//!
//! - [`defs`]: `watch/watches.toml`, durations, URL normalisation, `add` checks.
//! - [`state`]: `watch/state.json` (a cache; the store is the truth).
//! - [`ignore`]: hidden / ignored directories / `.sageignore` / `--exclude`.
//! - [`scan`]: walking a watched root (a scan: no OS notifications in v0.9, §8).
//! - [`engine`]: one pass (settle, new / changed / deleted / moved, URL checks, commits),
//!   `once` and `run`.
//! - [`fetch`], [`robots`]: HTTP. The client is only built when a URL check runs, so with no
//!   URL watch there is no network traffic of any kind (§4.1).

pub mod defs;
pub mod engine;
pub mod fetch;
pub mod ignore;
pub mod robots;
pub mod scan;
pub mod state;
#[cfg(test)]
mod tests;

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::app::{Sage, StoreChange};
use defs::{Kind, OnDelete, WatchDef, WatchFile};
use state::{State, WatchStatus};

pub use engine::{once, run, OnceOptions, RunOptions};

/// Errors of the watch commands. [`WatchError::exit_code`] maps them to §1.7.
#[derive(Debug)]
pub enum WatchError {
    /// An invalid target, a duplicate, no match (exit 1).
    Invalid(String),
    /// `watches.toml` can't be read or parsed (exit 1).
    Defs(String),
    /// A file of the watch directory can't be written (exit 1).
    Io(String),
    /// The knowledge store can't be read or written, or its lock was held too long (exit 1).
    Store(String),
    /// Another `run` / `once` holds `watch/run.lock` (exit 3).
    Busy { pid: Option<u32> },
}

impl std::fmt::Display for WatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WatchError::Invalid(m) | WatchError::Io(m) => write!(f, "{m}"),
            WatchError::Defs(m) => write!(f, "watches.toml can't be read: {m}"),
            WatchError::Store(m) => write!(f, "{m}"),
            WatchError::Busy { pid: Some(p) } => write!(f, "another sage watch is running (pid {p})"),
            WatchError::Busy { pid: None } => write!(f, "another sage watch is running"),
        }
    }
}

impl std::error::Error for WatchError {}

impl WatchError {
    pub fn exit_code(&self) -> i32 {
        match self {
            WatchError::Busy { .. } => 3,
            _ => 1,
        }
    }
}

/// Where the watch files live in a data directory (§2).
#[derive(Clone, Debug)]
pub struct WatchPaths {
    pub home: PathBuf,
    pub dir: PathBuf,
    pub defs: PathBuf,
    pub state: PathBuf,
    pub run_lock: PathBuf,
    defs_lock: PathBuf,
}

impl WatchPaths {
    pub fn new(home: &Path) -> Self {
        let dir = home.join("watch");
        WatchPaths {
            home: home.to_path_buf(),
            defs: dir.join("watches.toml"),
            state: dir.join("state.json"),
            run_lock: dir.join("run.lock"),
            defs_lock: dir.join("watches.lock"),
            dir,
        }
    }

    fn ensure_dir(&self) -> Result<(), WatchError> {
        create_private_dir(&self.dir).map_err(|e| WatchError::Io(format!("{}: {e}", self.dir.display())))
    }

    /// Serialise read-modify-write of `watches.toml` between `add` / `remove` processes.
    fn lock_defs(&self) -> Result<File, WatchError> {
        self.ensure_dir()?;
        let f = open_private(&self.defs_lock).map_err(|e| WatchError::Io(format!("{}: {e}", self.defs_lock.display())))?;
        f.lock().map_err(|e| WatchError::Io(format!("{}: {e}", self.defs_lock.display())))?;
        Ok(f)
    }
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

fn open_private(path: &Path) -> std::io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// Write `bytes` to `path` through a temp file and a rename (mode 0600), fsynced first when
/// `durable` (the watch definitions; not the state, which is only a cache).
pub(crate) fn atomic_write(path: &Path, bytes: &[u8], durable: bool) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    create_private_dir(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let mut o = OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let result = (|| {
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        if durable {
            f.sync_all()?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ── The one-watcher lock (§1.6) ──────────────────────────────────────────────────────────────

/// `watch/run.lock`, held by `run` / `once`, with their pid in it.
pub struct RunLock {
    _file: File,
}

impl RunLock {
    /// Take the lock, waiting up to 2 s for another watcher; then [`WatchError::Busy`].
    pub fn acquire(paths: &WatchPaths) -> Result<RunLock, WatchError> {
        paths.ensure_dir()?;
        let io = |e: std::io::Error| WatchError::Io(format!("{}: {e}", paths.run_lock.display()));
        let mut f = open_private(&paths.run_lock).map_err(io)?;
        let start = std::time::Instant::now();
        loop {
            match f.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) if start.elapsed() < std::time::Duration::from_secs(2) => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(fs::TryLockError::WouldBlock) => return Err(WatchError::Busy { pid: read_pid(&mut f) }),
                Err(fs::TryLockError::Error(e)) => return Err(io(e)),
            }
        }
        f.set_len(0).map_err(io)?;
        f.rewind().map_err(io)?;
        f.write_all(format!("{}\n", std::process::id()).as_bytes()).map_err(io)?;
        f.flush().map_err(io)?;
        Ok(RunLock { _file: f })
    }
}

fn read_pid(f: &mut File) -> Option<u32> {
    let mut s = String::new();
    f.rewind().ok()?;
    f.read_to_string(&mut s).ok()?;
    s.trim().parse().ok()
}

/// Is a watcher running (it holds `run.lock`), and its pid. Never takes the lock for longer
/// than a try.
pub fn watcher(paths: &WatchPaths) -> (bool, Option<u32>) {
    let Ok(mut f) = File::open(&paths.run_lock) else { return (false, None) };
    match f.try_lock_shared() {
        Ok(()) => (false, None),
        Err(fs::TryLockError::WouldBlock) => (true, read_pid(&mut f)),
        Err(fs::TryLockError::Error(_)) => (false, None),
    }
}

// ── JSON of one watch (§6.1) ─────────────────────────────────────────────────────────────────

fn secs_value(d: std::time::Duration) -> Value {
    let s = d.as_secs_f64();
    if s.fract() == 0.0 {
        json!(s as u64)
    } else {
        json!(s)
    }
}

pub fn watch_json(w: &WatchDef, st: Option<&WatchStatus>) -> Value {
    let default = WatchStatus::default();
    let st = st.unwrap_or(&default);
    let http = if w.kind == Kind::Url {
        let h = st.http.clone().unwrap_or_default();
        json!({
            "status": h.status, "etag": h.etag, "last_modified": h.last_modified,
            "content_type": h.content_type, "failures": h.failures, "robots": h.robots,
        })
    } else {
        Value::Null
    };
    json!({
        "id": w.id,
        "kind": w.kind.as_str(),
        "target": w.target,
        "every_secs": secs_value(w.every()),
        "on_delete": if w.kind == Kind::Url { Value::Null } else { json!(w.on_delete().as_str()) },
        "exclude": w.exclude,
        "added_at": w.added_at,
        "state": st.state,
        "error": st.error,
        "last_checked": st.last_checked,
        "last_changed": st.last_changed,
        "next_check": st.next_check,
        "sources": st.sources,
        "totals": st.totals,
        "problems": st.problems,
        "problems_total": st.problems_total,
        "http": http,
    })
}

// ── add ──────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct AddOptions {
    pub every: Option<String>,
    pub exclude: Vec<String>,
    pub on_delete: Option<OnDelete>,
}

/// `sage watch add` (§1.1): validate and record. Never touches the store or the network.
pub fn add(home: &Path, target: &str, opts: &AddOptions) -> Result<WatchDef, WatchError> {
    let paths = WatchPaths::new(home);
    let (kind, target) = if defs::looks_like_url(target) {
        (Kind::Url, defs::normalize_url(target).map_err(WatchError::Invalid)?)
    } else {
        defs::check_path_target(target, home).map_err(WatchError::Invalid)?
    };
    if kind != Kind::Dir && !opts.exclude.is_empty() {
        return Err(WatchError::Invalid("--exclude only applies to directory watches".into()));
    }
    if kind == Kind::Url && opts.on_delete.is_some() {
        return Err(WatchError::Invalid("--on-delete only applies to directory and file watches".into()));
    }
    for p in &opts.exclude {
        if p.trim().is_empty() || p.trim().starts_with('#') || p.contains('\n') {
            return Err(WatchError::Invalid(format!("--exclude {p:?} is not a pattern")));
        }
    }
    let every = match &opts.every {
        Some(e) => {
            let d = defs::parse_duration(e).map_err(|m| WatchError::Invalid(format!("--every: {m}")))?;
            defs::check_every(d, kind).map_err(WatchError::Invalid)?;
            defs::format_duration(d)
        }
        None => defs::format_duration(if kind == Kind::Url { defs::URL_EVERY_DEFAULT } else { defs::PATH_EVERY_DEFAULT }),
    };
    let _guard = paths.lock_defs()?;
    let mut f = WatchFile::load(&paths.defs)?;
    if let Some(w) = f.watches.iter().find(|w| w.target == target) {
        return Err(WatchError::Invalid(format!("{target} is already watched as {}", w.id)));
    }
    let def = WatchDef {
        id: format!("w{}", f.next_id),
        kind,
        target,
        every,
        on_delete: if kind == Kind::Url { None } else { Some(opts.on_delete.unwrap_or(OnDelete::Forget)) },
        exclude: opts.exclude.clone(),
        added_at: now_secs(),
    };
    f.next_id += 1;
    f.watches.push(def.clone());
    f.save(&paths.defs)?;
    Ok(def)
}

// ── list ─────────────────────────────────────────────────────────────────────────────────────

/// `sage watch list --json` (§6.1). Reads only; no store lock, no network.
pub fn list(home: &Path) -> Result<Value, WatchError> {
    let paths = WatchPaths::new(home);
    let f = WatchFile::load(&paths.defs)?;
    let st = State::load(&paths.state);
    let (running, pid) = watcher(&paths);
    let watches: Vec<Value> = f.watches.iter().map(|w| watch_json(w, st.watches.get(&w.id))).collect();
    Ok(json!({ "watcher": { "running": running, "pid": pid }, "watches": watches }))
}

/// The `watch` block of `sage status` (§6.4): `None` when nothing is watched.
pub fn summary(home: &Path) -> Value {
    let paths = WatchPaths::new(home);
    let f = WatchFile::load(&paths.defs).unwrap_or_default();
    let st = State::load(&paths.state);
    let errors = f.watches.iter().filter(|w| st.watches.get(&w.id).is_some_and(|s| s.state == "error")).count();
    let (running, pid) = watcher(&paths);
    json!({ "watches": f.watches.len(), "errors": errors, "running": running, "pid": pid })
}

// ── remove ───────────────────────────────────────────────────────────────────────────────────

/// What `sage watch remove` did.
#[derive(Debug)]
pub struct Removed {
    pub watch: WatchDef,
    pub forgotten: Vec<String>,
}

/// Find the watch `arg` names: an id, then a URL (normalised), then a path (canonical).
fn find<'a>(f: &'a WatchFile, arg: &str) -> Option<&'a WatchDef> {
    if let Some(w) = f.get(arg.trim()) {
        return Some(w);
    }
    if defs::looks_like_url(arg) {
        let n = defs::normalize_url(arg).ok()?;
        return f.watches.iter().find(|w| w.kind == Kind::Url && w.target == n);
    }
    let abs = defs::absolute(arg);
    let canonical = fs::canonicalize(&abs).unwrap_or(abs.clone());
    let lexical = abs.to_string_lossy().trim_end_matches('/').to_string();
    f.watches.iter().find(|w| {
        w.kind != Kind::Url && (Path::new(&w.target) == canonical || w.target == lexical)
    })
}

/// `sage watch remove` (§1.3). With `forget`, the watch leaves `watches.toml` under the store's
/// write lock, then every source it managed that no remaining watch manages is forgotten in the
/// same lock, in one commit.
pub fn remove(home: &Path, arg: &str, forget: bool) -> Result<Removed, WatchError> {
    let paths = WatchPaths::new(home);
    let _guard = paths.lock_defs()?;
    let f = WatchFile::load(&paths.defs)?;
    let Some(def) = find(&f, arg).cloned() else {
        return Err(WatchError::Invalid(format!("no watch matches {arg} (see `sage watch list`)")));
    };
    let write_defs = |paths: &WatchPaths| -> Result<WatchFile, WatchError> {
        let mut now = WatchFile::load(&paths.defs)?;
        now.watches.retain(|w| w.id != def.id);
        now.save(&paths.defs)?;
        Ok(now)
    };
    let mut forgotten = Vec::new();
    if forget {
        let mut sage = Sage::open_at(home)
            .map_err(|e| WatchError::Store(e.to_string()))?
            .with_lock_wait(std::time::Duration::from_secs(30));
        let mut written: Option<Result<WatchFile, WatchError>> = None;
        let outcomes = sage
            .apply_changes(|store| {
                let res = write_defs(&paths);
                let changes = match (&res, store) {
                    (Ok(remaining), Some(store)) => store
                        .source_records()
                        .iter()
                        .filter(|s| def.manages(&s.source) && !remaining.watches.iter().any(|w| w.manages(&s.source)))
                        .map(|s| StoreChange::Remove(s.source.clone()))
                        .collect(),
                    _ => Vec::new(),
                };
                written = Some(res);
                changes
            })
            .map_err(|e| WatchError::Store(lock_message(&e)))?;
        written.expect("the plan ran")?;
        forgotten = outcomes
            .into_iter()
            .filter(|(_, o)| matches!(o, crate::app::ChangeOutcome::Removed { .. }))
            .map(|(s, _)| s)
            .collect();
    } else {
        write_defs(&paths)?;
    }
    // Drop its state, unless a watcher is running (it drops it on its next look at
    // watches.toml, and two writers of state.json would race).
    if let Ok(_lock) = RunLock::acquire_now(&paths) {
        let mut st = State::load(&paths.state);
        if st.watches.remove(&def.id).is_some() {
            st.save(&paths.state)?;
        }
    }
    Ok(Removed { watch: def, forgotten })
}

impl RunLock {
    /// Take the lock only if it is free right now.
    fn acquire_now(paths: &WatchPaths) -> Result<RunLock, WatchError> {
        let f = open_private(&paths.run_lock).map_err(|e| WatchError::Io(e.to_string()))?;
        match f.try_lock() {
            Ok(()) => Ok(RunLock { _file: f }),
            Err(_) => Err(WatchError::Busy { pid: None }),
        }
    }
}

/// A store error, with the lock case in the spec's words.
pub(crate) fn lock_message(e: &crate::app::AppError) -> String {
    if e.is_locked() {
        "the knowledge store's write lock was held by another sage process for more than 30 s; nothing was lost, try again".into()
    } else {
        format!("knowledge store: {e}")
    }
}
