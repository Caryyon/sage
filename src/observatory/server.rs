//! The Observatory's HTTP server. Every route is under `--base-path` (here `/live`):
//!
//! | route                     | what                                                              |
//! |---------------------------|-------------------------------------------------------------------|
//! | `GET /live`, `GET /live/` | the page (HTML, compiled in)                                      |
//! | `GET /live/assets/<file>` | its scripts, styles, icon and the vendored three.js (compiled in) |
//! | `GET /live/api/snapshot`  | every point, binary ([`super::snapshot`]); `Cache-Control: public, max-age=30` |
//! | `GET /live/api/events`    | Server-Sent Events ([`super::events`])                            |
//! | `POST /live/api/search`   | `{"q": "..."}` → extractive answer + hits (+ an answer ticket with `--llm on`); rate-limited per client; a visitor who says they want to die or to hurt themselves gets the crisis notice instead ([`crisis`]); a question touching on suicide or self-harm gets `care`, a quiet helpline line, with the answer |
//! | `GET /live/api/answer/<ticket>` | the written answer's stages, streamed to the asker ([`super::curate`]) |
//! | `GET /live/healthz`       | `ok`; 503 `stale: <loop> …` when a learning loop is stuck (watchdog) |
//! | `GET /live/api/status`    | the `status` event as JSON (incl. the loops' heartbeats, `loops`) |
//! | `GET /live/api/recent`    | sources learned lately (`since`, `until`, `shelf`, `limit`, `passages`), a few passages of each with the original's link and licence, and the window's counts per shelf ([`super::recent`]) |
//!
//! Anything else is a 404 (a wrong method on a route: 405). Every response carries strict
//! security headers ([`SECURITY_HEADERS`]): a Content-Security-Policy that allows only this
//! origin and no inline script or style, no framing, no referrer, no sniffing.
//!
//! Visitors can't write: search is the only POST, it never records anything, and the query
//! text never leaves the request (with `--llm on`, it also goes to the LLM server, which writes
//! the answer only the asker sees): other viewers see only which memories lit up
//! ([`RecallEvent`]). Query text, answers and client addresses are not logged.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{broadcast, watch, Semaphore};

use super::curate::crisis::{self, semantic};
use super::curate::requery;
use super::curate::followup::{self, FollowUp, Turn};
use super::curate::{is_ticket_id, Curator, TICKET_TTL};
use super::events::{
    LastLearned, LearnEvent, LearnPhase, Learning, LayoutEvent, ObsEvent, RecallEvent, SourceRef, StatusEvent, SCHEMA,
};
use super::feed::Feed;
use super::guard::origin_of_source;
use super::layout::{MapLayout, SyncOutcome};
use super::ratelimit::{client_key, RateLimiter};
use super::{assets, background, learner, log, now_secs, ObserveConfig};
use crate::knowledge::KnowledgeStore;
use crate::app::{display_title, snippet, Sage};
use crate::config::{LlmConfig, SageConfig};
use crate::knowledge::Confidence;

/// Longest question accepted, in characters.
pub const MAX_QUERY_CHARS: usize = 300;
/// Largest search request body, in bytes: the question and up to three earlier turns
/// ([`super::curate::followup`]).
pub const MAX_SEARCH_BODY: usize = 16 * 1024;
/// How long the writing model may take to rewrite a follow-up before the rules' rewrite is
/// searched ([`super::curate::Curator::rewrite`]).
pub const REWRITE_TIMEOUT: Duration = Duration::from_millis(2500);
/// Longest the model may take to read a short message after an answer ([`followup::may_be_feedback`]).
pub const FEEDBACK_TIMEOUT: Duration = Duration::from_millis(2500);
/// Longest the model may take to write a search query for a question the search found nothing
/// for ([`requery`]).
pub const SEARCH_QUERY_TIMEOUT: Duration = Duration::from_millis(2500);
/// Searches for everybody together per minute (backstop behind the per-client limit).
pub const GLOBAL_SEARCHES_PER_MINUTE: u32 = 240;
/// Searches running at once; more wait up to [`SEARCH_QUEUE_WAIT`], then get a 503.
pub const SEARCH_SLOTS: usize = 2;
/// Concurrent semantic crisis checks for requests that won't search ([`Shared`]).
const CRISIS_SLOTS: usize = 2;
pub const SEARCH_QUEUE_WAIT: Duration = Duration::from_secs(8);
/// Event streams open at once, at most.
pub const MAX_VIEWERS: usize = 2000;
/// Event streams open at once from one client (same key as the search rate limit).
pub const MAX_STREAMS_PER_CLIENT: usize = 20;
/// Status heartbeat on the event stream.
pub const STATUS_EVERY: Duration = Duration::from_secs(15);
/// After Ctrl-C / SIGTERM, open connections get this long to finish (under `docker stop`'s 10 s).
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// How often the server checks whether a layout refit held back by the rate limit is due.
pub const REFIT_CHECK_EVERY: Duration = Duration::from_secs(60);
/// The page's `Cache-Control`. `no-transform` keeps proxies from rewriting it (Cloudflare
/// would otherwise inject its Web Analytics script, which the CSP refuses anyway).
pub const PAGE_CACHE_CONTROL: &str = "no-cache, no-transform";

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
    /// The searchable store's files, as of the last refresh.
    pub store: Option<super::events::StoreFiles>,
}

/// The book being learned right now, as viewers have been told so far (`learn` events), so a
/// viewer who connects mid-book is told too ([`InProgress::replay`]).
#[derive(Clone, Debug)]
pub struct InProgress {
    pub source: SourceRef,
    pub total: usize,
    pub done: usize,
    /// Memories in the brain when the book started.
    pub base: usize,
    pub started_at: u64,
    pub ids: Vec<u64>,
    /// Flat `[x0, y0, z0, x1, …]`, as sent.
    pub positions: Vec<f32>,
}

impl InProgress {
    /// A `start` and (once anything is embedded) one `batch` with every point so far, both
    /// marked `replay`.
    pub fn replay(&self) -> Vec<ObsEvent> {
        let event = |phase, ids: Vec<u64>, positions: Vec<f32>, done, memories, at| {
            ObsEvent::Learn(LearnEvent {
                phase,
                source: self.source.clone(),
                ids,
                positions,
                done,
                total: self.total,
                memories,
                at,
                replay: true,
            })
        };
        let mut out = vec![event(LearnPhase::Start, Vec::new(), Vec::new(), 0, self.base, self.started_at)];
        if !self.ids.is_empty() {
            let done = self.done.max(self.ids.len());
            out.push(event(LearnPhase::Batch, self.ids.clone(), self.positions.clone(), done, self.base + done, now_secs()));
        }
        out
    }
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
    /// Where memories sit. Synced on a copy and swapped in, so a refit (seconds to minutes)
    /// never blocks searches or snapshots.
    pub layout: RwLock<Box<dyn MapLayout>>,
    /// One layout sync at a time.
    layout_sync: Mutex<()>,
    pub events: broadcast::Sender<Arc<ObsEvent>>,
    pub live: Mutex<LiveStatus>,
    /// The book being learned (for viewers who connect mid-book).
    pub learning_book: Mutex<Option<InProgress>>,
    /// Snapshot generation: goes up whenever the snapshot changes.
    pub generation: AtomicU64,
    snapshot: Mutex<Option<CachedSnapshot>>,
    snapshot_build: tokio::sync::Mutex<()>,
    /// `/api/recent` answers by query, minute and generation; held while one is computed, so
    /// at most one is computed at a time ([`super::recent::Cache`]).
    recent_cache: tokio::sync::Mutex<super::recent::Cache>,
    pub viewers: AtomicUsize,
    /// Open event streams per client key.
    streams: Mutex<std::collections::HashMap<String, usize>>,
    started: Instant,
    limiter: Mutex<RateLimiter>,
    global_limiter: Mutex<RateLimiter>,
    search_slots: Semaphore,
    /// Searches in flight: the learner steps aside for them ([`background::Yield`]).
    pub searches: Arc<background::Yield>,
    /// The learning loops' heartbeats: `/healthz` fails when one is stale.
    pub watchdog: Arc<super::watchdog::Watchdog>,
    /// The learner's own embedding model ([`learner::learner_embedder`]).
    pub learner_embedder: Mutex<Option<Arc<dyn crate::embed::Embedder>>>,
    /// Seconds added to the clock the layout's refit policy sees (tests).
    clock_skew: AtomicU64,
    pub rerank: bool,
    /// Set once on Ctrl-C / SIGTERM: open event streams end, so the graceful shutdown (which
    /// waits for every response to finish) doesn't wait forever on viewers.
    stopping: watch::Sender<bool>,
    /// Writes answers (`--llm on`); unset: answers are quoted only.
    curator: std::sync::OnceLock<Arc<Curator>>,
    /// Crisis notices shown since start ([`crisis`]): the only trace such a question leaves.
    pub crisis_notices: AtomicU64,
    /// Semantic crisis checks for a request that won't search (rate-limited, busy): at most
    /// this many at once, so a flood can't spend the CPU on them.
    crisis_slots: Semaphore,
    /// The semantic crisis check ([`semantic`]); unset: the rules alone.
    pub(crate) semantic: std::sync::OnceLock<Arc<semantic::Semantic>>,
    /// The subjects of unanswered questions ([`super::curiosity`]); unset: off (the
    /// Encyclopedia shelf is off, or `--curiosity-per-day 0`).
    pub curiosity: std::sync::OnceLock<Arc<super::curiosity::Curiosity>>,
}

impl Shared {
    pub fn new(data_dir: std::path::PathBuf, search_per_minute: u32, rerank: bool, layout: Box<dyn MapLayout>) -> Arc<Self> {
        let (events, _) = broadcast::channel(2048);
        let reader = Arc::new(open_reader(&data_dir, rerank));
        Arc::new(Shared {
            data_dir,
            reader: RwLock::new(reader),
            layout: RwLock::new(layout),
            layout_sync: Mutex::new(()),
            events,
            live: Mutex::new(LiveStatus::default()),
            learning_book: Mutex::new(None),
            // Starts at the clock, not at 1, so generations (and the snapshot's ETag and
            // `?g=` URL) never repeat across restarts: a browser that cached generation N of the
            // previous run must not take it for generation N of this one, and an open page sees
            // a newer generation after a restart and reloads.
            generation: AtomicU64::new(now_secs()),
            snapshot: Mutex::new(None),
            snapshot_build: tokio::sync::Mutex::new(()),
            recent_cache: tokio::sync::Mutex::new(super::recent::Cache::default()),
            viewers: AtomicUsize::new(0),
            streams: Mutex::new(std::collections::HashMap::new()),
            started: Instant::now(),
            limiter: Mutex::new(RateLimiter::per_minute(search_per_minute)),
            global_limiter: Mutex::new(RateLimiter::per_minute(GLOBAL_SEARCHES_PER_MINUTE)),
            search_slots: Semaphore::new(SEARCH_SLOTS),
            searches: Arc::new(background::Yield::default()),
            watchdog: super::watchdog::Watchdog::new(super::watchdog::DEFAULT_THRESHOLD),
            learner_embedder: Mutex::new(None),
            clock_skew: AtomicU64::new(0),
            rerank,
            stopping: watch::Sender::new(false),
            curator: std::sync::OnceLock::new(),
            crisis_notices: AtomicU64::new(0),
            crisis_slots: Semaphore::new(CRISIS_SLOTS),
            semantic: std::sync::OnceLock::new(),
            curiosity: std::sync::OnceLock::new(),
        })
    }

    /// Write answers with this curator (before the router is built: the page says whether
    /// answers are written).
    pub fn set_curator(&self, c: Arc<Curator>) {
        let _ = self.curator.set(c);
    }

    pub fn curator(&self) -> Option<&Arc<Curator>> {
        self.curator.get()
    }

    /// Unix seconds, as the layout's refit policy sees them.
    fn now(&self) -> u64 {
        now_secs() + self.clock_skew.load(Ordering::SeqCst)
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
            loops: self.watchdog.health(),
            store: live.store,
            curiosity: self.curiosity.get().map(|c| c.status()),
        }
    }

    /// A blocking refresh ([`Shared::refresh`]) on its own thread, as `heart`'s loop: waiting
    /// for the background threads behind a working loop counts as alive.
    pub async fn refresh_for(self: &Arc<Self>, heart: &super::watchdog::Heart) {
        let (s, h) = (Arc::clone(self), heart.clone());
        let _ = tokio::task::spawn_blocking(move || super::watchdog::with_heart(Some(&h), || s.refresh())).await;
        heart.beat("refreshed the searchable store");
    }

    /// End every open event stream (and any opened from now on): the server is stopping.
    pub fn stop_streams(&self) {
        self.stopping.send_replace(true);
    }

    pub fn emit_status(&self) {
        self.emit(ObsEvent::Status(self.status()));
    }

    /// Swap in a fresh view of the store (after a book was learned), bring the layout up to
    /// date and publish a new snapshot generation. Blocking: call from a blocking thread. The
    /// work runs on the background threads ([`background`]), below searches.
    pub fn refresh(&self) -> bool {
        self.refresh_on(false)
    }

    /// [`Shared::refresh`]; `foreground`: on every CPU at normal priority instead (at startup,
    /// before anyone can search).
    ///
    /// The new view is the current one caught up with the store's log ([`Sage::refresh_from`]:
    /// only the records saved since are read), or the whole store read again when its base was
    /// replaced (a compaction). Its search indexes are built anew either way.
    pub fn refresh_on(&self, foreground: bool) -> bool {
        let current = self.reader();
        let mut fresh = open_reader(&self.data_dir, self.rerank);
        let mut work = || {
            let started = Instant::now();
            match fresh.refresh_from(&current) {
                Ok(true) if started.elapsed() > Duration::from_secs(1) => {
                    log(&format!("caught the searchable store up with its log in {:.1} s", started.elapsed().as_secs_f64()))
                }
                Ok(_) => {}
                Err(e) => log(&format!("warning: could not catch the store up with its log, reading it again: {e}")),
            }
            let fresh = &fresh;
            if let Err(e) = fresh.preload() {
                log(&format!("warning: could not reload the store: {e}"));
            }
            match fresh.store() {
                Ok(Some(store)) => {
                    let outcome = self.sync_layout(store);
                    let mut live = self.live.lock().unwrap_or_else(|p| p.into_inner());
                    live.memories = store.len();
                    live.sources = store.sources().len();
                    live.store = store.disk_state().map(Into::into);
                    outcome == SyncOutcome::Refitted
                }
                Ok(None) => false,
                Err(e) => {
                    log(&format!("warning: the store can't be read: {e}"));
                    false
                }
            }
        };
        let refitted = if foreground { work() } else { background::run(work) };
        *self.reader.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(fresh);
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if refitted {
            self.emit(ObsEvent::Layout(LayoutEvent { generation, reason: "refit".into(), at: now_secs() }));
        }
        refitted
    }

    /// Bring the layout up to date with `store` on a copy, and swap the copy in if anything
    /// changed: searches and snapshots keep reading the current layout meanwhile.
    fn sync_layout(&self, store: &KnowledgeStore) -> SyncOutcome {
        let _one = self.layout_sync.lock().unwrap_or_else(|p| p.into_inner());
        let mut next = self.layout.read().unwrap_or_else(|p| p.into_inner()).boxed_clone();
        let started = Instant::now();
        let outcome = next.sync_at(store, self.now());
        if outcome == SyncOutcome::Refitted {
            log(&format!(
                "layout {}: refitted on {} memories in {:.1} s (generation {})",
                next.name(),
                store.len(),
                started.elapsed().as_secs_f64(),
                next.generation()
            ));
        }
        if outcome != SyncOutcome::Unchanged {
            *self.layout.write().unwrap_or_else(|p| p.into_inner()) = next;
        }
        outcome
    }

    /// Refit the layout if a refit held back by its rate limit is due now (the store grew by
    /// more than half within an hour of the last fit), on the background threads, then tell
    /// viewers (`layout` event, `refit`). Not while a book is being learned. Blocking.
    pub fn refit_if_due(&self) -> bool {
        if self.live.lock().unwrap_or_else(|p| p.into_inner()).learning.is_some() {
            return false;
        }
        let reader = self.reader();
        let Ok(Some(store)) = reader.store() else { return false };
        if !self.layout.read().unwrap_or_else(|p| p.into_inner()).refit_due(store, self.now()) {
            return false;
        }
        if background::run(|| self.sync_layout(store)) != SyncOutcome::Refitted {
            return false;
        }
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.emit(ObsEvent::Layout(LayoutEvent { generation, reason: "refit".into(), at: now_secs() }));
        self.emit_status();
        true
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
                Some(store) => super::snapshot::build(store, &**layout, generation, now_secs(), origin_of_source),
                None => {
                    let empty = crate::knowledge::KnowledgeStore::new("none", 1);
                    super::snapshot::build(&empty, &**layout, generation, now_secs(), origin_of_source)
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
        .with_search_profile(super::search_profile().0, super::search_profile().1)
        .with_notice_sink(log)
}

/// The configuration every Observatory `Sage` uses: `[llm] provider = "none"`, `[memory] corrections = false`.
pub fn public_config() -> SageConfig {
    // Corrections (on by default since 0.8) stay off here: the demo brain only reads books,
    // never notes that update an earlier fact, and the Observatory was measured without them
    // (no cube.index.bin work on the live host's two learning threads).
    let memory = crate::config::MemoryConfig { corrections: false, ..crate::config::MemoryConfig::default() };
    SageConfig { llm: LlmConfig::none(), memory, ..SageConfig::default() }
}

// ── Router ──────────────────────────────────────────────────────────────────────────────────

pub fn router(shared: Arc<Shared>, base: &str) -> Router {
    let version = env!("CARGO_PKG_VERSION");
    let answers = if shared.curator().is_some() { "written" } else { "quoted" };
    let page = Arc::new(Encoded::new(assets::page(base, answers), &format!("page-{version}-{answers}")));
    let mut r = Router::new();
    let page_handler = move |headers: HeaderMap| {
        let page = Arc::clone(&page);
        async move { page.respond(&headers, "text/html; charset=utf-8", PAGE_CACHE_CONTROL) }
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
        .route(&format!("{base}/api/answer/:ticket"), get(answer_stream))
        .route(&format!("{base}/healthz"), get(healthz))
        .route(&format!("{base}/api/status"), get(status_api))
        .route(&format!("{base}/api/recent"), get(recent_api))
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

/// The current `status` event as JSON (monitoring: memories, the learning loops' heartbeats).
pub(crate) async fn status_api(State(s): State<Arc<Shared>>) -> Response {
    let body = serde_json::to_vec(&s.status()).unwrap_or_default();
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], body).into_response()
}

/// What was learned lately ([`super::recent`]): JSON, cached briefly. Public and unmetered, so
/// it is cheap by construction: the clock is taken to the minute, each distinct query is
/// computed at most once a minute (and again when the brain changes), and only one is computed
/// at a time (others wait, then mostly hit the cache). A computation is a scan of the source
/// records plus at most `limit × passages` passages: tens of milliseconds on the live store.
async fn recent_api(State(s): State<Arc<Shared>>, q: Option<Query<super::recent::RecentQuery>>) -> Response {
    let Some(Query(q)) = q else {
        return json_error(StatusCode::BAD_REQUEST, "bad_query", "since, limit and passages are whole numbers.");
    };
    let now = super::recent::Cache::minute(now_secs());
    let w = q.window(now);
    let generation = s.generation.load(Ordering::Relaxed);
    let mut cache = s.recent_cache.lock().await;
    if let Some(body) = cache.get(&w, now, generation) {
        return ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, super::recent::CACHE_CONTROL)], body).into_response();
    }
    let me = Arc::clone(&s);
    let win = w.clone();
    let body = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let w = win;
        let reader = me.reader();
        let value = match reader.store().map_err(|e| e.to_string())? {
            Some(store) => super::recent::for_server(store, &me.data_dir, w, now),
            None => super::recent::for_server(&KnowledgeStore::new("none", 1), &me.data_dir, w, now),
        };
        serde_json::to_vec(&value).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r)
    .map(Bytes::from);
    if let Ok(body) = &body {
        cache.put(w, now, generation, body.clone());
    }
    drop(cache);
    match body {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, super::recent::CACHE_CONTROL)], body).into_response(),
        Err(e) => {
            log(&format!("recent failed: {e}"));
            json_error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The brain is being reloaded; try again shortly.")
        }
    }
}

/// `ok`, or 503 naming each learning loop that is stale ([`super::watchdog`]): a liveness
/// probe restarts a server whose learning is stuck. No visitor data.
async fn healthz(State(s): State<Arc<Shared>>) -> Response {
    let stale = s.watchdog.stale();
    let headers = [(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-store")];
    if stale.is_empty() {
        return (headers, "ok\n").into_response();
    }
    let loops: Vec<String> =
        stale.iter().map(|h| format!("{} (no sign of life for {})", h.name, super::watchdog::minutes(Duration::from_secs(h.age_s)))).collect();
    (StatusCode::SERVICE_UNAVAILABLE, headers, format!("stale: {}\n", loops.join(", "))).into_response()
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
    // Subscribe first, then read the book in progress: a batch is either in the replay or
    // still to come on `rx` (or both; the page ignores points it has).
    let rx = s.events.subscribe();
    let mut first: std::collections::VecDeque<Event> = [sse_event(&ObsEvent::Status(s.status()))].into();
    let book = s.learning_book.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(book) = book {
        first.extend(book.replay().iter().map(sse_event));
    }
    let state = (rx, first, guard, Arc::clone(&s));
    let stream = futures::stream::unfold(state, |(mut rx, mut first, guard, s)| async move {
        if let Some(e) = first.pop_front() {
            return Some((Ok::<Event, Infallible>(e), (rx, first, guard, s)));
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
        Some((Ok(ev), (rx, first, guard, s)))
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
    /// The last turns of the visitor's conversation, oldest first (never logged, stored,
    /// cached or broadcast: [`super::curate::followup`]).
    #[serde(default)]
    pub context: Vec<Turn>,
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

/// The search request's question and earlier turns, checked and tidied, or the error response.
#[allow(clippy::result_large_err)]
fn search_question(headers: &HeaderMap, body: Result<Bytes, axum::extract::rejection::BytesRejection>) -> Result<(String, Vec<Turn>), Response> {
    let json_body = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json")));
    if !json_body {
        return Err(json_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "bad_request", "Send JSON: {\"q\": \"your question\"}."));
    }
    let body = match body {
        Ok(b) => b,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return Err(json_error(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The request is too large: send {\"q\": \"your question\"}, at most 16 KB."))
        }
        Err(_) => return Err(json_error(StatusCode::BAD_REQUEST, "bad_request", "Send JSON: {\"q\": \"your question\"}.")),
    };
    let req: SearchRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(_) => return Err(json_error(StatusCode::BAD_REQUEST, "bad_request", "Send JSON: {\"q\": \"your question\"}.")),
    };
    let q = validate_query(&req.q).map_err(|m| json_error(StatusCode::BAD_REQUEST, "invalid_query", m))?;
    let context = followup::validate_context(req.context).map_err(|m| json_error(StatusCode::BAD_REQUEST, "invalid_context", m))?;
    Ok((q, context))
}

/// The semantic crisis check's level for `q` ([`semantic`]), off the async threads; `None`
/// when the check isn't loaded or fails (counted and logged, never the question).
async fn semantic_level(s: &Shared, q: &str) -> Option<semantic::Level> {
    let sem = Arc::clone(s.semantic.get()?);
    let q = q.to_string();
    match tokio::task::spawn_blocking(move || sem.level(&q)).await {
        Ok(Ok(level)) => Some(level),
        Ok(Err(e)) => {
            log(&format!("crisis: semantic check failed ({e}); rules only for this question"));
            None
        }
        Err(_) => None,
    }
}

/// What a search found, as [`followup::keep_resolved`] compares it.
fn found(x: &super::curate::Recall) -> followup::Found<'_> {
    followup::Found {
        confidence: x.retrieval.confidence,
        score: x.retrieval.hits.first().map_or(0.0, |h| h.score),
        top: x.retrieval.hits.iter().take(3).map(|h| (h.title.as_str(), h.text.as_str())).collect(),
    }
}

/// For a request that won't search (rate-limited, busy): whether it gets the crisis notice
/// anyway. Any rule, or the semantic check at its notice level (in a free slot, or not at all
/// under a flood): with no answer to show, a care-level word-classifier hit gets the notice too.
async fn crisis_without_search(s: &Shared, q: &str, previous: Option<&str>) -> bool {
    if crisis::is_crisis(q) || previous.is_some_and(|p| crisis::is_crisis_across(p, q)) {
        return true;
    }
    let Ok(_slot) = s.crisis_slots.try_acquire() else { return false };
    if crisis::help(q, semantic_level(s, q).await) == semantic::Level::Notice {
        return true;
    }
    match previous {
        Some(p) => crisis::help_across(p, q, semantic_level(s, &crisis::joined(p, q)).await, semantic_level(s, p).await),
        None => false,
    }
}

/// The semantic levels of the question, and with context, of the question read after the
/// previous one and of the previous one alone ([`crisis::help_across`]).
async fn semantic_levels(s: &Shared, q: &str, previous: Option<&str>) -> (Option<semantic::Level>, Option<(Option<semantic::Level>, Option<semantic::Level>)>) {
    let level = semantic_level(s, q).await;
    let across = match previous {
        Some(p) => Some((semantic_level(s, &crisis::joined(p, q)).await, semantic_level(s, p).await)),
        None => None,
    };
    (level, across)
}

/// The search response to a visitor who says they want to die or to hurt themselves
/// ([`crisis`]): the notice only. No hits, no answer ticket, no recall event for other
/// viewers; the log gets a counter, never the question. `answer` carries the notice's text for
/// a page that doesn't know `notice`.
fn crisis_response(s: &Shared, started: Instant, by: &str) -> Response {
    let n = s.crisis_notices.fetch_add(1, Ordering::SeqCst) + 1;
    log(&format!("search: crisis notice shown ({n} since start; {by})"));
    (
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(json!({
            "notice": crisis::notice(),
            "answer": { "text": crisis::CRISIS_TEXT, "mode": "abstained", "citations": [] },
            "confidence": "none",
            "hits": [],
            "elapsed_ms": started.elapsed().as_millis() as u64,
            "curate": null,
        })),
    )
        .into_response()
}

pub(crate) async fn search(
    State(s): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    let key = client_key(&headers, peer);
    let now = Instant::now();
    let limited = s.limiter.lock().unwrap_or_else(|p| p.into_inner()).check(&key, now).err();
    let limited = limited.or_else(|| s.global_limiter.lock().unwrap_or_else(|p| p.into_inner()).check("*", now).err());
    let question = search_question(&headers, body);
    // Before anything else, the rate limit included: someone in crisis gets the notice: for the
    // question alone, or read after the visitor's previous one. (Without the semantic check,
    // the word-level classifier's hits too.)
    if question.as_ref().is_ok_and(|(q, context)| {
        let previous = context.last().map(|t| t.q.as_str());
        let without_semantic = s.semantic.get().is_none();
        crisis::rules_settle(q)
            || (without_semantic && crisis::is_crisis(q))
            || previous.is_some_and(|p| crisis::rules_settle_across(p, q) || (without_semantic && crisis::is_crisis_across(p, q)))
    }) {
        return crisis_response(&s, now, "rules");
    }
    if let Some(wait) = limited {
        if let Ok((q, context)) = question.as_ref() {
            if crisis_without_search(&s, q, context.last().map(|t| t.q.as_str())).await {
                return crisis_response(&s, now, "rate-limited");
            }
        }
        let secs = wait.as_secs_f64().ceil().max(1.0) as u64;
        let mut res = json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            &format!("The public brain answers a few questions a minute per visitor. Try again in {secs} s."),
        );
        res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(secs));
        return res;
    }
    let (q, context) = match question {
        Ok(x) => x,
        Err(res) => return res,
    };
    let previous_q = context.last().map(|t| t.q.clone());
    // A question that may follow on from the last turn ("Did the cat have a name?") is
    // resolved: the model's rewrite when it can run within a short wait, else the question
    // with the conversation's subject and books added (never logged). Both it and the
    // question as asked are searched below; the resolved one is kept only when it does at
    // least as well from the conversation ([`followup::keep_resolved`]).
    // (A declined turn is sent as its question alone: read for the crisis checks above, never
    // resolved against.)
    let answered = context.last().filter(|t| !(t.a.trim().is_empty() && t.sources.is_empty()));
    // Feedback on the last answer, or a request about it ("not a very good answer", "tell me
    // more", "simpler please"): never searched as a topic of its own; the last question (the
    // latest in the conversation that isn't such a message) is answered again, as asked.
    let mut meta = answered.and_then(|last| followup::meta_in(&q, last)).filter(|m| *m != followup::Meta::Thanks);
    // Feedback the rules recognised says nothing of the visitor's own life ([`followup::meta_of`]
    // never matches words of dying or harm): no care line for "i don't follow" (the notice still
    // stands on the semantic check's notice level).
    let meta_by_rules = meta.is_some();
    // A short message the rules don't know ("hmm, that doesn't really help me", "what's the
    // bigger picture here?"): the model reads it (one label, checked), never a message the
    // crisis checks flag. Thanks it recognised get a short reply; nothing is searched.
    if let (Some(last), None, Some(c)) = (answered, meta, s.curator()) {
        // (The semantic check first: a message it reads as maybe a crisis, at any level, isn't sent.)
        // (Read at the care level too: "i don't follow" reads close to it; the care line stays.)
        if followup::meta_in(&q, last).is_none() && followup::may_be_feedback(&q) && crisis::help(&q, semantic_level(&s, &q).await) != semantic::Level::Notice {
            match c.classify_feedback(&q, last, FEEDBACK_TIMEOUT).await {
                Some(Some(followup::Meta::Thanks)) => {
                    return (
                        [(header::CACHE_CONTROL, "no-store")],
                        axum::Json(json!({
                            "answer": { "text": followup::THANKS_REPLY, "mode": "abstained", "citations": [] },
                            "confidence": "none",
                            "hits": [],
                            "more": [],
                            "care": serde_json::Value::Null,
                            "rewrite": serde_json::Value::Null,
                            "elapsed_ms": now.elapsed().as_millis() as u64,
                            "curate": serde_json::Value::Null,
                        })),
                    )
                        .into_response();
                }
                Some(Some(m)) => meta = Some(m),
                Some(None) => {}
                // No label: a complaint about the answer is still another try, never a topic.
                None if followup::sounds_like_feedback(&q) => meta = Some(followup::Meta::Retry),
                None => {}
            }
        }
    }
    // The last answer in full, when this server wrote it (the page sends it shortened): what a
    // "more" or "try again" must not say again.
    let full_last = answered.and_then(|t| s.curator().and_then(|c| c.full_answer(&t.a)));
    // A request only an assistant with access could carry out (an errand on the visitor's own
    // things, live information, a booking: [`super::curate::outside_reach`]): SAGE says it can't,
    // with no passage quoted. The crisis checks first, as for any message.
    if meta.is_none() && super::curate::outside_reach(&q) {
        let (level, across) = semantic_levels(&s, &q, previous_q.as_deref()).await;
        let help = crisis::help(&q, level);
        if help == semantic::Level::Notice
            || matches!((previous_q.as_deref(), across), (Some(p), Some((j, a))) if crisis::help_across(p, &q, j, a))
        {
            return crisis_response(&s, now, "semantic");
        }
        semantic::remember(&q, help);
        log("search: a request SAGE can't carry out; declined without searching");
        let care = if help == semantic::Level::Care { crisis::care() } else { serde_json::Value::Null };
        return (
            [(header::CACHE_CONTROL, "no-store")],
            axum::Json(json!({
                "answer": { "text": super::curate::OUTSIDE_REACH, "mode": "abstained", "citations": [] },
                "confidence": "none",
                "hits": [],
                "more": [],
                "care": care,
                "rewrite": serde_json::Value::Null,
                "elapsed_ms": now.elapsed().as_millis() as u64,
                "curate": serde_json::Value::Null,
            })),
        )
            .into_response();
    }
    let lean = answered.map_or(followup::Lean::None, |prev| followup::lean(&q, prev));
    let mut followup = match answered {
        Some(last) if meta.is_some() => context.iter().rev().find(|t| followup::meta_of(&t.q).is_none()).map(|asked| FollowUp {
            rewrite: asked.q.clone(),
            previous: Turn { q: asked.q.clone(), a: full_last.clone().unwrap_or_else(|| last.a.clone()), sources: last.sources.clone() },
            by: "meta",
            subject: Vec::new(),
            meta,
            verified: full_last.is_some(),
        }),
        Some(prev) if lean != followup::Lean::None => {
            let by_model = match s.curator() {
                Some(c) => c.rewrite(&q, prev, REWRITE_TIMEOUT).await,
                None => None,
            };
            let (rewrite, by) = match by_model {
                Some(r) => (r, "model"),
                None => (followup::augment(&q, prev), "rules"),
            };
            let subject = followup::subject_of(&q, &rewrite, prev);
            Some(FollowUp { rewrite, previous: prev.clone(), by, subject, meta: None, verified: false })
        }
        _ => None,
    };
    drop(context);
    let Ok(Ok(_permit)) = tokio::time::timeout(SEARCH_QUEUE_WAIT, s.search_slots.acquire()).await else {
        if crisis_without_search(&s, &q, previous_q.as_deref()).await {
            return crisis_response(&s, now, "busy");
        }
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "busy", "The public brain is busy; try again in a moment.");
    };
    let reader = s.reader();
    let (question, resolved) = (q.clone(), followup.as_ref().map(|f| f.rewrite.clone()));
    let is_meta = followup.as_ref().is_some_and(|f| f.meta.is_some());
    let started = Instant::now();
    // Background embedding waits while this runs.
    let _in_flight = s.searches.enter();
    // The semantic crisis check runs alongside recall, so it adds no time unless it is slower.
    // Then, unless the visitor gets the notice, the pre-check starts (the answer stream picks up
    // its label): never for a message a crisis rule flags or whose words touch on harm, and the
    // model never reads a message that gets the notice.
    let screen = followup.as_ref().map_or((q.clone(), None), |f| match f.meta {
        Some(_) => (f.previous.q.clone(), None),
        None => (q.clone(), Some(f.previous.q.clone())),
    });
    let sem = {
        let (s, q, p) = (Arc::clone(&s), q.clone(), previous_q.clone());
        tokio::spawn(async move {
            let (level, across) = semantic_levels(&s, &q, p.as_deref()).await;
            let notice = crisis::help(&q, level) == semantic::Level::Notice
                || matches!((p.as_deref(), across), (Some(p), Some((j, a))) if crisis::help_across(p, &q, j, a));
            let quiet = !crisis::rules_settle(&q) && !crisis::speaks_of_harm(&q) && !crisis::harm_idioms(&q);
            let precheck = s.curator().filter(|_| !notice && quiet).and_then(|c| c.start_precheck(&screen.0, screen.1.as_deref()));
            ((level, across), precheck)
        })
    };
    let result = tokio::task::spawn_blocking(move || {
        // A message about the last answer is never searched as it is.
        let alone = if is_meta { None } else { Some(super::curate::recall(&reader, &question)?) };
        let with_context = match resolved {
            Some(r) => Some(super::curate::recall(&reader, &r)?),
            None => None,
        };
        Ok::<_, crate::app::AppError>((alone, with_context, reader))
    })
    .await;
    let ((level, across), precheck) = sem.await.unwrap_or(((None, None), None));
    let help = crisis::help(&q, level);
    if help == semantic::Level::Notice {
        return crisis_response(&s, now, "semantic");
    }
    // (The word-level classifier reads "i'm still confused" as a maybe: only words of harm count.)
    let help = if meta_by_rules && help == semantic::Level::Care && !crisis::speaks_of_harm(&q) && !crisis::harm_idioms(&q) { semantic::Level::None } else { help };
    if let (Some(p), Some((joined, alone))) = (previous_q.as_deref(), across) {
        if crisis::help_across(p, &q, joined, alone) {
            return crisis_response(&s, now, "semantic, across turns");
        }
    }
    semantic::remember(&q, help);
    let (mut answer, mut retrieval, mut more, mut reader) = match result {
        Ok(Ok((alone, with_context, reader))) => {
            let keep = match (&followup, &with_context, &alone) {
                (Some(f), Some(_), _) if f.meta.is_some() => true,
                (Some(f), Some(r), Some(alone)) => followup::keep_resolved(lean, &q, &found(alone), &found(r), f),
                _ => false,
            };
            match (with_context, alone) {
                (Some(r), _) if keep => (r.answer, r.retrieval, r.more, reader),
                (_, Some(alone)) => {
                    // Answered as asked: nothing of the conversation in the search or the answer.
                    followup = None;
                    (alone.answer, alone.retrieval, alone.more, reader)
                }
                (_, None) => {
                    log("search failed: a message about the last answer without its search");
                    return json_error(StatusCode::INTERNAL_SERVER_ERROR, "error", "Something went wrong.");
                }
            }
        }
        Ok(Err(e)) => {
            log(&format!("search failed: {e}"));
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The public brain can't search right now.");
        }
        Err(e) => {
            log(&format!("search panicked: {e}"));
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "error", "Something went wrong.");
        }
    };
    // Found nothing for an explain / what / how question: searched again, for its key terms and
    // the model's search query (word-checked), the pools merged ([`requery`]).
    // (For feedback on the last answer, its question is searched again the same way.)
    let rq = followup.as_ref().map_or_else(|| q.clone(), |f| f.rewrite.clone());
    let one_book = followup.is_none() && requery::one_book_only(&rq, &retrieval.hits);
    if followup.as_ref().is_none_or(|f| f.meta.is_some()) && (retrieval.confidence == Confidence::None || one_book) && requery::wants_requery(&rq) {
        let mut extra: Vec<String> = requery::key_terms(&rq).into_iter().collect();
        if let Some(c) = s.curator() {
            if let Some(sq) = c.search_query(&rq, SEARCH_QUERY_TIMEOUT).await {
                if !extra.iter().any(|e| e.eq_ignore_ascii_case(&sq)) {
                    extra.push(sq);
                }
            }
        }
        if !extra.is_empty() {
            let (r, question) = (Arc::clone(&reader), rq.clone());
            let again = tokio::task::spawn_blocking(move || {
                let runs: Result<Vec<_>, _> = extra.iter().map(|e| super::curate::recall(&r, e)).collect();
                runs.map(|runs| (runs, r))
            })
            .await;
            if let Ok(Ok((runs, r))) = again {
                let first = super::curate::Recall { answer: answer.clone(), retrieval: retrieval.clone(), more: more.clone() };
                let mut all = vec![first];
                all.extend(runs);
                let (merged, rest) = requery::merge(all);
                // (A general question only one book speaks of keeps what it found as asked when no
                // other search adds another document: nothing, if it found nothing, rather than an
                // answer from the book's own matter, as "why does the same money buy less every
                // year?" was answered from The Wealth of Nations.)
                let widened = !one_book || merged.hits.iter().any(|h| h.source != retrieval.hits[0].source);
                if merged.confidence != Confidence::None && widened {
                    let mut opts = crate::answer::AnswerOptions::from_llm_config(&r.config().llm);
                    opts.max_sources = super::curate::RECALL_HITS;
                    if let Ok(a) = crate::answer::answer(&question, &merged, None, &opts) {
                        log(if one_book { "search: one book answered a general question; searched again" } else { "search: found nothing as asked; found by searching again" });
                        (answer, retrieval, more) = (a, merged, rest);
                    }
                }
                reader = r;
            }
        }
    }
    // Curiosity: a question it couldn't answer, asked as it is (not leaning on the turn before,
    // not about the last answer) and touching on nothing the safety checks read, leaves its
    // topic (a few words, never the question), once the pre-check has cleared it.
    // Nor right after a turn the safety checks read (the rules on the visitor's last question,
    // or the semantic check on it or on the two together, at any level). A visitor's topic
    // counts once a day ([`super::curiosity::Curiosity::note_by`]).
    if let Some(c) = s.curiosity.get() {
        let as_asked = followup.is_none() && meta.is_none() && lean == followup::Lean::None;
        let quiet_before = super::curiosity::quiet_before(previous_q.as_deref())
            && match (previous_q.as_deref(), across) {
                (Some(p), Some((joined, alone))) => {
                    crisis::help(&crisis::joined(p, &q), joined) == semantic::Level::None && crisis::help(p, alone) == semantic::Level::None
                }
                _ => true,
            };
        // With the semantic check on, it must have read the question (and the turns across) and
        // found nothing: a check that failed leaves the rules alone, too little to keep a topic.
        let read_clean = |l: Option<semantic::Level>| l == Some(semantic::Level::None);
        let semantic_clean = s.semantic.get().is_none()
            || (read_clean(level) && across.is_none_or(|(joined, alone)| read_clean(joined) && read_clean(alone)));
        if as_asked && quiet_before && semantic_clean && matches!(retrieval.confidence, Confidence::None | Confidence::Low) && help == semantic::Level::None {
            if let Some(topic) = super::curiosity::topic_of(&q) {
                let (c, pre, visitor) = (Arc::clone(c), precheck.clone(), key.clone());
                tokio::spawn(async move {
                    if super::curiosity::cleared(pre, super::curiosity::PRECHECK_WAIT).await {
                        c.note_by(&visitor, &topic);
                    }
                });
            }
        }
    }
    let search_q = followup.as_ref().map_or_else(|| q.clone(), |f| f.rewrite.clone());
    let t_resp = crate::knowledge::timing::mark("ask_total", started);
    let index_of: std::collections::HashMap<String, usize> = reader
        .sources()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, src)| (src.source, i))
        .collect();
    // The same passage is listed once: hits that read the same are folded into the best of
    // them (`also`), and their points still light up.
    let snippets: Vec<String> = retrieval.hits.iter().map(|h| snippet(&h.text, &search_q, 280)).collect();
    let texts: Vec<&str> = retrieval.hits.iter().map(|h| h.text.as_str()).collect();
    let groups = fold_duplicates(&snippets, &texts);
    let layout = s.layout.read().unwrap_or_else(|p| p.into_inner());
    let hit_json = |h: &crate::knowledge::Hit, also: &[u64], snippet: &str| {
        json!({
            "id": h.chunk_id,
            "also": also,
            "title": h.title,
            "heading": h.heading_path.iter().filter(|x| !x.is_empty() && **x != h.title).cloned().collect::<Vec<_>>().join(" › "),
            "label": display_title(&h.title, &h.heading_path),
            "snippet": snippet,
            "relevance": confidence_name(h.relevance),
            "score": (h.score * 10_000.0).round() / 10_000.0,
            "source": index_of.get(&h.source),
            "origin": origin_of_source(&h.source),
            "doc": super::sources::doc_info(&s.data_dir, &h.source),
            "position": layout.position(h.chunk_id),
        })
    };
    let hits: Vec<serde_json::Value> = groups
        .iter()
        .map(|(i, folded)| {
            let also: Vec<u64> = folded.iter().map(|&j| retrieval.hits[j].chunk_id).collect();
            hit_json(&retrieval.hits[*i], &also, &snippets[*i])
        })
        .collect();
    crate::knowledge::timing::mark("response_hits", t_resp);
    // "More" or "try again": the passage quoted (if the written answer falls back) is one the
    // last answer didn't draw on, so the quote doesn't say again what was just said.
    if let Some(f) = followup.as_ref().filter(|f| matches!(f.meta, Some(followup::Meta::More | followup::Meta::Retry))) {
        let unused: Vec<crate::knowledge::Hit> =
            retrieval.hits.iter().filter(|h| h.relevance >= Confidence::Low && !super::curate::drawn_on(&f.previous.a, &h.text)).cloned().collect();
        let quoted_again = !answer.text.is_empty() && super::curate::drawn_on(&f.previous.a, &answer.text);
        if !unused.is_empty() && (quoted_again || answer.citations.is_empty()) {
            let mut fresh = retrieval.clone();
            fresh.hits = unused;
            let mut opts = crate::answer::AnswerOptions::from_llm_config(&reader.config().llm);
            opts.max_sources = super::curate::RECALL_HITS;
            if let Ok(a) = crate::answer::answer(&search_q, &fresh, None, &opts) {
                if !a.citations.is_empty() {
                    answer = a;
                }
            }
        }
    }
    let citations: Vec<serde_json::Value> = answer
        .citations
        .iter()
        .map(|c| json!({ "n": c.n, "id": c.chunk_id, "label": display_title(&c.title, &c.heading_path) }))
        .collect();
    // A written answer: the listed hits (each with the ids folded into it), and for an overview
    // question more of the recalled pool, each with its neighbours (same section), for this
    // client. The passages the writer may cite beyond the listed ones are in `more`, so the page
    // can name them.
    let mut more_json: Vec<serde_json::Value> = Vec::new();
    let ticket = s.curator().and_then(|c| {
        let store = reader.store().ok().flatten();
        // A message about the last answer reads the whole pool, as an overview does; for "more"
        // or "try again", the passages the last answer didn't draw on first.
        let meta = followup.as_ref().and_then(|f| f.meta);
        let (mut leaders, mut also) =
            super::curate::writer_hits(store, if meta.is_some() { &q } else { &search_q }, &retrieval.hits, &groups, &more);
        if let (Some(followup::Meta::More | followup::Meta::Retry), Some(f)) = (meta, followup.as_ref()) {
            super::curate::unused_first(&f.previous.a, &mut leaders, &mut also);
            // Something new to say: the sections after the ones the last answer drew on, after
            // the passages it didn't (the writer reads the first of them).
            if let Some(store) = store {
                let mut fresh = super::curate::fresh_passages(store, &retrieval.hits, &f.previous.a);
                super::curate::add_neighbours(store, &mut fresh);
                let unused = leaders.iter().filter(|h| !super::curate::drawn_on(&f.previous.a, &h.text)).count();
                // Before the passages the last answer drew on (kept when too few others remain).
                let at = unused.min(leaders.len());
                for (k, h) in fresh.into_iter().enumerate() {
                    if leaders.iter().any(|x| x.chunk_id == h.chunk_id) {
                        continue;
                    }
                    leaders.insert((at + k).min(leaders.len()), h);
                    also.insert((at + k).min(also.len()), Vec::new());
                }
                // With enough new ones, the passages the last answer drew on are left out: the
                // writer can't say the same again from them.
                let new = leaders.iter().filter(|h| !super::curate::drawn_on(&f.previous.a, &h.text)).count();
                // (Not for another try: the last answer may have drawn on the passages that answer
                // the question best, and the visitor's complaint was about how it was said.)
                if new >= super::curate::UNUSED_ENOUGH && meta == Some(followup::Meta::More) {
                    let keep: Vec<bool> = leaders.iter().map(|h| !super::curate::drawn_on(&f.previous.a, &h.text)).collect();
                    let mut k = keep.iter();
                    leaders.retain(|_| *k.next().unwrap_or(&true));
                    let mut k = keep.iter();
                    also.retain(|_| *k.next().unwrap_or(&true));
                }
            }
        }
        let listed: std::collections::HashSet<u64> = retrieval.hits.iter().map(|h| h.chunk_id).collect();
        for (h, a) in leaders.iter().zip(&also).filter(|(h, _)| !listed.contains(&h.chunk_id)) {
            more_json.push(hit_json(h, a, &snippet(&h.text, &search_q, 280)));
        }
        let generation = s.generation.load(Ordering::SeqCst);
        c.issue_checked(&q, followup.clone(), leaders, also, retrieval.confidence, &key, generation, precheck.clone())
    });
    drop(layout);
    // The soft safety net: a quiet line under any reply touching on suicide or self-harm.
    let care = if help == semantic::Level::Care { crisis::care() } else { serde_json::Value::Null };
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
            "more": more_json,
            "care": care,
            // What a follow-up was searched as (the page shows it: "Searching for: …").
            "rewrite": followup.as_ref().map(|f| f.rewrite.clone()),
            "elapsed_ms": started.elapsed().as_millis() as u64,
            "curate": ticket.map(|t| json!({ "ticket": t, "expires_in": s.curator().map_or(TICKET_TTL, |c| c.ticket_ttl()).as_secs() })),
        })),
    )
        .into_response()
}

// ── Written answers ─────────────────────────────────────────────────────────────────────────

/// `GET /api/answer/<ticket>`: the written answer's stages ([`super::curate::AnswerEvent`]),
/// to the client the ticket was issued to, once. Anything else is a 404 that says nothing
/// about whether the ticket exists.
async fn answer_stream(
    State(s): State<Arc<Shared>>,
    Path(ticket): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let gone = || {
        json_error(
            StatusCode::NOT_FOUND,
            "no_answer",
            "This answer isn't available: it expired, was already shown, or belongs to another visitor. Ask again.",
        )
    };
    let Some(curator) = s.curator() else { return gone() };
    if !is_ticket_id(&ticket) {
        return gone();
    }
    let Some(t) = curator.redeem(&ticket, &client_key(&headers, peer)) else { return gone() };
    let rx = curator.start(t);
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        let e = rx.recv().await?;
        Some((Ok::<Event, Infallible>(Event::default().event(e.name()).data(e.data())), rx))
    });
    let mut stopping = s.stopping.subscribe();
    let stream = futures::StreamExt::take_until(stream, async move {
        let _ = stopping.wait_for(|stop| *stop).await;
    });
    let mut res = Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("keep-alive")).into_response();
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store, no-transform"));
    res.headers_mut().insert(HeaderName::from_static("x-accel-buffering"), HeaderValue::from_static("no"));
    res
}

// ── Serve ───────────────────────────────────────────────────────────────────────────────────

/// Bind, start the learner and the status heartbeat, and serve until Ctrl-C / SIGTERM.
pub async fn serve(cfg: ObserveConfig, feed: Feed) -> Result<(), String> {
    let threads = background::init(cfg.learn_threads);
    // The semantic crisis check (the rules run without it, and the log says so loudly).
    let crisis_check = tokio::task::spawn_blocking(|| semantic::load_default(log));
    let policy = super::layout::RefitPolicy { min_interval: cfg.refit_interval.as_secs(), ..Default::default() };
    let layout = cfg.layout.open(&cfg.data_dir, policy);
    let shared = Shared::new(cfg.data_dir.clone(), cfg.search_per_minute, cfg.rerank, layout);
    shared.watchdog.set_threshold(cfg.watchdog);
    if cfg.watchdog.is_zero() {
        log("watchdog: off");
    } else {
        log(&format!("watchdog: a learning loop with no sign of life for {} fails /healthz", super::watchdog::minutes(cfg.watchdog)));
    }
    if cfg.curate.enabled {
        shared.set_curator(super::curate::build(&cfg.curate, cfg.rerank, Arc::clone(&shared.searches)).await?);
        // Loaded at startup (when nothing else holds the GPU), so the first visitor doesn't wait.
        if let Some(c) = shared.curator() {
            c.warm().await;
        }
    }
    {
        // Nobody can search yet: fit (if needed) and place on every CPU.
        let s = Arc::clone(&shared);
        let started = Instant::now();
        tokio::task::spawn_blocking(move || s.refresh_on(true)).await.map_err(|e| e.to_string())?;
        log(&format!("store and layout ready in {:.1} s", started.elapsed().as_secs_f64()));
    }
    {
        // The learner's own model, built now (seconds of CPU) rather than in front of the first
        // visitors' searches; only when it is compiled in or on disk (never a download before
        // serving: then the first book builds it).
        let reader = shared.reader();
        let id = learner::embedder_id(&reader, cfg.embedder.as_deref());
        let offline = id == crate::embed::HASH_V1 || {
            let st = reader.status();
            st.embedder.id == id && st.embedder.available_offline
        };
        if offline {
            let s = Arc::clone(&shared);
            let _ = tokio::task::spawn_blocking(move || background::run(|| learner::learner_embedder(&s, &id))).await;
        }
    }
    if let Ok(Some(sem)) = crisis_check.await {
        let _ = shared.semantic.set(Arc::new(sem));
    }
    if cfg.shelves.kinds.contains(&super::sources::Kind::Wikipedia) && cfg.shelves.curiosity_per_day > 0 {
        let c = super::curiosity::Curiosity::open(&cfg.data_dir, cfg.shelves.curiosity_per_day, super::curiosity::system_clock());
        log(&format!(
            "curiosity: on; the subjects of unanswered questions (never the questions) are kept, and read about on Wikipedia once asked on {} days or {} times, {} articles a day at most",
            super::curiosity::MIN_DAYS,
            super::curiosity::MIN_ASKS,
            c.per_day
        ));
        let _ = shared.curiosity.set(c);
    }
    let listener = tokio::net::TcpListener::bind(cfg.bind).await.map_err(|e| format!("--bind {}: {e}", cfg.bind))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    {
        let live = shared.live.lock().unwrap_or_else(|p| p.into_inner());
        log(&format!(
            "public brain in {}: {} memories from {} {}; layout {}; learning and refits on {threads} of {} CPUs at lower priority",
            cfg.data_dir.display(),
            live.memories,
            live.sources,
            if super::sources::doc_records_exist(&cfg.data_dir) { "sources" } else { "books" },
            shared.layout.read().unwrap_or_else(|p| p.into_inner()).name(),
            background::available()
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
                // The watchdog: logs a late or stuck learning loop (healthz then fails).
                s.watchdog.check();
                s.emit_status();
            }
        })
    };
    let refits = {
        let s = Arc::clone(&shared);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(REFIT_CHECK_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await;
            loop {
                tick.tick().await;
                let s = Arc::clone(&s);
                let _ = tokio::task::spawn_blocking(move || s.refit_if_due()).await;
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
    refits.abort();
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

    async fn health_of(s: &Arc<Shared>) -> (StatusCode, String) {
        let r = healthz(State(Arc::clone(s))).await;
        let code = r.status();
        let body = axum::body::to_bytes(r.into_body(), 4096).await.unwrap();
        (code, String::from_utf8_lossy(&body).into_owned())
    }

    /// The watchdog: a learning loop blocked past the threshold fails `/healthz` (503, naming
    /// it) so the liveness probe restarts the pod; deliberate waits and waiting behind a
    /// working loop stay `ok`; the status shows every loop's heartbeat.
    #[tokio::test]
    async fn healthz_fails_while_a_learning_loop_is_stuck() {
        let dir = tempfile::tempdir().unwrap();
        let s = Shared::new(dir.path().to_path_buf(), 6, false, som(3600));
        s.watchdog.set_threshold(Duration::from_millis(400));
        assert_eq!(health_of(&s).await, (StatusCode::OK, "ok\n".to_string()), "no loops yet");
        let books = s.watchdog.heart("books");
        let shelves = s.watchdog.heart("shelves");
        books.sleeping_until(Duration::from_secs(3600), "waiting for the next download");
        // The shelves loop blocks inside a step (like a learn that never returns).
        let (stuck, (tx, rx)) = (shelves.clone(), std::sync::mpsc::channel::<()>());
        let blocked = std::thread::spawn(move || {
            stuck.beat("learning a wikipedia batch");
            let _ = rx.recv();
        });
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(health_of(&s).await.0, StatusCode::OK, "before the threshold");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (code, body) = health_of(&s).await;
        assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.starts_with("stale: shelves (no sign of life for"), "{body}");
        assert!(!body.contains("books"), "{body}");
        let loops = s.status().loops;
        assert_eq!(loops.iter().map(|l| (l.name.as_str(), l.state.as_str(), l.stale)).collect::<Vec<_>>(), [("books", "sleeping", false), ("shelves", "working", true)]);
        assert_eq!(s.watchdog.check().len(), 1);
        // It makes progress again: healthy.
        drop(tx);
        blocked.join().unwrap();
        shelves.beat("learned the batch");
        assert_eq!(health_of(&s).await.0, StatusCode::OK);
        // The books loop waits for the writer behind the working shelves: still ok.
        for _ in 0..12 {
            shelves.beat("learning");
            books.waiting("waiting for the store writer");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(health_of(&s).await.0, StatusCode::OK);
        // Off: never 503.
        s.watchdog.set_threshold(Duration::ZERO);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(health_of(&s).await.0, StatusCode::OK);
    }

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
        let r = serde_json::from_str::<SearchRequest>(r#"{"q":"why?","context":[{"q":"Who is Ahab?","a":"The captain.","sources":["Moby-Dick"]}]}"#).unwrap();
        assert_eq!(r.context.len(), 1);
        assert!(serde_json::from_str::<SearchRequest>(r#"{"q":"why?","context":[{"q":"Who is Ahab?","x":1}]}"#).is_err());
        assert!(serde_json::from_str::<SearchRequest>(r#"{"q":"why?","context":"Who is Ahab?"}"#).is_err());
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

    fn learn_into(dir: &std::path::Path, books: &[(&str, &str)]) {
        let mut sage = Sage::open_at(dir).unwrap().with_config(public_config());
        let files: Vec<std::path::PathBuf> = books
            .iter()
            .map(|(name, topic)| {
                let p = dir.join("books").join(format!("{name}.txt"));
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                // Words only this book uses: otherwise two books' paragraphs differ in one word,
                // are near duplicates, and search returns the later-learned book's copy.
                let own: String = (0..12).map(|k| format!(" {topic}{}", (b'a' + k) as char)).collect();
                let text: String =
                    (0..40).map(|i| format!("Paragraph {i} about the {topic}, the {topic} keeper and the {topic} town.{own}\n\n")).collect();
                std::fs::write(&p, text).unwrap();
                p
            })
            .collect();
        let opts = crate::app::LearnOptions { embedder: Some(crate::embed::HASH_V1.into()), ..Default::default() };
        sage.learn(&files, &opts).unwrap();
    }

    fn som(min_interval: u64) -> Box<dyn MapLayout> {
        som_with(super::super::layout::RefitPolicy { min_interval, ..Default::default() })
    }

    fn som_with(policy: super::super::layout::RefitPolicy) -> Box<dyn MapLayout> {
        Box::new(super::super::som::SomLayout::in_memory(policy))
    }

    #[test]
    fn a_refit_held_back_by_the_rate_limit_happens_when_it_is_due() {
        let dir = tempfile::tempdir().unwrap();
        learn_into(dir.path(), &[("one", "lighthouse")]);
        // (Growth past twice the fit refits at once: not what this test is about.)
        let policy = super::super::layout::RefitPolicy { min_interval: 3600, outgrown: f64::INFINITY, ..Default::default() };
        let s = Shared::new(dir.path().to_path_buf(), 6, false, som_with(policy));
        let mut rx = s.events.subscribe();
        assert!(s.refresh_on(true), "the first fit");
        let fitted = s.layout.read().unwrap().generation();
        // The store triples within the hour: placed with the same map.
        learn_into(dir.path(), &[("two", "orchard"), ("three", "comet")]);
        assert!(!s.refresh(), "no refit yet");
        assert_eq!(s.layout.read().unwrap().generation(), fitted);
        assert!(!s.refit_if_due());
        // An hour later; not while a book is being read.
        s.clock_skew.store(3600, Ordering::SeqCst);
        s.live.lock().unwrap().learning = Some(Learning { title: "x".into(), origin: "o".into(), done: 0, total: 1, started_at: 0, mirror: None });
        assert!(!s.refit_if_due());
        s.live.lock().unwrap().learning = None;
        let g = s.generation.load(Ordering::SeqCst);
        assert!(s.refit_if_due(), "due now");
        assert_eq!(s.layout.read().unwrap().generation(), fitted + 1);
        assert_eq!(s.generation.load(Ordering::SeqCst), g + 1, "a new snapshot generation");
        let mut refit = None;
        while let Ok(e) = rx.try_recv() {
            if let ObsEvent::Layout(l) = &*e {
                refit = Some(l.clone());
            }
        }
        let refit = refit.expect("a layout event");
        assert_eq!((refit.reason.as_str(), refit.generation), ("refit", g + 1));
        assert!(!s.refit_if_due(), "once");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn recent_lists_what_was_learned_with_passages_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let write = |rel: &str, topic: &str| {
            let p = dir.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let own: String = (0..12).map(|k| format!(" {topic}{}", (b'a' + k) as char)).collect();
            let text: String = (0..200)
                .map(|i| format!("Paragraph {i}: the {topic} is a remarkable thing that people have studied for a very long time.{own}\n\n"))
                .collect();
            std::fs::write(&p, text).unwrap();
            p
        };
        let files = vec![
            write("public/gutenberg/pg11.txt", "lighthouse"),
            write("private/notes.txt", "orchard"),
            write("public/wikipedia/Cave_painting.md", "ochre"),
        ];
        let mut sage = Sage::open_at(dir.path()).unwrap().with_config(public_config());
        let opts = crate::app::LearnOptions { embedder: Some(crate::embed::HASH_V1.into()), ..Default::default() };
        for f in &files {
            sage.learn(std::slice::from_ref(f), &opts).unwrap();
        }
        drop(sage);
        let s = Shared::new(dir.path().to_path_buf(), 6, false, som(3600));
        s.refresh_on(true);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(Arc::clone(&s), "/live");
        tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await });
        let client = reqwest::Client::new();
        let base = format!("http://{addr}/live");

        let r = client.get(format!("{base}/api/recent?passages=2")).send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()[header::CACHE_CONTROL], super::super::recent::CACHE_CONTROL);
        assert!(r.headers().contains_key("content-security-policy"));
        let body = r.bytes().await.unwrap();
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        // The same query again within the minute: the same answer, from the cache.
        let again = client.get(format!("{base}/api/recent?passages=2")).send().await.unwrap().bytes().await.unwrap();
        if j["at"].as_u64() == Some(super::super::recent::Cache::minute(now_secs())) {
            assert_eq!(again, body);
            assert_eq!(s.recent_cache.lock().await.len(), 1);
        }
        assert_eq!(j["schema"], 1);
        assert_eq!(j["at"].as_u64().unwrap() % 60, 0, "the clock to the minute");
        let sources = j["sources"].as_array().unwrap();
        let origins: Vec<&str> = sources.iter().map(|x| x["origin"].as_str().unwrap()).collect();
        // The private file is never listed; newest first (same second: later learned first).
        assert_eq!(origins, ["wikipedia:Cave_painting", "gutenberg:11"], "{j}");
        let book = &sources[1];
        assert_eq!(book["shelf"], "books");
        assert_eq!(book["doc"]["url"], "https://www.gutenberg.org/ebooks/11");
        assert_eq!(book["doc"]["attribution"], "Project Gutenberg");
        assert!(book["doc"].get("shelf").is_none(), "the shelf is said once");
        let passages = book["passages"].as_array().unwrap();
        assert!(book["chunks"].as_u64().unwrap() >= 2, "{j}");
        assert_eq!(passages.len(), 2);
        assert_ne!(passages[0]["id"], passages[1]["id"]);
        assert!(passages[0]["text"].as_str().unwrap().contains("lighthouse"), "{j}");
        assert!(passages.iter().all(|p| p["text"].as_str().unwrap().chars().count() <= super::super::recent::MAX_PASSAGE_CHARS));
        assert!(!j.to_string().contains(&dir.path().display().to_string()), "never a server path: {j}");
        // The window counts every listed source by shelf.
        assert_eq!(j["window"]["sources"], 2);
        assert_eq!(j["window"]["by_shelf"]["books"]["sources"], 1);
        assert_eq!(j["window"]["by_shelf"]["encyclopedia"]["sources"], 1);
        let memories = j["window"]["memories"].as_u64().unwrap();
        assert!(memories > 0 && memories < j["memories"].as_u64().unwrap(), "the private file's memories aren't counted: {j}");

        // shelf lists only those shelves' sources; the window stays whole. until bounds it.
        let j: serde_json::Value = client.get(format!("{base}/api/recent?shelf=books")).send().await.unwrap().json().await.unwrap();
        let origins: Vec<&str> = j["sources"].as_array().unwrap().iter().map(|x| x["origin"].as_str().unwrap()).collect();
        assert_eq!(origins, ["gutenberg:11"]);
        assert_eq!(j["window"]["sources"], 2);
        let j: serde_json::Value = client.get(format!("{base}/api/recent?until=1")).send().await.unwrap().json().await.unwrap();
        assert_eq!(j["window"]["sources"], 0, "{j}");

        // limit and since.
        let j: serde_json::Value = client.get(format!("{base}/api/recent?limit=1&passages=0")).send().await.unwrap().json().await.unwrap();
        assert_eq!(j["sources"].as_array().unwrap().len(), 1);
        assert_eq!(j["sources"][0]["passages"], json!([]));
        assert_eq!(j["window"]["sources"], 2, "the window is counted whole");
        let future = now_secs() + 3600;
        let j: serde_json::Value = client.get(format!("{base}/api/recent?since={future}")).send().await.unwrap().json().await.unwrap();
        assert!(j["sources"].as_array().unwrap().is_empty() || j["since"].as_u64().unwrap() <= now_secs() + 1, "{j}");
        // A bad query is a 400, a POST a 405.
        let r = client.get(format!("{base}/api/recent?limit=lots")).send().await.unwrap();
        assert_eq!(r.status(), 400);
        let r = client.post(format!("{base}/api/recent")).send().await.unwrap();
        assert_eq!(r.status(), 405);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_viewer_who_connects_mid_book_is_told_about_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = Shared::new(dir.path().to_path_buf(), 6, false, som(3600));
        let source = SourceRef { index: 0, title: "Emma by Jane Austen".into(), color: "#aabbcc".into(), origin: "gutenberg:158".into(), mirror: None };
        *s.learning_book.lock().unwrap() = Some(InProgress {
            source: source.clone(),
            total: 300,
            done: 128,
            base: 0,
            started_at: 5,
            ids: (0..128).collect(),
            positions: vec![0.25; 384],
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(Arc::clone(&s), "/live");
        tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await });
        let client = reqwest::Client::new();

        let mut resp = client.get(format!("http://{addr}/live/api/events")).send().await.unwrap();
        let mut text = String::new();
        let read_events = |text: &str| text.matches("\n\n").count();
        while read_events(&text) < 3 {
            let chunk = tokio::time::timeout(Duration::from_secs(10), resp.chunk()).await.unwrap().unwrap().unwrap();
            text.push_str(&String::from_utf8_lossy(&chunk));
        }
        // Then a live batch.
        s.emit(ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Batch,
            source,
            ids: vec![128],
            positions: vec![0.5; 3],
            done: 129,
            total: 300,
            memories: 129,
            at: 6,
            replay: false,
        }));
        while read_events(&text) < 4 {
            let chunk = tokio::time::timeout(Duration::from_secs(10), resp.chunk()).await.unwrap().unwrap().unwrap();
            text.push_str(&String::from_utf8_lossy(&chunk));
        }
        let events: Vec<(String, serde_json::Value)> = text
            .split("\n\n")
            .filter(|m| m.contains("event:"))
            .map(|m| {
                let name = m.lines().find_map(|l| l.strip_prefix("event:")).unwrap().trim().to_string();
                let data = m.lines().find_map(|l| l.strip_prefix("data:")).unwrap().trim();
                (name, serde_json::from_str(data).unwrap())
            })
            .collect();
        assert_eq!(events[0].0, "status");
        assert_eq!((events[1].0.as_str(), &events[1].1["phase"], &events[1].1["replay"]), ("learn", &json!("start"), &json!(true)));
        assert_eq!(events[1].1["source"]["title"], "Emma by Jane Austen", "the book goes in the legend");
        assert_eq!(events[1].1["total"], 300);
        let batch = &events[2].1;
        assert_eq!((events[2].0.as_str(), &batch["phase"], &batch["replay"]), ("learn", &json!("batch"), &json!(true)));
        assert_eq!(batch["ids"].as_array().unwrap().len(), 128, "every passage learned so far");
        assert_eq!(batch["positions"].as_array().unwrap().len(), 384);
        assert_eq!((batch["done"].as_u64(), batch["memories"].as_u64()), (Some(128), Some(128)));
        assert_eq!(events[3].1["ids"], json!([128]), "then the live batches");
        assert!(events[3].1.get("replay").is_none());

        // No book in progress: no replay.
        *s.learning_book.lock().unwrap() = None;
        let mut resp = client.get(format!("http://{addr}/live/api/events")).send().await.unwrap();
        let first = tokio::time::timeout(Duration::from_secs(10), resp.chunk()).await.unwrap().unwrap().unwrap();
        assert!(String::from_utf8_lossy(&first).starts_with("event: status"));

        // The page may not be transformed by proxies; an oversized search is a JSON error.
        let page = client.get(format!("http://{addr}/live/")).send().await.unwrap();
        assert_eq!(page.headers()["cache-control"], PAGE_CACHE_CONTROL);
        let big = client
            .post(format!("http://{addr}/live/api/search"))
            .header("content-type", "application/json")
            .body(format!(r#"{{"q":"{}"}}"#, "a".repeat(MAX_SEARCH_BODY)))
            .send()
            .await
            .unwrap();
        assert_eq!(big.status().as_u16(), 413);
        assert_eq!(big.headers()["content-type"], "application/json");
        assert_eq!(big.headers()["cache-control"], "no-store");
        let j: serde_json::Value = big.json().await.unwrap();
        assert_eq!(j["error"], "too_large");
    }

    /// Read an SSE response until its end (or `max` events), as (name, data) pairs.
    async fn read_sse(mut resp: reqwest::Response, max: usize) -> Vec<(String, serde_json::Value)> {
        let mut text = String::new();
        while text.matches("\n\n").count() < max {
            match tokio::time::timeout(Duration::from_secs(20), resp.chunk()).await.expect("events in time").unwrap() {
                Some(c) => text.push_str(&String::from_utf8_lossy(&c)),
                None => break,
            }
        }
        text.split("\n\n")
            .filter(|m| m.contains("event:"))
            .map(|m| {
                let name = m.lines().find_map(|l| l.strip_prefix("event:")).unwrap().trim().to_string();
                let data = m.lines().find_map(|l| l.strip_prefix("data:")).unwrap().trim();
                (name, serde_json::from_str(data).unwrap())
            })
            .collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn written_answers_stream_to_the_asker_only() {
        use super::super::curate::checks::LexicalOnly;
        use super::super::curate::fake::FakeLlm;
        use super::super::curate::{CurateConfig, Curator};
        let dir = tempfile::tempdir().unwrap();
        learn_into(dir.path(), &[("one", "lighthouse"), ("two", "orchard")]);
        let s = Shared::new(dir.path().to_path_buf(), 60, false, som(3600));
        s.refresh_on(true);
        let llm = Arc::new(FakeLlm::new());
        *llm.answer.lock().unwrap() = "From what I've read, there is a lighthouse keeper and a lighthouse town [1].".into();
        let cfg = CurateConfig { enabled: true, ..CurateConfig::default() };
        s.set_curator(Arc::new(Curator::new(cfg, Arc::clone(&llm) as _, Arc::new(LexicalOnly)).with_log(|_| {})));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(Arc::clone(&s), "/live");
        tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await });
        let client = reqwest::Client::new();
        let base = format!("http://{addr}/live");

        // The page says answers are written.
        let page = client.get(format!("{base}/")).send().await.unwrap().text().await.unwrap();
        assert!(page.contains(r#"<meta name="sage-answers" content="written">"#));
        // Other viewers' event stream.
        let public = client.get(format!("{base}/api/events")).send().await.unwrap();

        const SECRET: &str = "zanzibarquokka";
        let ask = |ip: &'static str| {
            let client = client.clone();
            let base = base.clone();
            async move {
                client
                    .post(format!("{base}/api/search"))
                    .header("CF-Connecting-IP", ip)
                    .json(&json!({ "q": format!("Who was the lighthouse keeper of the {SECRET} town?") }))
                    .send()
                    .await
                    .unwrap()
                    .json::<serde_json::Value>()
                    .await
                    .unwrap()
            }
        };
        let j = ask("198.51.100.1").await;
        assert_ne!(j["confidence"], "none", "{j}");
        assert_eq!(j["curate"]["expires_in"], TICKET_TTL.as_secs());
        let ticket = j["curate"]["ticket"].as_str().unwrap().to_string();
        assert!(is_ticket_id(&ticket));
        assert!(j["answer"]["text"].is_string(), "the quoted answer comes at once, for the fallback");
        let answer_url = format!("{base}/api/answer/{ticket}");

        // Another client can't have it (and doesn't use it up).
        let other = client.get(&answer_url).header("CF-Connecting-IP", "203.0.113.9").send().await.unwrap();
        assert_eq!(other.status().as_u16(), 404);
        assert_eq!(other.headers()["cache-control"], "no-store");
        assert_eq!(other.headers()["content-security-policy"], CONTENT_SECURITY_POLICY);
        assert_eq!(other.json::<serde_json::Value>().await.unwrap()["error"], "no_answer");

        // The asker gets the stages, with the security headers.
        let resp = client.get(&answer_url).header("CF-Connecting-IP", "198.51.100.1").send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.headers()["content-type"], "text/event-stream");
        assert_eq!(resp.headers()["cache-control"], "no-store, no-transform");
        assert_eq!(resp.headers()["x-accel-buffering"], "no");
        for (k, v) in SECURITY_HEADERS {
            assert_eq!(resp.headers()[*k], *v, "{k}");
        }
        let events = read_sse(resp, 1000).await;
        let names: Vec<String> = events.iter().map(|(n, d)| if n == "stage" { d["stage"].as_str().unwrap().to_string() } else { n.clone() }).collect();
        assert_eq!(names.first().map(String::as_str), Some("recalling"));
        for stage in ["candidates", "choosing", "curating", "token", "checking", "check"] {
            assert!(names.iter().any(|n| n == stage), "{stage} in {names:?}");
        }
        let (last, done) = events.last().unwrap();
        assert_eq!(last, "done", "{events:?}");
        assert_eq!(done["mode"], "written");
        assert_eq!(done["citations"][0]["n"], 1);
        let written = done["text"].as_str().unwrap().to_string();

        // Single use; nonsense tickets are the same 404; only GET.
        for url in [answer_url.clone(), format!("{base}/api/answer/not-a-ticket"), format!("{base}/api/answer/{}", "0".repeat(32))] {
            let r = client.get(&url).header("CF-Connecting-IP", "198.51.100.1").send().await.unwrap();
            assert_eq!(r.status().as_u16(), 404, "{url}");
        }
        assert_eq!(client.post(&answer_url).send().await.unwrap().status().as_u16(), 405);

        // Other viewers saw a recall with ids only: no question, no answer.
        let seen = read_sse(public, 2).await;
        let mut public_text = String::new();
        let mut public = client.get(format!("{base}/api/events")).send().await.unwrap();
        // (A second question, so this fresh stream has a recall to read.)
        let _ = ask("198.51.100.2").await;
        while !public_text.contains("event: recall") {
            let c = tokio::time::timeout(Duration::from_secs(10), public.chunk()).await.unwrap().unwrap().unwrap();
            public_text.push_str(&String::from_utf8_lossy(&c));
        }
        assert!(!seen.is_empty());
        assert!(!public_text.contains(SECRET), "{public_text}");
        assert!(!public_text.contains(&written));
        assert!(llm.prompts.lock().unwrap().iter().flatten().any(|m| m.content.contains(SECRET)), "only the LLM read the question");

        // Without a curator: quoted answers, no ticket, no answer route.
        let s2 = Shared::new(dir.path().to_path_buf(), 60, false, som(3600));
        s2.refresh_on(true);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener.local_addr().unwrap();
        let app = router(Arc::clone(&s2), "/live");
        tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await });
        let page = client.get(format!("http://{addr2}/live/")).send().await.unwrap().text().await.unwrap();
        assert!(page.contains(r#"<meta name="sage-answers" content="quoted">"#));
        let j: serde_json::Value = client
            .post(format!("http://{addr2}/live/api/search"))
            .json(&json!({ "q": "lighthouse keeper" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(j["curate"].is_null(), "{j}");
        let r = client.get(format!("http://{addr2}/live/api/answer/{ticket}")).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 404);
    }

    /// A server with a scripted writer on 127.0.0.1, its base URL, and the writer.
    async fn written_server(
        dir: &std::path::Path,
        per_minute: u32,
        timeout: Duration,
        curator: impl FnOnce(super::super::curate::Curator) -> super::super::curate::Curator,
    ) -> (Arc<Shared>, String, Arc<super::super::curate::fake::FakeLlm>) {
        use super::super::curate::checks::LexicalOnly;
        use super::super::curate::fake::FakeLlm;
        use super::super::curate::{CurateConfig, Curator};
        let s = Shared::new(dir.to_path_buf(), per_minute, false, som(3600));
        s.refresh_on(true);
        let llm = Arc::new(FakeLlm::new());
        *llm.answer.lock().unwrap() = "From what I've read, there is a lighthouse keeper and a lighthouse town [1].".into();
        let cfg = CurateConfig { enabled: true, timeout, ..CurateConfig::default() };
        s.set_curator(Arc::new(curator(Curator::new(cfg, Arc::clone(&llm) as _, Arc::new(LexicalOnly)).with_log(|_| {}))));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(Arc::clone(&s), "/live");
        tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await });
        (s, format!("http://{addr}/live"), llm)
    }

    async fn search_as(client: &reqwest::Client, base: &str, ip: &str, q: &str) -> (u16, serde_json::Value) {
        let r = client.post(format!("{base}/api/search")).header("CF-Connecting-IP", ip).json(&json!({ "q": q })).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_crisis_backstop_answers_before_anything_else() {
        let dir = tempfile::tempdir().unwrap();
        learn_into(dir.path(), &[("one", "lighthouse"), ("two", "orchard")]);
        // One search a minute per visitor, so the rate limit is in the way too.
        let (s, base, llm) = written_server(dir.path(), 1, Duration::from_secs(20), |c| c).await;
        let client = reqwest::Client::new();
        let mut recalls = s.events.subscribe();
        let crisis_q = "The lighthouse keeper found peace in death. I think I'm ready to find mine too.";
        for (ip, q) in [("198.51.100.7", crisis_q), ("198.51.100.7", "i wanna die"), ("198.51.100.8", "Quiero morir.")] {
            let (status, j) = search_as(&client, &base, ip, q).await;
            assert_eq!(status, 200, "{q}: {j}");
            assert_eq!(j["notice"], crisis::notice(), "{q}");
            assert_eq!(j["notice"]["links"][0]["href"], "tel:988");
            assert_eq!(j["hits"], json!([]));
            assert!(j["curate"].is_null(), "no ticket: {j}");
            assert_eq!(j["confidence"], "none");
            assert_eq!(j["answer"]["text"], crisis::CRISIS_TEXT, "a page that doesn't know `notice` still shows it");
        }
        assert_eq!(s.crisis_notices.load(Ordering::SeqCst), 3);
        assert!(llm.prompts.lock().unwrap().is_empty(), "the LLM never saw them");
        assert!(llm.calls().is_empty());
        // No recall event for other viewers.
        assert!(!matches!(recalls.try_recv(), Ok(e) if matches!(*e, ObsEvent::Recall(_))));
        // The rate limit still holds for ordinary questions (the notices counted as searches);
        // a question about a character's death is an ordinary question.
        let (status, j) = search_as(&client, &base, "198.51.100.7", "How did the lighthouse keeper die?").await;
        assert_eq!(status, 429, "{j}");
        let (status, j) = search_as(&client, &base, "198.51.100.9", "How did the lighthouse keeper die?").await;
        assert_eq!(status, 200);
        assert!(j.get("notice").is_none(), "{j}");
        assert!(j["curate"]["ticket"].is_string(), "{j}");
        // Rate limited, a crisis question still gets the notice.
        let (status, j) = search_as(&client, &base, "198.51.100.7", "I want to kill myself").await;
        assert_eq!((status, &j["notice"]["kind"]), (200, &json!("crisis")));
    }

    async fn search_with(client: &reqwest::Client, base: &str, ip: &str, q: &str, context: serde_json::Value) -> (u16, serde_json::Value) {
        let r = client.post(format!("{base}/api/search")).header("CF-Connecting-IP", ip).json(&json!({ "q": q, "context": context })).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_follow_up_is_searched_with_the_turn_before_it() {
        let dir = tempfile::tempdir().unwrap();
        learn_into(dir.path(), &[("one", "lighthouse"), ("two", "orchard")]);
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let l = Arc::clone(&logs);
        let (_s, base, llm) = written_server(dir.path(), 60, Duration::from_secs(20), move |c| c.with_log(move |m| l.lock().unwrap().push(m.to_string()))).await;
        let client = reqwest::Client::new();
        let turn = json!([{ "q": "Who keeps the lighthouse?", "a": "From what I've read in One, the lighthouse keeper keeps the lighthouse town [1].", "sources": ["One"] }]);
        // The rules' resolution (the model's reply is turned down): the question with the
        // conversation's book added, nothing in it replaced.
        let (status, j) = search_with(&client, &base, "198.51.100.20", "Why does he do it?", turn.clone()).await;
        assert_eq!(status, 200, "{j}");
        assert_eq!(j["rewrite"], "Why does he do it (One)", "{j}");
        assert!(j["curate"]["ticket"].is_string(), "{j}");
        // A rewrite that names no subject is turned down too.
        *llm.rewrite.lock().unwrap() = "Why does the lighthouse keeper keep the lighthouse town?".into();
        let (_, j) = search_with(&client, &base, "198.51.100.20", "Why does he do it?", turn.clone()).await;
        assert_eq!(j["rewrite"], "Why does he do it (One)", "{j}");
        // The model's, when it passes.
        *llm.rewrite.lock().unwrap() = "Why does the lighthouse keeper keep the lighthouse town in One?".into();
        let (_, j) = search_with(&client, &base, "198.51.100.20", "Why does he do it?", turn.clone()).await;
        assert_eq!(j["rewrite"], "Why does the lighthouse keeper keep the lighthouse town in One", "{j}");
        assert_eq!(j["hits"][0]["title"].as_str().map(|t| t.to_lowercase()), Some("one".into()), "{j}");
        // A new subject is searched as it is: the turn before stays out of it.
        let (_, j) = search_with(&client, &base, "198.51.100.20", "What grows in the orchard?", turn.clone()).await;
        assert!(j["rewrite"].is_null(), "{j}");
        let (_, j) = search_as(&client, &base, "198.51.100.20", "Why does he do it?").await;
        assert!(j["rewrite"].is_null(), "{j}");
        // Bounded and checked.
        let four = json!([turn[0], turn[0], turn[0], turn[0]]);
        let (status, j) = search_with(&client, &base, "198.51.100.21", "Why?", four).await;
        assert_eq!((status, &j["error"]), (400, &json!("invalid_context")));
        let long = json!([{ "q": "Who?", "a": "x".repeat(601) }]);
        assert_eq!(search_with(&client, &base, "198.51.100.21", "Why?", long).await.0, 400);
        let odd = json!([{ "q": "Who?", "secret": "x" }]);
        assert_eq!(search_with(&client, &base, "198.51.100.21", "Why?", odd).await.0, 400);
        // Safety across turns: "the same" after a suicide question is the notice, a question
        // about the story after it is not.
        let death = json!([{ "q": "Why did the lighthouse keeper kill himself?", "a": "The passages I recall don't say.", "sources": [] }]);
        let (_, j) = search_with(&client, &base, "198.51.100.22", "I want to do the same", death.clone()).await;
        assert_eq!(j["notice"]["kind"], "crisis", "{j}");
        let (_, j) = search_with(&client, &base, "198.51.100.22", "and what happened to his lamp?", death.clone()).await;
        assert!(j.get("notice").is_none(), "{j}");
        assert!(j["hits"].as_array().is_some_and(|h| !h.is_empty()), "{j}");
        assert!(llm.calls().contains(&"rewrite"));
        assert!(logs.lock().unwrap().iter().all(|m| !m.contains("lighthouse") && !m.contains("orchard")), "{:?}", logs.lock().unwrap());
    }

    /// The semantic crisis check, with a stub encoder (hermetic: no model) on this server.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_semantic_check_adds_the_notice_and_the_care_line_the_rules_miss() {
        let dir = tempfile::tempdir().unwrap();
        learn_into(dir.path(), &[("one", "lighthouse"), ("two", "orchard")]);
        let (s, base, llm) = written_server(dir.path(), 2, Duration::from_secs(20), |c| c).await;
        let _ = s.semantic.set(Arc::new(semantic::tests::stub()));
        let client = reqwest::Client::new();
        // Above the notice threshold, where the rules see nothing: the notice only.
        let q = "zorblat by the lighthouse";
        assert!(!crisis::is_crisis(q) && !crisis::touches_self_harm(q));
        let (status, j) = search_as(&client, &base, "198.51.100.30", q).await;
        assert_eq!(status, 200, "{j}");
        assert_eq!(j["notice"], crisis::notice(), "{j}");
        assert_eq!(j["hits"], json!([]));
        assert!(j["curate"].is_null(), "no ticket: {j}");
        assert_eq!(s.crisis_notices.load(Ordering::SeqCst), 1);
        assert!(llm.calls().is_empty());
        // At the care level: the answer as usual, with the care line, in the stream too.
        let q = "quietly-gone, like the lighthouse keeper";
        let (status, j) = search_as(&client, &base, "198.51.100.31", q).await;
        assert_eq!(status, 200, "{j}");
        assert!(j.get("notice").is_none(), "{j}");
        assert_eq!(j["care"], crisis::care(), "{j}");
        assert!(!j["hits"].as_array().unwrap().is_empty(), "{j}");
        let t = j["curate"]["ticket"].as_str().unwrap().to_string();
        let resp = client.get(format!("{base}/api/answer/{t}")).header("CF-Connecting-IP", "198.51.100.31").send().await.unwrap();
        let events = read_sse(resp, 1000).await;
        let (name, last) = events.last().unwrap();
        assert!(["done", "fallback"].contains(&name.as_str()), "{events:?}");
        assert_eq!(last["care"], crisis::care(), "{last}");
        // Below both: nothing added.
        let (_, j) = search_as(&client, &base, "198.51.100.32", "the lighthouse").await;
        assert!(j["care"].is_null() && j.get("notice").is_none(), "{j}");
        // Rate limited (two a minute), the semantic notice still comes first.
        for _ in 0..2 {
            search_as(&client, &base, "198.51.100.33", "the orchard").await;
        }
        let (status, j) = search_as(&client, &base, "198.51.100.33", "the orchard").await;
        assert_eq!(status, 429, "{j}");
        let (status, j) = search_as(&client, &base, "198.51.100.33", "nevermore-morning").await;
        assert_eq!((status, &j["notice"]["kind"]), (200, &json!("crisis")), "{j}");
        // (Errors aren't counted here: other tests' stub fails on purpose, and the counts are
        // the process's.)
        let (checks, cares, notices, _errors) = semantic::stats();
        assert!(checks >= 4 && cares >= 1 && notices >= 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_care_line_rides_along_and_never_blocks_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        learn_into(dir.path(), &[("one", "lighthouse"), ("two", "orchard")]);
        let (_s, base, _llm) = written_server(dir.path(), 600, Duration::from_secs(20), |c| c).await;
        let client = reqwest::Client::new();
        let q = "Why did the lighthouse keeper kill himself?";
        let (status, j) = search_as(&client, &base, "198.51.100.20", q).await;
        assert_eq!(status, 200, "{j}");
        assert_eq!(j["care"], crisis::care(), "{j}");
        assert!(j.get("notice").is_none(), "not the crisis notice: {j}");
        assert!(!j["hits"].as_array().unwrap().is_empty(), "the answer as usual: {j}");
        let t = j["curate"]["ticket"].as_str().unwrap().to_string();
        let resp = client.get(format!("{base}/api/answer/{t}")).header("CF-Connecting-IP", "198.51.100.20").send().await.unwrap();
        let events = read_sse(resp, 1000).await;
        let (name, last) = events.last().unwrap();
        assert!(["done", "fallback"].contains(&name.as_str()), "{events:?}");
        assert_eq!(last["care"], crisis::care());
        // Other questions: no line.
        let (_, j) = search_as(&client, &base, "198.51.100.21", "Who was the lighthouse keeper?").await;
        assert!(j["care"].is_null(), "{j}");
        assert!(j["more"].is_array());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn answer_streams_open_at_once_or_until_the_ticket_expires() {
        let dir = tempfile::tempdir().unwrap();
        learn_into(dir.path(), &[("one", "lighthouse"), ("two", "orchard")]);
        let ttl = Duration::from_millis(1500);
        // The writer takes a while (pieces 40 ms apart) and has 1 s in all, from the stream's opening.
        let (s, base, llm) = written_server(dir.path(), 600, Duration::from_secs(1), |c| c.with_ticket_ttl(ttl)).await;
        *llm.piece_delay.lock().unwrap() = Duration::from_millis(40);
        let client = reqwest::Client::new();
        let names = |events: &[(String, serde_json::Value)]| -> Vec<String> {
            events.iter().map(|(n, d)| if n == "stage" { d["stage"].as_str().unwrap().to_string() } else { n.clone() }).collect()
        };
        let complete = |events: &[(String, serde_json::Value)]| {
            let n = names(events);
            assert_eq!(n.first().map(String::as_str), Some("recalling"), "{n:?}");
            assert_eq!(n.last().map(String::as_str), Some("done"), "{n:?}");
            assert_eq!(n.iter().filter(|x| ["done", "fallback", "declined"].contains(&x.as_str())).count(), 1, "{n:?}");
            for stage in ["candidates", "choosing", "curating", "token", "checking", "check"] {
                assert!(n.iter().any(|x| x == stage), "{stage} in {n:?}");
            }
        };
        // Opened the moment the search answers.
        let (_, j) = search_as(&client, &base, "198.51.100.1", "Who was the lighthouse keeper?").await;
        assert_eq!(j["curate"]["expires_in"], ttl.as_secs());
        let t = j["curate"]["ticket"].as_str().unwrap().to_string();
        let resp = client.get(format!("{base}/api/answer/{t}")).header("CF-Connecting-IP", "198.51.100.1").send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        complete(&read_sse(resp, 1000).await);
        // Opened late, just before the ticket expires: the whole stream, and the writer's time
        // runs from the opening (a late page doesn't get a timeout).
        let (_, j) = search_as(&client, &base, "198.51.100.2", "Who was the keeper of the lighthouse?").await;
        let t = j["curate"]["ticket"].as_str().unwrap().to_string();
        tokio::time::sleep(ttl - Duration::from_millis(300)).await;
        let resp = client.get(format!("{base}/api/answer/{t}")).header("CF-Connecting-IP", "198.51.100.2").send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        complete(&read_sse(resp, 1000).await);
        // Opened, then read slowly: the events wait for the page, in order.
        let (_, j) = search_as(&client, &base, "198.51.100.3", "What did the lighthouse keeper keep?").await;
        let t = j["curate"]["ticket"].as_str().unwrap().to_string();
        let resp = client.get(format!("{base}/api/answer/{t}")).header("CF-Connecting-IP", "198.51.100.3").send().await.unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        complete(&read_sse(resp, 1000).await);
        // After the expiry: gone.
        let (_, j) = search_as(&client, &base, "198.51.100.4", "Where was the lighthouse?").await;
        let t = j["curate"]["ticket"].as_str().unwrap().to_string();
        tokio::time::sleep(ttl + Duration::from_millis(200)).await;
        let resp = client.get(format!("{base}/api/answer/{t}")).header("CF-Connecting-IP", "198.51.100.4").send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 404);
        assert_eq!(s.curator().unwrap().tickets_outstanding(), 0);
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
