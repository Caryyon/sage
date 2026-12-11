//! `sage watch` end to end through the library: a temp data directory, the `hash:v1` embedder
//! (no model, no network) and a short `[watch] settle`.

use std::fs;
use std::path::PathBuf;

use super::engine::{page_format_for_test, read_verified_for_test, text_hash};
use super::*;
use crate::app::{LearnOptions, Sage};

struct Env {
    _dir: tempfile::TempDir,
    home: PathBuf,
    data: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::Builder::new().prefix("sage-watch-test-").tempdir_in(std::env::temp_dir()).unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let home = root.join("home");
    let data = root.join("data");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&data).unwrap();
    fs::write(home.join("config.toml"), "[llm]\nprovider = \"none\"\n[memory]\ncorrections = false\n[watch]\nsettle = \"0.5s\"\n").unwrap();
    // A store with the hash:v1 embedder and one note outside every watch.
    let seed = root.join("seed.md");
    fs::write(&seed, "# Seed\n\nThe seed note.\n").unwrap();
    Sage::open_at(&home)
        .unwrap()
        .learn(&[seed], &LearnOptions { embedder: Some("hash:v1".into()), ..Default::default() })
        .unwrap();
    Env { _dir: dir, home, data }
}

impl Env {
    fn write(&self, rel: &str, text: &str) -> String {
        let p = self.data.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn sources(&self) -> std::collections::BTreeMap<String, String> {
        Sage::open_at(&self.home).unwrap().sources().unwrap().into_iter().map(|s| (s.source, s.content_hash)).collect()
    }

    fn store_bytes(&self) -> (Vec<u8>, Vec<u8>) {
        (fs::read(self.home.join("knowledge.bin")).unwrap_or_default(), fs::read(self.home.join("knowledge.log")).unwrap_or_default())
    }

    fn once(&self) -> engine::OnceReport {
        once(&self.home, &OnceOptions::default()).unwrap()
    }
}

fn actions(r: &engine::OnceReport, action: &str) -> Vec<(String, Option<String>)> {
    r.changes.iter().filter(|c| c.action == action).map(|c| (c.source.clone(), c.from.clone())).collect()
}

#[test]
fn add_list_remove_touch_neither_store_nor_state() {
    let e = env();
    e.write("notes/a.md", "# A\n\nalpha\n");
    let before = e.store_bytes();
    let w = add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).unwrap();
    assert_eq!(w.id, "w1");
    assert!(add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).is_err(), "duplicate");
    assert!(add(&e.home, e.home.to_str().unwrap(), &AddOptions::default()).is_err(), "data directory");
    let u = add(&e.home, "https://Example.org/x#frag", &AddOptions::default()).unwrap();
    assert_eq!(u.target, "https://example.org/x");
    let l = list(&e.home).unwrap();
    assert_eq!(l["watches"].as_array().unwrap().len(), 2);
    assert_eq!(l["watcher"]["running"], false);
    assert_eq!(e.store_bytes(), before);
    remove(&e.home, "https://example.org/x", false).unwrap();
    assert!(remove(&e.home, "w2", false).is_err(), "already removed");
    let again = add(&e.home, "https://example.org/y", &AddOptions::default()).unwrap();
    assert_eq!(again.id, "w3", "ids are never reused");
}

#[test]
fn once_learns_replaces_moves_and_forgets() {
    let e = env();
    let a = e.write("notes/a.md", "# A\n\nalpha one\n");
    let b = e.write("notes/sub/b.md", "# B\n\nbeta\n");
    let c = e.write("notes/c.txt", "gamma\n");
    add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).unwrap();
    let r = e.once();
    assert_eq!(r.added, 3, "{:?}", r.changes);
    let s = e.sources();
    assert!(s.contains_key(&a) && s.contains_key(&b) && s.contains_key(&c));

    // Nothing changed: no store write, everything unchanged.
    let fp = e.store_bytes();
    let r = e.once();
    assert_eq!((r.added, r.replaced, r.moved, r.forgotten, r.unchanged), (0, 0, 0, 0, 3));
    assert_eq!(e.store_bytes(), fp);
    // Losing the cache re-reads but writes nothing.
    fs::remove_file(e.home.join("watch/state.json")).unwrap();
    e.once();
    assert_eq!(e.store_bytes(), fp);

    // Change, rename, delete in one pass.
    e.write("notes/a.md", "# A\n\nalpha two\n");
    let b2 = e.data.join("notes/b-moved.md").to_string_lossy().into_owned();
    fs::rename(&b, &b2).unwrap();
    fs::remove_file(&c).unwrap();
    let r = e.once();
    assert_eq!(actions(&r, "replaced"), vec![(a.clone(), None)]);
    assert_eq!(actions(&r, "moved"), vec![(b2.clone(), Some(b.clone()))]);
    assert_eq!(actions(&r, "forgotten"), vec![(c.clone(), None)]);
    let s = e.sources();
    assert!(!s.contains_key(&b) && s.contains_key(&b2) && !s.contains_key(&c));
    assert_eq!(s[&a], crate::ingest::content_hash(b"# A\n\nalpha two\n"));
    let st = &list(&e.home).unwrap()["watches"][0];
    // (totals restarted with the deleted state.json: they are informational)
    assert_eq!(st["totals"]["moved"], 1);
    assert_eq!(st["totals"]["replaced"], 1);
    assert_eq!(st["totals"]["forgotten"], 1);
    assert_eq!(st["sources"], 2);
}

#[test]
fn a_folder_that_vanishes_or_empties_forgets_nothing() {
    let e = env();
    let a = e.write("notes/a.md", "# A\n\nalpha\n");
    add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).unwrap();
    e.once();
    let fp = e.store_bytes();
    fs::remove_file(&a).unwrap();
    let r = e.once();
    assert_eq!(r.forgotten, 0, "an emptied root forgets nothing");
    assert_eq!(e.store_bytes(), fp);
    assert_eq!(list(&e.home).unwrap()["watches"][0]["state"], "error");
    fs::remove_dir(e.data.join("notes")).unwrap();
    e.once();
    assert_eq!(e.store_bytes(), fp, "a missing root forgets nothing");
}

#[test]
fn binary_empty_and_unreadable_files() {
    let e = env();
    let ok = e.write("notes/ok.md", "# Ok\n\nfine\n");
    let bin = e.write("notes/bin.txt", "a\u{0}b");
    let empty = e.write("notes/empty.md", "");
    add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).unwrap();
    e.once();
    let s = e.sources();
    assert!(s.contains_key(&ok) && !s.contains_key(&bin) && !s.contains_key(&empty));
    let w = &list(&e.home).unwrap()["watches"][0];
    let skipped: Vec<&str> = w["problems"].as_array().unwrap().iter().map(|p| p["path"].as_str().unwrap()).collect();
    assert!(skipped.contains(&bin.as_str()) && skipped.contains(&empty.as_str()), "{skipped:?}");
    // A learned file that becomes binary is forgotten.
    fs::write(&ok, b"\0\0\0").unwrap();
    e.once();
    assert!(!e.sources().contains_key(&ok));
    #[cfg(unix)]
    if unsafe { libc::geteuid() } != 0 {
        use std::os::unix::fs::PermissionsExt;
        let r = e.write("notes/r.md", "# R\n\nreadable\n");
        e.once();
        assert!(e.sources().contains_key(&r));
        fs::set_permissions(&r, fs::Permissions::from_mode(0o000)).unwrap();
        let fp = e.store_bytes();
        let rep = e.once();
        assert!(e.sources().contains_key(&r), "an unreadable file keeps its memories");
        assert_eq!(e.store_bytes(), fp);
        assert!(rep.errors >= 1);
        fs::set_permissions(&r, fs::Permissions::from_mode(0o644)).unwrap();
    }
}

#[test]
fn remove_forget_spares_what_another_watch_manages() {
    let e = env();
    let a = e.write("proj/a.md", "# A\n\nparent only\n");
    let b = e.write("proj/sub/b.md", "# B\n\nin both\n");
    add(&e.home, e.data.join("proj").to_str().unwrap(), &AddOptions::default()).unwrap();
    add(&e.home, e.data.join("proj/sub").to_str().unwrap(), &AddOptions::default()).unwrap();
    e.once();
    let r = remove(&e.home, "w1", true).unwrap();
    assert_eq!(r.forgotten, vec![a.clone()]);
    let s = e.sources();
    assert!(!s.contains_key(&a) && s.contains_key(&b) && s.len() == 2, "{s:?}");
}

#[test]
fn a_held_write_lock_makes_once_fail_without_losing_anything() {
    let e = env();
    e.write("notes/a.md", "# A\n\nalpha\n");
    add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).unwrap();
    let _lock = crate::knowledge::WriteLock::try_acquire(&e.home.join("knowledge.bin")).unwrap();
    // `once` waits 30 s for the lock; the library call is tested with the lock taken from
    // this process, which `flock` also excludes. Shorten the wait by running a pass directly.
    let mut eng = engine::Engine::open_for_test(&e.home);
    eng.pass_all().unwrap(); // the new file is seen, not settled yet
    std::thread::sleep(std::time::Duration::from_millis(600));
    let out = eng.pass_all();
    assert!(out.is_err(), "a pass whose commit can't take the lock reports it");
    assert!(list(&e.home).unwrap()["watches"][0]["error"].as_str().unwrap().contains("write lock"));
    drop(_lock);
    assert_eq!(e.once().added, 1);
}

#[test]
fn a_file_swapped_for_a_symlink_is_not_read_through_it() {
    let e = env();
    let a = e.write("notes/a.md", "# A\n\nalpha\n");
    let secret = e.write("elsewhere/secret.md", "# S\n\nsecret\n");
    let meta = scan::Meta::of(&fs::metadata(&a).unwrap());
    assert!(read_verified_for_test(&a, &meta).unwrap().is_some());
    // Replaced by another file: a different inode.
    fs::remove_file(&a).unwrap();
    fs::write(&a, "# A\n\nalpha\n").unwrap();
    let fresh = scan::Meta::of(&fs::metadata(&a).unwrap());
    if fresh.ino != meta.ino {
        assert!(read_verified_for_test(&a, &meta).unwrap().is_none());
    }
    #[cfg(unix)]
    {
        fs::remove_file(&a).unwrap();
        std::os::unix::fs::symlink(&secret, &a).unwrap();
        assert!(read_verified_for_test(&a, &fresh).unwrap().is_none(), "a symlink in its place is not followed");
    }
}

#[test]
fn page_hash_ignores_markup_and_formats_follow_content_type() {
    let page = |extra: &str, code: &str| {
        format!(
            "<html><head><title>T</title><script>var x='{extra}';</script></head><body><nav><a href='/'>h</a> <a href='/a'>a</a> <a href='/b'>b</a></nav>\
             <main {extra}><h1>T</h1>\n  <p class='{extra}'>The   code is {code}.</p></main><!-- {extra} --><footer>{extra}</footer></body></html>"
        )
    };
    let doc = |html: String| crate::ingest::document_from_bytes(html.as_bytes(), "html", "https://x.org/", "https://x.org/", None).unwrap();
    assert_eq!(text_hash(&doc(page("1", "abc"))), text_hash(&doc(page("data-x=\"2\"", "abc"))));
    assert_ne!(text_hash(&doc(page("1", "abc"))), text_hash(&doc(page("1", "abd"))));
    let u = |s: &str| reqwest::Url::parse(s).unwrap();
    assert_eq!(page_format_for_test(Some("text/html; charset=utf-8"), &u("https://x/a")).unwrap().0, "html");
    assert_eq!(page_format_for_test(Some("text/plain"), &u("https://x/a.md")).unwrap().0, "markdown");
    assert_eq!(page_format_for_test(Some("text/plain"), &u("https://x/a")).unwrap().0, "text");
    assert_eq!(page_format_for_test(Some("application/pdf"), &u("https://x/a")).unwrap().0, "pdf");
    assert_eq!(page_format_for_test(None, &u("https://x/a.html")).unwrap().0, "html");
    assert!(page_format_for_test(None, &u("https://x/a")).is_err());
    assert!(page_format_for_test(Some("image/png"), &u("https://x/a.html")).unwrap_err().contains("content type"));
    assert_eq!(page_format_for_test(Some("text/html; charset=\"iso-8859-1\""), &u("https://x/")).unwrap().1.as_deref(), Some("iso-8859-1"));
}

#[test]
fn no_url_watch_means_no_http_client() {
    // With only directory watches, a pass never builds the HTTP client.
    let e = env();
    e.write("notes/a.md", "# A\n\nalpha\n");
    add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).unwrap();
    let mut eng = engine::Engine::open_for_test(&e.home);
    eng.pass_all().unwrap();
    assert!(!eng.http_built(), "an HTTP client was created without a URL watch");
}

#[cfg(unix)]
#[test]
fn a_folder_replaced_by_a_symlink_to_its_new_place_is_a_move() {
    // notes/sub moved to notes/real and a symlink left in its place: the old source path
    // still opens (through the link), but it is the same file as notes/real/x.md.
    let e = env();
    e.write("notes/keep.md", "# K\n\nkeep\n");
    let old = e.write("notes/sub/x.md", "# X\n\nx marks\n");
    add(&e.home, e.data.join("notes").to_str().unwrap(), &AddOptions::default()).unwrap();
    e.once();
    fs::rename(e.data.join("notes/sub"), e.data.join("notes/real")).unwrap();
    std::os::unix::fs::symlink("real", e.data.join("notes/sub")).unwrap();
    let r = e.once();
    let new = e.data.join("notes/real/x.md").to_string_lossy().into_owned();
    assert_eq!(actions(&r, "moved"), vec![(new.clone(), Some(old.clone()))], "{:?}", r.changes);
    let s = e.sources();
    assert!(s.contains_key(&new) && !s.contains_key(&old));
}

#[test]
fn hand_edited_forbidden_targets_are_refused_per_watch() {
    let e = env();
    e.write("notes/a.md", "# A\n\nalpha\n");
    let inner = e.home.join("inner");
    fs::create_dir_all(&inner).unwrap();
    fs::write(inner.join("x.md"), "# X\n\nx\n").unwrap();
    fs::create_dir_all(e.home.join("watch")).unwrap();
    fs::write(
        e.home.join("watch/watches.toml"),
        format!("next_id = 3\n[[watch]]\nid = \"w1\"\nkind = \"dir\"\ntarget = {:?}\nevery = \"5s\"\n[[watch]]\nid = \"w2\"\nkind = \"dir\"\ntarget = {:?}\nevery = \"5s\"\n", inner.to_str().unwrap(), e.data.join("notes").to_str().unwrap()),
    )
    .unwrap();
    let r = e.once();
    assert_eq!(r.added, 1, "{:?}", r.changes);
    let l = list(&e.home).unwrap();
    assert_eq!(l["watches"][0]["state"], "error");
    assert!(!e.sources().contains_key(inner.join("x.md").to_str().unwrap()));
}
