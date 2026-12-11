//! Walking a watched root (WATCH_SPEC §3.2, §3.6, §3.7): which files are included, with
//! their metadata, and what is reported. Nothing is read here but directories and metadata.

use std::fs;
use std::path::{Path, PathBuf};

use super::defs::{Kind, WatchDef};
use super::ignore::Rules;
use super::state::{FileEntry, Problem};

/// What tells one version of a file from another without reading it: size, mtime, ctime and
/// inode (ctime catches a same-size edit with the mtime put back).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    pub size: u64,
    pub mtime_ns: i64,
    pub ctime_ns: i64,
    pub ino: u64,
}

impl Meta {
    pub fn of(m: &fs::Metadata) -> Meta {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Meta {
                size: m.len(),
                mtime_ns: m.mtime().saturating_mul(1_000_000_000).saturating_add(m.mtime_nsec()),
                ctime_ns: m.ctime().saturating_mul(1_000_000_000).saturating_add(m.ctime_nsec()),
                ino: m.ino(),
            }
        }
        #[cfg(not(unix))]
        {
            let ns = |t: std::io::Result<std::time::SystemTime>| {
                t.ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i64)
                    .unwrap_or(0)
            };
            Meta { size: m.len(), mtime_ns: ns(m.modified()), ctime_ns: ns(m.created()), ino: 0 }
        }
    }

    pub fn of_entry(e: &FileEntry) -> Meta {
        Meta { size: e.size, mtime_ns: e.mtime_ns, ctime_ns: e.ctime_ns, ino: e.ino }
    }

    pub fn entry(self, seen: f64) -> FileEntry {
        FileEntry {
            size: self.size,
            mtime_ns: self.mtime_ns,
            ctime_ns: self.ctime_ns,
            ino: self.ino,
            seen,
            hash: None,
            problem: None,
            missing_since: None,
            kept: false,
        }
    }
}

/// One root's scan.
#[derive(Debug, Default)]
pub struct Walk {
    /// Included files: canonical path and metadata (of the target, for a symlinked file).
    pub files: Vec<(String, Meta)>,
    pub problems: Vec<Problem>,
    /// Directories that couldn't be listed: everything learned below them is kept.
    pub protected: Vec<String>,
    /// Hidden, ignored, unsupported entries (only counted).
    pub ignored: usize,
}

/// Resolve a watch's root again (§3.7). `Err` is the root problem (nothing is learned or
/// forgotten for the watch); `Ok(None)` is a file watch whose file is gone (a deletion).
pub fn resolve_root(w: &WatchDef) -> Result<Option<Meta>, String> {
    let target = Path::new(&w.target);
    match w.kind {
        Kind::Dir => {
            let meta = fs::metadata(target).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => "the watched folder is missing; nothing is forgotten until it is back".to_string(),
                _ => format!("the watched folder can't be read: {e}"),
            })?;
            let canonical = fs::canonicalize(target).map_err(|e| format!("the watched folder can't be resolved: {e}"))?;
            if canonical != target {
                return Err(format!("the watched folder now resolves to {}; nothing is learned or forgotten", canonical.display()));
            }
            if !meta.is_dir() {
                return Err("the watched path is no longer a directory".into());
            }
            let mut entries = fs::read_dir(target).map_err(|e| format!("the watched folder can't be read: {e}"))?;
            if entries.next().is_none() {
                return Err("the watched folder is empty (an unmounted drive?); nothing is forgotten".into());
            }
            Ok(None)
        }
        Kind::File => {
            let parent = target.parent().unwrap_or(Path::new("/"));
            match fs::metadata(parent) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => return Err("the watched file's folder is no longer a directory".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err("the watched file's folder is missing; nothing is forgotten until it is back".into())
                }
                Err(e) => return Err(format!("the watched file's folder can't be read: {e}")),
            }
            match fs::symlink_metadata(target) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(format!("the watched file can't be read: {e}")),
                Ok(_) => {}
            }
            let canonical = match fs::canonicalize(target) {
                Ok(c) => c,
                // A broken symlink in its place: the file is gone.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(format!("the watched file can't be resolved: {e}")),
            };
            if canonical != target {
                return Err(format!("the watched file now resolves to {}; nothing is learned or forgotten", canonical.display()));
            }
            let m = fs::metadata(target).map_err(|e| format!("the watched file can't be read: {e}"))?;
            if !m.is_file() {
                return Err("the watched path is no longer a regular file".into());
            }
            Ok(Some(Meta::of(&m)))
        }
        Kind::Url => Ok(None),
    }
}

/// Walk a directory root (canonical) with its rules.
pub fn walk_dir(root: &Path, rules: &Rules) -> Walk {
    let mut w = Walk::default();
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel_dir)) = stack.pop() {
        let read = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(e) => {
                let d = dir.to_string_lossy().into_owned();
                w.problems.push(Problem::error(&d, format!("can't be listed: {e}; what was learned below it is kept")));
                w.protected.push(d);
                continue;
            }
        };
        for entry in read {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    let d = dir.to_string_lossy().into_owned();
                    w.problems.push(Problem::error(&d, format!("can't be listed: {e}; what was learned below it is kept")));
                    w.protected.push(d);
                    break;
                }
            };
            let path = entry.path();
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                if !entry.file_name().to_string_lossy().starts_with('.') {
                    w.problems.push(Problem::skipped(&path.to_string_lossy(), crate::ingest::SkipReason::NonUtf8Path.to_string()));
                }
                continue;
            };
            let rel = if rel_dir.is_empty() { name.clone() } else { format!("{rel_dir}/{name}") };
            let Ok(ft) = entry.file_type() else {
                w.problems.push(Problem::error(&path.to_string_lossy(), "can't be read"));
                continue;
            };
            if ft.is_dir() {
                if rules.entry_ignored(&rel, true).is_some() {
                    w.ignored += 1;
                } else {
                    stack.push((path, rel));
                }
            } else if ft.is_file() {
                if rules.entry_ignored(&rel, false).is_some() {
                    w.ignored += 1;
                    continue;
                }
                match entry.metadata() {
                    Ok(m) => w.files.push((path.to_string_lossy().into_owned(), Meta::of(&m))),
                    Err(e) => w.problems.push(Problem::error(&path.to_string_lossy(), format!("can't be read: {e}"))),
                }
            } else if ft.is_symlink() {
                symlink(root, &path, &rel, rules, &mut w);
            } else {
                w.ignored += 1;
            }
        }
    }
    w.files.sort_by(|a, b| a.0.cmp(&b.0));
    w.files.dedup_by(|a, b| a.0 == b.0);
    w
}

/// A symlink below the root (§3.6): directories are never followed; a file is followed only
/// if its canonical target is inside the root and not ignored there.
fn symlink(root: &Path, path: &Path, rel: &str, rules: &Rules, w: &mut Walk) {
    let shown = path.to_string_lossy().into_owned();
    let target = fs::metadata(path);
    let is_dir = target.as_ref().is_ok_and(|m| m.is_dir());
    if rules.entry_ignored(rel, is_dir).is_some() {
        w.ignored += 1;
        return;
    }
    let m = match target {
        Ok(m) => m,
        Err(_) => {
            w.problems.push(Problem::skipped(&shown, "broken symlink"));
            return;
        }
    };
    if m.is_dir() || !m.is_file() {
        // Symlinked directories are never followed (no loops, no escaping).
        w.ignored += 1;
        return;
    }
    let Ok(canonical) = fs::canonicalize(path) else {
        w.problems.push(Problem::skipped(&shown, "broken symlink"));
        return;
    };
    let inside = canonical.strip_prefix(root).ok().and_then(|r| r.to_str()).filter(|r| !r.is_empty()).map(str::to_string);
    match inside {
        None => w.problems.push(Problem::skipped(&shown, "symlink to a file outside the watched folder (not followed)")),
        Some(r) if rules.path_ignored(&r).is_some() => w.ignored += 1,
        Some(_) => match canonical.to_str() {
            Some(c) => w.files.push((c.to_string(), Meta::of(&m))),
            None => w.problems.push(Problem::skipped(&shown, crate::ingest::SkipReason::NonUtf8Path.to_string())),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_follows_the_rules() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.md"), "# S\n\nx\n").unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.md"), "# A\n\nx\n").unwrap();
        fs::write(root.join("sub/b.txt"), "b\n").unwrap();
        fs::write(root.join(".h.md"), "h\n").unwrap();
        fs::write(root.join("x.json"), "{}").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("a.md", root.join("link.md")).unwrap();
            std::os::unix::fs::symlink(outside.path().join("secret.md"), root.join("out.md")).unwrap();
            std::os::unix::fs::symlink(root.join("nope.md"), root.join("broken.md")).unwrap();
            std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
        }
        let w = walk_dir(&root, &Rules::default());
        let files: Vec<&str> = w.files.iter().map(|(p, _)| p.as_str()).collect();
        let a = root.join("a.md");
        let b = root.join("sub/b.txt");
        assert_eq!(files, vec![a.to_str().unwrap(), b.to_str().unwrap()]);
        #[cfg(unix)]
        {
            let skipped: Vec<&str> = w.problems.iter().map(|p| p.path.as_str()).collect();
            assert!(skipped.contains(&root.join("out.md").to_str().unwrap()));
            assert!(skipped.contains(&root.join("broken.md").to_str().unwrap()));
        }
    }
}
