//! The continuous learner: seed the public brain, then learn the next book on the reading
//! list every `--feed-interval`.
//!
//! - **Seed**: when the store is empty, the `pg<id>.txt` books of `--seed-corpus` are learned
//!   one by one. Without a seed corpus, the first `--bootstrap` books of the feed are fetched
//!   back to back instead (one download at a time, [`BOOTSTRAP_SPACING`] apart).
//! - **Feed**: then one book per interval, at most one download per interval.
//! - **Mirrors** ([`feed::fetch`]): each book is downloaded from the first of the feed's
//!   mirrors that serves it (www.gutenberg.org, then the PGLAF mirrors, by default); a mirror
//!   that fails moves on to the next at once, and the attempt fails only when every mirror did.
//! - **Failures** ([`FailureKind`]): a download that fails for a reason that isn't the book's
//!   (network, timeout, HTTP 429 / 5xx, a maintenance page, on every mirror) is retried with
//!   exponential backoff, capped at [`MAX_BACKOFF`], and never given up on; while downloads
//!   keep failing the interval stretches too (up to 4×, at most [`MAX_BACKOFF`]), and a
//!   bootstrap stops fetching back to back. Only a book that downloaded but isn't usable or
//!   couldn't be learned counts toward giving up ([`MAX_ATTEMPTS`]); a 404 / 410 from every
//!   mirror gives up at once, and a 404 / 410 from some with the others failing transiently
//!   (an ebook with no plain-text file, a mirror that can't be reached) after [`MAX_MISSING`]
//!   such attempts, so it never holds up the books after it. When the mirror list changes, the backoff from transient
//!   failures is reset ([`FeedState::use_mirrors`]).
//! - **Resume**: `observatory.state.json` (next attempt, failures and their backoff) and the
//!   provenance file survive restarts, and a restart waits for the next attempt it records,
//!   empty store or not. Books already learned are skipped; a book that was downloaded but not
//!   learned (a crash mid-learn) is learned from its file without downloading again.
//!
//! Every book is learned through [`Sage::learn`] (locked, atomic save) with a
//! [`ProgressSink`] that turns each embedding batch into a `learn` event with the new points.
//! Learning runs on the background threads ([`background`]) with the learner's own copy of
//! the embedding model, below the visitors' searches.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::events::{flat_positions, LastLearned, LearnEvent, LearnPhase, Learning, ObsEvent, SourceRef};
use super::feed::{self, DownloadError, Feed, FeedEntry, Fetched, PUBLIC_DIR};
use super::guard::{origin_of_source, write_atomic, Provenance, ProvenanceItem};
use super::background;
use super::watchdog::{self, Heart};
use super::server::{public_config, InProgress, Shared};
use super::snapshot::colour_of;
use super::{log, now_secs, ObserveConfig};
use crate::app::{FileOutcome, LearnOptions, LearnProgress, PathFilter, ProgressSink, Sage};
use crate::knowledge::store::CompactionPolicy;

/// Feed state next to the store.
pub const STATE_FILE: &str = "observatory.state.json";
/// Time between two downloads while bootstrapping (at most one feed interval).
pub const BOOTSTRAP_SPACING: Duration = Duration::from_secs(10);
/// A book is given up on after this many attempts that failed because of the book itself
/// ([`FailureKind::Invalid`]). Transient failures never count.
pub const MAX_ATTEMPTS: u32 = 6;
/// A book is given up on after this many attempts on which some mirrors said 404 / 410 and the
/// others failed transiently ([`FailureKind::Missing`]).
pub const MAX_MISSING: u32 = 3;
/// The longest a failed book, or the feed, waits before the next attempt (unless the feed
/// interval itself is longer).
pub const MAX_BACKOFF: Duration = Duration::from_secs(24 * 3600);
/// While bootstrapping, this many transient failures in a row stop the back-to-back fetching
/// (the server is probably down): the next attempt is a feed interval away (stretched), and a
/// restart waits for it too.
pub const BOOTSTRAP_FAILURES_IN_A_ROW: u32 = 2;
/// When the download mirrors change while the feed is backing off, the next attempt comes this
/// soon after the start instead of when the backoff said ([`FeedState::use_mirrors`]).
pub const MIRRORS_CHANGED_DELAY: Duration = Duration::from_secs(10);

/// Why an attempt at a book failed, which decides whether it is ever given up on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// Not the book's fault: network trouble, a timeout, HTTP 429 / 5xx, an error page
    /// instead of the book, a local I/O error. Retried with backoff, never given up on.
    Transient,
    /// The book itself: it downloaded but isn't a usable book (not a Gutenberg text, too
    /// large, …), or it couldn't be learned. Given up on after [`MAX_ATTEMPTS`] of these.
    Invalid,
    /// HTTP 404 / 410: Gutenberg has no such book. Given up on at once.
    Gone,
    /// HTTP 404 / 410 from some mirrors, the others down or unreachable: most likely no
    /// plain-text file. Given up on after [`MAX_MISSING`] of these.
    Missing,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FeedState {
    /// Unix seconds of the next feed attempt (kept across restarts, so a restart never
    /// hurries it).
    pub next_feed_at: Option<u64>,
    /// Transient failures in a row (any book): stretch the interval while the server is down.
    pub consecutive_failures: u32,
    pub failures: BTreeMap<u64, Failure>,
    pub last_learned: Option<LastLearned>,
    /// The seed corpus (or the bootstrap books) has been gone through.
    #[serde(default)]
    pub seeded: bool,
    /// The download mirrors the failures above were met on ([`feed::mirrors_hash`]). Absent
    /// in state files from before mirrors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirrors: Option<String>,
}

/// What [`FeedState::use_mirrors`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MirrorsChange {
    /// The same mirrors as when the state was written.
    Same,
    /// Other mirrors (or the first list recorded); there was no backoff to reset.
    Recorded,
    /// Other mirrors: the backoff from transient failures was reset.
    BackoffReset,
}

/// The failed attempts at one book. (A state file from before 0.7's failure kinds has a
/// `permanent` flag here; it is ignored, so such a book is tried again and classified anew.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    /// Failed attempts in a row, of any kind: sets the backoff.
    pub attempts: u32,
    /// Of those, [`FailureKind::Invalid`] ones.
    #[serde(default)]
    pub invalid: u32,
    /// HTTP 404 / 410.
    #[serde(default)]
    pub gone: bool,
    /// Of the attempts, [`FailureKind::Missing`] ones.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub missing: u32,
    /// Unix seconds; not tried before then.
    pub retry_at: u64,
    pub reason: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Failure {
    /// Never tried again.
    pub fn given_up(&self) -> bool {
        self.gone || self.invalid >= MAX_ATTEMPTS || self.missing >= MAX_MISSING
    }
}

/// `interval × factor`, at most [`MAX_BACKOFF`] (or the interval, if that is longer).
fn capped(interval: Duration, factor: u64) -> u64 {
    let interval = interval.as_secs().max(1);
    interval.saturating_mul(factor).min(MAX_BACKOFF.as_secs().max(interval))
}

impl FeedState {
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(STATE_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        match serde_json::to_vec_pretty(self) {
            Ok(b) => {
                if let Err(e) = write_atomic(&dir.join(STATE_FILE), &b) {
                    log(&format!("warning: could not save the feed state: {e}"));
                }
            }
            Err(e) => log(&format!("warning: could not save the feed state: {e}")),
        }
    }

    /// Record a failed attempt at `id`.
    pub fn failed(&mut self, id: u64, reason: &str, kind: FailureKind, interval: Duration, now: u64) {
        let f = self.failures.entry(id).or_insert(Failure { attempts: 0, invalid: 0, gone: false, missing: 0, retry_at: 0, reason: String::new() });
        f.attempts += 1;
        f.reason = reason.chars().take(300).collect();
        match kind {
            FailureKind::Transient => self.consecutive_failures += 1,
            FailureKind::Invalid => f.invalid += 1,
            FailureKind::Gone => f.gone = true,
            FailureKind::Missing => f.missing += 1,
        }
        // 2, 4, 8, … intervals, at most MAX_BACKOFF.
        f.retry_at = now + capped(interval, 1 << f.attempts.min(20));
    }

    /// The feed downloads from the mirrors identified by `hash` ([`feed::mirrors_hash`]). When
    /// the state was written with other mirrors (another `--feed-mirror` list, or a state file
    /// from before mirrors), its transient failures were met on other servers, so their backoff
    /// is forgotten: a book that only failed transiently is tried again as soon as it is next
    /// in line; a book's own failures (invalid, gone) stand, their backoff counted anew from
    /// now; and a feed that was backing off tries again [`MIRRORS_CHANGED_DELAY`] from now
    /// instead of hours later. A feed that wasn't failing keeps its next time (still at most
    /// one book per interval).
    pub fn use_mirrors(&mut self, hash: &str, interval: Duration, now: u64) -> MirrorsChange {
        if self.mirrors.as_deref() == Some(hash) {
            return MirrorsChange::Same;
        }
        self.mirrors = Some(hash.to_string());
        let mut reset = false;
        self.failures.retain(|_, f| {
            if f.given_up() || f.attempts <= f.invalid {
                return true;
            }
            reset = true;
            if f.invalid == 0 {
                return false;
            }
            // Another mirror may have it: the 404s count anew too.
            f.missing = 0;
            f.attempts = f.invalid;
            f.retry_at = f.retry_at.min(now + capped(interval, 1 << f.attempts.min(20)));
            true
        });
        if self.consecutive_failures > 0 {
            self.consecutive_failures = 0;
            reset = true;
            let soon = now + MIRRORS_CHANGED_DELAY.as_secs();
            if self.next_feed_at.is_some_and(|at| at > soon) {
                self.next_feed_at = Some(soon);
            }
        }
        if reset {
            MirrorsChange::BackoffReset
        } else {
            MirrorsChange::Recorded
        }
    }

    /// When to try next after an attempt: one interval, stretched up to 4× (at most
    /// [`MAX_BACKOFF`]) while downloads keep failing (the server is probably down).
    pub fn schedule_next(&mut self, interval: Duration, now: u64) -> u64 {
        let at = now + capped(interval, 1 << self.consecutive_failures.min(2));
        self.next_feed_at = Some(at);
        at
    }
}

fn given_up(state: &FeedState, id: u64) -> bool {
    state.failures.get(&id).is_some_and(Failure::given_up)
}

/// The next book to learn: the first on the list that isn't learned yet and isn't waiting out
/// a failure. `learned` says whether an id is in the store.
pub fn next_book<'a>(entries: &'a [FeedEntry], state: &FeedState, learned: &dyn Fn(u64) -> bool, now: u64) -> Option<&'a FeedEntry> {
    entries.iter().find(|e| !learned(e.id) && state.failures.get(&e.id).is_none_or(|f| !f.given_up() && f.retry_at <= now))
}

/// Books on the list not learned yet and not given up on.
pub fn remaining(entries: &[FeedEntry], state: &FeedState, learned: &dyn Fn(u64) -> bool) -> usize {
    entries.iter().filter(|e| !learned(e.id) && !given_up(state, e.id)).count()
}

/// Whether any of the first `n` books (the bootstrap set) is still to be learned.
pub fn bootstrap_pending(entries: &[FeedEntry], n: usize, state: &FeedState, learned: &dyn Fn(u64) -> bool) -> bool {
    entries.iter().take(n).any(|e| !learned(e.id) && !given_up(state, e.id))
}

/// How fast the feed goes.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// The first `bootstrap` books of the list are fetched back to back (0: none).
    pub bootstrap: usize,
    /// `--feed-interval`.
    pub interval: Duration,
    /// Between two bootstrap books (at most `interval`).
    pub spacing: Duration,
}

/// After an attempt at a book (`outcome`), set the time of the next one. While bootstrapping,
/// the next book of the bootstrap set comes `spacing` later, unless downloads keep failing
/// ([`BOOTSTRAP_FAILURES_IN_A_ROW`]); otherwise the next attempt is a feed interval away
/// ([`FeedState::schedule_next`]). Returns that time.
pub fn plan_next(
    state: &mut FeedState,
    entries: &[FeedEntry],
    learned: &dyn Fn(u64) -> bool,
    outcome: Result<(), FailureKind>,
    pace: Pace,
    now: u64,
) -> u64 {
    let spacing = pace.spacing.min(pace.interval).as_secs();
    let failing = outcome == Err(FailureKind::Transient) && state.consecutive_failures >= BOOTSTRAP_FAILURES_IN_A_ROW;
    let in_bootstrap = |id: u64| entries.iter().take(pace.bootstrap).any(|b| b.id == id);
    let quick = !failing && next_book(entries, state, learned, now + spacing).is_some_and(|e| in_bootstrap(e.id));
    if quick {
        state.next_feed_at = Some(now + spacing);
        now + spacing
    } else {
        state.schedule_next(pace.interval, now)
    }
}

struct Learner {
    shared: Arc<Shared>,
    cfg: ObserveConfig,
    feed: Feed,
    writer: Arc<Mutex<Sage>>,
    state: FeedState,
    client: reqwest::Client,
    /// The books loop's heartbeat (the watchdog).
    heart: Heart,
}

/// Run the learner until the task is aborted.
pub async fn run(shared: Arc<Shared>, cfg: ObserveConfig, feed: Feed) {
    let heart = shared.watchdog.heart("books");
    let writer = Sage::open_at(&cfg.data_dir)
        .expect("opening a Sage never fails")
        .with_config(public_config())
        .with_reranking(false)
        .with_lock_wait(Duration::from_secs(60))
        // Saves append to the store's log; the log is folded into a new base only between
        // books (`compact_if_due`), never in the middle of a book's save.
        .with_compaction_policy(CompactionPolicy::manual())
        .with_notice_sink(log);
    let mut state = FeedState::load(&cfg.data_dir);
    if let Feed::List { mirrors, .. } = &feed {
        let hosts: Vec<&str> = mirrors.iter().map(|m| m.host.as_str()).collect();
        log(&format!("downloads from {}, in that order", hosts.join(", ")));
        let now = now_secs();
        match state.use_mirrors(&feed::mirrors_hash(mirrors), cfg.feed_interval, now) {
            MirrorsChange::Same => {}
            MirrorsChange::Recorded => state.save(&cfg.data_dir),
            MirrorsChange::BackoffReset => {
                let next = state.next_feed_at.map(|at| format!(", next attempt {}", when(at, now))).unwrap_or_default();
                log(&format!("the download mirrors changed: the backoff from earlier failed downloads is reset{next}"));
                state.save(&cfg.data_dir);
            }
        }
    }
    let mut l = Learner {
        shared,
        cfg,
        feed,
        writer: Arc::new(Mutex::new(writer)),
        state,
        client: feed::http_client(),
        heart,
    };
    // A withdrawn source's documents forgotten before anything is learned (a no-op once done).
    super::shelves::forget_withdrawn_at_start(Arc::clone(&l.shared), Arc::clone(&l.writer), l.cfg.data_dir.clone(), l.heart.clone()).await;
    if !l.cfg.shelves.kinds.is_empty() {
        // Their own task, sharing the writer: no failure of theirs reaches the books or the server.
        let (shared, writer) = (Arc::clone(&l.shared), Arc::clone(&l.writer));
        tokio::spawn(super::shelves::run(shared, writer, l.cfg.data_dir.clone(), l.cfg.embedder.clone(), l.cfg.shelves.clone()));
    }
    l.publish_progress();
    l.fetch_reranker().await;
    l.seed_from_corpus().await;
    if l.cfg.seed_corpus.is_none() && l.store_is_empty() {
        // An empty store (first start, or emptied) is bootstrapped (again); the failures and
        // the next attempt recorded in the state still apply.
        l.state.seeded = false;
    }
    let pace = l.pace();
    if pace.bootstrap > 0 {
        let learned = l.learned_ids();
        let todo = l.feed.entries().iter().take(pace.bootstrap).filter(|e| !learned.contains(&e.id) && !given_up(&l.state, e.id)).count();
        log(&format!("bootstrap: {todo} of the first {} books of the feed to fetch, back to back", pace.bootstrap));
    }
    loop {
        let now = now_secs();
        let pace = l.pace();
        let at = match l.state.next_feed_at {
            Some(at) => at,
            // First start: a bootstrap begins at once, the feed one interval later.
            None if pace.bootstrap > 0 => now,
            None => l.state.schedule_next(l.cfg.feed_interval, now),
        };
        if at > now + QUIET_FOR_COMPACTION.as_secs() {
            l.compact_if_due().await;
        }
        let now = now_secs();
        l.publish_progress();
        if at > now {
            if l.state.consecutive_failures > 0 {
                log(&format!("next download attempt {}", when(at, now)));
            }
            l.heart.sleeping_until(Duration::from_secs(at - now), "waiting for the next download");
            tokio::time::sleep(Duration::from_secs(at - now)).await;
        }
        l.heart.beat("choosing the next book");
        let now = now_secs();
        let learned = l.learned_ids();
        let Some(entry) = next_book(l.feed.entries(), &l.state, &|id| learned.contains(&id), now).cloned() else {
            if remaining(l.feed.entries(), &l.state, &|id| learned.contains(&id)) == 0 {
                log("the reading list is done; nothing more to learn");
                l.state.next_feed_at = None;
                l.state.save(&l.cfg.data_dir);
                l.publish_progress();
                l.heart.done("the reading list is done");
                // The shelves keep appending to the store after the books are done: keep
                // folding the log into the base at a quiet moment, once an hour.
                loop {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                    l.compact_if_due().await;
                    l.heart.done("the reading list is done");
                }
            }
            // Everything left is waiting out a failure.
            l.state.schedule_next(l.cfg.feed_interval, now);
            l.state.save(&l.cfg.data_dir);
            continue;
        };
        let origin = match &l.feed {
            Feed::List { .. } => "feed",
            Feed::Dir { .. } => "feed-dir",
        };
        let outcome = l.learn_entry(&entry, origin).await;
        let now = now_secs();
        if outcome.is_ok() {
            l.state.consecutive_failures = 0;
            l.state.failures.remove(&entry.id);
        }
        let pace = l.pace();
        let learned = l.learned_ids();
        let next = plan_next(&mut l.state, l.feed.entries(), &|id| learned.contains(&id), outcome, pace, now);
        if outcome == Err(FailureKind::Transient) && next > now + pace.spacing.as_secs() {
            log(&format!(
                "downloads are failing ({} in a row); backing off, next attempt {}",
                l.state.consecutive_failures,
                when(next, now)
            ));
        }
        l.state.save(&l.cfg.data_dir);
        l.heart.beat("planned the next book");
    }
}

/// The embedder the learner uses: the store's, or for a new store `--embedder` or SAGE's default.
/// Compact only before a wait at least this long for the next book: a compaction rewrites the
/// whole store (seconds on a fast CPU, a minute or more on the live host's).
const QUIET_FOR_COMPACTION: Duration = Duration::from_secs(5 * 60);

pub fn embedder_id(sage: &Sage, new_store: Option<&str>) -> String {
    sage.embedder_id().ok().flatten().map(str::to_string).unwrap_or_else(|| new_store.unwrap_or(crate::embed::DEFAULT_EMBEDDER).to_string())
}

/// The learner's own copy of embedder `id` ([`background::private_embedder`]), embedding a
/// few passages at a time and stepping aside while a search runs ([`background::Yielding`]).
/// Built once (kept in [`Shared::learner_embedder`]). Call it on a background thread. `None`
/// (logged) if it can't be built: learning then uses the shared model.
pub fn learner_embedder(shared: &Shared, id: &str) -> Option<Arc<dyn crate::embed::Embedder>> {
    let mut slot = shared.learner_embedder.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(e) = slot.as_ref().filter(|e| e.id() == id) {
        return Some(Arc::clone(e));
    }
    let started = std::time::Instant::now();
    match background::private_embedder(id, background::threads()) {
        Ok(e) => {
            let e: Arc<dyn crate::embed::Embedder> = Arc::new(background::Yielding::new(e, Arc::clone(&shared.searches)));
            log(&format!("the learner's embedding model ({id}) is ready ({:.1} s)", started.elapsed().as_secs_f64()));
            *slot = Some(Arc::clone(&e));
            Some(e)
        }
        Err(e) => {
            log(&format!("warning: no separate embedding model for the learner: {e}"));
            None
        }
    }
}

/// "at 2026-11-30 14:00 UTC (in 2 h 5 min)", for the log.
fn when(at: u64, now: u64) -> String {
    let stamp = jiff::Timestamp::from_second(at as i64).ok().map(|t| t.strftime("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_default();
    let d = at.saturating_sub(now);
    let rel = if d < 120 { format!("{d} s") } else if d < 7200 { format!("{} min", d / 60) } else { format!("{} h {} min", d / 3600, d % 3600 / 60) };
    format!("at {stamp} (in {rel})")
}

impl Learner {
    fn data_dir(&self) -> &Path {
        &self.cfg.data_dir
    }

    fn book_path(&self, id: u64) -> PathBuf {
        self.data_dir().join(PUBLIC_DIR).join(format!("pg{id}.txt"))
    }

    fn store_is_empty(&self) -> bool {
        self.shared.reader().store().ok().flatten().is_none_or(|s| s.is_empty())
    }

    /// How fast to go now. The first `--bootstrap` books are fetched back to back when there
    /// is no seed corpus, until each is learned or given up on (then `seeded` records it).
    fn pace(&mut self) -> Pace {
        let spacing = match self.feed {
            Feed::List { .. } => BOOTSTRAP_SPACING,
            Feed::Dir { .. } => Duration::ZERO,
        };
        let mut bootstrap = 0;
        if self.cfg.seed_corpus.is_none() && self.cfg.bootstrap > 0 && !self.state.seeded {
            let learned = self.learned_ids();
            if bootstrap_pending(self.feed.entries(), self.cfg.bootstrap, &self.state, &|id| learned.contains(&id)) {
                bootstrap = self.cfg.bootstrap;
            } else {
                log("bootstrap done");
                self.state.seeded = true;
                self.state.save(self.data_dir());
            }
        }
        Pace { bootstrap, interval: self.cfg.feed_interval, spacing }
    }

    /// Ids of the feed books in the store.
    /// Fold the store's log into a new base when it has grown past the limits
    /// ([`Sage::compaction_due`]), under the writer (the shelves wait), on the background
    /// threads (below searches), then let readers see the new base. A failure is a warning:
    /// the log stays and the next quiet moment tries again.
    async fn compact_if_due(&self) {
        let (writer, heart) = (Arc::clone(&self.writer), self.heart.clone());
        let result = tokio::task::spawn_blocking(move || watchdog::with_heart(Some(&heart), || {
            // The writer first, then the pool (as in `learn_file`).
            let mut guard = watchdog::lock_patiently(&writer, "waiting for the store writer");
            if !guard.compaction_due() {
                return Ok(None);
            }
            heart.beat("compacting the store");
            let w: &mut Sage = &mut guard;
            let started = std::time::Instant::now();
            background::run(move || w.compact()).map(|r| r.map(|r| (r, started.elapsed())))
        }))
        .await;
        match result {
            Ok(Ok(Some((r, took)))) => {
                self.heart.beat("compacted the store");
                log(&format!(
                    "compacted the store in {:.1} s: base {:.0} MB + log {:.0} MB -> base {:.0} MB",
                    took.as_secs_f64(),
                    r.base_bytes_before as f64 / 1e6,
                    r.log_bytes_before as f64 / 1e6,
                    r.base_bytes_after as f64 / 1e6
                ));
                self.shared.refresh_for(&self.heart).await;
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => log(&format!("warning: compacting the store failed (the log is kept; trying again later): {e}")),
            Err(e) => log(&format!("warning: compacting the store panicked: {e}")),
        }
    }

    fn learned_ids(&self) -> HashSet<u64> {
        let reader = self.shared.reader();
        reader.sources().unwrap_or_default().iter().filter_map(|s| super::guard::feed_id_of_source(&s.source)).collect()
    }

    fn publish_progress(&self) {
        let learned = self.learned_ids();
        let rem = remaining(self.feed.entries(), &self.state, &|id| learned.contains(&id));
        {
            let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
            live.next_feed_at = self.state.next_feed_at.filter(|_| rem > 0);
            live.feed_remaining = rem;
            if live.last_learned.is_none() {
                live.last_learned = self.state.last_learned.clone();
            }
        }
        self.shared.emit_status();
    }

    /// Without a bundled or downloaded reranker, fetch it once (search is better with it).
    async fn fetch_reranker(&self) {
        if !self.shared.rerank {
            return;
        }
        let reader = self.shared.reader();
        let is_model = reader.embedder_id().ok().flatten().map(|id| id != crate::embed::HASH_V1).unwrap_or(self.cfg.embedder.as_deref() != Some(crate::embed::HASH_V1));
        if !is_model || reader.status().reranker.available_offline {
            return;
        }
        log("downloading the search reranker (~39 MB, once)…");
        match tokio::task::spawn_blocking(move || reader.fetch_reranker()).await {
            Ok(Ok(())) => {
                log("reranker ready");
                self.shared.refresh_for(&self.heart).await;
            }
            Ok(Err(e)) => log(&format!("warning: no reranker, search ranks without it: {e}")),
            Err(e) => log(&format!("warning: reranker download failed: {e}")),
        }
    }

    /// Learn the seed corpus when the store is empty, and finish a seed that a restart
    /// interrupted: books already learned are skipped. (Local files: no network.)
    async fn seed_from_corpus(&mut self) {
        let Some(dir) = self.cfg.seed_corpus.clone() else { return };
        if self.state.seeded && !self.store_is_empty() {
            return;
        }
        let learned_before = self.learned_ids();
        let books = match feed::local_books(&dir) {
            Ok(b) => b,
            Err(e) => {
                log(&format!("--seed-corpus: {e}"));
                return;
            }
        };
        if books.is_empty() {
            log(&format!("--seed-corpus {}: no pg<id>.txt books in it; nothing seeded", dir.display()));
            return;
        }
        let todo: Vec<_> = books.into_iter().filter(|(_, e)| !learned_before.contains(&e.id)).collect();
        log(&format!("seeding from {} ({} books to learn)", dir.display(), todo.len()));
        let mut learned = 0;
        for (path, entry) in todo {
            match self.stage_local(&path, &entry, "seed") {
                Ok(staged) => match self.learn_file(&staged, &entry).await {
                    Ok(()) => learned += 1,
                    Err((e, _)) => log(&format!("seed: {} was not learned: {e}", path.display())),
                },
                Err((e, _)) => log(&format!("seed: skipped {}: {e}", path.display())),
            }
        }
        log(&format!("seeded {learned} books"));
        self.state.seeded = true;
        self.state.save(self.data_dir());
    }

    /// Get one feed book onto disk (download, or copy from the feed directory, or the file a
    /// crash left behind) and learn it. A failure is recorded in the state, by kind.
    async fn learn_entry(&mut self, entry: &FeedEntry, origin: &str) -> Result<(), FailureKind> {
        let staged = match self.staged_unlearned(entry.id) {
            Some(p) => Ok(p),
            None => match self.feed.clone() {
                Feed::Dir { dir, .. } => self.stage_local(&dir.join(format!("pg{}.txt", entry.id)), entry, origin),
                Feed::List { mirrors, .. } => {
                    log(&format!("downloading {} (Gutenberg #{})", entry.display_title(), entry.id));
                    self.heart.beat(&format!("downloading Gutenberg #{}", entry.id));
                    // The content checks, so a mirror that serves something else is passed over.
                    let (id, listed) = (entry.id, listed_entry(entry));
                    let accept = move |raw: &[u8]| feed::prepare_book(id, raw, listed.as_ref()).map(|_| ());
                    match feed::fetch(&self.client, &mirrors, entry.id, &accept).await {
                        Ok(got) => {
                            self.heart.beat(&format!("downloaded Gutenberg #{}", entry.id));
                            log(&format!("downloaded Gutenberg #{} from {} ({} bytes)", entry.id, got.mirror.host, got.raw.len()));
                            self.stage_bytes(entry, &got.raw, origin, Some(&got))
                        }
                        Err(DownloadError::Transient(e)) => Err((e, FailureKind::Transient)),
                        Err(DownloadError::Gone(e)) => Err((e, FailureKind::Gone)),
                        Err(DownloadError::Invalid(e)) => Err((e, FailureKind::Invalid)),
                        Err(DownloadError::Missing(e)) => Err((e, FailureKind::Missing)),
                    }
                }
            },
        };
        let (reason, kind) = match staged {
            Ok(path) => match self.learn_file(&path, entry).await {
                Ok(()) => return Ok(()),
                Err(f) => f,
            },
            Err(f) => f,
        };
        self.state.failed(entry.id, &reason, kind, self.cfg.feed_interval, now_secs());
        let given_up = given_up(&self.state, entry.id);
        let what = match kind {
            FailureKind::Transient => "will try again".to_string(),
            FailureKind::Invalid if !given_up => "counts toward giving up on it".to_string(),
            FailureKind::Missing if !given_up => format!(
                "no mirror has it, {} of {MAX_MISSING} times before giving up on it",
                self.state.failures.get(&entry.id).map_or(0, |f| f.missing)
            ),
            FailureKind::Missing => format!("no mirror had it {MAX_MISSING} times: skipped for good"),
            FailureKind::Invalid | FailureKind::Gone => "giving up on it".to_string(),
        };
        log(&format!("feed: skipped Gutenberg #{} ({what}): {reason}", entry.id));
        Err(kind)
    }

    /// A book file already staged and vouched for, but not in the store (a crash mid-learn).
    fn staged_unlearned(&self, id: u64) -> Option<PathBuf> {
        let path = self.book_path(id);
        let bytes = std::fs::read(&path).ok()?;
        let prov = Provenance::load(self.data_dir()).ok()?;
        (prov.books.get(&id)?.sha256 == crate::ingest::content_hash(&bytes)).then_some(path)
    }

    fn stage_local(&self, path: &Path, entry: &FeedEntry, origin: &str) -> Result<PathBuf, (String, FailureKind)> {
        let raw = std::fs::read(path).map_err(|e| (format!("{}: {e}", path.display()), FailureKind::Transient))?;
        self.stage_bytes(entry, &raw, origin, None)
    }

    /// Check a book ([`feed::prepare_book`]; a refusal is the book's fault), write it to
    /// `public/gutenberg/pg<id>.txt` and record its provenance, with the mirror that served a
    /// download (an error there isn't the book's fault).
    fn stage_bytes(&self, entry: &FeedEntry, raw: &[u8], origin: &str, from: Option<&Fetched>) -> Result<PathBuf, (String, FailureKind)> {
        let listed = listed_entry(entry);
        let bytes = feed::prepare_book(entry.id, raw, listed.as_ref()).map_err(|e| (e, FailureKind::Invalid))?;
        let io = |e: String| (e, FailureKind::Transient);
        let path = self.book_path(entry.id);
        write_atomic(&path, &bytes).map_err(io)?;
        let item = ProvenanceItem {
            id: entry.id,
            title: entry.display_title(),
            origin: origin.to_string(),
            url: entry.url(),
            sha256: crate::ingest::content_hash(&bytes),
            added_at: now_secs(),
            mirror: from.map(|f| f.mirror.host.clone()),
            download_url: from.map(|f| f.url.clone()),
        };
        super::guard::update_provenance(self.data_dir(), |prov| {
            prov.books.insert(entry.id, item);
        })
        .map_err(io)?;
        Ok(path)
    }

    /// Learn one staged book with live events. `Ok` when it is in the store; otherwise why
    /// not and whose fault that is (the book's: it didn't learn; not the book's: the store
    /// couldn't be written).
    async fn learn_file(&mut self, path: &Path, entry: &FeedEntry) -> Result<(), (String, FailureKind)> {
        let shared = Arc::clone(&self.shared);
        // The mirror that served it, if it was downloaded (also after a crash mid-learn).
        let mirror = Provenance::load(self.data_dir()).ok().and_then(|p| p.books.get(&entry.id).and_then(|b| b.mirror.clone()));
        let watch = Arc::new(Watch::new(Arc::clone(&shared), entry.display_title(), mirror.clone(), Some(self.heart.clone())));
        let sink = {
            let w = Arc::clone(&watch);
            ProgressSink::new(move |p| w.on(p))
        };
        let public = self.data_dir().join(PUBLIC_DIR);
        let opts = LearnOptions {
            recursive: false,
            embedder: self.cfg.embedder.clone(),
            important: false,
            progress: false,
            // Defence in depth: only ever files in the public feed directory.
            allow: Some(PathFilter::new(move |p| p.starts_with(&public))),
            on_progress: Some(sink),
        };
        let writer = Arc::clone(&self.writer);
        let shared = Arc::clone(&self.shared);
        let new_store_embedder = self.cfg.embedder.clone();
        let file = path.to_path_buf();
        let started = std::time::Instant::now();
        let heart = self.heart.clone();
        heart.beat(&format!("learning Gutenberg #{}", entry.id));
        // On a background thread (lower priority), with the learner's own copy of the model.
        let result = tokio::task::spawn_blocking(move || watchdog::with_heart(Some(&heart), || {
            // Take the writer BEFORE entering the background pool. A pool thread that waits inside a
            // parallel loop may run another queued pool job; if that job blocked on this lock (not
            // reentrant), held further up the same thread, both learners would hang for good.
            // Waiting behind the shelves' learning counts as alive (the watchdog).
            let mut guard = watchdog::lock_patiently(&writer, "waiting for the store writer");
            let w: &mut crate::app::Sage = &mut guard;
            background::run(move || {
                let id = embedder_id(&*w, new_store_embedder.as_deref());
                if let Some(e) = learner_embedder(&shared, &id) {
                    w.use_embedder(e);
                }
                w.learn(&[file], &opts)
            })
        }))
        .await;
        self.heart.beat(&format!("learned and saved Gutenberg #{}", entry.id));
        let report = match result {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                // The store couldn't be opened, locked or saved: not the book's fault.
                watch.finish_failed();
                return Err((format!("learning it failed: {e}"), FailureKind::Transient));
            }
            Err(e) => {
                watch.finish_failed();
                return Err((format!("learning it panicked: {e}"), FailureKind::Invalid));
            }
        };
        let Some(file) = report.files.first() else {
            watch.finish_failed();
            return Err(("it was not learned (no report)".into(), FailureKind::Invalid));
        };
        let chunks = match &file.outcome {
            FileOutcome::Added { chunks } | FileOutcome::Replaced { chunks, .. } => *chunks,
            FileOutcome::Unchanged => 0,
            FileOutcome::Skipped { reason } | FileOutcome::Failed { reason } => {
                watch.finish_failed();
                return Err((format!("it was not learned: {reason}"), FailureKind::Invalid));
            }
        };
        self.shared.refresh_for(&self.heart).await;
        let title = file.title.clone().unwrap_or_else(|| entry.display_title());
        let via = mirror.as_deref().map(|m| format!(" (downloaded from {m})")).unwrap_or_default();
        log(&format!("learned {title}: {chunks} memories in {:.1} s{via}", started.elapsed().as_secs_f64()));
        let last = LastLearned { title, origin: format!("gutenberg:{}", entry.id), chunks, at: now_secs(), mirror };
        self.state.last_learned = Some(last.clone());
        self.state.save(self.data_dir());
        {
            let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
            live.learning = None;
            live.last_learned = Some(last);
        }
        watch.finish_done(chunks);
        self.publish_progress();
        Ok(())
    }
}

/// The reading list's entry for a book (the built-in list's, else the feed's own): titles
/// a stripped text ([`feed::prepare_book`]).
fn listed_entry(entry: &FeedEntry) -> Option<FeedEntry> {
    feed::builtin().into_iter().find(|e| e.id == entry.id).or_else(|| Some(entry.clone()))
}

/// Turns [`LearnProgress`] into `learn` events and the status panel's "currently learning".
pub(super) struct Watch {
    shared: Arc<Shared>,
    fallback_title: String,
    /// The download mirror that served the book, if any.
    mirror: Option<String>,
    inner: Mutex<WatchInner>,
    /// New documents started so far (a batch).
    fresh: std::sync::atomic::AtomicUsize,
    /// The learning loop's heartbeat: each passage batch embedded is progress.
    heart: Option<Heart>,
}

#[derive(Default)]
struct WatchInner {
    source: Option<SourceRef>,
    total: usize,
    done: usize,
    /// Memories in the brain when the book started: the live count is this plus `done`.
    base: usize,
    /// Points embedded before the layout had a basis (the very first book): placed once the
    /// provisional basis is fitted.
    unplaced: Vec<(u64, Vec<f32>)>,
}

/// Rows needed to fit a provisional basis for the very first book.
const PROVISIONAL_ROWS: usize = 48;

impl Watch {
    pub(super) fn new(shared: Arc<Shared>, fallback_title: String, mirror: Option<String>, heart: Option<Heart>) -> Self {
        Watch { shared, fallback_title, mirror, inner: Mutex::new(WatchInner::default()), fresh: std::sync::atomic::AtomicUsize::new(0), heart }
    }

    pub(super) fn on(&self, p: &LearnProgress<'_>) {
        if let Some(h) = &self.heart {
            match p {
                LearnProgress::FileStarted { title, .. } => h.beat(&format!("learning {title}")),
                LearnProgress::Embedded { done, total, .. } => h.beat(&format!("learning: {done} of {total} passages embedded")),
                LearnProgress::FileFinished { .. } => h.beat("saving what it learned"),
            }
        }
        match p {
            LearnProgress::FileStarted { source, title, chunks } => self.started(source, title, *chunks),
            LearnProgress::Embedded { ids, vectors, done, total, .. } => self.embedded(ids, vectors, *done, *total),
            LearnProgress::FileFinished { outcome, .. } => {
                if matches!(outcome, FileOutcome::Failed { .. } | FileOutcome::Skipped { .. }) {
                    self.finish_failed();
                }
            }
        }
    }

    fn started(&self, source: &str, title: &str, chunks: usize) {
        let reader = self.shared.reader();
        let sources = reader.sources().unwrap_or_default();
        // A batch learns several new documents before the store is saved: each its own index.
        let index = sources
            .iter()
            .position(|s| s.source == source)
            .unwrap_or_else(|| sources.len() + self.fresh.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
        let title = if title.trim().is_empty() { self.fallback_title.clone() } else { title.to_string() };
        let src = SourceRef { index, title: title.clone(), color: colour_of(index, &origin_of_source(source)), origin: origin_of_source(source), mirror: self.mirror.clone() };
        let now = now_secs();
        let base = {
            let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
            live.learning =
                Some(Learning { title: title.clone(), origin: src.origin.clone(), done: 0, total: chunks, started_at: now, mirror: self.mirror.clone() });
            live.memories
        };
        {
            let mut w = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            *w = WatchInner { source: Some(src.clone()), total: chunks, done: 0, base, unplaced: Vec::new() };
        }
        // Before the event: a viewer who connects from now on is told about this book.
        *self.shared.learning_book.lock().unwrap_or_else(|p| p.into_inner()) = Some(InProgress {
            source: src.clone(),
            total: chunks,
            done: 0,
            base,
            started_at: now,
            ids: Vec::new(),
            positions: Vec::new(),
        });
        let via = self.mirror.as_deref().map(|m| format!(" (downloaded from {m})")).unwrap_or_default();
        log(&format!("learning {title}: {chunks} passages{via}"));
        self.shared.emit(ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Start,
            source: src,
            ids: Vec::new(),
            positions: Vec::new(),
            done: 0,
            total: chunks,
            memories: base,
            at: now,
            replay: false,
        }));
        self.shared.emit_status();
    }

    fn embedded(&self, ids: &[u64], vectors: &[Vec<f32>], done: usize, total: usize) {
        // Exactly the rows the store will hold, so these points are placed where the stored
        // book's points will be (the map's jitter hashes the embedding's bits).
        let normalised: Vec<Vec<f32>> = vectors.iter().map(|v| crate::knowledge::KnowledgeStore::stored_row(v)).collect();
        let mut w = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        w.done = done;
        w.total = total;
        let base = w.base;
        let Some(src) = w.source.clone() else { return };

        let fitted = self.shared.layout.read().unwrap_or_else(|p| p.into_inner()).is_fitted();
        let mut batch: Vec<(u64, Vec<f32>)> = ids.iter().copied().zip(normalised).collect();
        if !fitted {
            w.unplaced.append(&mut batch);
            if w.unplaced.len() < PROVISIONAL_ROWS && done < total {
                self.update_learning(done, total, base);
                return;
            }
            let dim = w.unplaced[0].1.len();
            let rows: Vec<f32> = w.unplaced.iter().flat_map(|(_, v)| v.iter().copied()).collect();
            let embedder = self.shared.reader().embedder_id().ok().flatten().unwrap_or("provisional").to_string();
            self.shared.layout.write().unwrap_or_else(|p| p.into_inner()).fit_provisional(&rows, dim, &embedder);
            batch = std::mem::take(&mut w.unplaced);
        }
        let layout = self.shared.layout.read().unwrap_or_else(|p| p.into_inner());
        let points: Vec<[f32; 3]> = batch.iter().map(|(_, v)| layout.place(v).unwrap_or([0.5, 0.5, 0.5])).collect();
        drop(layout);
        drop(w);
        self.update_learning(done, total, base);
        let ids: Vec<u64> = batch.iter().map(|(id, _)| *id).collect();
        let positions = flat_positions(&points);
        if let Some(book) = self.shared.learning_book.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            book.ids.extend_from_slice(&ids);
            book.positions.extend_from_slice(&positions);
            book.done = done;
            book.total = total;
        }
        self.shared.emit(ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Batch,
            source: src,
            ids,
            positions,
            done,
            total,
            memories: base + done,
            at: now_secs(),
            replay: false,
        }));
    }

    /// The status panel follows the book batch by batch: progress, and the memories count
    /// with this book's passages so far.
    fn update_learning(&self, done: usize, total: usize, base: usize) {
        let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(l) = live.learning.as_mut() {
            l.done = done;
            l.total = total;
        }
        live.memories = base + done;
    }

    fn finish(&self, phase: LearnPhase, chunks: usize) {
        let w = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let Some(src) = w.source.clone() else { return };
        let total = if phase == LearnPhase::Done { chunks } else { w.total };
        let done = if phase == LearnPhase::Done { chunks } else { w.done };
        let base = w.base;
        drop(w);
        let memories = {
            let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
            if phase == LearnPhase::Failed {
                // Its passages are gone again.
                live.learning = None;
                live.memories = base;
            }
            // (Done: the store's count, set by `Shared::refresh` before this.)
            live.memories
        };
        *self.shared.learning_book.lock().unwrap_or_else(|p| p.into_inner()) = None;
        // Points of a stored book are in the next snapshot with exactly these ids.
        self.shared.emit(ObsEvent::Learn(LearnEvent {
            phase,
            source: src,
            ids: Vec::new(),
            positions: Vec::new(),
            done,
            total,
            memories,
            at: now_secs(),
            replay: false,
        }));
        self.shared.emit_status();
    }

    pub(super) fn finish_done(&self, chunks: usize) {
        self.finish(LearnPhase::Done, chunks);
    }

    pub(super) fn finish_failed(&self) {
        let mut w = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if w.source.is_none() {
            return;
        }
        w.unplaced.clear();
        drop(w);
        self.finish(LearnPhase::Failed, 0);
        // Only once.
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).source = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use FailureKind::{Gone, Invalid, Missing, Transient};

    const HOUR: u64 = 3600;

    fn entries() -> Vec<FeedEntry> {
        [1u64, 2, 3, 4].iter().map(|&id| FeedEntry { id, title: format!("B{id}"), author: "A".into() }).collect()
    }

    #[test]
    fn picks_the_first_unlearned_book_not_in_backoff() {
        let e = entries();
        let mut st = FeedState::default();
        let none = |_: u64| false;
        assert_eq!(next_book(&e, &st, &none, 100).unwrap().id, 1);
        let learned = |id: u64| id == 1;
        assert_eq!(next_book(&e, &st, &learned, 100).unwrap().id, 2);
        let iv = Duration::from_secs(60);
        st.failed(2, "HTTP 503", Transient, iv, 100);
        assert_eq!(st.failures[&2].retry_at, 100 + 120, "first retry after two intervals");
        assert_eq!(next_book(&e, &st, &learned, 100).unwrap().id, 3, "2 waits out its backoff");
        assert_eq!(next_book(&e, &st, &learned, 220).unwrap().id, 2, "then it's retried");
        st.failed(3, "HTTP 404", Gone, iv, 100);
        assert_eq!(next_book(&e, &st, &|id| id <= 2, 10_000).unwrap().id, 4, "3 is given up on at once");
        assert_eq!(remaining(&e, &st, &learned), 2);
        assert!(next_book(&e, &st, &|id| id != 3, 10_000).is_none());
    }

    #[test]
    fn transient_failures_never_give_up_and_back_off_at_most_a_day() {
        let e = entries();
        let mut st = FeedState::default();
        let iv = Duration::from_secs(2 * HOUR);
        let mut last = 0;
        for i in 0..200 {
            let now = 1_000_000 + i * 100;
            st.failed(1, "HTTP 503", Transient, iv, now);
            let f = &st.failures[&1];
            assert!(!f.given_up(), "a transient failure is never final (attempt {})", i + 1);
            let wait = f.retry_at - now;
            assert!(wait <= 24 * HOUR, "backoff capped at 24 h, got {wait} s");
            assert!(wait >= last.min(24 * HOUR), "backoff never shrinks");
            last = wait;
        }
        assert_eq!(last, 24 * HOUR, "and reaches the cap");
        let f = st.failures[&1].clone();
        assert_eq!(next_book(&e, &st, &|_| false, f.retry_at).unwrap().id, 1, "still tried once its wait is over");
        assert_eq!(remaining(&e, &st, &|_| false), 4);
        // While everything fails the interval stretches, up to 4×, and never past 24 h.
        assert_eq!(st.schedule_next(iv, 0), 8 * HOUR);
        assert_eq!(st.schedule_next(Duration::from_secs(10 * HOUR), 0), 24 * HOUR);
        assert_eq!(st.schedule_next(Duration::from_secs(30 * HOUR), 0), 30 * HOUR, "an interval longer than the cap is kept");
        st.consecutive_failures = 0;
        assert_eq!(st.schedule_next(iv, 0), 2 * HOUR);
    }

    #[test]
    fn only_the_book_itself_counts_toward_giving_up() {
        let mut st = FeedState::default();
        let iv = Duration::from_secs(10);
        for i in 0..MAX_ATTEMPTS {
            // Transient failures in between don't count, and don't reset the count either.
            st.failed(7, "HTTP 429", Transient, iv, 1000);
            st.failed(7, "not a Gutenberg text", Invalid, iv, 1000);
            assert_eq!(st.failures[&7].given_up(), i + 1 >= MAX_ATTEMPTS, "after {} invalid downloads", i + 1);
        }
        assert_eq!(st.consecutive_failures, MAX_ATTEMPTS, "only transient failures stretch the interval");
        st.failed(8, "HTTP 410", Gone, iv, 1000);
        assert!(st.failures[&8].given_up());
    }

    #[test]
    fn a_book_no_mirror_has_is_skipped_for_good_after_a_few_tries() {
        let e = entries();
        let mut st = FeedState::default();
        let iv = Duration::from_secs(20 * 60);
        let mut now = 1000;
        for i in 0..MAX_MISSING {
            assert_eq!(next_book(&e, &st, &|_| false, now).unwrap().id, 1, "still tried (attempt {})", i + 1);
            // Transient failures in between don't count.
            st.failed(1, "aleph.pglaf.org: timed out", Transient, iv, now);
            st.failed(1, "www.gutenberg.org: HTTP 404; aleph.pglaf.org: TLS error", Missing, iv, now);
            assert_eq!(st.failures[&1].given_up(), i + 1 >= MAX_MISSING, "after {} missing", i + 1);
            now = st.failures[&1].retry_at;
        }
        assert_eq!(st.consecutive_failures, MAX_MISSING, "only the transient ones stretch the interval");
        assert_eq!(next_book(&e, &st, &|_| false, now + 10 * MAX_BACKOFF.as_secs()).unwrap().id, 2, "never tried again");
        assert_eq!(remaining(&e, &st, &|_| false), 3);
        // Persisted, and a state file from before `missing` reads as none.
        let dir = tempfile::tempdir().unwrap();
        st.save(dir.path());
        assert!(FeedState::load(dir.path()).failures[&1].given_up());
        let old = r#"{"next_feed_at":null,"consecutive_failures":0,"failures":{"5":{"attempts":4,"invalid":0,"gone":false,"retry_at":9,"reason":"x"}}}"#;
        std::fs::write(dir.path().join(STATE_FILE), old).unwrap();
        let f = &FeedState::load(dir.path()).failures[&5];
        assert_eq!(f.missing, 0);
        assert!(!f.given_up());
        // Other mirrors: a book not given up on yet is counted anew; one given up on stays so.
        let mut st = FeedState::default();
        st.failed(2, "404", Missing, iv, 0);
        st.failed(3, "404", Missing, iv, 0);
        st.failed(3, "not a book", Invalid, iv, 0);
        st.failed(1, "404", Missing, iv, 0);
        st.failures.get_mut(&1).unwrap().missing = MAX_MISSING;
        st.use_mirrors("other", iv, 0);
        assert!(!st.failures.contains_key(&2));
        assert_eq!(st.failures[&3].missing, 0);
        assert!(st.failures[&1].given_up());
    }

    #[test]
    fn state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = FeedState::default();
        st.schedule_next(Duration::from_secs(7200), 50);
        st.failed(9, "x", Transient, Duration::from_secs(7200), 50);
        st.failed(10, "y", Invalid, Duration::from_secs(7200), 50);
        st.last_learned = Some(LastLearned { title: "T".into(), origin: "gutenberg:1".into(), chunks: 3, at: 4, mirror: Some("gutenberg.pglaf.org".into()) });
        st.mirrors = Some("0123456789abcdef".into());
        st.save(dir.path());
        assert_eq!(FeedState::load(dir.path()), st);
        assert_eq!(FeedState::load(&dir.path().join("missing")), FeedState::default());
    }

    #[test]
    fn books_marked_permanent_by_an_older_state_file_are_tried_again() {
        // Before failure kinds, 6 network errors made a book permanent.
        let old = r#"{"next_feed_at": 500, "consecutive_failures": 6, "seeded": true, "last_learned": null,
            "failures": {"84": {"attempts": 6, "retry_at": 400, "permanent": true, "reason": "error sending request"}}}"#;
        let st: FeedState = serde_json::from_str(old).unwrap();
        assert!(!st.failures[&84].given_up());
        assert_eq!(next_book(&[FeedEntry { id: 84, title: "F".into(), author: "S".into() }], &st, &|_| false, 400).unwrap().id, 84);
        assert_eq!(st.next_feed_at, Some(500), "its next attempt still stands");
    }

    #[test]
    fn new_mirrors_reset_the_backoff_of_transient_failures() {
        let e = entries();
        let iv = Duration::from_secs(2 * HOUR);
        let now = 1_000_000;
        // Every mirror was down for a while: book 1 failed twice, the feed backs off 8 h.
        let mut st = FeedState { mirrors: Some("old-mirrors".into()), ..FeedState::default() };
        st.failed(1, "HTTP 503", Transient, iv, now - 3 * HOUR);
        st.failed(1, "HTTP 503", Transient, iv, now - HOUR);
        st.schedule_next(iv, now);
        assert_eq!(st.next_feed_at, Some(now + 8 * HOUR));
        // Book 2: once not a usable book, twice transient. Book 3: gone.
        st.failed(2, "not a Gutenberg text", Invalid, iv, now);
        st.failed(2, "HTTP 503", Transient, iv, now);
        st.failed(2, "HTTP 503", Transient, iv, now);
        st.failed(3, "HTTP 404", Gone, iv, now);
        let gone = st.failures[&3].clone();

        assert_eq!(st.use_mirrors("old-mirrors", iv, now), MirrorsChange::Same);
        assert_eq!(st.next_feed_at, Some(now + 8 * HOUR), "the same mirrors: the backoff stands");

        assert_eq!(st.use_mirrors("new-mirrors", iv, now), MirrorsChange::BackoffReset);
        assert_eq!(st.mirrors.as_deref(), Some("new-mirrors"));
        assert_eq!(st.consecutive_failures, 0);
        assert_eq!(st.next_feed_at, Some(now + MIRRORS_CHANGED_DELAY.as_secs()), "the next attempt within a minute");
        assert!(MIRRORS_CHANGED_DELAY <= Duration::from_secs(60));
        assert!(!st.failures.contains_key(&1), "only transient failures: forgotten");
        assert_eq!(next_book(&e, &st, &|_| false, now + 10).unwrap().id, 1, "and it is next in line again");
        let f = &st.failures[&2];
        assert_eq!((f.attempts, f.invalid), (1, 1), "the book's own failure stands");
        assert_eq!(f.retry_at, now + 2 * 2 * HOUR, "its backoff counted from now, without the transient attempts");
        assert_eq!(st.failures[&3], gone, "gone stays gone");
        // Recorded once: a restart with the same mirrors changes nothing.
        let saved = st.clone();
        assert_eq!(st.use_mirrors("new-mirrors", iv, now + 5), MirrorsChange::Same);
        assert_eq!(st, saved);

        // A feed that wasn't failing keeps its time: at most one book per interval.
        let mut st = FeedState { mirrors: Some("a".into()), ..FeedState::default() };
        st.schedule_next(iv, now);
        assert_eq!(st.use_mirrors("b", iv, now), MirrorsChange::Recorded);
        assert_eq!(st.next_feed_at, Some(now + 2 * HOUR));
        // A backoff that ends sooner than the delay isn't postponed.
        let mut st = FeedState { consecutive_failures: 1, next_feed_at: Some(now + 3), ..FeedState::default() };
        assert_eq!(st.use_mirrors("b", iv, now), MirrorsChange::BackoffReset);
        assert_eq!(st.next_feed_at, Some(now + 3));
    }

    #[test]
    fn a_state_file_from_before_mirrors_loads_and_its_backoff_is_reset() {
        // As the deployed 0.7 Observatory writes it after gutenberg.org answered 503 twice.
        let dir = tempfile::tempdir().unwrap();
        let old = r#"{
  "next_feed_at": 1764700000,
  "consecutive_failures": 2,
  "failures": {
    "74": {"attempts": 2, "invalid": 0, "gone": false, "retry_at": 1764714400,
           "reason": "https://www.gutenberg.org/cache/epub/74/pg74.txt: HTTP 503 Service Unavailable"}
  },
  "last_learned": {"title": "The War of the Worlds by H. G. Wells", "origin": "gutenberg:36", "chunks": 412, "at": 1764600000},
  "seeded": true
}"#;
        std::fs::write(dir.path().join(STATE_FILE), old).unwrap();
        let mut st = FeedState::load(dir.path());
        assert!(st.seeded && st.consecutive_failures == 2 && st.failures.contains_key(&74), "loaded, not reset to the default: {st:?}");
        assert_eq!(st.mirrors, None);
        assert_eq!(st.last_learned.as_ref().unwrap().mirror, None);
        let now = 1_764_690_000;
        assert_eq!(st.use_mirrors("abc", Duration::from_secs(2 * HOUR), now), MirrorsChange::BackoffReset);
        assert_eq!(st.next_feed_at, Some(now + MIRRORS_CHANGED_DELAY.as_secs()));
        assert!(st.failures.is_empty());
        st.save(dir.path());
        let again = FeedState::load(dir.path());
        assert_eq!(again, st);
        assert_eq!(again.mirrors.as_deref(), Some("abc"));
        // A brand-new state just records the mirrors.
        assert_eq!(FeedState::default().use_mirrors("abc", Duration::from_secs(60), now), MirrorsChange::Recorded);
    }

    fn pace(bootstrap: usize) -> Pace {
        Pace { bootstrap, interval: Duration::from_secs(2 * HOUR), spacing: Duration::from_secs(10) }
    }

    #[test]
    fn a_bootstrap_goes_back_to_back_until_downloads_keep_failing() {
        let e = entries();
        let mut st = FeedState::default();
        let mut learned: HashSet<u64> = HashSet::new();
        // Book 1 learned: book 2 (in the bootstrap set of 3) follows 10 s later.
        learned.insert(1);
        assert_eq!(plan_next(&mut st, &e, &|id| learned.contains(&id), Ok(()), pace(3), 0), 10);
        // A 404 is the book's problem, not the server's: on to book 3, 10 s later.
        st.failed(2, "HTTP 404", Gone, pace(3).interval, 10);
        assert_eq!(plan_next(&mut st, &e, &|id| learned.contains(&id), Err(Gone), pace(3), 10), 20);
        // One network error: maybe a blip, try the next bootstrap book (none left but 3 itself,
        // which now waits out its backoff: so the feed interval).
        st.failed(3, "connection refused", Transient, pace(3).interval, 20);
        assert_eq!(plan_next(&mut st, &e, &|id| learned.contains(&id), Err(Transient), pace(3), 20), 20 + 2 * 2 * HOUR);
        // With more books left: one blip goes on quickly, two in a row back off.
        let mut st = FeedState::default();
        st.failed(1, "connection refused", Transient, pace(4).interval, 0);
        assert_eq!(plan_next(&mut st, &e, &|_| false, Err(Transient), pace(4), 0), 10);
        st.failed(2, "connection refused", Transient, pace(4).interval, 10);
        let at = plan_next(&mut st, &e, &|_| false, Err(Transient), pace(4), 10);
        assert_eq!(at, 10 + 4 * 2 * HOUR, "the server is down: a stretched interval");
        assert_eq!(st.next_feed_at, Some(at), "persisted with the state, so a restart waits for it too");
        // After the bootstrap set, the feed's own pace.
        let mut st = FeedState::default();
        assert_eq!(plan_next(&mut st, &e, &|id| id <= 3, Ok(()), pace(3), 0), 2 * HOUR);
        assert_eq!(plan_next(&mut st, &e, &|_| false, Ok(()), pace(0), 0), 2 * HOUR);
        // The spacing is never longer than the interval.
        let fast = Pace { bootstrap: 4, interval: Duration::from_secs(3), spacing: Duration::from_secs(10) };
        assert_eq!(plan_next(&mut FeedState::default(), &e, &|_| false, Ok(()), fast, 0), 3);
    }

    #[test]
    fn bootstrap_pending_ignores_books_given_up_on() {
        let e = entries();
        let mut st = FeedState::default();
        assert!(bootstrap_pending(&e, 2, &st, &|id| id == 1));
        st.failed(2, "HTTP 404", Gone, Duration::from_secs(60), 0);
        assert!(!bootstrap_pending(&e, 2, &st, &|id| id == 1));
        st.failed(1, "HTTP 503", Transient, Duration::from_secs(60), 0);
        assert!(bootstrap_pending(&e, 2, &st, &|_| false), "a transient failure keeps it pending");
    }
}
