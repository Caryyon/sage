//! The Observatory's HTTP server. Every route is under `--base-path` (here `/live`):
//!
//! | route                     | what                                                              |
//! |---------------------------|-------------------------------------------------------------------|
//! | `GET /live`, `GET /live/` | the page (HTML, compiled in)                                      |
//! | `GET /live/assets/<file>` | its scripts, styles, icon and the vendored three.js (compiled in) |
//! | `GET /live/api/snapshot`  | every point, binary ([`super::snapshot`]); `Cache-Control: public, max-age=30` |
//! | `GET /live/api/events`    | Server-Sent Events ([`super::events`])                            |
//! | `POST /live/api/search`   | `{"q": "..."}` → extractive answer + hits; rate-limited per client |
//! | `GET /live/healthz`       | `ok`                                                              |
//!
//! Anything else is a 404 (a wrong method on a route: 405). Every response carries strict
//! security headers ([`SECURITY_HEADERS`]): a Content-Security-Policy that allows only this
//! origin and no inline script or style, no framing, no referrer, no sniffing.
//!
//! Visitors can't write: search is the only POST, it never records anything, and the query
//! text never leaves the request: other viewers see only which memories lit up ([`RecallEvent`]).
//! Query text and client addresses are not logged.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{broadcast, watch, Semaphore};

use super::events::{LastLearned, Learning, LayoutEvent, ObsEvent, RecallEvent, StatusEvent, SCHEMA};
use super::feed::Feed;
use super::guard::origin_of_source;
use super::layout::{MapLayout, PcaLayout};
use super::ratelimit::{client_key, RateLimiter};
use super::{assets, learner, log, now_secs, ObserveConfig};
use crate::app::{display_title, snippet, AskOptions, Sage};
use crate::config::{LlmConfig, SageConfig};
use crate::knowledge::Confidence;

/// Longest question accepted, in characters.
pub const MAX_QUERY_CHARS: usize = 300;
/// Largest search request body, in bytes.
pub const MAX_SEARCH_BODY: usize = 4096;
/// Searches for everybody together per minute (backstop behind the per-client limit).
pub const GLOBAL_SEARCHES_PER_MINUTE: u32 = 240;
/// Searches running at once; more wait up to [`SEARCH_QUEUE_WAIT`], then get a 503.
pub const SEARCH_SLOTS: usize = 2;
pub const SEARCH_QUEUE_WAIT: Duration = Duration::from_secs(8);
/// Event streams open at once, at most.
pub const MAX_VIEWERS: usize = 2000;
/// Event streams open at once from one client (same key as the search rate limit).
pub const MAX_STREAMS_PER_CLIENT: usize = 20;
/// Status heartbeat on the event stream.
pub const STATUS_EVERY: Duration = Duration::from_secs(15);
/// After Ctrl-C / SIGTERM, open connections get this long to finish (under `docker stop`'s 10 s).
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

pub const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
    connect-src 'self'; font-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Sent with every response.
pub const SECURITY_HEADERS: &[(&str, &str)] = &[
    ("content-security-policy", CONTENT_SECURITY_POLICY),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-resource-policy", "same-origin"),
    ("permissions-policy", "accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()"),
    ("strict-transport-security", "max-age=31536000"),
];

/// What the page's status panel shows, kept up to date by the learner.
#[derive(Clone, Debug, Default)]
pub struct LiveStatus {
    pub memories: usize,
    pub sources: usize,
    pub learning: Option<Learning>,
    pub last_learned: Option<LastLearned>,
    pub next_feed_at: Option<u64>,
    pub feed_remaining: usize,
}

struct CachedSnapshot {
    generation: u64,
    body: Encoded,
}

/// A response body with its gzip variant (when compressing helps) and an ETag per variant.
#[derive(Clone)]
pub struct Encoded {
    pub identity: Bytes,
    pub gzip: Option<Bytes>,
    pub etag: String,
}

impl Encoded {
    pub fn new(bytes: impl Into<Bytes>, tag: &str) -> Self {
        let identity: Bytes = bytes.into();
        let gzip = gzip(&identity).filter(|g| g.len() + 64 < identity.len()).map(Bytes::from);
        Encoded { identity, gzip, etag: format!("\"{tag}\"") }
    }

    /// The response: gzip when the client accepts it, 304 when its ETag matches.
    fn respond(&self, req: &HeaderMap, content_type: &'static str, cache: &'static str) -> Response {
        let gz = self.gzip.as_ref().filter(|_| accepts_gzip(req));
        let etag = match gz {
            Some(_) => format!("{}-gz\"", self.etag.trim_end_matches('"')),
            None => self.etag.clone(),
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
        headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        if let Ok(v) = HeaderValue::from_str(&etag) {
            headers.insert(header::ETAG, v);
        }
        let matches = req
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(',').any(|t| t.trim() == etag));
        if matches {
            return (StatusCode::NOT_MODIFIED, headers).into_response();
        }
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        let body = match gz {
            Some(g) => {
                headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                g.clone()
            }
            None => self.identity.clone(),
        };
        (headers, body).into_response()
    }
}

fn gzip(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write as _;
    let mut z = flate2::write::GzEncoder::new(Vec::with_capacity(bytes.len() / 2), flate2::Compression::best());
    z.write_all(bytes).ok()?;
    z.finish().ok()
}

/// Whether `Accept-Encoding` allows gzip (`gzip`, `gzip;q=0.5`, `*`; not `gzip;q=0`).
pub fn accepts_gzip(h: &HeaderMap) -> bool {
    h.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|item| {
        let mut parts = item.split(';').map(str::trim);
        let coding = parts.next().unwrap_or_default();
        let q_zero = parts.any(|p| p.strip_prefix("q=").and_then(|q| q.trim().parse::<f32>().ok()).is_some_and(|q| q <= 0.0));
        (coding.eq_ignore_ascii_case("gzip") || coding == "*") && !q_zero
    })
}

/// State shared by the routes and the learner.
pub struct Shared {
    pub data_dir: std::path::PathBuf,
    /// The brain visitors search: a read-only view, swapped for a fresh one after each book.
    pub reader: RwLock<Arc<Sage>>,
    pub layout: RwLock<PcaLayout>,
    pub events: broadcast::Sender<Arc<ObsEvent>>,
    pub live: Mutex<LiveStatus>,
    /// Snapshot generation: goes up whenever the snapshot changes.
    pub generation: AtomicU64,
    snapshot: Mutex<Option<CachedSnapshot>>,
    snapshot_build: tokio::sync::Mutex<()>,
    pub viewers: AtomicUsize,
    /// Open event streams per client key.
    streams: Mutex<std::collections::HashMap<String, usize>>,
    started: Instant,
    limiter: Mutex<RateLimiter>,
    global_limiter: Mutex<RateLimiter>,
    search_slots: Semaphore,
    pub rerank: bool,
    /// Set once on Ctrl-C / SIGTERM: open event streams end, so the graceful shutdown (which
    /// waits for every response to finish) doesn't wait forever on viewers.
    stopping: watch::Sender<bool>,
}

impl Shared {
    pub fn new(data_dir: std::path::PathBuf, search_per_minute: u32, rerank: bool) -> Arc<Self> {
        let (events, _) = broadcast::channel(2048);
        let reader = Arc::new(open_reader(&data_dir, rerank));
        let layout = PcaLayout::open(&data_dir);
        Arc::new(Shared {
            data_dir,
            reader: RwLock::new(reader),
            layout: RwLock::new(layout),
            events,
            live: Mutex::new(LiveStatus::default()),
            // Starts at the clock, not at 1, so generations (and the snapshot's ETag and
            // `?g=` URL) never repeat across restarts: a browser that cached generation N of the
            // previous run must not take it for generation N of this one, and an open page sees
            // a newer generation after a restart and reloads.
            generation: AtomicU64::new(now_secs()),
            snapshot: Mutex::new(None),
            snapshot_build: tokio::sync::Mutex::new(()),
            viewers: AtomicUsize::new(0),
            streams: Mutex::new(std::collections::HashMap::new()),
            started: Instant::now(),
            limiter: Mutex::new(RateLimiter::per_minute(search_per_minute)),
            global_limiter: Mutex::new(RateLimiter::per_minute(GLOBAL_SEARCHES_PER_MINUTE)),
            search_slots: Semaphore::new(SEARCH_SLOTS),
            rerank,
            stopping: watch::Sender::new(false),
        })
    }

    pub fn reader(&self) -> Arc<Sage> {
        Arc::clone(&self.reader.read().unwrap_or_else(|p| p.into_inner()))
    }

    pub fn emit(&self, e: ObsEvent) {
        // No receivers is fine: nobody is watching.
        let _ = self.events.send(Arc::new(e));
    }

    pub fn status(&self) -> StatusEvent {
        let live = self.live.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let layout = self.layout.read().unwrap_or_else(|p| p.into_inner()).name().to_string();
        StatusEvent {
            schema: SCHEMA,
            memories: live.memories,
            sources: live.sources,
            generation: self.generation.load(Ordering::SeqCst),
            layout,
            learning: live.learning,
            last_learned: live.last_learned,
            next_feed_at: live.next_feed_at,
            feed_remaining: live.feed_remaining,
            viewers: self.viewers.load(Ordering::SeqCst),
            uptime_s: self.started.elapsed().as_secs(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            at: now_secs(),
        }
    }

    /// End every open event stream (and any opened from now on): the server is stopping.
    pub fn stop_streams(&self) {
        self.stopping.send_replace(true);
    }

    pub fn emit_status(&self) {
        self.emit(ObsEvent::Status(self.status()));
    }

    /// Swap in a fresh view of the store (after a book was learned), bring the layout up to
    /// date and publish a new snapshot generation. Blocking: call from a blocking thread.
    pub fn refresh(&self) -> bool {
        let fresh = Arc::new(open_reader(&self.data_dir, self.rerank));
        if let Err(e) = fresh.preload() {
            log(&format!("warning: could not reload the store: {e}"));
        }
        let refitted = match fresh.store() {
            Ok(Some(store)) => {
                let outcome = self.layout.write().unwrap_or_else(|p| p.into_inner()).sync(store);
                let mut live = self.live.lock().unwrap_or_else(|p| p.into_inner());
                live.memories = store.len();
                live.sources = store.sources().len();
                outcome == super::layout::SyncOutcome::Refitted
            }
            Ok(None) => false,
            Err(e) => {
                log(&format!("warning: the store can't be read: {e}"));
                false
            }
        };
        *self.reader.write().unwrap_or_else(|p| p.into_inner()) = fresh;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if refitted {
            self.emit(ObsEvent::Layout(LayoutEvent { generation, reason: "refit".into(), at: now_secs() }));
        }
        refitted
    }

    /// The current snapshot body (built and compressed at most once per generation).
    async fn snapshot(self: &Arc<Self>) -> Result<Encoded, String> {
        let generation = self.generation.load(Ordering::SeqCst);
        if let Some(c) = self.snapshot.lock().unwrap_or_else(|p| p.into_inner()).as_ref().filter(|c| c.generation == generation) {
            return Ok(c.body.clone());
        }
        // One build at a time; whoever waited finds it cached.
        let _building = self.snapshot_build.lock().await;
        if let Some(c) = self.snapshot.lock().unwrap_or_else(|p| p.into_inner()).as_ref().filter(|c| c.generation == generation) {
            return Ok(c.body.clone());
        }
        let me = Arc::clone(self);
        let body = tokio::task::spawn_blocking(move || -> Result<Encoded, String> {
            let reader = me.reader();
            let layout = me.layout.read().unwrap_or_else(|p| p.into_inner());
            let bytes = match reader.store().map_err(|e| e.to_string())? {
                Some(store) => super::snapshot::build(store, &*layout, generation, now_secs(), origin_of_source),
                None => {
                    let empty = crate::knowledge::KnowledgeStore::new("none", 1);
                    super::snapshot::build(&empty, &*layout, generation, now_secs(), origin_of_source)
                }
            };
            drop(layout);
            let tag = format!("g{generation}-{}", bytes.len());
            Ok(Encoded::new(bytes, &tag))
        })
        .await
        .map_err(|e| e.to_string())??;
        *self.snapshot.lock().unwrap_or_else(|p| p.into_inner()) = Some(CachedSnapshot { generation, body: body.clone() });
        Ok(body)
    }
}

/// A read-only view of the Observatory's store: no LLM whatever `config.toml` says, notices
/// to the log.
pub fn open_reader(data_dir: &std::path::Path, rerank: bool) -> Sage {
    Sage::open_at(data_dir)
        .expect("opening a Sage never fails")
        .with_config(public_config())
        .with_reranking(rerank)
        .with_notice_sink(log)
}

/// The configuration every Observatory `Sage` uses: `[llm] provider = "none"`.
pub fn public_config() -> SageConfig {
    SageConfig { llm: LlmConfig::none(), ..SageConfig::default() }
}

// ── Router ──────────────────────────────────────────────────────────────────────────────────

pub fn router(shared: Arc<Shared>, base: &str) -> Router {
    let version = env!("CARGO_PKG_VERSION");
    let page = Arc::new(Encoded::new(assets::page(base), &format!("page-{version}")));
    let mut r = Router::new();
    let page_handler = move |headers: HeaderMap| {
        let page = Arc::clone(&page);
        async move { page.respond(&headers, "text/html; charset=utf-8", "no-cache") }
    };
    r = r.route(&format!("{base}/"), get(page_handler.clone()));
    if !base.is_empty() {
        r = r.route(base, get(page_handler));
    }
    for a in assets::ASSETS {
        let body = Arc::new(Encoded::new(Bytes::from_static(a.bytes), &format!("{}-{version}-{}", a.name, a.bytes.len())));
        r = r.route(
            &format!("{base}/assets/{}", a.name),
            get(move |headers: HeaderMap| {
                let body = Arc::clone(&body);
                async move { body.respond(&headers, a.content_type, "public, max-age=300") }
            }),
        );
    }
    r.route(&format!("{base}/api/snapshot"), get(snapshot))
        .route(&format!("{base}/api/events"), get(events))
        .route(&format!("{base}/api/search"), post(search).layer(DefaultBodyLimit::max(MAX_SEARCH_BODY)))
        .route(&format!("{base}/healthz"), get(healthz))
        .fallback(not_found)
        .layer(middleware::from_fn(security_headers))
        .with_state(shared)
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    for (k, v) in SECURITY_HEADERS {
        h.insert(HeaderName::from_static(k), HeaderValue::from_static(v));
    }
    res
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], "Not found\n").into_response()
}

async fn healthz() -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], "ok\n").into_response()
}

#[derive(Deserialize)]
struct SnapshotQuery {
    /// Cache buster (the generation the client wants); not otherwise used.
    #[allow(dead_code)]
    g: Option<u64>,
}

async fn snapshot(State(s): State<Arc<Shared>>, _q: Query<SnapshotQuery>, headers: HeaderMap) -> Response {
    match s.snapshot().await {
        Ok(body) => body.respond(&headers, "application/octet-stream", "public, max-age=30"),
        Err(e) => {
            log(&format!("snapshot failed: {e}"));
            json_error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The brain is being reloaded; try again shortly.")
        }
    }
}

/// Counts an open event stream (in total and per client) until it ends.
struct ViewerGuard {
    shared: Arc<Shared>,
    key: String,
}

impl ViewerGuard {
    /// Refused when the client already has [`MAX_STREAMS_PER_CLIENT`] streams open (`429`), or
    /// everybody together has [`MAX_VIEWERS`] (`503`).
    fn open(shared: &Arc<Shared>, key: String) -> Result<Self, StatusCode> {
        {
            let mut per = shared.streams.lock().unwrap_or_else(|p| p.into_inner());
            let n = per.entry(key.clone()).or_insert(0);
            if *n >= MAX_STREAMS_PER_CLIENT {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            *n += 1;
        }
        // From here on, dropping the guard undoes both counts.
        let guard = ViewerGuard { shared: Arc::clone(shared), key };
        if shared.viewers.fetch_add(1, Ordering::SeqCst) >= MAX_VIEWERS {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        Ok(guard)
    }
}

impl Drop for ViewerGuard {
    fn drop(&mut self) {
        self.shared.viewers.fetch_sub(1, Ordering::SeqCst);
        let mut per = self.shared.streams.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(n) = per.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                per.remove(&self.key);
            }
        }
    }
}

fn sse_event(e: &ObsEvent) -> Event {
    Event::default().event(e.name()).data(e.data())
}

async fn events(State(s): State<Arc<Shared>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    let guard = match ViewerGuard::open(&s, client_key(&headers, peer)) {
        Ok(g) => g,
        Err(StatusCode::TOO_MANY_REQUESTS) => {
            return json_error(StatusCode::TOO_MANY_REQUESTS, "too_many_streams", "Too many open views from your address.")
        }
        Err(_) => return json_error(StatusCode::SERVICE_UNAVAILABLE, "busy", "Too many viewers right now; try again in a minute."),
    };
    let rx = s.events.subscribe();
    let first = sse_event(&ObsEvent::Status(s.status()));
    let state = (rx, Some(first), guard, Arc::clone(&s));
    let stream = futures::stream::unfold(state, |(mut rx, first, guard, s)| async move {
        if let Some(e) = first {
            return Some((Ok::<Event, Infallible>(e), (rx, None, guard, s)));
        }
        let ev = match rx.recv().await {
            Ok(e) => sse_event(&e),
            Err(broadcast::error::RecvError::Lagged(_)) => {
                // This viewer fell behind: tell it to reload the snapshot.
                let generation = s.generation.load(Ordering::SeqCst);
                sse_event(&ObsEvent::Layout(LayoutEvent { generation, reason: "resync".into(), at: now_secs() }))
            }
            Err(broadcast::error::RecvError::Closed) => return None,
        };
        Some((Ok(ev), (rx, None, guard, s)))
    });
    // Ends when the server is stopping; the browser's EventSource then reconnects by itself
    // (to the restarted server).
    let mut stopping = s.stopping.subscribe();
    let stream = futures::StreamExt::take_until(stream, async move {
        let _ = stopping.wait_for(|stop| *stop).await;
    });
    let mut res = Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)).text("keep-alive")).into_response();
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    res.headers_mut().insert(HeaderName::from_static("x-accel-buffering"), HeaderValue::from_static("no"));
    res
}

// ── Search ──────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    pub q: String,
}

/// Check and tidy a visitor's question: control characters dropped, whitespace collapsed, at
/// most [`MAX_QUERY_CHARS`] characters, not empty.
pub fn validate_query(q: &str) -> Result<String, &'static str> {
    if q.chars().count() > MAX_QUERY_CHARS {
        return Err("Questions can be at most 300 characters long.");
    }
    let cleaned: String = q.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return Err("Ask something: the question is empty.");
    }
    if !cleaned.chars().any(char::is_alphanumeric) {
        return Err("Ask with words: the question has no letters or digits.");
    }
    Ok(cleaned)
}

/// Two snippets show the same text when this share of the shorter one's word 3-shingles is in
/// the other: e.g. neighbouring chunks (they overlap by a sentence) both shown around that
/// sentence. Different passages share next to none.
pub const SAME_SNIPPET: f64 = 0.6;
/// Passages whose word 3-shingles overlap at least this much (Jaccard) are the same passage.
pub const SAME_PASSAGE: f64 = 0.8;

/// Lowercase words, without punctuation (so a snippet's "…" and quotes don't matter).
fn plain_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

fn shingles(words: &[String]) -> std::collections::HashSet<String> {
    words.windows(3.min(words.len()).max(1)).map(|w| w.join(" ")).collect()
}

/// Which search hits show the same passage: their snippets read the same (ignoring case,
/// punctuation and the "…" where text was cut) or mostly the same ([`SAME_SNIPPET`]), or
/// their passages are near-identical ([`SAME_PASSAGE`]; e.g. one passage in two editions).
/// Returns, best first, the index of each hit to show with the indexes of the hits folded
/// into it.
pub fn fold_duplicates(snippets: &[String], texts: &[&str]) -> Vec<(usize, Vec<usize>)> {
    let keys: Vec<Vec<String>> = snippets.iter().map(|s| plain_words(s)).collect();
    let shown: Vec<_> = keys.iter().map(|k| shingles(k)).collect();
    let passages: Vec<_> = texts.iter().map(|t| shingles(&plain_words(t))).collect();
    let same = |i: usize, j: usize| {
        if !keys[i].is_empty() && keys[i] == keys[j] {
            return true;
        }
        let (a, b) = (&shown[i], &shown[j]);
        let smaller = a.len().min(b.len());
        if smaller >= 4 && a.intersection(b).count() as f64 / smaller as f64 >= SAME_SNIPPET {
            return true;
        }
        let (a, b) = (&passages[i], &passages[j]);
        if a.is_empty() || b.is_empty() {
            return false;
        }
        let shared = a.intersection(b).count();
        shared as f64 / (a.len() + b.len() - shared) as f64 >= SAME_PASSAGE
    };
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for i in 0..snippets.len().min(texts.len()) {
        match groups.iter_mut().find(|(first, folded)| std::iter::once(first).chain(folded.iter()).any(|&j| same(i, j))) {
            Some((_, folded)) => folded.push(i),
            None => groups.push((i, Vec::new())),
        }
    }
    groups
}

fn json_error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], axum::Json(json!({ "error": code, "message": message }))).into_response()
}

fn confidence_name(c: Confidence) -> &'static str {
    match c {
        Confidence::None => "none",
        Confidence::Low => "low",
        Confidence::Medium => "medium",
        Confidence::High => "high",
    }
}

async fn search(
    State(s): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let key = client_key(&headers, peer);
    let now = Instant::now();
    let limited = s.limiter.lock().unwrap_or_else(|p| p.into_inner()).check(&key, now).err();
    let limited = limited.or_else(|| s.global_limiter.lock().unwrap_or_else(|p| p.into_inner()).check("*", now).err());
    if let Some(wait) = limited {
        let secs = wait.as_secs_f64().ceil().max(1.0) as u64;
        let mut res = json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            &format!("The public brain answers a few questions a minute per visitor. Try again in {secs} s."),
        );
        res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(secs));
        return res;
    }
    let json_body = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json")));
    if !json_body {
        return json_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "bad_request", "Send JSON: {\"q\": \"your question\"}.");
    }
    let req: SearchRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "bad_request", "Send JSON: {\"q\": \"your question\"}."),
    };
    let q = match validate_query(&req.q) {
        Ok(q) => q,
        Err(m) => return json_error(StatusCode::BAD_REQUEST, "invalid_query", m),
    };
    let Ok(Ok(_permit)) = tokio::time::timeout(SEARCH_QUEUE_WAIT, s.search_slots.acquire()).await else {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "busy", "The public brain is busy; try again in a moment.");
    };
    let reader = s.reader();
    let question = q.clone();
    let started = Instant::now();
    let result = tokio::task::spawn_blocking(move || {
        let opts = AskOptions { no_llm: true, top_k: 5, lexical_only: false, record_access: false };
        reader.ask(&question, &opts).map(|(a, r)| (a, r, reader))
    })
    .await;
    let (answer, retrieval, reader) = match result {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => {
            log(&format!("search failed: {e}"));
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The public brain can't search right now.");
        }
        Err(e) => {
            log(&format!("search panicked: {e}"));
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "error", "Something went wrong.");
        }
    };
    let index_of: std::collections::HashMap<String, usize> = reader
        .sources()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, src)| (src.source, i))
        .collect();
    // The same passage is listed once: hits that read the same are folded into the best of
    // them (`also`), and their points still light up.
    let snippets: Vec<String> = retrieval.hits.iter().map(|h| snippet(&h.text, &q, 280)).collect();
    let texts: Vec<&str> = retrieval.hits.iter().map(|h| h.text.as_str()).collect();
    let layout = s.layout.read().unwrap_or_else(|p| p.into_inner());
    let hits: Vec<serde_json::Value> = fold_duplicates(&snippets, &texts)
        .into_iter()
        .map(|(i, folded)| {
            let h = &retrieval.hits[i];
            json!({
                "id": h.chunk_id,
                "also": folded.iter().map(|&j| retrieval.hits[j].chunk_id).collect::<Vec<_>>(),
                "title": h.title,
                "heading": h.heading_path.iter().filter(|x| !x.is_empty() && **x != h.title).cloned().collect::<Vec<_>>().join(" › "),
                "label": display_title(&h.title, &h.heading_path),
                "snippet": snippets[i],
                "relevance": confidence_name(h.relevance),
                "score": (h.score * 10_000.0).round() / 10_000.0,
                "source": index_of.get(&h.source),
                "origin": origin_of_source(&h.source),
                "position": layout.position(h.chunk_id),
            })
        })
        .collect();
    drop(layout);
    let citations: Vec<serde_json::Value> = answer
        .citations
        .iter()
        .map(|c| json!({ "n": c.n, "id": c.chunk_id, "label": display_title(&c.title, &c.heading_path) }))
        .collect();
    if !retrieval.hits.is_empty() {
        s.emit(ObsEvent::Recall(RecallEvent {
            hits: retrieval.hits.iter().map(|h| h.chunk_id).collect(),
            confidence: confidence_name(retrieval.confidence).into(),
            at: now_secs(),
        }));
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(json!({
            "answer": { "text": answer.text, "mode": answer.mode, "citations": citations },
            "confidence": confidence_name(retrieval.confidence),
            "hits": hits,
            "elapsed_ms": started.elapsed().as_millis() as u64,
        })),
    )
        .into_response()
}

// ── Serve ───────────────────────────────────────────────────────────────────────────────────

/// Bind, start the learner and the status heartbeat, and serve until Ctrl-C / SIGTERM.
pub async fn serve(cfg: ObserveConfig, feed: Feed) -> Result<(), String> {
    let shared = Shared::new(cfg.data_dir.clone(), cfg.search_per_minute, cfg.rerank);
    {
        let s = Arc::clone(&shared);
        tokio::task::spawn_blocking(move || s.refresh()).await.map_err(|e| e.to_string())?;
    }
    let listener = tokio::net::TcpListener::bind(cfg.bind).await.map_err(|e| format!("--bind {}: {e}", cfg.bind))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    {
        let live = shared.live.lock().unwrap_or_else(|p| p.into_inner());
        log(&format!(
            "public brain in {}: {} memories from {} books; layout {}",
            cfg.data_dir.display(),
            live.memories,
            live.sources,
            shared.layout.read().unwrap_or_else(|p| p.into_inner()).name()
        ));
    }
    // The line tests and scripts wait for.
    println!("SAGE Observatory listening on http://{addr}{}/", cfg.base_path);
    use std::io::Write as _;
    let _ = std::io::stdout().flush();

    let heartbeat = {
        let s = Arc::clone(&shared);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(STATUS_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                s.emit_status();
            }
        })
    };
    let learner = tokio::spawn(learner::run(Arc::clone(&shared), cfg.clone(), feed));

    let app = router(Arc::clone(&shared), &cfg.base_path);
    let signalled = Arc::new(tokio::sync::Notify::new());
    let server = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown({
        let s = Arc::clone(&shared);
        let signalled = Arc::clone(&signalled);
        async move {
            shutdown_signal().await;
            s.stop_streams();
            signalled.notify_one();
        }
    });
    // The graceful shutdown waits for every open connection, including one that never finishes
    // sending its request (there is no header read timeout): stop anyway after SHUTDOWN_GRACE.
    let result = tokio::select! {
        r = std::future::IntoFuture::into_future(server) => r.map_err(|e| e.to_string()),
        _ = async {
            signalled.notified().await;
            tokio::time::sleep(SHUTDOWN_GRACE).await;
        } => {
            log("some connections were still open; stopping anyway");
            Ok(())
        }
    };
    heartbeat.abort();
    learner.abort();
    log("stopped");
    result
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}

/// `sage observe --healthcheck`: GET `<bind>/<base>/healthz`, true on `200 ok`.
pub fn healthcheck(bind: SocketAddr, base: &str) -> bool {
    let host = if bind.ip().is_unspecified() {
        if bind.is_ipv4() { "127.0.0.1".to_string() } else { "[::1]".to_string() }
    } else if bind.is_ipv6() {
        format!("[{}]", bind.ip())
    } else {
        bind.ip().to_string()
    };
    let url = format!("http://{host}:{}{base}/healthz", bind.port());
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .ok()
        .and_then(|c| c.get(&url).send().ok())
        .is_some_and(|r| r.status().is_success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_validation() {
        assert_eq!(validate_query("  Who is   Mr. Darcy?\n").unwrap(), "Who is Mr. Darcy?");
        assert_eq!(validate_query("a\u{1b}[2Jb\u{0}c").unwrap(), "a [2Jb c");
        assert!(validate_query("").is_err());
        assert!(validate_query(" \n\t ").is_err());
        assert!(validate_query("?!…").is_err());
        assert!(validate_query(&"x".repeat(300)).is_ok());
        assert!(validate_query(&"x".repeat(301)).is_err());
        // Characters, not bytes.
        assert!(validate_query(&"é".repeat(300)).is_ok());
    }

    #[test]
    fn search_requests_take_only_q() {
        assert!(serde_json::from_str::<SearchRequest>(r#"{"q":"whale"}"#).is_ok());
        assert!(serde_json::from_str::<SearchRequest>(r#"{"q":"whale","llm":true}"#).is_err());
        assert!(serde_json::from_str::<SearchRequest>(r#"{"query":"whale"}"#).is_err());
        assert!(serde_json::from_str::<SearchRequest>(r#"{"q":5}"#).is_err());
    }

    #[test]
    fn the_same_passage_is_listed_once() {
        let passage = "It is a truth universally acknowledged, that a single man in possession of a good fortune, \
                       must be in want of a wife. However little known the feelings or views of such a man may be on \
                       his first entering a neighbourhood, this truth is so well fixed in the minds of the surrounding families.";
        let other = "Call me Ishmael. Some years ago, never mind how long precisely, having little or no money in my purse, \
                     and nothing particular to interest me on shore, I thought I would sail about a little and see the watery part.";
        // The same passage in another edition (a word's spelling and the punctuation differ),
        // its snippet taken elsewhere in it: folded because the passages are near-identical.
        let edition = passage.replace("neighbourhood", "neighborhood").replace(", ", " ; ");
        let edition_snippet = edition[edition.len() - 100..].to_string();
        // A neighbouring, overlapping chunk: different text, but the same snippet window.
        let overlap = format!("{} Mr. Bennet replied that he had not.", &passage[..120]);
        let s = |t: &str| t.chars().take(100).collect::<String>();
        assert_ne!(plain_words(&edition_snippet), plain_words(&s(passage)));
        let snippets = vec![s(passage), s(other), edition_snippet, format!("…{}…", s(passage).to_uppercase()), s("Chapter 1")];
        let texts = vec![passage, other, edition.as_str(), overlap.as_str(), "Chapter 1"];
        let groups = fold_duplicates(&snippets, &texts);
        assert_eq!(groups, vec![(0, vec![2, 3]), (1, vec![]), (4, vec![])]);

        // Neighbouring chunks share a sentence; asked about it, both snippets show mostly
        // that sentence (Crime and Punishment, chunks 9923 and 9924 of the 20-book store).
        let sentence = "The purse was stuffed very full; Raskolnikov thrust it in his pocket without looking at it, \
                        flung the crosses on the old woman's body and rushed back into the bedroom, this time taking the axe with him.";
        let a = format!("He was not mistaken, it was a purse. On the string were two crosses, one of Cyprus wood and one of \
                         copper, and an image in silver filigree, and with them a small greasy chamois leather purse with a \
                         steel rim and ring. {sentence}");
        let b = format!("{sentence} He was in terrible haste, he snatched the keys, and began trying them again. But he was \
                         unsuccessful. They would not fit in the locks.");
        let snip_a = format!("… and with them a small greasy chamois leather purse with a steel rim and ring. {sentence}");
        let snip_b = format!("{sentence} He was in terrible haste, he snatched the keys, and began trying them again. …");
        assert_eq!(fold_duplicates(&[snip_b.clone(), snip_a], &[b.as_str(), a.as_str()]), vec![(0, vec![1])]);
        // Asked about something else, the same two chunks show different text: both stay.
        let snip_a = "… one of Cyprus wood and one of copper, and an image in silver filigree, and with them a small \
                      greasy chamois leather purse with a steel rim and ring. The purse was stuffed very full; …";
        assert_eq!(fold_duplicates(&[snip_b, snip_a.to_string()], &[b.as_str(), a.as_str()]).len(), 2);

        // Different passages with different snippets all stay.
        let texts = [passage, other, "Chapter 1"];
        let snippets: Vec<String> = texts.iter().map(|t| s(t)).collect();
        assert_eq!(fold_duplicates(&snippets, &texts).len(), 3);
        // Empty snippets don't make hits equal.
        assert_eq!(fold_duplicates(&["".into(), "".into()], &[passage, other]).len(), 2);
        assert!(fold_duplicates(&[], &[]).is_empty());
    }

    #[test]
    fn gzip_negotiation() {
        let h = |v: &str| {
            let mut m = HeaderMap::new();
            m.insert(header::ACCEPT_ENCODING, HeaderValue::from_str(v).unwrap());
            m
        };
        assert!(accepts_gzip(&h("gzip, deflate, br")));
        assert!(accepts_gzip(&h("br;q=1.0, gzip;q=0.8")));
        assert!(accepts_gzip(&h("*")));
        assert!(!accepts_gzip(&h("gzip;q=0")));
        assert!(!accepts_gzip(&h("br, identity")));
        assert!(!accepts_gzip(&HeaderMap::new()));

        let body = Encoded::new("abc ".repeat(1000), "t");
        let g = body.gzip.clone().expect("repetitive text compresses");
        let mut out = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&g[..]), &mut out).unwrap();
        assert_eq!(out, "abc ".repeat(1000));
        assert!(Encoded::new("tiny", "t").gzip.is_none(), "not worth it");
    }

    #[test]
    fn the_csp_allows_only_this_origin() {
        assert!(CONTENT_SECURITY_POLICY.contains("default-src 'none'"));
        assert!(CONTENT_SECURITY_POLICY.contains("script-src 'self';"));
        for bad in ["unsafe-inline", "unsafe-eval", "http:", "https:", "*", "data:", "blob:"] {
            assert!(!CONTENT_SECURITY_POLICY.contains(bad), "{bad}");
        }
    }
}
