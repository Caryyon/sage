//! Hermetic tests: a stub server stands in for the MediaWiki API and codeload.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Handler = Arc<dyn Fn(&str) -> (u16, Vec<u8>) + Send + Sync>;

/// A one-request-per-connection HTTP server on 127.0.0.1: `handler(path and query)`.
async fn stub(handler: Handler) -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let h = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let handler = Arc::clone(&handler);
            h.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf);
                let target = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, body) = handler(&target);
                let resp = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.write_all(&body).await;
            });
        }
    });
    (base, hits)
}

fn param(target: &str, key: &str) -> String {
    let q = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    q.split('&')
        .find_map(|kv| kv.strip_prefix(&format!("{key}=")))
        .map(|v| {
            let v = v.replace('+', " ");
            let mut out = Vec::new();
            let b = v.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'%' && i + 2 < b.len() {
                    out.push(u8::from_str_radix(&v[i + 1..i + 3], 16).unwrap_or(b'?'));
                    i += 3;
                } else {
                    out.push(b[i]);
                    i += 1;
                }
            }
            String::from_utf8_lossy(&out).into_owned()
        })
        .unwrap_or_default()
}

fn article(title: &str, words: usize, extra: &str) -> Vec<u8> {
    let text = format!("{title} is a subject of study. {}\n\n== References ==\nA citation", "Scholars describe it in detail. ".repeat(words / 5));
    serde_json::json!({ "query": { "pages": [{
        "title": title, "pageid": 7, "lastrevid": 42,
        "fullurl": format!("https://en.example.org/wiki/{}", title.replace(' ', "_")),
        "extract": text, "pageprops": if extra == "disambiguation" { serde_json::json!({"disambiguation": ""}) } else { serde_json::json!({}) }
    }]}})
    .to_string()
    .into_bytes()
}

/// A context against `base`, whose learner "learns" every file (3 memories each) into `store`.
fn ctx(dir: &Path, base: &str, store: Arc<Mutex<HashSet<String>>>, cfg: ShelvesConfig) -> Ctx {
    let s2 = Arc::clone(&store);
    Ctx {
        data_dir: dir.to_path_buf(),
        cfg: ShelvesConfig {
            endpoints: Endpoints {
                wikipedia: format!("{base}/wikipedia/api.php"),
                wikinews: format!("{base}/wikinews/api.php"),
                wikibooks: format!("{base}/wikibooks/api.php"),
                codeload: format!("{base}/codeload"),
                about: format!("{base}/site"),
            },
            gap: Duration::from_millis(1),
            ..cfg
        },
        http: Http::new(reqwest::Client::new(), Duration::from_millis(1)),
        learn: Box::new(move |paths, _kind| {
            let store = Arc::clone(&s2);
            Box::pin(async move {
                let mut s = store.lock().unwrap();
                Ok(paths
                    .into_iter()
                    .map(|p| {
                        let key = doc_key_of_source(p.to_str().unwrap()).unwrap().1;
                        s.insert(key);
                        (p, Ok(3))
                    })
                    .collect())
            })
        }),
        learned_keys: Box::new(move || store.lock().unwrap().clone()),
    }
}

#[tokio::test]
async fn an_encyclopedia_batch_skips_stubs_and_stops_at_a_failing_request() {
    let first = wiki::builtin_wikipedia();
    let (t0, t1, t2) = (first[0].title.clone(), first[1].title.clone(), first[2].title.clone());
    let (a, b) = (t0.clone(), t1.clone());
    let (base, _) = stub(Arc::new(move |target: &str| {
        let title = param(target, "titles");
        assert!(target.contains("maxlag=5"), "{target}");
        if title == a {
            (200, article(&title, 400, ""))
        } else if title == b {
            (200, article(&title, 400, "disambiguation"))
        } else {
            (503, b"busy".to_vec())
        }
    }))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { batch: 5, ..Default::default() });
    let mut st = ShelfState::default();
    let err = run_batch(&mut c, Kind::Wikipedia, &mut st).await.unwrap_err();
    assert!(err.contains("503"), "{err}");
    // The first was still learned, the disambiguation page skipped for good, the third is next.
    let key = wiki::wikipedia_key(&t0);
    assert!(store.lock().unwrap().contains(&key));
    assert!(st.skipped.contains_key(&wiki::wikipedia_key(&t1)));
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let rec = &prov.documents[&key];
    assert_eq!((rec.kind, rec.license.as_str()), (Kind::Wikipedia, "CC BY-SA 4.0"));
    let text = std::fs::read(doc_path(dir.path(), &key)).unwrap();
    assert_eq!(rec.sha256, crate::ingest::content_hash(&text));
    assert!(!String::from_utf8_lossy(&text).contains("citation"));
    assert!(prov.vouches_for(doc_path(dir.path(), &key).to_str().unwrap(), &rec.sha256));
    assert_eq!(pending(Kind::Wikipedia, &st, &store.lock().unwrap(), &[], 1)[0].title, t2);
    // Backoff: doubling, capped; a good batch resets it.
    let iv = Duration::from_secs(120);
    let mut s = ShelfState::default();
    let fail: Result<Batch, String> = Err("HTTP 503".into());
    assert_eq!(schedule(&mut s, &fail, iv, 99, 1000), 1000 + 240);
    assert_eq!(schedule(&mut s, &fail, iv, 99, 1000), 1000 + 480);
    for _ in 0..20 {
        schedule(&mut s, &fail, iv, 99, 1000);
    }
    assert_eq!(s.next_at, Some(1000 + MAX_BACKOFF));
    assert_eq!(schedule(&mut s, &Ok(Batch::default()), iv, 99, 1000), 1120);
    assert_eq!((s.failures_in_a_row, s.last_error.as_deref()), (0, None));
    assert_eq!(schedule(&mut s, &Ok(Batch { idle: true, ..Default::default() }), iv, 99, 1000), 1099);
}

#[tokio::test]
async fn news_and_courses_are_listed_then_read_in_order_up_to_the_cap() {
    let (base, _) = stub(Arc::new(|target: &str| {
        if target.contains("list=categorymembers") && target.starts_with("/wikinews/") {
            assert!(target.contains("cmsort=timestamp&cmdir=desc"));
            let m = serde_json::json!({"query": {"categorymembers": [
                {"title": "Late news", "pageid": 2, "timestamp": "2026-05-01T10:00:00Z"},
                {"title": "Old news", "pageid": 1, "timestamp": "2010-03-02T10:00:00Z"}]}});
            return (200, m.to_string().into_bytes());
        }
        if target.contains("list=categorymembers") {
            let m = serde_json::json!({"query": {"categorymembers": [{"title": "Cookbook", "pageid": 9, "timestamp": "2020-01-01T00:00:00Z"}]}});
            return (200, m.to_string().into_bytes());
        }
        if target.contains("action=parse") {
            let w = serde_json::json!({"parse": {"wikitext": "[[/Eggs/]] [[Cookbook/Bread|bread]] [[/Tea/]]"}});
            return (200, w.to_string().into_bytes());
        }
        (200, article(&param(target, "titles"), 300, ""))
    }))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let cfg = ShelvesConfig { batch: 10, caps: [(Kind::Wikibooks, 2)].into(), ..Default::default() };
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), cfg);
    let mut news = ShelfState::default();
    let b = run_batch(&mut c, Kind::Wikinews, &mut news).await.unwrap();
    assert_eq!(b.learned, 2);
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let late = &prov.documents["wikinews/2026-05-01-2.md"];
    assert_eq!((late.title.as_str(), late.license.as_str()), ("Late news (1 May 2026)", "CC BY 4.0"));
    assert_eq!(prov.documents["wikinews/2010-03-02-1.md"].license, "CC BY 2.5");
    // Read: idle until the next check.
    assert!(run_batch(&mut c, Kind::Wikinews, &mut news).await.unwrap().idle);
    let mut courses = ShelfState::default();
    let b = run_batch(&mut c, Kind::Wikibooks, &mut courses).await.unwrap();
    assert_eq!(b.learned, 2, "capped at 2");
    let keys: Vec<String> = store.lock().unwrap().iter().filter(|k| k.starts_with("wikibooks/")).cloned().collect();
    assert!(keys.contains(&"wikibooks/Cookbook/01-Eggs.md".to_string()) && keys.contains(&"wikibooks/Cookbook/02-Bread.md".to_string()), "{keys:?}");
    assert!(run_batch(&mut c, Kind::Wikibooks, &mut courses).await.unwrap().idle);
    assert_eq!(courses.queue.len(), 1, "Tea waits for a higher cap");
}

#[tokio::test]
async fn docs_are_read_from_the_tarball_then_learned_in_batches() {
    let c0 = docs::builtin_docs().remove(0);
    let page = |t: &str| format!("# {t}\n\n{}", "Ownership rules apply to every value in Rust. ".repeat(30));
    let (p1, p2, p3) = (page("Getting Started"), page("Ownership"), page("Structs"));
    let tgz = docs::tests::tarball(&[
        ("LICENSE-APACHE", "Apache License\nVersion 2.0"),
        ("src/ch01-00-getting-started.md", &p1),
        ("src/ch04-00-ownership.md", &p2),
        ("src/ch05-00-structs.md", &p3),
        ("src/SUMMARY.md", &p3),
    ]);
    let commit = c0.commit.clone();
    let (base, hits) = stub(Arc::new(move |target: &str| {
        if target == format!("/codeload/rust-lang/book/tar.gz/{commit}") {
            (200, tgz.clone())
        } else {
            (404, Vec::new())
        }
    }))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let cfg = ShelvesConfig { batch: 2, ..Default::default() };
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), cfg);
    let mut st = ShelfState::default();
    // Batch 1: the Rust book's tarball is read (its pages staged and recorded), nothing learned yet.
    let b = run_batch(&mut c, Kind::Docs, &mut st).await.unwrap();
    assert_eq!(b.learned, 2, "learned in the same batch, once read");
    assert_eq!(st.queue.len(), 1);
    // Batches 2 and 3: the other collections aren't on the stub (404: skipped for good), the last page is learned.
    let b = run_batch(&mut c, Kind::Docs, &mut st).await.unwrap();
    assert_eq!(b.learned, 1);
    assert!(st.skipped.contains_key("docs/kubernetes"));
    let _ = run_batch(&mut c, Kind::Docs, &mut st).await.unwrap();
    assert!(run_batch(&mut c, Kind::Docs, &mut st).await.unwrap().idle);
    assert_eq!(store.lock().unwrap().len(), 3);
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let rec = &prov.documents["docs/rust-book/ch04-00-ownership.md"];
    assert_eq!(rec.url, "https://doc.rust-lang.org/book/ch04-00-ownership.html");
    assert_eq!((rec.license.as_str(), rec.revision.as_deref()), ("MIT OR Apache-2.0", Some(c0.commit.as_str())));
    assert!(rec.title.starts_with("Ownership — "));
    assert!(!dir.path().join("docs-rust-book.tar.gz.part").exists());
    assert!(hits.load(Ordering::SeqCst) <= 3, "each tarball downloaded once");
}

#[test]
fn shelves_take_turns_and_flags_parse() {
    let kinds = [Kind::Wikipedia, Kind::Wikinews, Kind::Docs];
    let mut state = ShelvesState::default();
    assert_eq!(next_shelf(&kinds, &state, None, 50), Some((Kind::Wikipedia, 50)));
    assert_eq!(next_shelf(&kinds, &state, Some(Kind::Wikipedia), 50), Some((Kind::Wikinews, 50)));
    state.shelves.insert(Kind::Wikinews, ShelfState { next_at: Some(10), ..Default::default() });
    assert_eq!(next_shelf(&kinds, &state, Some(Kind::Wikinews), 50), Some((Kind::Wikinews, 10)));
    let c = ShelvesConfig::from_flags(
        &["encyclopedia,news".into(), "docs".into()],
        &["wikipedia=20".into(), "docs/mdn=5".into()],
        &["5m".into(), "news=1h".into()],
        8,
        "3h",
    )
    .unwrap();
    assert_eq!(c.kinds, [Kind::Wikipedia, Kind::Wikinews, Kind::Docs]);
    assert_eq!((c.cap(Kind::Wikipedia), c.cap(Kind::Docs), c.collection_caps["mdn"]), (20, 2500, 5));
    assert_eq!((c.interval(Kind::Wikipedia).as_secs(), c.interval(Kind::Wikinews).as_secs()), (300, 3600));
    assert!(ShelvesConfig::from_flags(&["gutenberg".into()], &[], &[], 10, "6h").unwrap().kinds.is_empty());
    assert!(ShelvesConfig::from_flags(&["blogs".into()], &[], &[], 10, "6h").is_err());
    assert!(ShelvesConfig::from_flags(&[], &["gutenberg=3".into()], &[], 10, "6h").is_err());
    // An unreadable state file is set aside, not fatal.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(STATE_FILE), "{not json").unwrap();
    assert_eq!(ShelvesState::load(dir.path()), ShelvesState::default());
    assert!(dir.path().join("observatory.shelves.json.bad").exists());
    assert_eq!(interleave(vec![1, 3, 5, 7], vec![2, 4]), [1, 2, 3, 4, 5, 7]);
}

/// About SAGE: every page at each look; only new or changed ones learned (replacing the old
/// version); a failed re-learn leaves a store the guard still accepts, and is tried again.
#[tokio::test]
async fn about_sage_pages_are_learned_and_learned_again_when_they_change() {
    use crate::observatory::sources::about;
    let version = Arc::new(AtomicUsize::new(1));
    let v = Arc::clone(&version);
    let handler: Handler = Arc::new(move |target: &str| {
        let Some(page) = about::PAGES.iter().find(|p| target == format!("/site{}", p.path)) else { return (404, b"no".to_vec()) };
        let words = if page.slug == "memory" { 50 + v.load(Ordering::SeqCst) } else { 60 };
        (200, about::tests::html(page.title, words).into_bytes())
    });
    let (base, hits) = stub(handler).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig::default());
    let mut st = ShelfState::default();
    let b = run_batch(&mut c, Kind::About, &mut st).await.unwrap();
    assert_eq!((b.learned, b.idle, st.learned), (5, true, 5), "{b:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 5);
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let r = &prov.documents["self/memory.md"];
    assert_eq!((r.kind, r.license.as_str(), r.license_url.as_str(), r.attribution.as_str()), (Kind::About, "MIT", about::LICENSE_URL, about::ATTRIBUTION));
    assert_eq!((r.url.as_str(), r.title.as_str(), r.previous_sha256.clone()), ("https://whatssage.ai/memory/", "How SAGE remembers", None));
    let file = doc_path(dir.path(), "self/memory.md");
    let old_hash = crate::ingest::content_hash(&std::fs::read(&file).unwrap());
    assert_eq!(r.sha256, old_hash);
    let source = file.to_str().unwrap().to_string();
    assert!(prov.vouches_for(&source, &old_hash), "the guard accepts a page with its record");
    assert!(!prov.vouches_for(&source.replace("self", "selfie"), &old_hash));

    // Nothing changed: nothing learned.
    let b = run_batch(&mut c, Kind::About, &mut st).await.unwrap();
    assert_eq!((b.learned, b.idle), (0, true));

    // One page changed, and learning it fails: the old version stays vouched for.
    version.store(2, Ordering::SeqCst);
    c.learn = Box::new(|paths, _| Box::pin(async move { Ok(paths.into_iter().map(|p| (p, Err("refused".to_string()))).collect()) }));
    let b = run_batch(&mut c, Kind::About, &mut st).await.unwrap();
    assert_eq!((b.learned, b.skipped), (0, 1));
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let r = &prov.documents["self/memory.md"];
    assert_eq!(r.previous_sha256.as_deref(), Some(old_hash.as_str()));
    assert!(prov.vouches_for(&source, &old_hash) && prov.vouches_for(&source, &r.sha256));

    // Learned the next time: the record is the new version's only.
    let c2 = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig::default());
    c.learn = c2.learn;
    let b = run_batch(&mut c, Kind::About, &mut st).await.unwrap();
    assert_eq!(b.learned, 1, "{b:?}");
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let r = &prov.documents["self/memory.md"];
    let new_hash = crate::ingest::content_hash(&std::fs::read(&file).unwrap());
    assert_eq!((r.sha256.as_str(), r.previous_sha256.clone()), (new_hash.as_str(), None));
    assert!(!prov.vouches_for(&source, &old_hash), "the old version is no longer vouched for");

    // The site down: the shelf backs off, the pages stay.
    c.cfg.endpoints.about = "http://127.0.0.1:9/site".into();
    assert!(run_batch(&mut c, Kind::About, &mut st).await.is_err());
    assert!(file.is_file());
}

#[test]
fn about_sage_is_an_opt_in_source_and_in_all() {
    assert_eq!(ShelvesConfig::from_flags(&["self".into()], &[], &[], 10, "6h").unwrap().kinds, vec![Kind::About]);
    assert!(ShelvesConfig::from_flags(&["all".into()], &[], &[], 10, "6h").unwrap().kinds.contains(&Kind::About));
    assert!(!ShelvesConfig::from_flags(&["wikipedia".into()], &[], &[], 10, "6h").unwrap().kinds.contains(&Kind::About));
}
