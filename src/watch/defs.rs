//! Watch definitions: `watch/watches.toml` (WATCH_SPEC §6.2), durations, URL normalisation and
//! the checks `sage watch add` makes (§1.1).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{atomic_write, WatchError};
use crate::ingest;

/// Directory and file watches: default `--every`, and its bounds.
pub const PATH_EVERY_DEFAULT: Duration = Duration::from_secs(5);
const PATH_EVERY_MIN: Duration = Duration::from_secs(1);
const PATH_EVERY_MAX: Duration = Duration::from_secs(86_400);
/// URL watches: default `--every`, and its bounds.
pub const URL_EVERY_DEFAULT: Duration = Duration::from_secs(6 * 3600);
const URL_EVERY_MIN: Duration = Duration::from_secs(15 * 60);
const URL_EVERY_MAX: Duration = Duration::from_secs(30 * 86_400);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Dir,
    File,
    Url,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Dir => "dir",
            Kind::File => "file",
            Kind::Url => "url",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnDelete {
    Forget,
    Keep,
}

impl OnDelete {
    pub fn as_str(self) -> &'static str {
        match self {
            OnDelete::Forget => "forget",
            OnDelete::Keep => "keep",
        }
    }
}

/// One `[[watch]]` of `watches.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WatchDef {
    pub id: String,
    pub kind: Kind,
    /// Canonical path, or normalised URL.
    pub target: String,
    /// As written (`5s`, `6h`, ...).
    pub every: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_delete: Option<OnDelete>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub added_at: u64,
}

impl WatchDef {
    pub fn every(&self) -> Duration {
        parse_duration(&self.every).unwrap_or(match self.kind {
            Kind::Url => URL_EVERY_DEFAULT,
            _ => PATH_EVERY_DEFAULT,
        })
    }

    pub fn on_delete(&self) -> OnDelete {
        self.on_delete.unwrap_or(OnDelete::Forget)
    }

    /// Does this watch manage `source` (§3.8)? A directory watch every path inside its root, a
    /// file watch its file, a URL watch its URL.
    pub fn manages(&self, source: &str) -> bool {
        match self.kind {
            Kind::Dir => is_under(source, &self.target),
            Kind::File | Kind::Url => source == self.target,
        }
    }

    fn validate(&self) -> Result<(), String> {
        let every = parse_duration(&self.every).map_err(|e| format!("{}: every: {e}", self.id))?;
        match self.kind {
            Kind::Url => {
                let n = normalize_url(&self.target).map_err(|e| format!("{}: {e}", self.id))?;
                if n != self.target {
                    return Err(format!("{}: the URL is not normalised (expected {n})", self.id));
                }
                check_every(every, Kind::Url).map_err(|e| format!("{}: {e}", self.id))?;
            }
            Kind::Dir | Kind::File => {
                if !Path::new(&self.target).is_absolute() {
                    return Err(format!("{}: target must be an absolute path", self.id));
                }
                // `add` refuses it; a hand edit mustn't walk the whole filesystem either.
                if Path::new(&self.target).parent().is_none() {
                    return Err(format!("{}: refusing to watch / (choose the folders you mean)", self.id));
                }
                check_every(every, self.kind).map_err(|e| format!("{}: {e}", self.id))?;
            }
        }
        Ok(())
    }
}

/// `source` is `root` or lies below it.
pub fn is_under(source: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    source.len() > root.len() && source.starts_with(root) && source.as_bytes()[root.len()] == b'/'
}

/// `watches.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WatchFile {
    #[serde(default = "one")]
    pub next_id: u64,
    #[serde(default, rename = "watch")]
    pub watches: Vec<WatchDef>,
}

fn one() -> u64 {
    1
}

impl WatchFile {
    /// Read `path` (missing: no watches). A file that doesn't parse or holds an invalid watch
    /// is an error.
    pub fn load(path: &Path) -> Result<Self, WatchError> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(WatchFile { next_id: 1, watches: Vec::new() }),
            Err(e) => return Err(WatchError::Defs(format!("{}: {e}", path.display()))),
        };
        let mut f: WatchFile = toml::from_str(&text).map_err(|e| WatchError::Defs(format!("{}: {e}", path.display())))?;
        let mut ids = std::collections::HashSet::new();
        for w in &f.watches {
            w.validate().map_err(|e| WatchError::Defs(format!("{}: {e}", path.display())))?;
            if !ids.insert(w.id.clone()) {
                return Err(WatchError::Defs(format!("{}: the id {} is used twice", path.display(), w.id)));
            }
            // Ids are never reused: a hand-edited next_id that is too low is raised.
            if let Some(n) = w.id.strip_prefix('w').and_then(|n| n.parse::<u64>().ok()) {
                f.next_id = f.next_id.max(n + 1);
            }
        }
        f.next_id = f.next_id.max(1);
        Ok(f)
    }

    pub fn save(&self, path: &Path) -> Result<(), WatchError> {
        let body = toml::to_string(self).map_err(|e| WatchError::Io(format!("{}: {e}", path.display())))?;
        let text = format!("# Written by `sage watch add` / `sage watch remove`.\n{body}");
        atomic_write(path, text.as_bytes(), true).map_err(|e| WatchError::Io(format!("{}: {e}", path.display())))
    }

    pub fn get(&self, id: &str) -> Option<&WatchDef> {
        self.watches.iter().find(|w| w.id == id)
    }
}

// ── Durations ────────────────────────────────────────────────────────────────────────────────

/// `90s`, `30m`, `6h`, `1d`, fractions allowed (`0.5s`), or a bare number of seconds.
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let t = s.trim();
    let (num, unit) = match t.char_indices().find(|(_, c)| c.is_ascii_alphabetic()) {
        Some((i, _)) => (&t[..i], &t[i..]),
        None => (t, "s"),
    };
    let mult = match unit {
        "s" => 1.0,
        "m" => 60.0,
        "h" => 3600.0,
        "d" => 86_400.0,
        _ => return Err(format!("'{s}' is not a duration (use 90s, 30m, 6h, 1d or a number of seconds)")),
    };
    let valid = !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit() || c == '.')
        && num.matches('.').count() <= 1
        && !num.starts_with('.')
        && !num.ends_with('.');
    let n: f64 = if valid { num.parse().map_err(|_| format!("'{s}' is not a duration"))? } else {
        return Err(format!("'{s}' is not a duration (use 90s, 30m, 6h, 1d or a number of seconds)"));
    };
    let secs = n * mult;
    if !secs.is_finite() || secs > 1e9 {
        return Err(format!("'{s}' is too long"));
    }
    Ok(Duration::from_secs_f64(secs))
}

/// Short form of a duration for messages: `5s`, `15m`, `6h`, `1d`, `1.5s`.
pub fn format_duration(d: Duration) -> String {
    let s = d.as_secs_f64();
    for (unit, n) in [("d", 86_400.0), ("h", 3600.0), ("m", 60.0)] {
        if s >= n && (s / n).fract() == 0.0 {
            return format!("{}{unit}", (s / n) as u64);
        }
    }
    if s.fract() == 0.0 {
        format!("{}s", s as u64)
    } else {
        format!("{}s", (s * 1000.0).round() / 1000.0)
    }
}

/// `--every` bounds (§1.1).
pub fn check_every(d: Duration, kind: Kind) -> Result<(), String> {
    let (min, max) = match kind {
        Kind::Url => (URL_EVERY_MIN, URL_EVERY_MAX),
        Kind::Dir | Kind::File => (PATH_EVERY_MIN, PATH_EVERY_MAX),
    };
    if d < min || d > max {
        let what = if kind == Kind::Url { "a URL" } else { "a directory or file" };
        return Err(format!(
            "--every {} is out of range for {what} ({} to {})",
            format_duration(d),
            format_duration(min),
            format_duration(max)
        ));
    }
    Ok(())
}

// ── URLs ─────────────────────────────────────────────────────────────────────────────────────

/// Does `arg` look like a URL (`scheme://...`) rather than a path?
pub fn looks_like_url(arg: &str) -> bool {
    match arg.find("://") {
        Some(i) if i > 0 => {
            let scheme = &arg[..i];
            scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        _ => false,
    }
}

/// Normalise an `http`/`https` URL (§1.1): scheme and host lower-cased, default port dropped,
/// an empty path becomes `/`, the fragment dropped, the query kept. Credentials are refused.
pub fn normalize_url(arg: &str) -> Result<String, String> {
    let mut u = reqwest::Url::parse(arg.trim()).map_err(|e| format!("not a valid URL ({e}): {arg}"))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(format!("only http:// and https:// URLs can be watched, not {}:", u.scheme()));
    }
    if u.host_str().is_none_or(str::is_empty) {
        return Err(format!("the URL has no host: {arg}"));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("URLs with credentials (user:password@) can't be watched".into());
    }
    u.set_fragment(None);
    Ok(u.to_string())
}

// ── Paths ────────────────────────────────────────────────────────────────────────────────────

/// A path argument as an absolute path (`~` expanded, relative to the current directory).
pub fn absolute(arg: &str) -> PathBuf {
    let p = crate::paths::expand_tilde(arg);
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
    }
}

/// Check a directory or file target for `sage watch add` and return its kind and canonical
/// path (§1.1).
pub fn check_path_target(arg: &str, data_dir: &Path) -> Result<(Kind, String), String> {
    let path = absolute(arg);
    let canonical = fs::canonicalize(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{} doesn't exist", path.display()),
        _ => format!("{}: {e}", path.display()),
    })?;
    let Some(text) = canonical.to_str() else {
        return Err(format!("{}: {}", canonical.display(), ingest::SkipReason::NonUtf8Path));
    };
    let meta = fs::metadata(&canonical).map_err(|e| format!("{}: {e}", canonical.display()))?;
    if canonical == Path::new("/") {
        return Err("refusing to watch / (choose the folders you mean)".into());
    }
    if let Some(home) = crate::paths::user_home_dir().and_then(|h| fs::canonicalize(h).ok()) {
        if canonical == home {
            return Err(format!("refusing to watch your home directory {} itself (choose the folders you mean)", home.display()));
        }
    }
    let data = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    if canonical == data || canonical.starts_with(&data) {
        return Err(format!("{} is SAGE's data directory (or inside it); it can't be watched", canonical.display()));
    }
    if meta.is_dir() {
        fs::read_dir(&canonical).map_err(|e| format!("{}: can't be read: {e}", canonical.display()))?;
        Ok((Kind::Dir, text.to_string()))
    } else if meta.is_file() {
        if ingest::format_for_path(&canonical).is_none() {
            return Err(format!(
                "{}: unsupported file type (supported: {})",
                canonical.display(),
                ingest::SUPPORTED_EXTENSIONS.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(", ")
            ));
        }
        fs::File::open(&canonical).map_err(|e| format!("{}: can't be read: {e}", canonical.display()))?;
        Ok((Kind::File, text.to_string()))
    } else {
        Err(format!("{} is neither a directory nor a regular file", canonical.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("90s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_duration("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_duration("6h").unwrap(), Duration::from_secs(21600));
        assert_eq!(parse_duration("1d").unwrap(), Duration::from_secs(86400));
        assert_eq!(parse_duration("0.5s").unwrap(), Duration::from_millis(500));
        assert_eq!(parse_duration("899").unwrap(), Duration::from_secs(899));
        for bad in ["", "s", "5x", "-1s", ".5s", "1..2s", "1e3s", "5 s s"] {
            assert!(parse_duration(bad).is_err(), "{bad}");
        }
        assert_eq!(format_duration(Duration::from_secs(21600)), "6h");
        assert_eq!(format_duration(Duration::from_secs(90)), "90s");
        assert_eq!(format_duration(Duration::from_millis(1500)), "1.5s");
    }

    #[test]
    fn every_bounds() {
        assert!(check_every(Duration::from_secs(899), Kind::Url).is_err());
        assert!(check_every(Duration::from_secs(900), Kind::Url).is_ok());
        assert!(check_every(Duration::from_secs(0), Kind::Dir).is_err());
        assert!(check_every(Duration::from_secs(2 * 86400), Kind::Dir).is_err());
        assert!(check_every(Duration::from_secs(86400), Kind::File).is_ok());
    }

    #[test]
    fn urls() {
        assert_eq!(normalize_url("HTTP://127.0.0.1:80/Docs/Page.html?q=1#section").unwrap(), "http://127.0.0.1/Docs/Page.html?q=1");
        assert_eq!(normalize_url("https://Example.ORG").unwrap(), "https://example.org/");
        assert_eq!(normalize_url("https://example.org:443/a").unwrap(), "https://example.org/a");
        assert_eq!(normalize_url("https://example.org:8443/a").unwrap(), "https://example.org:8443/a");
        assert!(normalize_url("ftp://127.0.0.1/x").is_err());
        assert!(normalize_url("file:///etc/hostname").is_err());
        assert!(normalize_url("http://user:pw@127.0.0.1/").is_err());
        assert!(normalize_url("http://user@127.0.0.1/").is_err());
        assert!(looks_like_url("file:///etc/hostname"));
        assert!(looks_like_url("HTTP://x"));
        assert!(!looks_like_url("notes/a://b"));
        assert!(!looks_like_url("/tmp/x"));
    }

    #[test]
    fn under() {
        assert!(is_under("/a/b/c.md", "/a/b"));
        assert!(is_under("/a/b/c.md", "/a/b/"));
        assert!(!is_under("/a/bc/c.md", "/a/b"));
        assert!(!is_under("/a/b", "/a/b"));
    }

    #[test]
    fn watches_toml_roundtrip_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("watches.toml");
        let f = WatchFile {
            next_id: 3,
            watches: vec![
                WatchDef {
                    id: "w1".into(),
                    kind: Kind::Dir,
                    target: "/home/me/notes".into(),
                    every: "5s".into(),
                    on_delete: Some(OnDelete::Forget),
                    exclude: vec!["drafts/".into()],
                    added_at: 1,
                },
                WatchDef {
                    id: "w2".into(),
                    kind: Kind::Url,
                    target: "https://example.org/docs/".into(),
                    every: "6h".into(),
                    on_delete: None,
                    exclude: vec![],
                    added_at: 1,
                },
            ],
        };
        f.save(&p).unwrap();
        assert_eq!(WatchFile::load(&p).unwrap(), f);
        fs::write(&p, "next_id = 1\n[[watch]]\nid = \"w7\"\nkind = \"dir\"\ntarget = \"/x\"\nevery = \"5s\"\n").unwrap();
        assert_eq!(WatchFile::load(&p).unwrap().next_id, 8, "next_id is raised past the ids in use");
        fs::write(&p, "[[watch]]\nid = \"w1\"\nkind = \"url\"\ntarget = \"https://x.org/\"\nevery = \"1m\"\n").unwrap();
        assert!(WatchFile::load(&p).is_err(), "a URL every minute is refused on load too");
        fs::write(&p, "[[watch]]\nid = \"w1\"\nkind = \"dir\"\ntarget = \"/\"\nevery = \"5s\"\n").unwrap();
        assert!(WatchFile::load(&p).is_err(), "a hand-edited watch of / is refused");
        fs::write(&p, "this is not toml [").unwrap();
        assert!(WatchFile::load(&p).is_err());
        assert_eq!(WatchFile::load(&dir.path().join("none.toml")).unwrap().watches.len(), 0);
    }
}
