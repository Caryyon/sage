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
    let s3 = Arc::clone(&store);
    Ctx {
        data_dir: dir.to_path_buf(),
        cfg: ShelvesConfig {
            endpoints: Endpoints {
                wikipedia: format!("{base}/wikipedia/api.php"),
                wikinews: format!("{base}/wikinews/api.php"),
                wikibooks: format!("{base}/wikibooks/api.php"),
                codeload: format!("{base}/codeload"),
                about: format!("{base}/site"),
                wikisource: format!("{base}/wikisource/api.php"),
                arxiv: format!("{base}/arxiv"),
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
        learned_keys: Box::new(move || s3.lock().unwrap().clone()),
        forget: Box::new(move |keys| {
            let store = Arc::clone(&store);
            Box::pin(async move {
                let mut s = store.lock().unwrap();
                Ok(keys.iter().filter(|k| s.remove(*k)).count() * 3)
            })
        }),
        curiosity: None,
    }
}

/// The stub MediaWiki API for curiosity: `nearmatch` searches, page info with categories (and
/// redirects), articles. `pages`: title → (canonical title, categories, disambiguation, words).
pub(crate) fn curiosity_api(target: &str, pages: &[(&str, &str, &[&str], bool, usize)], searches: &[(&str, &str)]) -> (u16, Vec<u8>) {
    if target.contains("list=search") {
        let q = param(target, "srsearch");
        let near = target.contains("srwhat=nearmatch");
        let hits: Vec<serde_json::Value> = searches
            .iter()
            .filter(|(topic, title)| *topic == q && (!near || pages.iter().any(|p| p.0 == *title)))
            .map(|(_, title)| serde_json::json!({ "ns": 0, "title": title }))
            .collect();
        let hits = if near { hits.into_iter().take(1).collect() } else { hits };
        return (200, serde_json::json!({ "query": { "search": hits } }).to_string().into_bytes());
    }
    let title = param(target, "titles");
    let Some((_, canonical, cats, dis, words)) = pages.iter().find(|p| p.0 == title || p.1 == title) else {
        // Any other article (the reading list's).
        if target.contains("prop=extracts") {
            return (200, article(&title, 400, ""));
        }
        return (200, serde_json::json!({ "query": { "pages": [{ "title": title, "missing": true }] } }).to_string().into_bytes());
    };
    if target.contains("prop=info%7Cpageprops%7Ccategories") {
        let cats: Vec<serde_json::Value> = cats.iter().map(|c| serde_json::json!({ "ns": 14, "title": format!("Category:{c}") })).collect();
        let props = if *dis { serde_json::json!({ "disambiguation": "" }) } else { serde_json::json!({}) };
        return (200, serde_json::json!({ "query": { "pages": [{ "ns": 0, "title": canonical, "pageid": 9, "categories": cats, "pageprops": props }] } }).to_string().into_bytes());
    }
    (200, article(canonical, *words, if *dis { "disambiguation" } else { "" }))
}

#[tokio::test]
async fn curiosity_reads_what_visitors_asked_first_and_refuses_what_it_must() {
    use crate::observatory::curiosity::{self, Curiosity};
    use std::sync::atomic::AtomicU64;
    let pages: &[(&str, &str, &[&str], bool, usize)] = &[
        ("Hypatia", "Hypatia", &["4th-century births", "Ancient Greek mathematicians"], false, 400),
        ("Krebs cycle", "Citric acid cycle", &["Cellular respiration"], false, 400),
        ("Mercury", "Mercury", &[], true, 400),
        ("Jane Example", "Jane Example", &["1980 births", "Living people"], false, 400),
        ("Tiny thing", "Tiny thing", &[], false, 20),
    ];
    let searches: &[(&str, &str)] = &[
        ("hypatia", "Hypatia"),
        ("krebs cycle", "Krebs cycle"),
        ("mercury", "Mercury"),
        ("jane example", "Jane Example"),
        ("tiny thing", "Tiny thing"),
        // No title matches: an ordinary search's results that aren't the topic are refused.
        ("byzantine empire", "Byzantine–Ottoman wars"),
    ];
    let (base, hits) = stub(Arc::new(move |target: &str| {
        assert!(target.contains("maxlag=5"), "{target}");
        curiosity_api(target, pages, searches)
    }))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let now = Arc::new(AtomicU64::new(30_000 * 86_400));
    let n = Arc::clone(&now);
    let cur = Curiosity::open(dir.path(), 2, Arc::new(move || n.load(Ordering::SeqCst)));
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { batch: 4, ..Default::default() });
    c.curiosity = Some(Arc::clone(&cur));
    let topics = ["hypatia", "krebs cycle", "mercury", "jane example", "tiny thing", "byzantine empire"];
    // Asked once: nothing is looked up, the reading list goes on as before.
    for t in topics {
        cur.note(t);
    }
    let (mut st, before) = (ShelfState::default(), hits.load(Ordering::SeqCst));
    let b = run_batch(&mut c, Kind::Wikipedia, &mut st).await.unwrap();
    assert_eq!((b.learned, hits.load(Ordering::SeqCst) - before), (4, 4), "four reading-list articles, no lookup");
    assert_eq!(cur.status().topics_pending, 0);
    // The next day every topic is ripe; at most 2 articles a day (the cap), most asked first.
    now.fetch_add(86_400, Ordering::SeqCst);
    for t in topics {
        cur.note(t);
    }
    cur.note("hypatia");
    cur.note("krebs cycle");
    assert_eq!(cur.status().topics_pending, 6);
    let b = run_batch(&mut c, Kind::Wikipedia, &mut st).await.unwrap();
    let have = store.lock().unwrap().clone();
    assert!(have.contains("wikipedia/Hypatia.md"), "{have:?}");
    // "krebs cycle" redirects to its article, learned under the article's own title.
    assert!(have.contains("wikipedia/Citric_acid_cycle.md"), "{have:?}");
    assert_eq!(b.learned, 4, "two asked for, then the reading list");
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let rec = &prov.documents["wikipedia/Hypatia.md"];
    assert_eq!(rec.license, "CC BY-SA 4.0");
    assert!(rec.attribution.contains("Wikipedia") && rec.attribution.contains("revision 42"), "{}", rec.attribution);
    assert_eq!(cur.status(), curiosity::CuriosityStatus { topics_pending: 4, learned_today: 2, learned: 2, per_day: 2 });
    // Today's two are read: nothing more is looked up today.
    let before = hits.load(Ordering::SeqCst);
    let _ = run_batch(&mut c, Kind::Wikipedia, &mut st).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst) - before, 4, "four reading-list articles, no lookup");
    // The day after: the rest, all refused (a search result that isn't the topic, a living
    // person, a disambiguation page, a stub).
    now.fetch_add(86_400, Ordering::SeqCst);
    for _ in 0..2 {
        let _ = run_batch(&mut c, Kind::Wikipedia, &mut st).await.unwrap();
    }
    let have = store.lock().unwrap().clone();
    for k in ["Jane_Example", "Tiny_thing", "Byzantine", "Mercury"] {
        assert!(!have.iter().any(|h| h.contains(k)), "{k} refused: {have:?}");
    }
    let state = std::fs::read_to_string(dir.path().join(curiosity::STATE_FILE)).unwrap();
    for why in ["a biography of a living person", "a disambiguation page", "is a stub", "no article by that name"] {
        assert!(state.contains(why), "{why}: {state}");
    }
    assert!(!state.contains("jane example") && !state.contains("byzantine"), "refused topics are kept by a hash: {state}");
    assert_eq!(cur.status().topics_pending, 0);
    assert_eq!(cur.status().learned, 2);
}

/// A lookup that fails (Wikipedia busy, an answer too large) leaves the topic nowhere: not in
/// the batch's error (logged, kept as the shelf's last error), not in a refusal.
#[tokio::test]
async fn a_failed_curiosity_lookup_says_nothing_of_the_topic() {
    use crate::observatory::curiosity::Curiosity;
    let status = Arc::new(AtomicUsize::new(503));
    let st_ = Arc::clone(&status);
    let (base, _) = stub(Arc::new(move |target: &str| {
        if target.contains("list=search") {
            let code = st_.load(Ordering::SeqCst) as u16;
            if code == 200 {
                // Larger than any API answer may be.
                return (200, vec![b' '; crate::observatory::sources::wiki::MAX_API_BYTES + 1]);
            }
            return (code, b"busy".to_vec());
        }
        (200, article(&param(target, "titles"), 400, ""))
    }))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let cur = Curiosity::open(dir.path(), 5, crate::observatory::curiosity::system_clock());
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { batch: 2, ..Default::default() });
    c.curiosity = Some(Arc::clone(&cur));
    for _ in 0..3 {
        cur.note("zorblax pemberton");
    }
    let mut st = ShelfState::default();
    let e = run_batch(&mut c, Kind::Wikipedia, &mut st).await.unwrap_err();
    assert!(!e.contains("zorblax") && !e.contains("pemberton"), "{e}");
    assert!(e.contains("HTTP 503"), "{e}");
    // Too large: refused, and the refusal says why without the topic.
    status.store(200, Ordering::SeqCst);
    let _ = run_batch(&mut c, Kind::Wikipedia, &mut st).await;
    let state = std::fs::read_to_string(dir.path().join(crate::observatory::curiosity::STATE_FILE)).unwrap();
    assert!(!state.contains("zorblax") && !state.contains("pemberton"), "{state}");
    assert!(state.contains("too large"), "{state}");
}

#[tokio::test]
async fn an_encyclopedia_batch_skips_stubs_and_stops_at_a_failing_request() {
    // The explainers are read first.
    let first = wiki::builtin_explainers();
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
    assert!(st.skipped.contains_key("docs/nodejs-learn"));
    let mut rounds = 0;
    while !run_batch(&mut c, Kind::Docs, &mut st).await.unwrap().idle {
        rounds += 1;
        assert!(rounds < 20);
    }
    assert_eq!(store.lock().unwrap().len(), 3);
    let prov = crate::observatory::guard::Provenance::load(dir.path()).unwrap();
    let rec = &prov.documents["docs/rust-book/ch04-00-ownership.md"];
    assert_eq!(rec.url, "https://doc.rust-lang.org/book/ch04-00-ownership.html");
    assert_eq!((rec.license.as_str(), rec.revision.as_deref()), ("MIT OR Apache-2.0", Some(c0.commit.as_str())));
    assert!(rec.title.starts_with("Ownership — "));
    assert!(!dir.path().join("docs-rust-book.tar.gz.part").exists());
    assert!(hits.load(Ordering::SeqCst) <= docs::builtin_docs().len(), "each tarball downloaded once");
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
    assert_eq!((c.cap(Kind::Wikipedia), c.cap(Kind::Docs), c.collection_caps["mdn"]), (20, 4200, 5));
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

// ── The second set of shelves ───────────────────────────────────────────────────────────────

fn has(keys: &HashSet<String>, prefix: &str) -> bool {
    keys.iter().any(|k| k.starts_with(prefix))
}

fn provenance_has(dir: &Path, key: &str) -> bool {
    crate::observatory::guard::Provenance::load(dir).unwrap().documents.contains_key(key)
}

#[test]
fn openstax_is_withdrawn_refused_by_name_and_left_out_of_all() {
    let all = ShelvesConfig::from_flags(&["all".into()], &[], &[], 10, "6h").unwrap();
    assert!(!all.kinds.contains(&Kind::Openstax), "{:?}", all.kinds);
    assert!(all.kinds.contains(&Kind::Wikibooks) && all.kinds.contains(&Kind::Govnews));
    for given in ["openstax", "wikipedia,openstax", "OpenStax"] {
        let e = ShelvesConfig::from_flags(&[given.into()], &[], &[], 10, "6h").unwrap_err();
        assert!(e.contains("--source openstax") && e.contains("terms now forbid") && e.contains("generative AI"), "{e}");
    }
    // Courses is still Wikibooks; an old cap for it is accepted and changes nothing.
    assert_eq!(ShelvesConfig::from_flags(&["courses".into()], &[], &[], 10, "6h").unwrap().kinds, vec![Kind::Wikibooks]);
    let c = ShelvesConfig::from_flags(&["all".into()], &["openstax=650".into()], &[], 10, "6h").unwrap();
    assert_eq!(c.cap(Kind::Openstax), 0);
}

fn record(kind: Kind, key: &str) -> DocRecord {
    DocRecord {
        kind,
        title: key.into(),
        url: format!("https://example.org/{key}"),
        license: "CC BY 4.0".into(),
        license_url: sources::license_url("CC BY 4.0").unwrap().into(),
        attribution: "someone".into(),
        retrieved_at: 1,
        sha256: "ab".into(),
        item: "x".into(),
        fetched_from: None,
        published: None,
        revision: None,
        previous_sha256: None,
    }
}

#[tokio::test]
async fn a_withdrawn_source_is_forgotten_once_and_never_queued_again() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ostx = ["openstax/physics/0001-m2.md", "openstax/physics/0002-m3.md", "openstax/statistics/0001-m9.md"];
    let others = ["wikibooks/Cookbook/000-Intro.md", "wikipedia/Physics.md", "govnews/nasa/2026-12-06-T.md"];
    // A written but never learned module: its record and file go too.
    let unlearned = "openstax/physics/0003-m4.md";
    for key in ostx.iter().chain(&others).chain([&unlearned]) {
        let p = doc_path(d, key);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "# x\n").unwrap();
    }
    update_provenance(d, |p| {
        for key in ostx.iter().chain([&unlearned]) {
            p.documents.insert(key.to_string(), record(Kind::Openstax, key));
        }
        for (key, kind) in others.iter().zip([Kind::Wikibooks, Kind::Wikipedia, Kind::Govnews]) {
            p.documents.insert(key.to_string(), record(kind, key));
        }
    })
    .unwrap();
    let mut state = ShelvesState::default();
    state.shelves.insert(Kind::Openstax, ShelfState { queue: vec![Item { key: unlearned.into(), ..Default::default() }], ..Default::default() });
    state.shelves.insert(Kind::Wikibooks, ShelfState { learned: 1, books: vec!["Cookbook".into()], ..Default::default() });
    state.save(d);

    let store: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(ostx.iter().chain(&others).map(|k| k.to_string()).collect()));
    let mut c = ctx(d, "http://127.0.0.1:9", Arc::clone(&store), ShelvesConfig::default());
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    {
        let (store, calls) = (Arc::clone(&store), Arc::clone(&calls));
        c.forget = Box::new(move |keys| {
            let (store, calls) = (Arc::clone(&store), Arc::clone(&calls));
            Box::pin(async move {
                calls.lock().unwrap().push(keys.clone());
                let mut s = store.lock().unwrap();
                Ok(keys.iter().filter(|k| s.remove(*k)).count() * 7)
            })
        });
    }

    let done = forget_withdrawn(&c).await.unwrap();
    assert_eq!(done, vec![Withdrawn { kind: Kind::Openstax, documents: 3, memories: 21, records: 4 }]);
    // One forget (one save), of OpenStax's documents only.
    let mut forgotten = calls.lock().unwrap().clone();
    assert_eq!(forgotten.len(), 1);
    forgotten[0].sort();
    assert_eq!(forgotten[0], ostx.to_vec());
    // Everything else intact: the store, the records, the files, the other shelves' state.
    let left = store.lock().unwrap().clone();
    assert_eq!(left, others.iter().map(|k| k.to_string()).collect::<HashSet<_>>());
    let prov = crate::observatory::guard::Provenance::load(d).unwrap();
    assert_eq!(prov.documents.len(), 3);
    assert!(others.iter().all(|k| prov.documents.contains_key(*k) && doc_path(d, k).is_file()));
    assert!(!Kind::Openstax.dir(d).exists());
    let st = ShelvesState::load(d);
    assert!(!st.shelves.contains_key(&Kind::Openstax));
    assert_eq!(st.shelves[&Kind::Wikibooks], state.shelves[&Kind::Wikibooks]);

    // The next start: nothing to do, nothing forgotten, nothing saved.
    let before = std::fs::read(d.join(STATE_FILE)).unwrap();
    assert!(forget_withdrawn(&c).await.unwrap().is_empty());
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(std::fs::read(d.join(STATE_FILE)).unwrap(), before);

    // Interrupted after the store's save, before the records went: the next start finishes
    // the job without forgetting anything more.
    update_provenance(d, |p| p.documents.insert(unlearned.to_string(), record(Kind::Openstax, unlearned))).unwrap();
    let done = forget_withdrawn(&c).await.unwrap();
    assert_eq!(done, vec![Withdrawn { kind: Kind::Openstax, documents: 0, memories: 0, records: 1 }]);
    assert_eq!(calls.lock().unwrap().len(), 1);

    // Its shelf never reads again, even when asked to.
    let mut st = ShelfState::default();
    let b = run_batch(&mut c, Kind::Openstax, &mut st).await.unwrap();
    assert!(b.idle && b.learned == 0 && st.queue.is_empty());
    assert!(!store.lock().unwrap().iter().any(|k| k.starts_with("openstax/")));
}

fn nasa_item(title: &str, date: &str) -> (String, String, String, String) {
    (
        title.to_string(),
        format!("https://www.nasa.gov/news-release/{}/", title.to_lowercase().replace(' ', "-")),
        date.to_string(),
        format!("<p>{}</p>", "NASA astronauts tested the new lander on the Moon today. ".repeat(30)),
    )
}

#[tokio::test]
async fn us_government_news_keeps_a_rolling_window() {
    let day = Arc::new(AtomicUsize::new(1));
    let d2 = Arc::clone(&day);
    let handler: Handler = Arc::new(move |t: &str| {
        let long = "Scientists at the agency measured the river and the rocks. ".repeat(30);
        let rss = |items: Vec<(String, String, String, String)>| {
            let refs: Vec<(&str, &str, &str, &str)> = items.iter().map(|(a, b, c, d)| (a.as_str(), b.as_str(), c.as_str(), d.as_str())).collect();
            sources::govnews::tests::rss(&refs).into_bytes()
        };
        match t {
            "/nasa/news-release/feed/" => {
                let mut items = vec![nasa_item("Moon One", "Mon, 30 Nov 2026 10:00:00 +0000"), nasa_item("Moon Two", "Tue, 01 Dec 2026 10:00:00 +0000"), nasa_item("Moon Three", "Wed, 02 Dec 2026 10:00:00 +0000")];
                if d2.load(Ordering::SeqCst) >= 2 {
                    items.push(nasa_item("Moon Four", "Thu, 03 Dec 2026 10:00:00 +0000"));
                }
                (200, rss(items))
            }
            "/noaa/rss.xml" => (200, rss(vec![("Storm".into(), "https://www.noaa.gov/news/storm".into(), "Wed, 02 Dec 2026 10:00:00 +0000".into(), "<p>A teaser.</p>".into())])),
            "/usgs/robots.txt" => (200, b"User-agent: *\nDisallow: /news/private\n".to_vec()),
            t if t.starts_with("/usgs/news/") && t.ends_with("/feed") => (
                200,
                rss(vec![
                    ("Rivers".into(), "https://www.usgs.gov/news/national-news-release/rivers?utm_source=rss".into(), "Tue, 01 Dec 2026 10:00:00 EST".into(), "<p>teaser</p>".into()),
                    ("Secret".into(), "https://www.usgs.gov/news/private/secret".into(), "Tue, 01 Dec 2026 09:00:00 EST".into(), "<p>teaser</p>".into()),
                ]),
            ),
            "/usgs/news/national-news-release/rivers" => (200, format!("<html><body><nav>Menu</nav><main><div class=\"field-text-with-media\"><p>{long}</p></div></main></body></html>").into_bytes()),
            "/cdc/api/v2/resources/media/132608.rss" => (
                200,
                rss(vec![("Measles".into(), "https://tools.cdc.gov/api/embed/downloader/download.asp?m=132608&amp;c=766843".into(), "Tue, 17 Nov 2026 16:10:00 GMT".into(), String::new())]),
            ),
            "/cdc/api/v2/resources/media/766843/syndicate.json" => (
                200,
                serde_json::json!({"results": {"name": "Measles", "sourceUrl": "https://www.cdc.gov/media/releases/2026/measles.html", "content": format!("<h1>Measles</h1><p>{}</p>", "CDC and partners work to stop measles outbreaks. ".repeat(30))}}).to_string().into_bytes(),
            ),
            // VOA: its own article is read; one with a wire service's byline is not.
            "/voa/api/" => (
                200,
                rss(vec![
                    ("Wired".into(), "https://www.voanews.com/a/wired/2.html".into(), "Wed, 02 Dec 2026 10:00:00 -0500".into(), "<p>teaser</p>".into()),
                    ("Own".into(), "https://www.voanews.com/a/own/1.html".into(), "Tue, 01 Dec 2026 10:00:00 -0500".into(), "<p>teaser</p>".into()),
                ]),
            ),
            t if t.starts_with("/voa/a/") => {
                let by = if t.contains("wired") { "Associated Press" } else { "VOA News" };
                (200, format!("<html><body><main><div class=\"publishing-details\"><ul><li class=\"links__item\">By <a class=\"links__item-link\">{by}</a></li></ul></div><div class=\"wsw\"><p>{long}</p></div></main></body></html>").into_bytes())
            }
            // NSF: an article republished from elsewhere is skipped, a podcast never listed.
            "/nsf/rss/rss_www_news.xml" => (
                200,
                rss(vec![
                    ("Telescope".into(), "https://www.nsf.gov/news/telescope".into(), "Wed, 02 Dec 2026 10:00:00 -0500".into(), "<p>teaser</p>".into()),
                    ("Grants".into(), "https://www.nsf.gov/news/grants".into(), "Tue, 01 Dec 2026 10:00:00 -0500".into(), "<p>teaser</p>".into()),
                    ("Podcast: Lasers".into(), "https://www.nsf.gov/news/podcast-lasers".into(), "Thu, 03 Dec 2026 10:00:00 -0500".into(), "<p>teaser</p>".into()),
                ]),
            ),
            t if t.starts_with("/nsf/news/") => {
                let credit = if t.ends_with("telescope") { "<p>This article was originally published by Rubin Observatory.</p>" } else { "" };
                (200, format!("<html><body><main><div class=\"field-news-body\"><p>{long}</p>{credit}</div></main></body></html>").into_bytes())
            }
            // NIH, through NCI: news releases and a blog; a release adapted from a university's is skipped.
            "/nci/publishedcontent/rss/syndication/rss/ncinewsreleases.rss" => (
                200,
                rss(vec![
                    ("Adapted".into(), "https://www.cancer.gov/news-events/press-releases/2026/adapted".into(), "Wed, 02 Dec 2026 12:00:00 +0000".into(), "<p>teaser</p>".into()),
                    ("Tumors".into(), "https://www.cancer.gov/news-events/press-releases/2026/tumors".into(), "Tue, 01 Dec 2026 12:00:00 +0000".into(), "<p>teaser</p>".into()),
                ]),
            ),
            "/nci/publishedcontent/rss/news-events/cancer-currents-blog.rss" => (200, rss(vec![("Spanish".into(), "https://www.cancer.gov/espanol/noticias/x".into(), "Thu, 03 Dec 2026 12:00:00 +0000".into(), "<p>teaser</p>".into())])),
            t if t.starts_with("/nci/news-events/") => {
                let credit = if t.ends_with("adapted") { "<p>This release was adapted from a university news release.</p>" } else { "" };
                (200, format!("<html><body><main><article><div class=\"usa-prose usa-prose--ncids-full-html\"><p>{long}</p>{credit}</div><footer class=\"cgdp-article-footer\"><p>Tumors was originally published by the National Cancer Institute.</p></footer></article></main></body></html>").into_bytes())
            }
            _ => (404, Vec::new()),
        }
    });
    let (base, _) = stub(handler).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let mut caps = BTreeMap::new();
    caps.insert(Kind::Govnews, 14); // seven agencies: two each
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { kinds: vec![Kind::Govnews], caps, batch: 12, ..Default::default() });
    for (host, to) in [("https://www.nasa.gov", "nasa"), ("https://www.noaa.gov", "noaa"), ("https://www.usgs.gov", "usgs"), ("https://tools.cdc.gov", "cdc"), ("https://www.voanews.com", "voa"), ("https://www.nsf.gov", "nsf"), ("https://www.cancer.gov", "nci")] {
        c.http.rewrite.push((host.to_string(), format!("{base}/{to}")));
    }
    let mut st = ShelfState::default();
    let b = run_batch(&mut c, Kind::Govnews, &mut st).await.unwrap();
    let keys = store.lock().unwrap().clone();
    assert_eq!(b.learned, 7, "{keys:?} {st:?}");
    assert!(keys.contains("govnews/nci/2026-12-01-Tumors.md"), "{keys:?}");
    assert!(st.skipped.iter().any(|(k, why)| k.starts_with("govnews/nci/2026-12-02-Adapted") && why.contains("adapted from")), "{:?}", st.skipped);
    assert!(!keys.iter().chain(st.skipped.keys()).any(|k| k.contains("Spanish")));
    assert!(keys.contains("govnews/voa/2026-12-01-Own.md") && keys.contains("govnews/nsf/2026-12-01-Grants.md"), "{keys:?}");
    assert!(st.skipped.iter().any(|(k, why)| k.starts_with("govnews/voa/2026-12-02-Wired") && why.contains("wire service (Associated Press)")), "{:?}", st.skipped);
    assert!(st.skipped.iter().any(|(k, why)| k.starts_with("govnews/nsf/2026-12-02-Telescope") && why.contains("originally published")), "{:?}", st.skipped);
    assert!(!keys.iter().chain(st.skipped.keys()).any(|k| k.contains("Podcast")));
    assert!(has(&keys, "govnews/nasa/2026-12-02-Moon_Three") && has(&keys, "govnews/nasa/2026-12-01-Moon_Two"));
    assert!(!keys.iter().any(|k| k.contains("Moon_One")), "older than the window");
    assert!(keys.contains("govnews/usgs/2026-12-01-Rivers.md") && keys.contains("govnews/cdc/2026-11-17-Measles.md"));
    assert!(st.skipped.keys().any(|k| k.starts_with("govnews/noaa/")), "a teaser is not an article");
    assert!(st.skipped.iter().any(|(k, why)| k.contains("Secret") && why.contains("robots.txt")));
    let rec = &crate::observatory::guard::Provenance::load(dir.path()).unwrap().documents["govnews/cdc/2026-11-17-Measles.md"];
    assert_eq!((rec.url.as_str(), rec.license.as_str()), ("https://www.cdc.gov/media/releases/2026/measles.html", "Public domain (US federal government work)"));
    assert_eq!(rec.published.as_deref(), Some("2026-11-17"));
    let old_keys = keys.clone();
    // Nothing new until the next listing.
    assert!(run_batch(&mut c, Kind::Govnews, &mut st).await.unwrap().idle);
    // A day later NASA has a newer article: it is learned and the oldest NASA one forgotten.
    day.store(2, Ordering::SeqCst);
    st.listed_at = st.listed_at.map(|t| t - ROLLING_REFRESH);
    let b = run_batch(&mut c, Kind::Govnews, &mut st).await.unwrap();
    assert_eq!(b.learned, 1);
    let keys = store.lock().unwrap().clone();
    assert!(has(&keys, "govnews/nasa/2026-12-03-Moon_Four"));
    let two = old_keys.iter().find(|k| k.starts_with("govnews/nasa/2026-12-01-Moon_Two")).unwrap();
    assert!(!keys.contains(two), "forgotten: {keys:?}");
    assert!(!doc_path(dir.path(), two).exists());
    assert!(!provenance_has(dir.path(), two));
    assert_eq!(st.learned, 7);
    // A smaller window (one each) with nothing new: kept all the same, the older ones forgotten.
    c.cfg.caps.insert(Kind::Govnews, 7);
    assert!(run_batch(&mut c, Kind::Govnews, &mut st).await.unwrap().idle);
    let keys = store.lock().unwrap().clone();
    assert!(has(&keys, "govnews/nasa/2026-12-03-Moon_Four") && !has(&keys, "govnews/nasa/2026-12-02"), "{keys:?}");
    assert!(keys.iter().filter(|k| k.starts_with("govnews/")).count() <= 7, "{keys:?}");
    assert_eq!(st.learned, keys.iter().filter(|k| k.starts_with("govnews/")).count());
}

#[tokio::test]
async fn one_news_agency_failing_does_not_hold_up_the_others() {
    // VOA answers 403 to everything (a block, as www.nih.gov does): its listing fails. NCI lists
    // but its article pages answer 403. USGS works: its (older) articles are still learned.
    let nci_pages = Arc::new(AtomicUsize::new(0));
    let n2 = Arc::clone(&nci_pages);
    let handler: Handler = Arc::new(move |t: &str| {
        let long = "Scientists at the agency measured the river and the rocks. ".repeat(30);
        let rss = |items: Vec<(String, String, String, String)>| {
            let refs: Vec<(&str, &str, &str, &str)> = items.iter().map(|(a, b, c, d)| (a.as_str(), b.as_str(), c.as_str(), d.as_str())).collect();
            sources::govnews::tests::rss(&refs).into_bytes()
        };
        match t {
            t if t.starts_with("/voa/") => (403, b"blocked".to_vec()),
            t if t.starts_with("/usgs/news/") && t.ends_with("/feed") => (
                200,
                rss(vec![
                    ("Rivers".into(), "https://www.usgs.gov/news/national-news-release/rivers".into(), "Tue, 01 Dec 2026 10:00:00 EST".into(), "<p>teaser</p>".into()),
                    ("Rocks".into(), "https://www.usgs.gov/news/national-news-release/rocks".into(), "Mon, 30 Nov 2026 10:00:00 EST".into(), "<p>teaser</p>".into()),
                ]),
            ),
            t if t.starts_with("/usgs/news/national-news-release/") => (200, format!("<html><body><main><div class=\"field-text-with-media\"><p>{long}</p></div></main></body></html>").into_bytes()),
            "/nci/publishedcontent/rss/syndication/rss/ncinewsreleases.rss" => (
                200,
                rss(vec![
                    ("Tumors".into(), "https://www.cancer.gov/news-events/press-releases/2026/tumors".into(), "Thu, 03 Dec 2026 12:00:00 +0000".into(), "<p>teaser</p>".into()),
                    ("Cells".into(), "https://www.cancer.gov/news-events/press-releases/2026/cells".into(), "Wed, 02 Dec 2026 12:00:00 +0000".into(), "<p>teaser</p>".into()),
                ]),
            ),
            "/nci/publishedcontent/rss/news-events/cancer-currents-blog.rss" => (200, rss(Vec::new())),
            t if t.starts_with("/nci/news-events/") => {
                n2.fetch_add(1, Ordering::SeqCst);
                (403, b"blocked".to_vec())
            }
            _ => (404, Vec::new()),
        }
    });
    let (base, _) = stub(handler).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { kinds: vec![Kind::Govnews], batch: 12, ..Default::default() });
    for (host, to) in [("https://www.nasa.gov", "nasa"), ("https://www.noaa.gov", "noaa"), ("https://www.usgs.gov", "usgs"), ("https://tools.cdc.gov", "cdc"), ("https://www.voanews.com", "voa"), ("https://www.nsf.gov", "nsf"), ("https://www.cancer.gov", "nci")] {
        c.http.rewrite.push((host.to_string(), format!("{base}/{to}")));
    }
    let mut st = ShelfState::default();
    // The batch reports the failure (so the shelf backs off) but has learned USGS's articles.
    let e = run_batch(&mut c, Kind::Govnews, &mut st).await.unwrap_err();
    assert!(e.contains("403"), "{e}");
    let keys = store.lock().unwrap().clone();
    assert!(keys.contains("govnews/usgs/2026-12-01-Rivers.md") && keys.contains("govnews/usgs/2026-11-30-Rocks.md"), "{keys:?}");
    // One request to the failing site per batch, its articles kept (not skipped), at the back.
    assert_eq!(nci_pages.load(Ordering::SeqCst), 1);
    assert!(!st.skipped.keys().any(|k| k.starts_with("govnews/nci/") || k.starts_with("govnews/voa/")), "{:?}", st.skipped);
    let queued: Vec<&str> = st.queue.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(queued, vec!["govnews/nci/2026-12-02-Cells.md", "govnews/nci/2026-12-03-Tumors.md"]);
    assert!(st.listed_at.is_some(), "listed: the others' news is not held up by VOA's block");
    // Every agency failing: the listing itself fails (and is tried again later).
    let blocked: Handler = Arc::new(|_: &str| (403, b"blocked".to_vec()));
    let (base, _) = stub(blocked).await;
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { kinds: vec![Kind::Govnews], batch: 12, ..Default::default() });
    for (host, to) in [("https://www.nasa.gov", "nasa"), ("https://www.noaa.gov", "noaa"), ("https://www.usgs.gov", "usgs"), ("https://tools.cdc.gov", "cdc"), ("https://www.voanews.com", "voa"), ("https://www.nsf.gov", "nsf"), ("https://www.cancer.gov", "nci")] {
        c.http.rewrite.push((host.to_string(), format!("{base}/{to}")));
    }
    let mut fresh = ShelfState::default();
    assert!(run_batch(&mut c, Kind::Govnews, &mut fresh).await.is_err());
    assert!(fresh.listed_at.is_none());
}

#[tokio::test]
async fn arxiv_abstracts_roll_per_category() {
    let day = Arc::new(AtomicUsize::new(1));
    let d2 = Arc::clone(&day);
    let handler: Handler = Arc::new(move |t: &str| match t {
        "/arxiv/rss/cs.AI" => {
            let d = d2.load(Ordering::SeqCst);
            let date = format!("Mon, 0{} Dec 2026 00:00:00 -0500", 6 + d);
            let (a, b) = (format!("2612.0{d}001"), format!("2612.0{d}002"));
            (200, sources::arxiv::tests::feed(&[(&a, "new", &date), (&b, "new", &date), ("2611.00009", "cross", &date)]).into_bytes())
        }
        t if t.starts_with("/arxiv/rss/") => (200, sources::arxiv::tests::feed(&[]).into_bytes()),
        _ => (404, Vec::new()),
    });
    let (base, _) = stub(handler).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let mut caps = BTreeMap::new();
    caps.insert(Kind::Arxiv, 14); // seven categories: two each
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { kinds: vec![Kind::Arxiv], caps, ..Default::default() });
    let mut st = ShelfState::default();
    assert_eq!(run_batch(&mut c, Kind::Arxiv, &mut st).await.unwrap().learned, 2);
    day.store(2, Ordering::SeqCst);
    st.listed_at = st.listed_at.map(|t| t - ROLLING_REFRESH);
    assert_eq!(run_batch(&mut c, Kind::Arxiv, &mut st).await.unwrap().learned, 2);
    let keys = store.lock().unwrap().clone();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(keys.contains("arxiv/cs-AI/2026-12-08-2612-02001.md") && keys.contains("arxiv/cs-AI/2026-12-08-2612-02002.md"));
    assert!(!provenance_has(dir.path(), "arxiv/cs-AI/2026-12-07-2612-01001.md"));
    let rec = &crate::observatory::guard::Provenance::load(dir.path()).unwrap().documents["arxiv/cs-AI/2026-12-08-2612-02001.md"];
    assert_eq!((rec.license.as_str(), rec.url.as_str()), ("CC0 1.0", "https://arxiv.org/abs/2612.02001"));
}

#[tokio::test]
async fn wikisource_documents_need_a_public_domain_template() {
    let handler: Handler = Arc::new(|t: &str| {
        let page = param(t, "page");
        let tpl = match page.as_str() {
            "United States Declaration of Independence (engrossed copy)" => "Template:PD-old",
            "Constitution of the United States of America" => "Template:Cc-by-sa-4.0",
            _ => return (200, serde_json::json!({"error": {"code": "missingtitle", "info": "The page you specified doesn't exist."}}).to_string().into_bytes()),
        };
        let text = format!("<div class=\"wst-header\">{page}</div><p>{}</p>", "When in the course of human events it becomes necessary. ".repeat(40));
        (200, serde_json::json!({"parse": {"title": page, "pageid": 3, "revid": 77, "text": text, "templates": [{"ns": 10, "title": "Template:Header"}, {"ns": 10, "title": tpl}]}}).to_string().into_bytes())
    });
    let (base, _) = stub(handler).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), ShelvesConfig { kinds: vec![Kind::Wikisource], batch: 3, ..Default::default() });
    let mut st = ShelfState::default();
    let b = run_batch(&mut c, Kind::Wikisource, &mut st).await.unwrap();
    assert_eq!((b.learned, b.skipped), (1, 2));
    assert!(store.lock().unwrap().contains("wikisource/founding/declaration-of-independence.md"));
    assert!(st.skipped["wikisource/founding/constitution.md"].contains("isn't public domain"));
    assert!(st.skipped["wikisource/founding/bill-of-rights.md"].contains("not on Wikisource"));
    let rec = &crate::observatory::guard::Provenance::load(dir.path()).unwrap().documents["wikisource/founding/declaration-of-independence.md"];
    assert_eq!(rec.license, "Public domain");
    assert!(rec.attribution.contains("PD-old"));
}

#[test]
fn new_sources_are_opt_in_and_rolling_windows_share_the_cap() {
    let c = ShelvesConfig::from_flags(&["govnews,arxiv,wikisource".into()], &["arxiv=700".into()], &[], 10, "6h").unwrap();
    assert_eq!(c.kinds, vec![Kind::Govnews, Kind::Arxiv, Kind::Wikisource]);
    assert_eq!(window(&c, Kind::Arxiv), 100);
    assert_eq!(window(&c, Kind::Govnews), 60, "seven agencies share 420");
    assert_eq!(batch_size(&c, Kind::Arxiv), 50);
    assert!(!ShelvesConfig::from_flags(&["wikipedia".into()], &[], &[], 10, "6h").unwrap().kinds.contains(&Kind::Arxiv));
    // Shelf names still mean the first kind of the shelf.
    assert_eq!(ShelvesConfig::from_flags(&["news".into()], &[], &[], 10, "6h").unwrap().kinds, vec![Kind::Wikinews]);
    assert_eq!(ShelvesConfig::from_flags(&["research".into()], &[], &[], 10, "6h").unwrap().kinds, vec![Kind::Arxiv]);
}

#[test]
fn guides_go_before_every_other_docs_page() {
    let item = |k: &str, guide: bool| Item { key: k.into(), guide, ..Default::default() };
    let queue = vec![item("a/ref1", false), item("a/guide1", true), item("a/ref2", false)];
    let new = vec![item("b/guide1", true), item("b/guide2", true), item("b/ref1", false)];
    let keys: Vec<String> = queue_docs(queue, new).into_iter().map(|i| i.key).collect();
    assert_eq!(keys, ["a/guide1", "b/guide1", "b/guide2", "a/ref1", "b/ref1", "a/ref2"]);
    // The flag is kept in the saved state, and an old state (no flag) reads as not a guide.
    let saved = serde_json::to_string(&item("x", true)).unwrap();
    assert!(serde_json::from_str::<Item>(&saved).unwrap().guide);
    assert!(!serde_json::from_str::<Item>(r#"{"key":"x","title":"t"}"#).unwrap().guide);
}

#[tokio::test]
async fn courses_go_on_to_the_completed_books_and_news_to_the_archive() {
    let (base, _) = stub(Arc::new(|target: &str| {
        if target.contains("list=categorymembers") && target.starts_with("/wikinews/") {
            // The archive: as many as asked for, newest first.
            let n: usize = param(target, "cmlimit").parse().unwrap();
            let m: Vec<serde_json::Value> = (0..n.min(6)).map(|i| serde_json::json!({"title": format!("News {i}"), "pageid": 100 + i, "timestamp": format!("2020-01-{:02}T00:00:00Z", 20 - i)})).collect();
            return (200, serde_json::json!({"query": {"categorymembers": m}}).to_string().into_bytes());
        }
        if target.contains("list=categorymembers") {
            let books: &[&str] = match param(target, "cmtitle").as_str() {
                "Category:Featured books" => &["Cookbook"],
                "Category:Completed books" => &["Cookbook", "Chess"],
                _ => &["Chess", "Cookbook", "Go"],
            };
            let m: Vec<serde_json::Value> = books.iter().enumerate().map(|(i, b)| serde_json::json!({"title": b, "pageid": i + 1, "timestamp": "2020-01-01T00:00:00Z"})).collect();
            return (200, serde_json::json!({"query": {"categorymembers": m}}).to_string().into_bytes());
        }
        if target.contains("action=parse") {
            return (200, serde_json::json!({"parse": {"wikitext": "[[/Openings/]] [[/Endgames/]]"}}).to_string().into_bytes());
        }
        (200, article(&param(target, "titles"), 300, ""))
    }))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(HashSet::new()));
    let cfg = ShelvesConfig { batch: 10, caps: [(Kind::Wikinews, 5)].into(), news_check: Duration::from_secs(0), ..Default::default() };
    let mut c = ctx(dir.path(), &base, Arc::clone(&store), cfg);
    // The featured books are read: the completed ones come next, the featured ones left out.
    let mut courses = ShelfState { listed_at: Some(1), ..Default::default() };
    let b = run_batch(&mut c, Kind::Wikibooks, &mut courses).await.unwrap();
    assert!(courses.more_books);
    assert_eq!(b.learned, 2);
    assert!(store.lock().unwrap().contains("wikibooks/Chess/01-Openings.md"));
    assert!(!store.lock().unwrap().iter().any(|k| k.starts_with("wikibooks/Cookbook/")), "featured books are not read again");
    // Then the books nearing completion, the featured and completed ones left out.
    let b = run_batch(&mut c, Kind::Wikibooks, &mut courses).await.unwrap();
    assert!(courses.nearly_done_books);
    assert_eq!(b.learned, 2);
    assert!(store.lock().unwrap().contains("wikibooks/Go/01-Openings.md"));
    assert!(run_batch(&mut c, Kind::Wikibooks, &mut courses).await.unwrap().idle, "listed once");
    // News read up to its first listing: the next check lists back through the archive, to the cap.
    let mut news = ShelfState { listed_at: Some(1), ..Default::default() };
    let b = run_batch(&mut c, Kind::Wikinews, &mut news).await.unwrap();
    assert_eq!(b.learned, 5);
}

/// End to end, in process: the real search route on a real (`hash:v1`) store, the fake writing
/// model for the pre-check, a stub MediaWiki API, the real learner, and an injectable clock. An
/// encyclopedic question it can't answer, asked on two days (across midnight), is recorded as a
/// topic, looked up, learned on the Encyclopedia shelf with its credit, and then answered; a
/// personal question and one the pre-check refuses leave nothing; the status has counts only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unanswered_question_asked_on_two_days_is_learned_then_answered() {
    use crate::observatory::curate::{fake::FakeLlm, llm::CurateLlm, checks::{LexicalOnly, Support}, CurateConfig, Curator};
    use crate::observatory::curiosity::{self, Curiosity};
    use crate::observatory::server::{self, Shared};
    use axum::extract::{ConnectInfo, State};
    use axum::http::{header, HeaderMap, HeaderValue};
    use std::sync::atomic::AtomicU64;

    const BEC: &str = "Bose–Einstein condensate";
    let body = format!(
        "A Bose–Einstein condensate is a state of matter that forms when a gas of bosons is cooled to temperatures very close to absolute zero. {}\n\n== History ==\n{}\n\n== References ==\nA citation",
        "Under such conditions a large fraction of the bosons occupy the lowest quantum state, and quantum effects become apparent on a macroscopic scale; the condensate was predicted by Satyendra Nath Bose and Albert Einstein. ".repeat(8),
        "The first gaseous condensate was produced by Eric Cornell and Carl Wieman in 1995 at the JILA laboratory, using a gas of rubidium atoms cooled to 170 nanokelvin. ".repeat(6)
    );
    let (base, _) = stub(Arc::new(move |target: &str| {
        if target.contains("list=search") {
            let hit = if param(target, "srsearch") == "bose einstein condensate" { vec![serde_json::json!({ "ns": 0, "title": "Bose einstein condensate" })] } else { vec![] };
            return (200, serde_json::json!({ "query": { "search": hit } }).to_string().into_bytes());
        }
        let title = param(target, "titles");
        if title != BEC && title != "Bose einstein condensate" {
            return (200, serde_json::json!({ "query": { "pages": [{ "title": title, "missing": true }] } }).to_string().into_bytes());
        }
        if target.contains("prop=info%7Cpageprops%7Ccategories") {
            return (200, serde_json::json!({ "query": { "pages": [{ "ns": 0, "title": BEC, "pageid": 4, "categories": [{ "ns": 14, "title": "Category:Condensed matter physics" }] }] } }).to_string().into_bytes());
        }
        let page = serde_json::json!({ "query": { "pages": [{ "title": BEC, "pageid": 4, "lastrevid": 77, "fullurl": "https://en.wikipedia.org/wiki/Bose%E2%80%93Einstein_condensate", "extract": body }] } });
        (200, page.to_string().into_bytes())
    }))
    .await;

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let shared = Shared::new(data.clone(), 1000, false, Box::new(crate::observatory::som::SomLayout::in_memory(Default::default())));
    // The fake writing model: its pre-check label decides whether a topic is kept.
    let llm = Arc::new(FakeLlm::new());
    let curator = Curator::new(
        CurateConfig { enabled: true, timeout: Duration::from_secs(5), ..CurateConfig::default() },
        Arc::clone(&llm) as Arc<dyn CurateLlm>,
        Arc::new(LexicalOnly) as Arc<dyn Support>,
    );
    shared.set_curator(Arc::new(curator));
    // 23:00 UTC: the second ask, two hours later, is on the next day.
    let now = Arc::new(AtomicU64::new(20_400 * 86_400 + 23 * 3600));
    let n = Arc::clone(&now);
    let cur = Curiosity::open(&data, 50, Arc::new(move || n.load(Ordering::SeqCst)));
    shared.curiosity.set(Arc::clone(&cur)).unwrap();
    // The semantic crisis check is on (a stub that reads nothing in these questions, and fails
    // on "encoderfail").
    let _ = shared.semantic.set(Arc::new(crate::observatory::curate::crisis::semantic::tests::stub()));

    let ask = |q: &'static str| {
        let s = Arc::clone(&shared);
        async move {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let peer: std::net::SocketAddr = "127.0.0.1:5000".parse().unwrap();
            let body = axum::body::Bytes::from(serde_json::json!({ "q": q }).to_string());
            let r = server::search(State(s), ConnectInfo(peer), h, Ok(body)).await;
            let b = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
            serde_json::from_slice::<serde_json::Value>(&b).unwrap()
        }
    };
    let state = || std::fs::read_to_string(data.join(curiosity::STATE_FILE)).unwrap_or_default();
    let topics = || serde_json::from_str::<serde_json::Value>(&state()).ok().and_then(|v| v["topics"].as_object().cloned()).unwrap_or_default();
    let topics_now = |n: usize| {
        let topics = topics.clone();
        async move {
            for _ in 0..200 {
                if topics().len() == n {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("never {n} topics: {:?}", topics());
        }
    };
    let q = "What is a Bose-Einstein condensate?";
    let r = ask(q).await;
    assert_eq!(r["confidence"], "none", "{r}");
    topics_now(1).await;
    // Asked once: kept by a hash, its words nowhere.
    assert!(!state().contains("bose") && !state().contains("einstein"), "{}", state());
    // Asked again the same day by the same visitor: not counted again.
    ask(q).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(topics().values().next().unwrap()["count"], 1, "{}", state());
    // Personal, about someone, the semantic check failing, and refused by the pre-check: never
    // recorded.
    ask("What is my blood type?").await;
    ask("What medication is Jane Doe on?").await;
    ask("What is an encoderfail quasar?").await;
    *llm.label.lock().unwrap() = "HARMFUL".into();
    ask("What is a zorblax quintuplet?").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(topics().len(), 1, "refused by the pre-check: {}", state());
    // The same question the pre-check lets through is counted: once (the refused ask wasn't).
    *llm.label.lock().unwrap() = "OK".into();
    ask("What is a zorblax quintuplet?").await;
    topics_now(2).await;
    assert!(topics().values().all(|a| a["count"] == 1), "{}", state());
    assert!(!state().contains("zorblax"));
    assert_eq!(cur.status().topics_pending, 0, "asked once");
    // Two hours later: the next day.
    now.fetch_add(2 * 3600, Ordering::SeqCst);
    ask(q).await;
    ask("What is my blood type?").await;
    for _ in 0..200 {
        if cur.status().topics_pending == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(cur.status().topics_pending, 1);
    let st = state();
    assert!(!st.contains("What is") && !st.contains("blood"), "{st}");

    // The Encyclopedia shelf: the topic looked up and learned, with the real learner.
    let writer = Arc::new(Mutex::new(
        crate::app::Sage::open_at(&data).unwrap().with_config(server::public_config()).with_reranking(false).with_lock_wait(Duration::from_secs(60)),
    ));
    let heart = shared.watchdog.heart("shelves");
    let (ls, lw, lh, ld) = (Arc::clone(&shared), Arc::clone(&writer), heart.clone(), data.clone());
    let reader = Arc::clone(&shared);
    let mut c = Ctx {
        data_dir: data.clone(),
        cfg: ShelvesConfig {
            kinds: vec![Kind::Wikipedia],
            batch: 1,
            endpoints: Endpoints { wikipedia: format!("{base}/wikipedia/api.php"), ..Default::default() },
            gap: Duration::from_millis(1),
            ..Default::default()
        },
        http: Http::new(reqwest::Client::new(), Duration::from_millis(1)),
        learn: Box::new(move |paths, kind| Box::pin(learn_files(Arc::clone(&ls), Arc::clone(&lw), Some("hash:v1".into()), ld.clone(), paths, kind, lh.clone()))),
        learned_keys: Box::new(move || reader.reader().sources().unwrap_or_default().iter().filter_map(|s| doc_key_of_source(&s.source).map(|(_, k)| k)).collect()),
        forget: Box::new(|_| Box::pin(async { Ok(0) })),
        curiosity: Some(Arc::clone(&cur)),
    };
    let mut shelf = ShelfState::default();
    let b = run_batch(&mut c, Kind::Wikipedia, &mut shelf).await.unwrap();
    assert_eq!(b.learned, 1, "{shelf:?}");
    let key = wiki::wikipedia_key(BEC);
    let prov = crate::observatory::guard::Provenance::load(&data).unwrap();
    let rec = &prov.documents[&key];
    assert_eq!(rec.license, "CC BY-SA 4.0");
    assert!(rec.attribution.contains("Wikipedia") && rec.attribution.contains("revision 77"), "{}", rec.attribution);
    assert_eq!(cur.status(), curiosity::CuriosityStatus { topics_pending: 0, learned_today: 1, learned: 1, per_day: 50 });
    let st = state();
    assert!(!st.contains("bose einstein condensate"), "the topic's words are dropped once resolved: {st}");

    // Asked again: answered from the article.
    let r = ask(q).await;
    assert_ne!(r["confidence"], "none", "{r}");
    assert!(r["hits"][0]["title"].as_str().unwrap_or_default().contains("Einstein"), "{r}");
    // The public status: counts only.
    let res = server::status_api(State(Arc::clone(&shared))).await;
    let b = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["curiosity"], serde_json::json!({ "topics_pending": 0, "learned_today": 1, "learned": 1, "per_day": 50 }));
    let text = String::from_utf8_lossy(&b);
    assert!(!text.contains("bose") && !text.contains("blood"), "{text}");
}

/// Smoke run on a copy of a real store (never the original), against the real English Wikipedia
/// API (a few requests, one at a time, the generic User-Agent), with an injectable clock:
/// `SAGE_CURIOSITY_SMOKE_DIR=<copy> SAGE_CURIOSITY_SMOKE_QUESTIONS='q1|q2|…' cargo test --release
/// --features observatory,bundled-models -- --ignored curiosity_smoke --nocapture`. Each question
/// is asked, the day moves on, it is asked again; the Encyclopedia shelf runs once; each is asked
/// a third time. Prints confidence and top hit before and after.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a store copy and the network"]
async fn curiosity_smoke_on_a_store_copy() {
    use crate::observatory::curiosity::Curiosity;
    use crate::observatory::server::{self, Shared};
    use axum::extract::{ConnectInfo, State};
    use axum::http::{header, HeaderMap, HeaderValue};
    use std::sync::atomic::AtomicU64;

    let Ok(dir) = std::env::var("SAGE_CURIOSITY_SMOKE_DIR") else { return };
    let questions: Vec<String> = std::env::var("SAGE_CURIOSITY_SMOKE_QUESTIONS").unwrap_or_default().split('|').map(str::to_string).filter(|q| !q.is_empty()).collect();
    let data = std::fs::canonicalize(&dir).unwrap();
    let shared = Shared::new(data.clone(), 10_000, true, Box::new(crate::observatory::som::SomLayout::in_memory(Default::default())));
    {
        let s = Arc::clone(&shared);
        let t = std::time::Instant::now();
        tokio::task::spawn_blocking(move || s.refresh_on(true)).await.unwrap();
        eprintln!("store loaded in {:.1} s", t.elapsed().as_secs_f64());
    }
    let now = Arc::new(AtomicU64::new(crate::observatory::now_secs() / 86_400 * 86_400 + 23 * 3600));
    let n = Arc::clone(&now);
    let cur = Curiosity::open(&data, 50, Arc::new(move || n.load(Ordering::SeqCst)));
    shared.curiosity.set(Arc::clone(&cur)).unwrap();
    let ask = |q: String| {
        let s = Arc::clone(&shared);
        async move {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let peer: std::net::SocketAddr = "127.0.0.1:5000".parse().unwrap();
            let body = axum::body::Bytes::from(serde_json::json!({ "q": q }).to_string());
            let r = server::search(State(s), ConnectInfo(peer), h, Ok(body)).await;
            let b = axum::body::to_bytes(r.into_body(), 1 << 22).await.unwrap();
            let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
            (v["confidence"].as_str().unwrap_or("?").to_string(), v["hits"][0]["title"].as_str().unwrap_or("-").to_string(), v["answer"]["text"].as_str().unwrap_or("").chars().take(160).collect::<String>())
        }
    };
    for q in &questions {
        let (c, t, _) = ask(q.clone()).await;
        eprintln!("day 1  | {q} → {c} ({t})");
    }
    now.fetch_add(2 * 3600, Ordering::SeqCst);
    for q in &questions {
        let (c, t, _) = ask(q.clone()).await;
        eprintln!("day 2  | {q} → {c} ({t})");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    eprintln!("status before the shelf: {:?}", cur.status());
    eprintln!("state: {}", std::fs::read_to_string(data.join(crate::observatory::curiosity::STATE_FILE)).unwrap_or_default());

    let writer = Arc::new(Mutex::new(
        crate::app::Sage::open_at(&data).unwrap().with_config(server::public_config()).with_reranking(false).with_lock_wait(Duration::from_secs(60)),
    ));
    let heart = shared.watchdog.heart("shelves");
    let (ls, lw, lh, ld) = (Arc::clone(&shared), Arc::clone(&writer), heart.clone(), data.clone());
    let reader = Arc::clone(&shared);
    let mut http = Http::new(crate::observatory::feed::http_client(), Duration::from_secs(1));
    http.heart = Some(heart.clone());
    let mut c = Ctx {
        data_dir: data.clone(),
        cfg: ShelvesConfig { kinds: vec![Kind::Wikipedia], batch: questions.len().max(1), ..Default::default() },
        http,
        learn: Box::new(move |paths, kind| Box::pin(learn_files(Arc::clone(&ls), Arc::clone(&lw), None, ld.clone(), paths, kind, lh.clone()))),
        learned_keys: Box::new(move || reader.reader().sources().unwrap_or_default().iter().filter_map(|s| doc_key_of_source(&s.source).map(|(_, k)| k)).collect()),
        forget: Box::new(|_| Box::pin(async { Ok(0) })),
        curiosity: Some(Arc::clone(&cur)),
    };
    let mut shelves = ShelvesState::load(&data);
    let mut st = shelves.shelves.get(&Kind::Wikipedia).cloned().unwrap_or_default();
    let t = std::time::Instant::now();
    let b = run_batch(&mut c, Kind::Wikipedia, &mut st).await;
    eprintln!("shelf batch in {:.1} s: {b:?} ({} requests)", t.elapsed().as_secs_f64(), c.http.requests);
    shelves.shelves.insert(Kind::Wikipedia, st);
    shelves.save(&data);
    eprintln!("status after the shelf: {:?}", cur.status());
    let prov = crate::observatory::guard::Provenance::load(&data).unwrap();
    for (k, r) in prov.documents.iter().filter(|(k, _)| cur.learned_keys().contains(*k)) {
        eprintln!("learned {k}: {} | {} | {}", r.license, r.attribution, r.url);
    }
    for q in &questions {
        let (c, t, a) = ask(q.clone()).await;
        eprintln!("after  | {q} → {c} ({t}) {a}");
    }
}
