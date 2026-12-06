//! Finding the files `sage learn` should read.
//!
//! Rules:
//! - Only supported extensions ([`SUPPORTED_EXTENSIONS`], case-insensitive).
//! - While walking a directory: skip hidden entries (name starts with `.`), the directories
//!   `target/`, `node_modules/` and `.git/`, and symlinks that point to directories (symlinked
//!   files are followed). Without `recursive`, only a directory's direct files are taken.
//! - Paths named explicitly on the command line are always honoured, even if hidden or
//!   symlinked: the user asked for them.
//! - Files larger than [`MAX_FILE_BYTES`] and entries that can't be read are skipped.
//! - Binaries: a text-format file (`.txt`, `.md`, `.html`, ...) whose first 8 KiB contain a NUL
//!   byte is skipped (unless it starts with a UTF-16 byte-order mark, which SAGE decodes).
//! - Paths that aren't valid UTF-8 are skipped ([`SkipReason::NonUtf8Path`]): sources are keyed
//!   by their path as text, and two such names would collapse into one key.
//! - Output: canonical absolute paths, de-duplicated and sorted.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::{format_for_path, MAX_FILE_BYTES};

/// Directory names never descended into.
pub const IGNORED_DIR_NAMES: &[&str] = &["target", "node_modules", ".git"];

/// Why [`discover_with_skips`] left a path out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// The path doesn't exist.
    NotFound,
    /// It exists but couldn't be read (permissions, broken symlink, I/O error).
    Unreadable(String),
    /// Not a supported file type.
    Unsupported,
    /// Hidden file or directory (name starts with `.`) found while walking a directory.
    Hidden,
    /// `target/`, `node_modules/` or `.git/`.
    IgnoredDirectory,
    /// A symlink to a directory, found while walking. Not followed (avoids loops and
    /// surprise trips out of the tree).
    SymlinkedDirectory,
    /// A subdirectory of a directory argument, and `recursive` was off.
    NotRecursive,
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge { bytes: u64 },
    /// A text-format file that contains binary data (NUL bytes).
    Binary,
    /// Not a regular file or directory (socket, FIFO, device).
    NotAFile,
    /// The path isn't valid UTF-8 (e.g. a Latin-1 file name from an old archive). Sources are
    /// keyed by their path as text, so two such names could collide; SAGE refuses them.
    NonUtf8Path,
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkipReason::NotFound => write!(f, "not found"),
            SkipReason::Unreadable(e) => write!(f, "unreadable: {e}"),
            SkipReason::Unsupported => write!(
                f,
                "unsupported file type (supported: {})",
                super::SUPPORTED_EXTENSIONS.join(", ")
            ),
            SkipReason::Hidden => write!(f, "hidden"),
            SkipReason::IgnoredDirectory => write!(f, "ignored directory"),
            SkipReason::SymlinkedDirectory => write!(f, "symlink to a directory (not followed)"),
            SkipReason::NotRecursive => write!(f, "directory (use --recursive to include it)"),
            SkipReason::TooLarge { bytes } => write!(
                f,
                "too large ({:.1} MB; limit {} MB)",
                *bytes as f64 / (1024.0 * 1024.0),
                MAX_FILE_BYTES / (1024 * 1024)
            ),
            SkipReason::Binary => write!(f, "binary data in a text file"),
            SkipReason::NotAFile => write!(f, "not a regular file"),
            SkipReason::NonUtf8Path => write!(f, "file name isn't valid UTF-8; rename it to learn it"),
        }
    }
}

/// Bytes sniffed for binary content.
const SNIFF_BYTES: u64 = 8 * 1024;

/// Does the start of this text-format file look binary? `Err` if it can't be read.
fn looks_binary(path: &Path) -> std::io::Result<bool> {
    let mut head = Vec::with_capacity(SNIFF_BYTES as usize);
    fs::File::open(path)?
        .take(SNIFF_BYTES)
        .read_to_end(&mut head)?;
    let utf16 = head.starts_with(b"\xFF\xFE") || head.starts_with(b"\xFE\xFF");
    Ok(!utf16 && head.contains(&0))
}

/// One path that was left out, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: SkipReason,
}

/// Result of [`discover_with_skips`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    /// Files to load: canonical absolute paths, sorted, no duplicates.
    pub files: Vec<PathBuf>,
    /// Everything left out, in the order it was met (deterministic).
    pub skipped: Vec<Skipped>,
}

/// The supported files under `paths`. See the module docs for the rules.
pub fn discover(paths: &[PathBuf], recursive: bool) -> Vec<PathBuf> {
    discover_with_skips(paths, recursive).files
}

/// Like [`discover`], but also reports what was skipped and why (for CLI output).
pub fn discover_with_skips(paths: &[PathBuf], recursive: bool) -> Discovery {
    let mut w = Walker {
        recursive,
        files: BTreeSet::new(),
        skipped: Vec::new(),
        seen_skips: HashSet::new(),
        visited_dirs: HashSet::new(),
    };
    for p in paths {
        w.argument(p);
    }
    Discovery {
        files: w.files.into_iter().collect(),
        skipped: w.skipped,
    }
}

struct Walker {
    recursive: bool,
    files: BTreeSet<PathBuf>,
    skipped: Vec<Skipped>,
    seen_skips: HashSet<PathBuf>,
    visited_dirs: HashSet<PathBuf>,
}

impl Walker {
    fn skip(&mut self, path: &Path, reason: SkipReason) {
        if self.seen_skips.insert(path.to_path_buf()) {
            self.skipped.push(Skipped {
                path: path.to_path_buf(),
                reason,
            });
        }
    }

    /// A path the user named: follow symlinks, ignore hidden-ness.
    fn argument(&mut self, path: &Path) {
        match fs::metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A dangling symlink also lands here.
                if fs::symlink_metadata(path).is_ok() {
                    self.skip(path, SkipReason::Unreadable("broken symlink".into()));
                } else {
                    self.skip(path, SkipReason::NotFound);
                }
            }
            Err(e) => self.skip(path, SkipReason::Unreadable(e.to_string())),
            Ok(m) if m.is_dir() => self.walk_dir(path),
            Ok(m) if m.is_file() => self.file(path, &m),
            Ok(_) => self.skip(path, SkipReason::NotAFile),
        }
    }

    fn walk_dir(&mut self, dir: &Path) {
        let canonical = match fs::canonicalize(dir) {
            Ok(c) => c,
            Err(e) => return self.skip(dir, SkipReason::Unreadable(e.to_string())),
        };
        if !self.visited_dirs.insert(canonical) {
            return;
        }
        let read = match fs::read_dir(dir) {
            Ok(r) => r,
            Err(e) => return self.skip(dir, SkipReason::Unreadable(e.to_string())),
        };
        let mut entries = Vec::new();
        for entry in read {
            match entry {
                Ok(e) => entries.push(e),
                Err(e) => self.skip(dir, SkipReason::Unreadable(e.to_string())),
            }
        }
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                self.skip(&path, SkipReason::Hidden);
                continue;
            }
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(e) => {
                    self.skip(&path, SkipReason::Unreadable(e.to_string()));
                    continue;
                }
            };
            if ft.is_symlink() {
                match fs::metadata(&path) {
                    Err(_) => self.skip(&path, SkipReason::Unreadable("broken symlink".into())),
                    Ok(m) if m.is_dir() => self.skip(&path, SkipReason::SymlinkedDirectory),
                    Ok(m) if m.is_file() => self.file(&path, &m),
                    Ok(_) => self.skip(&path, SkipReason::NotAFile),
                }
            } else if ft.is_dir() {
                if IGNORED_DIR_NAMES.contains(&name.as_ref()) {
                    self.skip(&path, SkipReason::IgnoredDirectory);
                } else if !self.recursive {
                    self.skip(&path, SkipReason::NotRecursive);
                } else {
                    self.walk_dir(&path);
                }
            } else if ft.is_file() {
                match entry.metadata() {
                    Ok(m) => self.file(&path, &m),
                    Err(e) => self.skip(&path, SkipReason::Unreadable(e.to_string())),
                }
            } else {
                self.skip(&path, SkipReason::NotAFile);
            }
        }
    }

    fn file(&mut self, path: &Path, meta: &fs::Metadata) {
        if path.to_str().is_none() {
            return self.skip(path, SkipReason::NonUtf8Path);
        }
        let Some(format) = format_for_path(path) else {
            return self.skip(path, SkipReason::Unsupported);
        };
        if meta.len() > MAX_FILE_BYTES {
            return self.skip(path, SkipReason::TooLarge { bytes: meta.len() });
        }
        if format == "pdf" {
            if let Err(e) = fs::File::open(path) {
                return self.skip(path, SkipReason::Unreadable(e.to_string()));
            }
        } else {
            match looks_binary(path) {
                Err(e) => return self.skip(path, SkipReason::Unreadable(e.to_string())),
                Ok(true) => return self.skip(path, SkipReason::Binary),
                Ok(false) => {}
            }
        }
        match fs::canonicalize(path) {
            Ok(c) if c.to_str().is_none() => self.skip(path, SkipReason::NonUtf8Path),
            Ok(c) => {
                self.files.insert(c);
            }
            Err(e) => self.skip(path, SkipReason::Unreadable(e.to_string())),
        }
    }
}
