//! Which files the MCP `learn` tool may read: only those inside a directory listed in
//! `[mcp] learn_roots`.
//!
//! A client's model can be steered by text it reads (prompt injection). If it could learn any
//! path, it could pull `~/.ssh/config` or a `.env` file into memory and then read it back with
//! `search`. So every path is resolved to its canonical form (absolute, `..` and symlinks
//! resolved) and must lie inside a canonicalised root, and no component below that root may be
//! hidden (start with `.`), so `.env`, `.git/` or `.aws/` inside an allowed tree stay out too.
//! Every file found by walking a directory is checked the same way, because the walk follows
//! symlinked files (which may point outside the root).

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::paths;

/// One configured root and what it resolves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// As written in `config.toml`.
    pub configured: String,
    /// The canonical directory, or why the entry can't be used.
    pub resolved: Result<PathBuf, String>,
}

/// Resolve the configured roots (`~/...` allowed; relative paths are not).
pub fn resolve(configured: &[String]) -> Vec<Root> {
    configured
        .iter()
        .map(|c| {
            let t = c.trim();
            let resolved = if t.is_empty() {
                Err("empty entry".to_string())
            } else {
                let p = paths::expand_tilde(t);
                if !p.is_absolute() {
                    Err("not an absolute path".to_string())
                } else {
                    match fs::canonicalize(&p) {
                        Ok(c) if c.is_dir() => Ok(c),
                        Ok(_) => Err("not a directory".to_string()),
                        Err(e) => Err(format!("can't be used: {e}")),
                    }
                }
            };
            Root { configured: c.clone(), resolved }
        })
        .collect()
}

/// The usable roots of [`resolve`].
pub fn usable(roots: &[Root]) -> Vec<PathBuf> {
    roots.iter().filter_map(|r| r.resolved.as_ref().ok().cloned()).collect()
}

fn is_hidden(name: &OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// `Ok` when the canonical path `canonical` is inside one of `roots` with no hidden component
/// below that root; otherwise why not.
pub fn check_inside(canonical: &Path, roots: &[PathBuf]) -> Result<(), String> {
    let mut hidden = None;
    for root in roots {
        let Ok(rest) = canonical.strip_prefix(root) else { continue };
        match rest.components().find_map(|c| match c {
            Component::Normal(n) if is_hidden(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        }) {
            None => return Ok(()),
            Some(h) => hidden = Some(h),
        }
    }
    match hidden {
        Some(h) => Err(format!("'{h}' is hidden, and hidden files and directories are never learned over MCP")),
        None => Err("outside the directories SAGE lets MCP clients learn from ([mcp] learn_roots)".to_string()),
    }
}

/// What a client hears about any path that isn't (lexically) inside a root, whether it
/// exists, is unreadable or resolves elsewhere: one answer, so `learn` can't be used to probe
/// which files exist outside the roots.
pub const OUTSIDE_OR_NOT_FOUND: &str =
    "outside the directories SAGE lets MCP clients learn from ([mcp] learn_roots), or not found";

/// `p` with `.` and `..` resolved lexically (no filesystem access).
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Check a path a client asked to learn: absolute (or `~/...`), existing, and inside a root
/// once resolved. Returns its canonical form. A path that isn't inside a root as written
/// (before resolving symlinks) gets [`OUTSIDE_OR_NOT_FOUND`] for every failure; it is still
/// accepted when it resolves into a root (a link from elsewhere into an allowed tree).
pub fn check_request(raw: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err("empty path".into());
    }
    let p = paths::expand_tilde(t);
    if !p.is_absolute() {
        return Err("relative paths are not accepted: give an absolute path (or ~/...)".into());
    }
    let written_inside = {
        let l = lexical(&p);
        roots.iter().any(|r| l.starts_with(r))
    };
    let uniform = |detail: String| if written_inside { detail } else { OUTSIDE_OR_NOT_FOUND.to_string() };
    let canonical = fs::canonicalize(&p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => uniform("not found".to_string()),
        _ => uniform(format!("unreadable: {e}")),
    })?;
    check_inside(&canonical, roots).map_err(uniform)?;
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tree {
        dir: tempfile::TempDir,
    }

    impl Tree {
        /// root/{a.md, sub/b.md, .hidden/c.md, .env.md}, outside/secret.md
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("root");
            fs::create_dir_all(root.join("sub")).unwrap();
            fs::create_dir_all(root.join(".hidden")).unwrap();
            fs::create_dir_all(dir.path().join("outside")).unwrap();
            for f in ["root/a.md", "root/sub/b.md", "root/.hidden/c.md", "root/.env.md", "outside/secret.md"] {
                fs::write(dir.path().join(f), "# x\n\ntext\n").unwrap();
            }
            Tree { dir }
        }

        fn p(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel)
        }

        fn s(&self, rel: &str) -> String {
            self.p(rel).to_string_lossy().into_owned()
        }

        fn roots(&self) -> Vec<PathBuf> {
            usable(&resolve(&[self.s("root")]))
        }
    }

    #[test]
    fn resolves_roots_and_reports_unusable_ones() {
        let t = Tree::new();
        let r = resolve(&[t.s("root"), t.s("missing"), t.s("root/a.md"), "relative/dir".into(), "  ".into()]);
        assert_eq!(r[0].resolved, Ok(fs::canonicalize(t.p("root")).unwrap()));
        assert!(r[1].resolved.as_ref().unwrap_err().contains("can't be used"), "{:?}", r[1]);
        assert_eq!(r[2].resolved, Err("not a directory".into()));
        assert_eq!(r[3].resolved, Err("not an absolute path".into()));
        assert_eq!(r[4].resolved, Err("empty entry".into()));
        assert_eq!(usable(&r).len(), 1);
    }

    #[test]
    fn allows_files_and_directories_inside_a_root() {
        let t = Tree::new();
        let roots = t.roots();
        assert_eq!(check_request(&t.s("root/a.md"), &roots), Ok(fs::canonicalize(t.p("root/a.md")).unwrap()));
        assert!(check_request(&t.s("root/sub"), &roots).is_ok());
        assert!(check_request(&t.s("root"), &roots).is_ok(), "the root itself");
        assert!(check_request(&format!("  {}  ", t.s("root/sub/b.md")), &roots).is_ok(), "trimmed");
    }

    #[test]
    fn refuses_paths_outside_relative_traversal_and_hidden() {
        let t = Tree::new();
        let roots = t.roots();
        let outside = check_request(&t.s("outside/secret.md"), &roots).unwrap_err();
        assert!(outside.contains("outside") && outside.contains("learn_roots"), "{outside}");
        // `..` is resolved before the check.
        let dotdot = check_request(&t.s("root/../outside/secret.md"), &roots).unwrap_err();
        assert!(dotdot.contains("outside"), "{dotdot}");
        // A sibling whose name merely starts with the root's name is outside.
        fs::create_dir_all(t.p("root2")).unwrap();
        fs::write(t.p("root2/x.md"), "x").unwrap();
        assert!(check_request(&t.s("root2/x.md"), &roots).is_err());
        assert!(check_request("relative/a.md", &roots).unwrap_err().contains("absolute"));
        assert_eq!(check_request(&t.s("root/nope.md"), &roots), Err("not found".into()));
        assert_eq!(check_request("", &roots), Err("empty path".into()));
        for hidden in ["root/.hidden/c.md", "root/.hidden", "root/.env.md"] {
            let e = check_request(&t.s(hidden), &roots).unwrap_err();
            assert!(e.contains("hidden"), "{hidden}: {e}");
        }
        // No roots: nothing is allowed.
        assert!(check_request(&t.s("root/a.md"), &[]).is_err());
    }

    #[test]
    fn paths_outside_the_roots_all_get_the_same_answer() {
        let t = Tree::new();
        let roots = t.roots();
        // Exists, doesn't exist, can't be read: indistinguishable from outside the roots.
        let exists = check_request(&t.s("outside/secret.md"), &roots).unwrap_err();
        let missing = check_request(&t.s("outside/nope.md"), &roots).unwrap_err();
        let missing_dir = check_request(&t.s("nowhere/at/all.md"), &roots).unwrap_err();
        assert_eq!(exists, OUTSIDE_OR_NOT_FOUND);
        assert_eq!(missing, exists);
        assert_eq!(missing_dir, exists);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir_all(t.p("locked")).unwrap();
            fs::write(t.p("locked/x.md"), "x").unwrap();
            fs::set_permissions(t.p("locked"), fs::Permissions::from_mode(0o000)).unwrap();
            let unreadable = check_request(&t.s("locked/x.md"), &roots).unwrap_err();
            fs::set_permissions(t.p("locked"), fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(unreadable, exists);
        }
        // Inside a root, the details still help.
        assert_eq!(check_request(&t.s("root/nope.md"), &roots), Err("not found".into()));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_judged_by_their_target() {
        let t = Tree::new();
        let roots = t.roots();
        std::os::unix::fs::symlink(t.p("outside/secret.md"), t.p("root/link.md")).unwrap();
        std::os::unix::fs::symlink(t.p("outside"), t.p("root/linkdir")).unwrap();
        assert!(check_request(&t.s("root/link.md"), &roots).unwrap_err().contains("outside"));
        assert!(check_request(&t.s("root/linkdir/secret.md"), &roots).unwrap_err().contains("outside"));
        // A link from outside into the root is fine: the target is inside.
        std::os::unix::fs::symlink(t.p("root/a.md"), t.p("outside/in.md")).unwrap();
        assert!(check_request(&t.s("outside/in.md"), &roots).is_ok());
        // A link inside the root to a hidden file inside the root is refused.
        std::os::unix::fs::symlink(t.p("root/.hidden/c.md"), t.p("root/visible.md")).unwrap();
        assert!(check_request(&t.s("root/visible.md"), &roots).unwrap_err().contains("hidden"));
    }

    #[test]
    fn a_hidden_root_is_allowed_but_hidden_entries_below_it_are_not() {
        let t = Tree::new();
        let roots = usable(&resolve(&[t.s("root"), t.s("root/.hidden")]));
        assert!(check_request(&t.s("root/.hidden/c.md"), &roots).is_ok(), "allowed by the second root");
        assert!(check_request(&t.s("root/.env.md"), &roots).is_err());
    }
}
