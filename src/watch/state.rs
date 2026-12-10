//! `watch/state.json` (WATCH_SPEC §2, §6.1): each watch's status, a per-file cache, and the
//! robots.txt cache. Only a cache: the knowledge store is the truth about what is learned, and
//! deleting this file is always safe.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::robots::Rule;
use super::{atomic_write, WatchError};

/// Problems kept per watch (`problems_total` counts them all).
pub const MAX_PROBLEMS: usize = 100;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub watches: BTreeMap<String, WatchStatus>,
    /// Canonical path → what the watcher last saw of that file.
    #[serde(default)]
    pub files: BTreeMap<String, FileEntry>,
    /// `scheme://host[:port]` → robots.txt rules.
    #[serde(default)]
    pub robots: BTreeMap<String, RobotsEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub added: u64,
    pub replaced: u64,
    pub moved: u64,
    pub forgotten: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub path: String,
    /// `skipped` or `error`.
    pub kind: String,
    pub reason: String,
}

impl Problem {
    pub fn skipped(path: &str, reason: impl Into<String>) -> Problem {
        Problem { path: path.to_string(), kind: "skipped".into(), reason: reason.into() }
    }

    pub fn error(path: &str, reason: impl Into<String>) -> Problem {
        Problem { path: path.to_string(), kind: "error".into(), reason: reason.into() }
    }

    pub fn is_error(&self) -> bool {
        self.kind == "error"
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HttpState {
    pub status: Option<u16>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
    pub failures: u32,
    /// `allowed`, `disallowed` or `unknown`.
    pub robots: String,
}

impl Default for HttpState {
    fn default() -> Self {
        HttpState { status: None, etag: None, last_modified: None, content_type: None, failures: 0, robots: "unknown".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WatchStatus {
    /// `new`, `ok` or `error`.
    pub state: String,
    pub error: Option<String>,
    pub last_checked: Option<u64>,
    pub last_changed: Option<u64>,
    pub next_check: Option<u64>,
    pub sources: usize,
    pub totals: Totals,
    pub problems: Vec<Problem>,
    pub problems_total: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<HttpState>,
}

impl Default for WatchStatus {
    fn default() -> Self {
        WatchStatus {
            state: "new".into(),
            error: None,
            last_checked: None,
            last_changed: None,
            next_check: None,
            sources: 0,
            totals: Totals::default(),
            problems: Vec::new(),
            problems_total: 0,
            http: None,
        }
    }
}

impl WatchStatus {
    pub fn set_problems(&mut self, mut problems: Vec<Problem>) {
        problems.sort_by(|a, b| a.path.cmp(&b.path));
        problems.dedup();
        self.problems_total = problems.len();
        problems.truncate(MAX_PROBLEMS);
        self.problems = problems;
    }
}

/// What the watcher knows about one file: the metadata it last saw, since when (`seen`, Unix
/// seconds), the content hash of those bytes if it read them, the problem they had, and when
/// the file went missing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub size: u64,
    pub mtime_ns: i64,
    pub ctime_ns: i64,
    pub ino: u64,
    pub seen: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_since: Option<f64>,
    /// A deletion kept by `--on-delete keep` was reported.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RobotsEntry {
    pub fetched_at: u64,
    pub rules: Vec<Rule>,
}

impl State {
    /// Read `path`; a missing or unreadable file is an empty state (it is only a cache).
    pub fn load(path: &Path) -> State {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), WatchError> {
        let bytes = serde_json::to_vec(self).map_err(|e| WatchError::Io(format!("{}: {e}", path.display())))?;
        atomic_write(path, &bytes, false).map_err(|e| WatchError::Io(format!("{}: {e}", path.display())))
    }
}
