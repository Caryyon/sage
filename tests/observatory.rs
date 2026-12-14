//! End-to-end test of `sage observe` (feature `observatory`): the real binary on 127.0.0.1:0
//! with a `hash:v1` store (no model downloads), a seed corpus and a local feed directory (no
//! network), `HOME` / `SAGE_HOME` in a throwaway sandbox.
//!
//! Checks every route, the security headers, 404/405 for everything else, search validation and
//! rate limiting, that learning a book emits `learn` events with points, that the map refits
//! (and says so) as the store grows, that recalls carry hit ids but never the question, the
//! private-data guard, and a restart on the same data directory (positions bit-identical; a new
//! book within the hour moves nobody).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use reqwest::StatusCode;
use sage::observatory::server::{CONTENT_SECURITY_POLICY, SECURITY_HEADERS};
use sage::observatory::snapshot;
use serde_json::{json, Value};

const SECRET_WORD: &str = "zanzibarquokka";

/// A small Project Gutenberg-style book about `topic`.
/// Words only this topic's book uses. Without them the three books' paragraphs differ in one
/// word and are near duplicates, and search returns the most recently learned book's copy.
fn own_words(topic: &str) -> String {
    (0..12).map(|k| format!("{topic}{}", (b'a' + k) as char)).collect::<Vec<_>>().join(" ")
}

fn book(id: u64, title: &str, topic: &str) -> String {
    let mut s = format!(
        "The Project Gutenberg eBook of {title}\n\nTitle: {title}\nAuthor: Test Author {id}\n\n\
         *** START OF THE PROJECT GUTENBERG EBOOK {} ***\n\n",
        title.to_uppercase()
    );
    for ch in 1..=4 {
        s.push_str(&format!("CHAPTER {ch}\n\n"));
        for p in 0..12 {
            s.push_str(&format!(
                "In chapter {ch} the {topic} story goes on: paragraph {p} tells how the {topic} keeper watched \
                 the {topic} for many long days and nights, writing notes about every {topic} that passed by \
                 the old harbour, and the town remembered the {topic} keeper number {p} for years. {}\n\n",
                own_words(topic)
            ));
        }
    }
    s.push_str(&format!("*** END OF THE PROJECT GUTENBERG EBOOK {} ***\n", title.to_uppercase()));
    s
}

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("sage-obs-test-").tempdir().unwrap();
        for d in ["home/.sage", "data", "feed", "seed"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("seed/pg90003.txt"), book(90003, "The Lighthouse Keeper", "lighthouse")).unwrap();
        std::fs::write(dir.path().join("feed/pg90001.txt"), book(90001, "The Orchard Year", "apple")).unwrap();
        std::fs::write(dir.path().join("feed/pg90002.txt"), book(90002, "Voyage of the Comet", "comet")).unwrap();
        // Not a feed book: must be ignored.
        std::fs::write(dir.path().join("feed/my-diary.txt"), "My secrets".repeat(100)).unwrap();
        Sandbox { dir }
    }

    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sage-cli"));
        for (k, _) in std::env::vars() {
            if k.starts_with("SAGE_") {
                cmd.env_remove(k);
            }
        }
        let home = self.path("home");
        cmd.args(args)
            .current_dir(self.dir.path())
            .env("HOME", &home)
            .env("SAGE_HOME", home.join(".sage"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("HF_HOME", home.join(".cache/huggingface"))
            .env("OLLAMA_HOST", "http://127.0.0.1:9")
            .env("NO_COLOR", "1");
        cmd
    }

    fn observe_args(&self) -> Vec<String> {
        let mut args = self.base_args();
        // Refit as soon as the store has grown by half (the default waits an hour).
        args.extend(["--refit-interval".to_string(), "0s".to_string()]);
        args
    }

    fn base_args(&self) -> Vec<String> {
        [
            "observe",
            "--data-dir",
            self.path("data").to_str().unwrap(),
            "--bind",
            "127.0.0.1:0",
            "--base-path",
            "/live",
            "--feed",
            self.path("feed").to_str().unwrap(),
            "--feed-interval",
            "2s",
            "--seed-corpus",
            self.path("seed").to_str().unwrap(),
            "--embedder",
            "hash:v1",
            "--no-rerank",
            "--search-rate",
            "6",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

struct Server {
    child: Child,
    url: String,
    log: Arc<Mutex<String>>,
}

impl Server {
    fn start(sb: &Sandbox) -> Server {
        Server::start_with(sb, &sb.observe_args())
    }

    fn start_with(sb: &Sandbox, args: &[String]) -> Server {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut child = sb.cmd(&args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("start sage observe");
        let log = Arc::new(Mutex::new(String::new()));
        let l = log.clone();
        let stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                l.lock().unwrap().push_str(&format!("{line}\n"));
            }
        });
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let url = line.trim().strip_prefix("SAGE Observatory listening on ").unwrap_or_else(|| {
            panic!("unexpected first line {line:?}; log:\n{}", log.lock().unwrap())
        });
        let url = url.trim_end_matches('/').to_string();
        assert!(url.starts_with("http://127.0.0.1:") && url.ends_with("/live"), "{url}");
        Server { child, url, log }
    }

    fn origin(&self) -> String {
        self.url.trim_end_matches("/live").to_string()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads the event stream into a string in the background.
fn listen(url: &str) -> Arc<Mutex<String>> {
    let text = Arc::new(Mutex::new(String::new()));
    let t = text.clone();
    let url = url.to_string();
    std::thread::spawn(move || {
        let client = Client::builder().timeout(None).build().unwrap();
        let Ok(resp) = client.get(&url).send() else { return };
        for line in BufReader::new(resp).lines().map_while(Result::ok) {
            t.lock().unwrap().push_str(&format!("{line}\n"));
        }
    });
    text
}

fn wait_for(what: &str, timeout: Duration, mut f: impl FnMut() -> bool, log: &Arc<Mutex<String>>) {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    panic!("timed out waiting for {what}; server log:\n{}", log.lock().unwrap());
}

/// The `data:` JSON of every SSE message named `name`.
fn events_named(sse: &str, name: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut current: Option<&str> = None;
    for line in sse.lines() {
        if let Some(n) = line.strip_prefix("event: ").or_else(|| line.strip_prefix("event:")) {
            current = Some(n.trim());
        } else if let Some(d) = line.strip_prefix("data: ").or_else(|| line.strip_prefix("data:")) {
            if current == Some(name) {
                out.push(serde_json::from_str(d.trim()).unwrap_or_else(|e| panic!("bad JSON in {name}: {e}: {d}")));
            }
        } else if line.is_empty() {
            current = None;
        }
    }
    out
}

fn assert_security_headers(r: &Response, what: &str) {
    for (k, v) in SECURITY_HEADERS {
        assert_eq!(r.headers().get(*k).and_then(|h| h.to_str().ok()), Some(*v), "{what}: header {k}");
    }
    assert_eq!(r.headers()["content-security-policy"], CONTENT_SECURITY_POLICY);
}

fn search(client: &Client, url: &str, ip: &str, body: Value) -> Response {
    client.post(format!("{url}/api/search")).header("CF-Connecting-IP", ip).json(&body).send().unwrap()
}

#[test]
fn observatory_end_to_end() {
    let sb = Sandbox::new();
    let server = Server::start(&sb);
    let url = server.url.clone();
    let client = Client::builder().timeout(Duration::from_secs(30)).redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let sse = listen(&format!("{url}/api/events"));

    // ── Learning: the seed book at once, then the two feed books, with live events ───────
    // (The seed may be learned before this client connects; the feed books come later.)
    wait_for(
        "both feed books to be learned",
        Duration::from_secs(120),
        || {
            let done = events_named(&sse.lock().unwrap(), "learn");
            ["The Orchard Year", "Voyage of the Comet"]
                .iter()
                .all(|t| done.iter().any(|e| e["phase"] == "done" && e["source"]["title"].as_str().unwrap().starts_with(t)))
        },
        &server.log,
    );
    let text = sse.lock().unwrap().clone();
    let status = events_named(&text, "status");
    assert!(!status.is_empty(), "a status event on connect");
    assert_eq!(status[0]["schema"], 1);
    let learn = events_named(&text, "learn");
    for e in learn.iter().filter(|e| e["phase"] == "done") {
        assert!(e["total"].as_u64().unwrap() > 0, "{e}");
    }
    let batches: Vec<&Value> = learn.iter().filter(|e| e["phase"] == "batch").collect();
    assert!(!batches.is_empty(), "points arrive in batches");
    let mut announced: Vec<u64> = Vec::new();
    for b in &batches {
        let ids = b["ids"].as_array().unwrap();
        let pos = b["positions"].as_array().unwrap();
        assert_eq!(pos.len(), ids.len() * 3);
        assert!(pos.iter().all(|x| (0.0..=1.0).contains(&x.as_f64().unwrap())), "positions in the unit cube");
        assert!(b["source"]["origin"].as_str().unwrap().starts_with("gutenberg:900"));
        announced.extend(ids.iter().map(|x| x.as_u64().unwrap()));
    }
    for e in learn.iter().filter(|e| e["phase"] == "start") {
        assert!(e["total"].as_u64().unwrap() > 0);
    }
    // The memories count follows the batches: the count before the book plus its passages so far.
    let mut by_book: std::collections::HashMap<String, Vec<&Value>> = std::collections::HashMap::new();
    for e in &learn {
        by_book.entry(e["source"]["origin"].as_str().unwrap().to_string()).or_default().push(e);
    }
    for events in by_book.values() {
        let Some(start) = events.iter().find(|e| e["phase"] == "start") else { continue };
        let base = start["memories"].as_u64().unwrap();
        for b in events.iter().filter(|e| e["phase"] == "batch") {
            assert_eq!(b["memories"].as_u64().unwrap(), base + b["done"].as_u64().unwrap(), "{b}");
        }
        if let Some(done) = events.iter().find(|e| e["phase"] == "done") {
            assert_eq!(done["memories"].as_u64().unwrap(), base + done["total"].as_u64().unwrap(), "{done}");
        }
    }

    // ── Snapshot ───────────────────────────────────────────────────────────────────────────
    let snap_url = format!("{url}/api/snapshot");
    let mut snap = None;
    wait_for(
        "a snapshot with all three books",
        Duration::from_secs(20),
        || {
            let r = client.get(&snap_url).send().unwrap();
            let d = snapshot::decode(&r.bytes().unwrap()).unwrap();
            let ok = d.header.sources.len() == 3;
            snap = Some(d);
            ok
        },
        &server.log,
    );
    let snap = snap.unwrap();
    let r = client.get(&snap_url).send().unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["cache-control"], "public, max-age=30");
    assert_eq!(r.headers()["content-type"], "application/octet-stream");
    assert_security_headers(&r, "snapshot");
    let etag = r.headers()["etag"].to_str().unwrap().to_string();
    let identity = r.bytes().unwrap();
    let not_modified = client.get(&snap_url).header("If-None-Match", &etag).send().unwrap();
    assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);
    // gzip when asked for, same bytes inside.
    for path in ["/api/snapshot", "/assets/three.module.min.js", "/"] {
        let r = client.get(format!("{url}{path}")).header("Accept-Encoding", "gzip").send().unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert_eq!(r.headers()["content-encoding"], "gzip", "{path}");
        assert_eq!(r.headers()["vary"], "accept-encoding", "{path}");
        let gz = r.bytes().unwrap();
        let mut plain = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&gz[..]), &mut plain).unwrap();
        let direct = client.get(format!("{url}{path}")).send().unwrap();
        assert!(direct.headers().get("content-encoding").is_none());
        assert_eq!(plain, direct.bytes().unwrap(), "{path}");
        assert!(gz.len() < plain.len());
    }
    assert_eq!(snapshot::decode(&identity).unwrap().header.points, snap.header.points);
    assert_eq!(snap.header.points, snap.header.stats.memories);
    assert_eq!(snap.positions.len(), snap.header.points);
    assert!(snap.positions.iter().all(|p| p.iter().all(|x| (0.0..=1.0).contains(x))));
    let ids = snap.ids();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "unique ids");
    for id in &announced {
        assert!(ids.contains(id), "announced point {id} is in the snapshot");
    }
    assert!(snap.header.sources.iter().all(|s| s.origin.starts_with("gutenberg:900") && s.color.starts_with('#')));
    let books: Vec<&str> = snap.header.sources.iter().map(|s| s.title.as_str()).collect();
    assert!(books[0].starts_with("The Lighthouse Keeper"), "the seed book first: {books:?}");
    assert_eq!(snap.header.sources[0].origin, "gutenberg:90003");
    let header_json = serde_json::to_string(&snap.header).unwrap();
    assert!(!header_json.contains(sb.path("data").to_str().unwrap()), "no server paths in the snapshot");
    assert!(!header_json.contains("diary"), "files that aren't feed books are never learned");
    assert_eq!(snap.header.layout.name, "som-3d", "the default layout");
    assert!(snap.header.layout.description.contains("not individual meanings"), "{}", snap.header.layout.description);

    // ── The map refitted as the store grew (and viewers were told) ───────────────────────────
    // Seed book (m passages) → feed book 1 (2m: more than half again: refit, no rate limit with
    // --refit-interval 0s) → feed book 2 (3m: exactly half again: no refit).
    let layout_events = events_named(&text, "layout");
    let refits: Vec<&Value> = layout_events.iter().filter(|e| e["reason"] == "refit").collect();
    assert!(!refits.is_empty(), "a refit event while the feed books arrived; layout events: {layout_events:?}");
    assert!(snap.header.layout.generation >= 3, "provisional, first fit, refit: {:?}", snap.header.layout);
    for e in &refits {
        assert!(e["generation"].as_u64().unwrap() <= snap.header.generation, "{e}");
    }

    // ── The page, its assets, health ───────────────────────────────────────────────────────
    for path in ["/", ""] {
        let r = client.get(format!("{url}{path}")).send().unwrap();
        assert_eq!(r.status(), StatusCode::OK, "GET /live{path}");
        assert_eq!(r.headers()["content-type"], "text/html; charset=utf-8");
        assert_security_headers(&r, "page");
        // No proxy may rewrite the page (Cloudflare would inject its analytics beacon).
        assert_eq!(r.headers()["cache-control"], "no-cache, no-transform", "GET /live{path}");
        let html = r.text().unwrap();
        assert!(html.contains("SAGE <span>Observatory</span>") && html.contains("/live/assets/app.js"));
        assert!(html.contains("learned 3D map") && html.contains("not individual meanings"), "the page says what positions are");
        // What the brain is doing: a pill whose details open on demand; no viewer count.
        assert!(html.contains("id=\"pill\"") && html.contains("aria-controls=\"sheet\"") && !html.contains("<span>watching</span>"));
        assert!(html.contains("/live/assets/lib.js"), "the page preloads its helpers");
    }
    for (asset, ct) in [
        ("app.js", "text/javascript; charset=utf-8"),
        ("view.js", "text/javascript; charset=utf-8"),
        ("lib.js", "text/javascript; charset=utf-8"),
        ("style.css", "text/css; charset=utf-8"),
        ("about.json", "application/json; charset=utf-8"),
        ("questions.json", "application/json; charset=utf-8"),
        ("favicon.svg", "image/svg+xml"),
        ("three.module.min.js", "text/javascript; charset=utf-8"),
        ("three.core.min.js", "text/javascript; charset=utf-8"),
        ("OrbitControls.js", "text/javascript; charset=utf-8"),
        ("LICENSE-three.txt", "text/plain; charset=utf-8"),
    ] {
        let r = client.get(format!("{url}/assets/{asset}")).send().unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{asset}");
        assert_eq!(r.headers()["content-type"], ct, "{asset}");
        assert_security_headers(&r, asset);
    }
    let r = client.get(format!("{url}/healthz")).send().unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_security_headers(&r, "healthz");
    assert_eq!(r.text().unwrap(), "ok\n");

    // ── Nothing else ───────────────────────────────────────────────────────────────────────
    let origin = server.origin();
    for path in [
        "/",
        "/healthz",
        "/index.html",
        "/live/nope",
        "/live/api",
        "/live/api/learn",
        "/live/api/remember",
        "/live/api/sources",
        "/live/assets/",
        "/live/assets/nope.js",
        "/live/assets/%2e%2e/%2e%2e/Cargo.toml",
        "/live/public/gutenberg/pg90001.txt",
        "/live/knowledge.bin",
        "/live/observatory.provenance.json",
    ] {
        let r = client.get(format!("{origin}{path}")).send().unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "GET {path}");
        assert_security_headers(&r, path);
    }
    let r = client.get(format!("{url}/api/search")).send().unwrap();
    assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED);
    for path in ["/api/snapshot", "/api/events", "/healthz", "/"] {
        let r = client.post(format!("{url}{path}")).body("x").send().unwrap();
        assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED, "POST {path}");
    }
    let r = client.delete(format!("{url}/api/search")).send().unwrap();
    assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED);

    // ── Search ─────────────────────────────────────────────────────────────────────────────
    let question = format!("lighthouse keeper harbour {SECRET_WORD}");
    let r = search(&client, &url, "198.51.100.1", json!({ "q": question }));
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["cache-control"], "no-store");
    assert_security_headers(&r, "search");
    let body = r.text().unwrap();
    assert!(!body.contains(sb.path("data").to_str().unwrap()), "no server paths in search results");
    let j: Value = serde_json::from_str(&body).unwrap();
    let hits = j["hits"].as_array().unwrap();
    assert!(!hits.is_empty(), "{j}");
    assert!(hits[0]["title"].as_str().unwrap().starts_with("The Lighthouse Keeper"), "{j}");
    for h in hits {
        for k in ["id", "title", "heading", "label", "snippet", "relevance", "score", "origin"] {
            assert!(!h[k].is_null(), "hit has {k}: {h}");
        }
        assert!(h["position"].as_array().is_some_and(|p| p.len() == 3), "{h}");
        assert!(h["also"].is_array(), "{h}");
    }
    // A passage is listed once (hits with the same snippet are folded into `also`).
    let plain = |s: &str| s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>();
    let snippets: Vec<Vec<String>> = hits.iter().map(|h| plain(h["snippet"].as_str().unwrap())).collect();
    for (i, a) in snippets.iter().enumerate() {
        assert!(!snippets[..i].contains(a), "the same snippet twice: {j}");
    }
    assert!(j["answer"]["text"].is_string() && j["answer"]["mode"].is_string(), "{j}");
    assert!(["none", "low", "medium", "high"].contains(&j["confidence"].as_str().unwrap()));
    // Every hit lights up, folded ones too: the recall names them all.
    let mut hit_ids: Vec<u64> = hits
        .iter()
        .flat_map(|h| std::iter::once(&h["id"]).chain(h["also"].as_array().unwrap()).map(|x| x.as_u64().unwrap()))
        .collect();
    hit_ids.sort_unstable();
    wait_for("the recall event", Duration::from_secs(10), || !events_named(&sse.lock().unwrap(), "recall").is_empty(), &server.log);
    let recall = events_named(&sse.lock().unwrap(), "recall");
    let mut recalled: Vec<u64> = recall[0]["hits"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
    recalled.sort_unstable();
    assert_eq!(recalled, hit_ids);
    let mut keys: Vec<&String> = recall[0].as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["at", "confidence", "hits"]);

    // Validation (each from its own client address, so the rate limit doesn't interfere).
    let bad = |ip: &str, body: Value| search(&client, &url, ip, body).status();
    assert_eq!(bad("198.51.100.2", json!({ "q": "" })), StatusCode::BAD_REQUEST);
    assert_eq!(bad("198.51.100.2", json!({ "q": "   \n " })), StatusCode::BAD_REQUEST);
    assert_eq!(bad("198.51.100.2", json!({ "q": "x".repeat(301) })), StatusCode::BAD_REQUEST);
    assert_eq!(bad("198.51.100.2", json!({ "q": "whale", "llm": true })), StatusCode::BAD_REQUEST);
    assert_eq!(bad("198.51.100.2", json!({ "query": "whale" })), StatusCode::BAD_REQUEST);
    assert_eq!(bad("198.51.100.3", json!({ "q": 42 })), StatusCode::BAD_REQUEST);
    assert_eq!(bad("198.51.100.3", json!({ "q": "x".repeat(300) })), StatusCode::OK);
    let r = client.post(format!("{url}/api/search")).header("CF-Connecting-IP", "198.51.100.3").body(r#"{"q":"comet"}"#).send().unwrap();
    assert_eq!(r.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE, "JSON only");
    let r = client
        .post(format!("{url}/api/search"))
        .header("CF-Connecting-IP", "198.51.100.3")
        .header("Content-Type", "application/json")
        .body("{not json")
        .send()
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let r = client
        .post(format!("{url}/api/search"))
        .header("CF-Connecting-IP", "198.51.100.4")
        .header("Content-Type", "application/json")
        .body(format!(r#"{{"q":"{}"}}"#, "a".repeat(20_000)))
        .send()
        .unwrap();
    assert_eq!(r.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&r, "413");
    assert_eq!(r.headers()["content-type"], "application/json", "the same error shape as every other error");
    let j: Value = r.json().unwrap();
    assert_eq!(j["error"], "too_large", "{j}");
    assert!(j["message"].as_str().is_some_and(|m| m.contains("16 KB")), "{j}");

    // Rate limiting: 6 a minute per client, keyed on CF-Connecting-IP.
    for i in 0..6 {
        assert_eq!(search(&client, &url, "203.0.113.7", json!({ "q": "apple orchard" })).status(), StatusCode::OK, "request {i}");
    }
    let r = search(&client, &url, "203.0.113.7", json!({ "q": "apple orchard" }));
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry: u64 = r.headers()["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=10).contains(&retry), "retry after {retry} s");
    assert_security_headers(&r, "429");
    assert_eq!(r.json::<Value>().unwrap()["error"], "rate_limited");
    assert_eq!(search(&client, &url, "203.0.113.8", json!({ "q": "apple orchard" })).status(), StatusCode::OK, "another client is fine");

    // Event streams per client are capped (20); others are unaffected.
    let streamer = Client::builder().timeout(None).build().unwrap();
    let mut open = Vec::new();
    for _ in 0..20 {
        let r = streamer.get(format!("{url}/api/events")).header("CF-Connecting-IP", "192.0.2.200").send().unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()["content-type"], "text/event-stream");
        // Proxies (an Ingress, Cloudflare) must pass events through as they come.
        let cache = r.headers()["cache-control"].to_str().unwrap();
        assert!(cache.split(',').any(|d| d.trim() == "no-cache"), "{cache}");
        assert_eq!(r.headers()["x-accel-buffering"], "no");
        open.push(r);
    }
    let r = client.get(format!("{url}/api/events")).header("CF-Connecting-IP", "192.0.2.200").send().unwrap();
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_security_headers(&r, "stream cap");
    let other = streamer.get(format!("{url}/api/events")).header("CF-Connecting-IP", "192.0.2.201").send().unwrap();
    assert_eq!(other.status(), StatusCode::OK);
    drop(other);
    drop(open);

    // The question never reaches other viewers.
    std::thread::sleep(Duration::from_millis(500));
    let all = sse.lock().unwrap().clone();
    assert!(!all.contains(SECRET_WORD) && !all.contains("harbour"), "query text was broadcast");
    assert!(!server.log.lock().unwrap().contains(SECRET_WORD), "query text was logged");

    // ── What's on disk ─────────────────────────────────────────────────────────────────────
    let data = sb.path("data");
    for id in [90001, 90002, 90003] {
        assert!(data.join(format!("public/gutenberg/pg{id}.txt")).is_file());
    }
    let prov: Value = serde_json::from_slice(&std::fs::read(data.join("observatory.provenance.json")).unwrap()).unwrap();
    assert_eq!(prov["books"]["90003"]["origin"], "seed");
    assert_eq!(prov["books"]["90001"]["origin"], "feed-dir");
    assert!(data.join("observatory.som.bin").is_file(), "the map is persisted next to the store");
    assert!(data.join("observatory.state.json").is_file());
    let points_before = snap.header.points;
    drop(server);

    // ── Restart on the same directory: accepted, nothing re-learned, positions identical ───
    // A fourth book arrives after the restart: 4m passages, more than half again the last fit
    // (2m) but not more than twice it (that would refit at once), and within the hour (the
    // default rate limit): placed with the same map, and nothing that was there moves.
    std::fs::write(sb.path("feed/pg90004.txt"), book(90004, "The Clockmaker", "clock")).unwrap();
    // The next download is due a feed interval after the restart (as after a book just
    // learned), and the viewer connects first: a book this small is learned in milliseconds,
    // and one finished before a viewer connects is neither replayed nor sent to it (the race
    // behind "the fourth book's batches were seen" failing on some runs when the stored
    // schedule had already passed).
    let state_path = data.join("observatory.state.json");
    let mut state: Value = serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    state["next_feed_at"] = serde_json::json!(now + 3);
    std::fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
    let server = Server::start_with(&sb, &sb.base_args());
    let sse = listen(&format!("{}/api/events", server.url));
    wait_for("the viewer to connect after the restart", Duration::from_secs(20), || !events_named(&sse.lock().unwrap(), "status").is_empty(), &server.log);
    let old: std::collections::HashMap<u64, [u32; 3]> = snap.ids().into_iter().zip(snap.positions.iter().map(|p| p.map(f32::to_bits))).collect();
    let unmoved = |d: &snapshot::Decoded| {
        for (id, p) in d.ids().into_iter().zip(&d.positions) {
            if let Some(q) = old.get(&id) {
                assert_eq!(&p.map(f32::to_bits), q, "chunk {id} moved");
            }
        }
    };
    let d = snapshot::decode(&client.get(format!("{}/api/snapshot", server.url)).send().unwrap().bytes().unwrap()).unwrap();
    assert!(d.header.points >= points_before);
    unmoved(&d);
    if d.header.points == points_before {
        assert_eq!(d.positions, snap.positions, "positions are bit-identical across restarts");
    }
    let generation = d.header.layout.generation;
    let mut grown = None;
    wait_for(
        "the fourth book",
        Duration::from_secs(60),
        || {
            let d = snapshot::decode(&client.get(format!("{}/api/snapshot", server.url)).send().unwrap().bytes().unwrap()).unwrap();
            let ok = d.header.sources.len() == 4;
            grown = Some(d);
            ok
        },
        &server.log,
    );
    let d = grown.unwrap();
    assert!(d.header.points > points_before);
    unmoved(&d);
    assert_eq!(d.header.layout.generation, generation, "no refit within the hour");
    // The book was appended to the store's log, not saved by rewriting the store, and the
    // status says so (the base's and the log's sizes, as searches see them).
    let status: Value = client.get(format!("{}/api/status", server.url)).send().unwrap().json().unwrap();
    let store = &status["store"];
    assert!(store["base_bytes"].as_u64().unwrap() > 0 && store["log_bytes"].as_u64().unwrap() > 0, "{status}");
    assert!(store["log_records"].as_u64().unwrap() >= 1, "{status}");
    let on_disk = std::fs::metadata(data.join("knowledge.log")).map(|m| m.len()).unwrap_or(0);
    assert!(store["log_bytes"].as_u64().unwrap() <= on_disk, "the log only grows between compactions: {status}");
    let after = sse.lock().unwrap().clone();
    assert!(events_named(&after, "layout").iter().all(|e| e["reason"] != "refit"));
    // The new book's points were shown where the stored book's points are (events round to
    // 4 decimals).
    let stored: std::collections::HashMap<u64, [f32; 3]> = d.ids().into_iter().zip(d.positions.iter().copied()).collect();
    let mut compared = 0;
    for b in events_named(&after, "learn").iter().filter(|e| e["phase"] == "batch") {
        let pos = b["positions"].as_array().unwrap();
        for (k, id) in b["ids"].as_array().unwrap().iter().enumerate() {
            let s = stored[&id.as_u64().unwrap()];
            for a in 0..3 {
                let live = pos[3 * k + a].as_f64().unwrap() as f32;
                assert!((live - s[a]).abs() <= 6e-5, "chunk {id}: shown at {live}, stored at {}", s[a]);
            }
            compared += 1;
        }
    }
    assert!(compared > 0, "the fourth book's batches were seen");
    let log = server.log.lock().unwrap().clone();
    for title in ["The Lighthouse Keeper", "The Orchard Year", "Voyage of the Comet"] {
        assert!(!log.contains(&format!("learning {title}")), "{title} re-learned:\n{log}");
    }
    drop(server);
}

fn refused(sb: &Sandbox, data_dir: &Path, sage_home: Option<&Path>) -> String {
    let mut cmd = sb.cmd(&["observe", "--data-dir", data_dir.to_str().unwrap(), "--bind", "127.0.0.1:0", "--embedder", "hash:v1", "--no-rerank"]);
    if let Some(h) = sage_home {
        cmd.env("SAGE_HOME", h);
    }
    let out = cmd.output().unwrap();
    assert!(!out.status.success(), "should refuse {}", data_dir.display());
    assert!(out.stdout.is_empty(), "never started serving");
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn observe_refuses_private_data() {
    let sb = Sandbox::new();
    // SAGE's own data directory.
    let home = sb.path("home/.sage");
    let err = refused(&sb, &home, None);
    assert!(err.contains("SAGE's own data directory"), "{err}");
    // The default ~/.sage even when SAGE_HOME points elsewhere.
    let err = refused(&sb, &home, Some(&sb.path("elsewhere")));
    assert!(err.contains("refusing"), "{err}");
    // A directory that contains it.
    let err = refused(&sb, &sb.path("home"), None);
    assert!(err.contains("contains SAGE's own data directory"), "{err}");

    // A store built from private documents with `sage learn`.
    let private = sb.path("private");
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(sb.path("diary.md"), "# My diary\n\nI hid the spare key under the blue flowerpot.\n").unwrap();
    let out = sb.cmd(&["learn", sb.path("diary.md").to_str().unwrap(), "--embedder", "hash:v1"]).env("SAGE_HOME", &private).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(private.join("knowledge.bin").is_file());
    let err = refused(&sb, &private, None);
    assert!(err.contains("did not come from the Observatory's public feed"), "{err}");
    assert!(err.contains("My diary"), "names what it found: {err}");

    // A seed corpus of private files learns nothing.
    let notes = sb.path("notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join("pg123456.txt"), "Bank PIN 4711 and other private things. ".repeat(40)).unwrap();
    std::fs::write(notes.join("taxes.txt"), "Private".repeat(100)).unwrap();
    let data = sb.path("data2");
    let mut child = sb
        .cmd(&[
            "observe", "--data-dir", data.to_str().unwrap(), "--bind", "127.0.0.1:0", "--seed-corpus", notes.to_str().unwrap(),
            "--feed", sb.path("empty-feed.txt").to_str().unwrap(), "--embedder", "hash:v1", "--no-rerank",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // `--feed` names a missing file: refused before serving.
    let status = child.wait().unwrap();
    assert!(!status.success());
    std::fs::write(sb.path("empty-feed.txt"), "123456 | Not a real book | Nobody\n").unwrap();
    let mut child = sb
        .cmd(&[
            "observe", "--data-dir", data.to_str().unwrap(), "--bind", "127.0.0.1:0", "--seed-corpus", notes.to_str().unwrap(),
            "--feed", sb.path("empty-feed.txt").to_str().unwrap(), "--feed-base-url", "http://127.0.0.1:9", "--embedder",
            "hash:v1", "--no-rerank",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let log = Arc::new(Mutex::new(String::new()));
    let l = log.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            l.lock().unwrap().push_str(&format!("{line}\n"));
        }
    });
    wait_for("the seed to be checked", Duration::from_secs(20), || log.lock().unwrap().contains("seeded 0 books"), &log);
    let _ = child.kill();
    let _ = child.wait();
    let text = log.lock().unwrap().clone();
    assert!(text.contains("neither a Project Gutenberg text"), "{text}");
    assert!(!data.join("knowledge.bin").exists(), "nothing was learned");
    assert!(!data.join("public/gutenberg/pg123456.txt").exists(), "nothing was copied");
}

/// SIGTERM (`docker stop`, systemd) must stop the server even while viewers are watching: the
/// graceful shutdown waits for every response to finish, and an event stream never does on its
/// own. The stream ends instead (browsers reconnect by themselves) and the process exits; a
/// client stuck mid-request gets `SHUTDOWN_GRACE`, not forever.
#[cfg(unix)]
#[test]
fn sigterm_ends_event_streams_and_exits() {
    let sb = Sandbox::new();
    let mut server = Server::start(&sb);
    let sse = listen(&format!("{}/api/events", server.url));
    wait_for("the first status event", Duration::from_secs(20), || sse.lock().unwrap().contains("event: status"), &server.log);
    // And a client that never finishes its request (slowloris): it gets the grace period only.
    let addr = server.origin().trim_start_matches("http://").to_string();
    let mut half_open = std::net::TcpStream::connect(&addr).unwrap();
    std::io::Write::write_all(&mut half_open, b"GET /live/ HTTP/1.1\r\nHost: x\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let status = Command::new("kill").args(["-TERM", &server.child.id().to_string()]).status().unwrap();
    assert!(status.success());
    let start = Instant::now();
    let exit = loop {
        if let Some(s) = server.child.try_wait().unwrap() {
            break s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "still running 10 s after SIGTERM with a viewer and a half-open request; log:\n{}",
            server.log.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(exit.success(), "{exit:?}; log:\n{}", server.log.lock().unwrap());
    drop(half_open);
}

/// A Gutenberg mirror that is down: every request gets a 503. Counts the requests.
fn failing_mirror() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = count.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { break };
            let mut buf = [0u8; 4096];
            let _ = std::io::Read::read(&mut sock, &mut buf);
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = std::io::Write::write_all(
                &mut sock,
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    (format!("http://127.0.0.1:{port}/cache/epub"), count)
}

/// A mock Gutenberg mirror on 127.0.0.1: `respond(path)` gives each response's status line,
/// content type and body. Returns the mirror's URL and the paths it was asked for.
fn mock_mirror(respond: impl Fn(&str) -> (&'static str, &'static str, String) + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { break };
            let mut buf = [0u8; 4096];
            let n = std::io::Read::read(&mut sock, &mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
            s.lock().unwrap().push(path.clone());
            let (status, content_type, body) = respond(&path);
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = std::io::Write::write_all(&mut sock, resp.as_bytes());
        }
    });
    (format!("http://127.0.0.1:{port}"), seen)
}

/// A mirror that has the books `books` (id, title, topic) and nothing else.
fn working_mirror(books: &[(u64, &'static str, &'static str)]) -> (String, Arc<Mutex<Vec<String>>>) {
    let books: Vec<(String, String)> = books.iter().map(|&(id, title, topic)| (format!("/cache/epub/{id}/pg{id}.txt"), book(id, title, topic))).collect();
    mock_mirror(move |path| match books.iter().find(|(p, _)| p == path) {
        Some((_, text)) => ("200 OK", "text/plain; charset=utf-8", text.clone()),
        None => ("404 Not Found", "text/plain", String::new()),
    })
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

/// gutenberg.org answers 503 and the next mirror a maintenance page with HTTP 200: the book comes
/// from the third mirror in the same attempt, each mirror asked once, nothing counted as a
/// failure, and the provenance, the state, the `learn` events and `status` name the mirror.
#[test]
fn a_book_comes_from_the_next_mirror_when_the_first_ones_fail() {
    let sb = Sandbox::new();
    let (down, down_seen) = mock_mirror(|_| ("503 Service Unavailable", "text/html", "<html><body>Maintenance</body></html>".into()));
    let (maintenance, maintenance_seen) =
        mock_mirror(|_| ("200 OK", "text/html", "<!DOCTYPE html><html><title>Down for maintenance</title></html>".into()));
    let (good, good_seen) = working_mirror(&[(90021, "The Glass Mountain", "glacier")]);
    let good_host = good.trim_start_matches("http://").to_string();
    std::fs::write(sb.path("list.txt"), "90021 | The Glass Mountain | Test Author 90021\n").unwrap();
    let data = sb.path("data");
    let args: Vec<String> = [
        "observe", "--data-dir", data.to_str().unwrap(), "--bind", "127.0.0.1:0", "--feed", sb.path("list.txt").to_str().unwrap(),
        "--feed-mirror", &down, "--feed-mirror", &maintenance, "--feed-mirror", &good, "--bootstrap", "0", "--feed-interval", "5s",
        "--embedder", "hash:v1", "--no-rerank",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let server = Server::start_with(&sb, &args);
    let sse = listen(&format!("{}/api/events", server.url));
    wait_for("the book to be learned", Duration::from_secs(60), || server.log.lock().unwrap().contains("learned "), &server.log);
    let has_last_learned = || events_named(&sse.lock().unwrap(), "status").iter().any(|s| !s["last_learned"].is_null());
    wait_for("a status naming the book", Duration::from_secs(30), has_last_learned, &server.log);
    let log = server.log.lock().unwrap().clone();
    let events = sse.lock().unwrap().clone();
    drop(server);

    let path = "/cache/epub/90021/pg90021.txt";
    for (name, seen) in [("gutenberg.org", &down_seen), ("the maintenance mirror", &maintenance_seen), ("the working mirror", &good_seen)] {
        assert_eq!(*seen.lock().unwrap(), [path], "{name} was asked once, for the same path; log:\n{log}");
    }
    assert!(log.contains(&format!("downloaded Gutenberg #90021 from {good_host}")), "{log}");
    assert!(!log.contains("feed: skipped"), "not a failure: {log}");

    let learn = events_named(&events, "learn");
    let start = learn.iter().find(|e| e["phase"] == "start").unwrap_or_else(|| panic!("no learn start: {events}"));
    assert_eq!(start["source"]["mirror"], good_host.as_str(), "{start}");
    assert!(learn.iter().filter(|e| e["phase"] == "batch").all(|e| e["source"]["mirror"] == good_host.as_str()));
    let status = events_named(&events, "status").into_iter().rev().find(|s| !s["last_learned"].is_null()).unwrap();
    assert_eq!(status["last_learned"]["mirror"], good_host.as_str(), "{status}");
    assert_eq!(status["last_learned"]["origin"], "gutenberg:90021");

    let prov = read_json(&data.join("observatory.provenance.json"));
    let item = &prov["books"]["90021"];
    assert_eq!(item["origin"], "feed");
    assert_eq!(item["mirror"], good_host.as_str(), "{prov}");
    assert_eq!(item["download_url"], format!("{good}{path}"), "{prov}");
    let state = read_json(&data.join("observatory.state.json"));
    assert_eq!(state["consecutive_failures"], 0, "{state}");
    assert!(state["failures"].as_object().unwrap().is_empty(), "{state}");
    assert_eq!(state["last_learned"]["mirror"], good_host.as_str(), "{state}");
    assert_eq!(state["mirrors"].as_str().map(str::len), Some(16), "the mirror list is recorded: {state}");
}

/// First start with an empty store while gutenberg.org is down: the bootstrap stops after two
/// failed downloads instead of trying all its books, nothing is given up on, and restarts
/// (a crash-looping pod) wait for the recorded backoff instead of bootstrapping again. Then a
/// mirror that has the books is added: the backoff is reset and the book comes from it within
/// seconds, not hours later.
#[test]
fn a_failing_bootstrap_backs_off_and_restarts_wait_for_it() {
    let sb = Sandbox::new();
    let (mirror, requests) = failing_mirror();
    let (mirror2, requests2) = failing_mirror();
    std::fs::write(sb.path("list.txt"), "90011 | One | A\n90012 | Two | B\n90013 | Three | C\n90014 | Four | D\n").unwrap();
    let data = sb.path("data");
    let args: Vec<String> = [
        "observe", "--data-dir", data.to_str().unwrap(), "--bind", "127.0.0.1:0", "--feed", sb.path("list.txt").to_str().unwrap(),
        // (The old flag still works, and adds to the list like --feed-mirror.)
        "--feed-base-url", &mirror, "--feed-mirror", &mirror2, "--bootstrap", "3", "--feed-interval", "1h", "--embedder", "hash:v1",
        "--no-rerank",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let n = || requests.load(std::sync::atomic::Ordering::SeqCst);
    let n2 = || requests2.load(std::sync::atomic::Ordering::SeqCst);

    let server = Server::start_with(&sb, &args);
    wait_for("two failed downloads and a back-off", Duration::from_secs(40), || server.log.lock().unwrap().contains("backing off"), &server.log);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!((n(), n2()), (2, 2), "two downloads in a row failed on both mirrors, then it stopped; log:\n{}", server.log.lock().unwrap());
    drop(server);

    let state = read_json(&data.join("observatory.state.json"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let next = state["next_feed_at"].as_u64().unwrap();
    assert!(next >= now + 3 * 3600 && next <= now + 4 * 3600 + 60, "next attempt in ~4 intervals: {state}");
    assert_eq!(state["seeded"], false, "the bootstrap isn't done: {state}");
    for id in ["90011", "90012"] {
        let f = &state["failures"][id];
        assert_eq!(f["attempts"], 1, "{state}");
        assert_eq!((f["invalid"].as_u64(), f["gone"].as_bool()), (Some(0), Some(false)), "a 503 never counts against the book: {state}");
        assert!(f["retry_at"].as_u64().unwrap() <= now + 24 * 3600);
    }

    // Restarts (still an empty store) wait for that time: no download at all.
    for _ in 0..2 {
        let server = Server::start_with(&sb, &args);
        wait_for("the learner to wait", Duration::from_secs(20), || server.log.lock().unwrap().contains("next download attempt at"), &server.log);
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!((n(), n2()), (2, 2), "a restart hurried the backoff; log:\n{}", server.log.lock().unwrap());
        drop(server);
    }
    assert!(!data.join("knowledge.bin").exists());

    // Both are still down, but a third mirror has the books: a new mirror list resets the
    // backoff, so the next attempt comes within seconds, not 4 hours later.
    let (good, good_seen) = working_mirror(&[(90011, "One", "river"), (90012, "Two", "mountain"), (90013, "Three", "forest")]);
    let mut with_good = args.clone();
    with_good.extend(["--feed-mirror".to_string(), good.clone()]);
    let started = Instant::now();
    let server = Server::start_with(&sb, &with_good);
    wait_for("a book from the new mirror", Duration::from_secs(60), || server.log.lock().unwrap().contains("learned "), &server.log);
    let took = started.elapsed();
    let log = server.log.lock().unwrap().clone();
    let asked = (n(), n2(), good_seen.lock().unwrap().clone());
    drop(server);
    assert!(log.contains("the download mirrors changed"), "{log}");
    assert!(took < Duration::from_secs(60), "the first book of the new list came {took:?} after the start");
    assert_eq!(asked, (3, 3, vec!["/cache/epub/90011/pg90011.txt".to_string()]), "each down mirror once more, then the new one; log:\n{log}");
    let good_host = good.trim_start_matches("http://");
    assert!(log.contains(&format!("downloaded Gutenberg #90011 from {good_host}")), "{log}");
    let prov = read_json(&data.join("observatory.provenance.json"));
    assert_eq!(prov["books"]["90011"]["mirror"], good_host, "{prov}");
    let state = read_json(&data.join("observatory.state.json"));
    assert_eq!(state["consecutive_failures"], 0, "{state}");
    assert!(state["failures"].get("90011").is_none(), "{state}");
    assert!(state["failures"].get("90012").is_none(), "its transient failure was forgotten with the backoff: {state}");
    assert!(data.join("knowledge.bin").exists());
}

/// A minimal Ollama for `--llm on`: the writing model `fake:7b` is loaded and all in VRAM; the
/// safety pre-check says OK; the writer answers with the first words of passage [1], cited; the
/// checking model says passage 1 states it.
/// Every request body is kept (the only place the question may go).
fn fake_ollama() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { break };
            let seen = seen.clone();
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                let (head, mut body) = loop {
                    let n = sock.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                    }
                };
                let len = head
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                    .unwrap_or(0);
                while body.len() < len {
                    let n = sock.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                let body = String::from_utf8_lossy(&body).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                seen.lock().unwrap().push(format!("{path} {body}"));
                let reply = match path.as_str() {
                    "/api/tags" => r#"{"models":[{"name":"fake:7b","size":4000000000}]}"#.to_string(),
                    "/api/ps" => r#"{"models":[{"name":"fake:7b","model":"fake:7b","size":5000,"size_vram":5000}]}"#.to_string(),
                    "/api/show" => r#"{"capabilities":["completion"]}"#.to_string(),
                    "/api/generate" => r#"{"done":true,"done_reason":"load"}"#.to_string(),
                    "/api/chat" => {
                        let v: Value = serde_json::from_str(&body).unwrap();
                        let msgs = v["messages"].as_array().unwrap();
                        let system = msgs[0]["content"].as_str().unwrap();
                        let text = if system.contains("You screen questions") {
                            "OK".to_string()
                        } else if system.contains("You check whether passages") {
                            "1".to_string()
                        } else if system.contains("into a short search query") {
                            "lighthouse keeper watch".to_string()
                        } else {
                            // (The passages are in the first user message: a second draft's last
                            // message is the request for more.)
                            let user = msgs.iter().filter_map(|m| m["content"].as_str()).find(|c| c.contains("\n[1] ")).unwrap();
                            let after = user.split("\n[1] ").nth(1).unwrap();
                            let passage = after.lines().nth(1).unwrap();
                            // Far enough into the passage to say what the keeper watched: an answer must
                            // speak to the question (`checks::on_the_question`).
                            let words: Vec<&str> = passage.split_whitespace().take(18).collect();
                            format!("From what I've read, {} [1].", words.join(" ").trim_end_matches([',', '.', ':', ';']))
                        };
                        let mut lines = String::new();
                        for piece in text.split_inclusive(' ') {
                            lines.push_str(&json!({ "message": { "role": "assistant", "content": piece }, "done": false }).to_string());
                            lines.push('\n');
                        }
                        lines.push_str(&json!({ "message": { "role": "assistant", "content": "" }, "done": true, "done_reason": "stop" }).to_string());
                        lines.push('\n');
                        lines
                    }
                    _ => String::from(r#"{"error":"not found"}"#),
                };
                let _ = sock.write_all(
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len())
                        .as_bytes(),
                );
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), bodies)
}

/// `--llm on` end to end, against a fake Ollama: a search returns its hits at once with a
/// ticket; the asker's answer stream goes through every stage to a written answer; another
/// client can't use the ticket, nor can the asker twice; the question and the answer appear
/// nowhere but the LLM's requests and the asker's stream (not the log, not other viewers').
#[test]
fn written_answers_end_to_end() {
    let sb = Sandbox::new();
    let (ollama, bodies) = fake_ollama();
    let mut args = sb.observe_args();
    args.extend(["--llm", "on", "--llm-url", &ollama, "--llm-model", "fake:7b", "--llm-timeout", "15s"].map(String::from));
    let server = Server::start_with(&sb, &args);
    let url = server.url.clone();
    let client = Client::builder().timeout(Duration::from_secs(30)).build().unwrap();
    let sse = listen(&format!("{url}/api/events"));
    wait_for(
        "the seed book",
        Duration::from_secs(120),
        || events_named(&sse.lock().unwrap(), "status").iter().any(|s| s["memories"].as_u64().unwrap_or(0) > 0),
        &server.log,
    );
    assert!(server.log.lock().unwrap().contains("answers: written by fake:7b"), "{}", server.log.lock().unwrap());
    let page = client.get(format!("{url}/")).send().unwrap().text().unwrap();
    assert!(page.contains(r#"<meta name="sage-answers" content="written">"#));

    let question = format!("What did the lighthouse keeper of {SECRET_WORD} watch?");
    let r = search(&client, &url, "198.51.100.40", json!({ "q": question }));
    assert_eq!(r.status(), StatusCode::OK);
    let j: Value = r.json().unwrap();
    assert!(!j["hits"].as_array().unwrap().is_empty(), "{j}");
    let ticket = j["curate"]["ticket"].as_str().unwrap_or_else(|| panic!("a ticket: {j}")).to_string();
    let answer_url = format!("{url}/api/answer/{ticket}");

    let r = client.get(&answer_url).header("CF-Connecting-IP", "203.0.113.41").send().unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND, "another client");
    let r = client.get(&answer_url).header("CF-Connecting-IP", "198.51.100.40").send().unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_security_headers(&r, "answer stream");
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    assert_eq!(r.headers()["cache-control"], "no-store, no-transform");
    let stream = r.text().unwrap();
    let stages: Vec<String> = events_named(&stream, "stage").iter().map(|e| e["stage"].as_str().unwrap().to_string()).collect();
    assert_eq!(stages, ["recalling", "candidates", "choosing", "curating", "checking"], "{stream}");
    assert!(!events_named(&stream, "token").is_empty(), "{stream}");
    assert!(events_named(&stream, "check").iter().all(|c| c["ok"] == true), "{stream}");
    let done = events_named(&stream, "done");
    assert_eq!(done.len(), 1, "{stream}");
    assert_eq!(done[0]["mode"], "written");
    assert_eq!(done[0]["model"], "fake:7b");
    let written = done[0]["text"].as_str().unwrap().to_string();
    assert!(written.starts_with("From what I've read,") && written.ends_with("[1]."), "{written}");
    let r = client.get(&answer_url).header("CF-Connecting-IP", "198.51.100.40").send().unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND, "single use");

    // The question went to the LLM (pre-check and writer, its second draft, and the search query when the one
    // book the sandbox has answered it: a general question is searched again; the checking
    // model gets the passages and the sentence, not the question), and nowhere else.
    let to_llm: Vec<String> = bodies.lock().unwrap().iter().filter(|b| b.contains(SECRET_WORD)).cloned().collect();
    let role = |b: &String| ["You screen questions", "into a short search query"].into_iter().find(|r| b.contains(r)).unwrap_or("writer");
    let roles: Vec<&str> = to_llm.iter().map(role).collect();
    assert_eq!(roles.iter().filter(|r| **r == "You screen questions").count(), 1, "the pre-check once: {roles:?}");
    // (The writer twice when its one-sentence draft is asked for more: `REDRAFT_SHORT`.)
    assert!((1..=2).contains(&roles.iter().filter(|r| **r == "writer").count()), "the writer once or twice: {roles:?}");
    assert!(roles.iter().filter(|r| **r == "into a short search query").count() <= 1, "the search query at most once: {roles:?}");
    assert!(bodies.lock().unwrap().iter().any(|b| b.contains("You check whether passages")), "the draft was checked");
    wait_for("the recall event", Duration::from_secs(10), || !events_named(&sse.lock().unwrap(), "recall").is_empty(), &server.log);
    let public = sse.lock().unwrap().clone();
    assert!(!public.contains(SECRET_WORD), "other viewers never see the question");
    assert!(!public.contains(&written), "nor the answer");
    let log = server.log.lock().unwrap().clone();
    assert!(!log.contains(SECRET_WORD), "the log never has the question:\n{log}");
    assert!(!log.contains(&written), "nor the answer:\n{log}");
    assert!(log.contains("answer: written in"), "{log}");
}
