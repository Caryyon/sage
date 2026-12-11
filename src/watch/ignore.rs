//! Ignore rules of a directory watch (WATCH_SPEC §3.2, §3.3): hidden names, `.git`,
//! `node_modules`, `target`, unsupported extensions, and the patterns of `<root>/.sageignore`
//! plus `--exclude`.

use std::path::Path;

use crate::ingest;

/// One pattern line.
#[derive(Clone, Debug, PartialEq)]
struct Pattern {
    /// Components (split on `/`).
    parts: Vec<String>,
    /// Contains a `/` other than a trailing one: matched against the whole relative path.
    anchored: bool,
    /// Ends in `/`: matches directories only.
    dir_only: bool,
}

impl Pattern {
    fn parse(line: &str) -> Option<Pattern> {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            return None;
        }
        let dir_only = t.ends_with('/');
        let body = t.trim_end_matches('/');
        let anchored = body.contains('/');
        let body = body.trim_start_matches('/');
        if body.is_empty() {
            return None;
        }
        let parts = body.split('/').filter(|p| !p.is_empty()).map(str::to_string).collect();
        Some(Pattern { parts, anchored, dir_only })
    }

    /// Does the pattern match the path `comps` (relative to the root), which is a directory
    /// when `is_dir`?
    fn matches(&self, comps: &[&str], is_dir: bool) -> bool {
        if self.dir_only && !is_dir {
            return false;
        }
        if self.anchored {
            let parts: Vec<&str> = self.parts.iter().map(String::as_str).collect();
            match_parts(&parts, comps)
        } else {
            comps.last().is_some_and(|name| glob(self.parts[0].as_str(), name))
        }
    }
}

/// `pat` components against path components; `**` is any number of components.
fn match_parts(pat: &[&str], path: &[&str]) -> bool {
    match pat.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|i| match_parts(rest, &path[i..])),
        Some((p, rest)) => path.split_first().is_some_and(|(c, prest)| glob(p, c) && match_parts(rest, prest)),
    }
}

/// `*` any characters, `?` one character (never `/`: components are matched one at a time).
fn glob(pat: &str, name: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Why a path below a root is not learned (§3.2, §3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ignored {
    Hidden,
    IgnoredDirectory,
    Pattern,
    Unsupported,
    DataDir,
}

/// The ignore rules of one directory watch.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    patterns: Vec<Pattern>,
    /// The SAGE data directory, relative to the root, when it is inside the root.
    data_rel: Option<String>,
}

impl Rules {
    /// The rules of a root: `<root>/.sageignore` (if readable) and `exclude`. `data_dir` is
    /// the canonical SAGE data directory.
    pub fn load(root: &Path, exclude: &[String], data_dir: &Path) -> Rules {
        let mut lines: Vec<String> = std::fs::read_to_string(root.join(".sageignore"))
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default();
        lines.extend(exclude.iter().cloned());
        let data_rel = data_dir.strip_prefix(root).ok().and_then(|r| r.to_str()).filter(|r| !r.is_empty()).map(str::to_string);
        Rules { patterns: lines.iter().filter_map(|l| Pattern::parse(l)).collect(), data_rel }
    }

    #[cfg(test)]
    fn from_lines(lines: &[&str]) -> Rules {
        Rules { patterns: lines.iter().filter_map(|l| Pattern::parse(l)).collect(), data_rel: None }
    }

    /// Is the entry `rel` (relative to the root, `/`-separated) ignored, given that it is a
    /// directory when `is_dir`? Only the entry itself is checked (the walk prunes directories);
    /// see [`Self::path_ignored`] for a whole path.
    pub fn entry_ignored(&self, rel: &str, is_dir: bool) -> Option<Ignored> {
        let comps: Vec<&str> = rel.split('/').filter(|c| !c.is_empty()).collect();
        let name = comps.last()?;
        if name.starts_with('.') {
            return Some(Ignored::Hidden);
        }
        if is_dir && ingest::IGNORED_DIR_NAMES.contains(name) {
            return Some(Ignored::IgnoredDirectory);
        }
        if is_dir && self.data_rel.as_deref() == Some(rel) {
            return Some(Ignored::DataDir);
        }
        if self.patterns.iter().any(|p| p.matches(&comps, is_dir)) {
            return Some(Ignored::Pattern);
        }
        if !is_dir && ingest::format_for_path(Path::new(name)).is_none() {
            return Some(Ignored::Unsupported);
        }
        None
    }

    /// Is the file `rel` ignored, by itself or by any directory above it?
    pub fn path_ignored(&self, rel: &str) -> Option<Ignored> {
        let comps: Vec<&str> = rel.split('/').filter(|c| !c.is_empty()).collect();
        for i in 1..=comps.len() {
            let is_dir = i < comps.len();
            if let Some(why) = self.entry_ignored(&comps[..i].join("/"), is_dir) {
                return Some(why);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("*.md", "a.md"));
        assert!(glob("scratch*", "scratch1.md"));
        assert!(glob("?.md", "a.md"));
        assert!(!glob("?.md", "ab.md"));
        assert!(glob("*.secret.md", "plan.secret.md"));
        assert!(!glob("*.secret.md", "plan.md"));
        assert!(glob("*", ""));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*b*c", "aXXbYY"));
    }

    #[test]
    fn spec_examples() {
        let r = Rules::from_lines(&["# comment line", "", "drafts/", "*.secret.md", "/top.md", "  deep/**/c.md  ", "scratch*"]);
        for ok in ["keep.md", "sub/top.md", "deep/a/other.md", "deep/c.md.txt"] {
            assert_eq!(r.path_ignored(ok), None, "{ok}");
        }
        for (bad, why) in [
            (".hidden.md", Ignored::Hidden),
            (".hdir/x.md", Ignored::Hidden),
            (".git/y.md", Ignored::Hidden),
            ("node_modules/z.md", Ignored::IgnoredDirectory),
            ("target/t.md", Ignored::IgnoredDirectory),
            ("sub/node_modules/z2.md", Ignored::IgnoredDirectory),
            ("drafts/d.md", Ignored::Pattern),
            ("sub/drafts/d2.md", Ignored::Pattern),
            ("notes/plan.secret.md", Ignored::Pattern),
            ("top.md", Ignored::Pattern),
            ("deep/a/b/c.md", Ignored::Pattern),
            ("deep/c.md", Ignored::Pattern),
            ("scratch1.md", Ignored::Pattern),
            ("sub/scratch2.md", Ignored::Pattern),
            ("data.json", Ignored::Unsupported),
        ] {
            assert_eq!(r.path_ignored(bad), Some(why), "{bad}");
        }
        // A directory-only pattern doesn't match a file of that name.
        assert_eq!(Rules::from_lines(&["drafts/"]).path_ignored("drafts"), Some(Ignored::Unsupported));
        assert_eq!(Rules::from_lines(&["drafts/"]).path_ignored("x/drafts.md"), None);
        // `x/**` excludes everything below x.
        assert_eq!(Rules::from_lines(&["x/**"]).path_ignored("x/a/b.md"), Some(Ignored::Pattern));
        assert_eq!(Rules::from_lines(&["**/b.md"]).path_ignored("b.md"), Some(Ignored::Pattern));
        assert_eq!(Rules::from_lines(&["a/**/b"]).path_ignored("a/b/c.md"), Some(Ignored::Pattern));
    }

    #[test]
    fn data_dir_inside_root() {
        let r = Rules::load(Path::new("/r"), &[], Path::new("/r/state/sage"));
        assert_eq!(r.path_ignored("state/sage/knowledge.md"), Some(Ignored::DataDir));
        assert_eq!(r.path_ignored("state/other.md"), None);
    }
}
