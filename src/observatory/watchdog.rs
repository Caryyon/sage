//! The learning loops' watchdog: a loop that stops making progress is reported, and
//! `/live/healthz` fails so the pod is restarted, instead of the server sitting silently stuck.
//!
//! Each learning loop (the books, the shelves) holds a [`Heart`] and beats it whenever it makes
//! progress: a download answered, a batch of passages embedded, a book learned and saved. A
//! deliberate wait (sleeping until the next scheduled item, a backoff) counts as alive until it
//! is due ([`Heart::sleeping_until`]); a loop with nothing left to do is never stale
//! ([`Heart::done`]). Waiting for a lock that another loop holds ([`lock_patiently`]: the store
//! writer, the background threads) counts as alive only while another loop is really working;
//! being blocked inside one step (a learn, a save, a refit, a fetch) does not.
//!
//! A loop whose last sign of life is older than the threshold (`--watchdog`, default 45 min)
//! is stale: [`Watchdog::check`] logs it loudly (and earlier, at half the threshold, that it is
//! late), and `/live/healthz` answers 503 naming it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// `--watchdog`'s default. The longest step without a heartbeat measured on 2 slow CPUs is
/// a few minutes (docs/observatory.md, "Watchdog"); this leaves a wide margin.
pub const DEFAULT_THRESHOLD: Duration = Duration::from_secs(45 * 60);

/// How often a thread waiting for a lock looks again.
const POLL: Duration = Duration::from_millis(200);

/// One loop's health, for `/live/api/status` and the `status` event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopHealth {
    pub name: String,
    /// Seconds since its last sign of life (0 while a deliberate wait isn't due yet).
    pub age_s: u64,
    /// `working`, `waiting` (for a lock another loop holds), `sleeping` (until its next item) or `done`.
    pub state: String,
    /// What it is doing (or was, when it last showed life).
    pub doing: String,
    /// The longest stretch without a sign of life so far (seconds): how close it came.
    pub longest_s: u64,
    /// Older than the threshold: `/live/healthz` fails.
    pub stale: bool,
}

#[derive(Clone, Debug)]
struct Beat {
    /// Last sign of life: progress, the start of a deliberate wait, or waiting behind a working loop.
    alive_at: Instant,
    /// Last real progress.
    worked_at: Instant,
    /// In a deliberate wait until then.
    until: Option<Instant>,
    waiting: bool,
    done: bool,
    doing: String,
    longest: Duration,
    /// 0 fine, 1 reported late, 2 reported stale.
    reported: u8,
}

impl Beat {
    fn since(&self) -> Instant {
        self.until.map_or(self.alive_at, |u| u.max(self.alive_at))
    }

    fn age(&self, now: Instant) -> Duration {
        if self.done {
            return Duration::ZERO;
        }
        now.saturating_duration_since(self.since())
    }

    fn state(&self, now: Instant) -> &'static str {
        if self.done {
            "done"
        } else if self.until.is_some_and(|u| u > now) {
            "sleeping"
        } else if self.waiting {
            "waiting"
        } else {
            "working"
        }
    }
}

#[derive(Debug)]
struct Loops {
    threshold: Duration,
    beats: BTreeMap<String, Beat>,
}

/// The loops' heartbeats. Shared by the loops, `/live/healthz` and the status.
#[derive(Debug)]
pub struct Watchdog {
    inner: Mutex<Loops>,
}

impl Watchdog {
    /// `threshold` zero: never stale (the watchdog is off; heartbeats are still shown).
    pub fn new(threshold: Duration) -> Arc<Self> {
        Arc::new(Watchdog { inner: Mutex::new(Loops { threshold, beats: BTreeMap::new() }) })
    }

    fn lock(&self) -> MutexGuard<'_, Loops> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn threshold(&self) -> Duration {
        self.lock().threshold
    }

    pub fn set_threshold(&self, threshold: Duration) {
        self.lock().threshold = threshold;
    }

    /// Watch loop `name` (alive from now on).
    pub fn heart(self: &Arc<Self>, name: &str) -> Heart {
        let now = Instant::now();
        self.lock().beats.insert(
            name.to_string(),
            Beat { alive_at: now, worked_at: now, until: None, waiting: false, done: false, doing: "starting".into(), longest: Duration::ZERO, reported: 0 },
        );
        Heart { dog: Arc::clone(self), name: Arc::from(name) }
    }

    fn update(&self, name: &str, f: impl FnOnce(&mut Beat, Instant, &BTreeMap<String, Beat>, Duration) -> bool, doing: &str) {
        let now = Instant::now();
        let mut loops = self.lock();
        let threshold = loops.threshold;
        let Some(mut beat) = loops.beats.remove(name) else { return };
        let before = beat.since();
        let alive = f(&mut beat, now, &loops.beats, threshold);
        if alive {
            beat.longest = beat.longest.max(now.saturating_duration_since(before));
            if beat.reported > 0 && !beat.done {
                super::log(&format!("watchdog: the {name} loop is moving again ({doing})"));
            }
            beat.reported = 0;
            if beat.doing != doing {
                beat.doing = doing.to_string();
            }
        }
        loops.beats.insert(name.to_string(), beat);
    }

    /// Every loop's health, by name.
    pub fn health(&self) -> Vec<LoopHealth> {
        let now = Instant::now();
        let loops = self.lock();
        loops.beats.iter().map(|(name, b)| health_of(name, b, now, loops.threshold)).collect()
    }

    /// The loops stale now (empty: all is well).
    pub fn stale(&self) -> Vec<LoopHealth> {
        self.health().into_iter().filter(|h| h.stale).collect()
    }

    /// Log a loop that is late (half the threshold) or stale, once each; the loops stale now.
    pub fn check(&self) -> Vec<LoopHealth> {
        let now = Instant::now();
        let mut loops = self.lock();
        let threshold = loops.threshold;
        let mut stale = Vec::new();
        for (name, b) in loops.beats.iter_mut() {
            let h = health_of(name, b, now, threshold);
            let age = b.age(now);
            if h.stale {
                if b.reported < 2 {
                    super::log(&format!(
                        "WATCHDOG: the {name} loop is STUCK: no sign of life for {} (last: {}); /live/healthz answers 503 so the pod is restarted",
                        minutes(age),
                        b.doing
                    ));
                    b.reported = 2;
                }
                stale.push(h);
            } else if !threshold.is_zero() && age >= threshold / 2 && b.reported < 1 {
                super::log(&format!(
                    "watchdog: warning: the {name} loop is late: no sign of life for {} (last: {}); stale after {}",
                    minutes(age),
                    b.doing,
                    minutes(threshold)
                ));
                b.reported = 1;
            }
        }
        stale
    }
}

fn health_of(name: &str, b: &Beat, now: Instant, threshold: Duration) -> LoopHealth {
    let age = b.age(now);
    LoopHealth {
        name: name.to_string(),
        age_s: age.as_secs(),
        state: b.state(now).to_string(),
        doing: b.doing.clone(),
        longest_s: b.longest.as_secs(),
        stale: !threshold.is_zero() && age > threshold,
    }
}

/// "47 min", "12 s".
pub fn minutes(d: Duration) -> String {
    if d.as_secs() >= 120 {
        format!("{} min", d.as_secs() / 60)
    } else {
        format!("{:.0} s", d.as_secs_f64())
    }
}

/// One loop's heartbeat. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Heart {
    dog: Arc<Watchdog>,
    name: Arc<str>,
}

impl Heart {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Progress (`doing`: what it is doing now).
    pub fn beat(&self, doing: &str) {
        self.dog.update(
            &self.name,
            |b, now, _, _| {
                b.alive_at = now;
                b.worked_at = now;
                b.until = None;
                b.waiting = false;
                b.done = false;
                true
            },
            doing,
        );
    }

    /// A deliberate wait of `wait`: alive until it is due (and the threshold after).
    pub fn sleeping_until(&self, wait: Duration, doing: &str) {
        self.dog.update(
            &self.name,
            |b, now, _, _| {
                b.alive_at = now;
                b.until = Some(now + wait);
                b.waiting = false;
                true
            },
            doing,
        );
    }

    /// Nothing more to do (the reading list is done): never stale.
    pub fn done(&self, doing: &str) {
        self.dog.update(
            &self.name,
            |b, now, _, _| {
                b.alive_at = now;
                b.until = None;
                b.done = true;
                true
            },
            doing,
        );
    }

    /// Waiting for a lock another loop may hold: alive only while another loop really works
    /// (its last progress within the threshold), so loops waiting for each other, or behind a
    /// stuck holder, still go stale.
    pub fn waiting(&self, doing: &str) {
        self.dog.update(
            &self.name,
            |b, now, others, threshold| {
                b.waiting = true;
                b.until = None;
                let behind_work = others.values().any(|o| !o.done && !o.waiting && (threshold.is_zero() || now.saturating_duration_since(o.worked_at) < threshold));
                if behind_work {
                    b.alive_at = now;
                }
                behind_work
            },
            doing,
        );
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Heart>> = const { RefCell::new(None) };
}

/// Run blocking `f` with `heart` as this thread's loop ([`lock_patiently`] beats it).
pub fn with_heart<R>(heart: Option<&Heart>, f: impl FnOnce() -> R) -> R {
    let before = CURRENT.with(|c| c.replace(heart.cloned()));
    struct Restore(Option<Heart>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            CURRENT.with(|c| *c.borrow_mut() = before);
        }
    }
    let _restore = Restore(before);
    f()
}

/// This thread's loop, if [`with_heart`] set one.
pub fn current() -> Option<Heart> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Lock `m`. On a loop's thread ([`with_heart`]), wait by polling and tell the watchdog
/// ([`Heart::waiting`]) meanwhile; elsewhere just lock.
pub fn lock_patiently<'a, T>(m: &'a Mutex<T>, doing: &str) -> MutexGuard<'a, T> {
    let Some(heart) = current() else { return m.lock().unwrap_or_else(|p| p.into_inner()) };
    loop {
        match m.try_lock() {
            Ok(g) => return g,
            Err(TryLockError::Poisoned(p)) => return p.into_inner(),
            Err(TryLockError::WouldBlock) => {
                heart.waiting(doing);
                std::thread::sleep(POLL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Duration = Duration::from_millis(300);

    fn stale_names(d: &Watchdog) -> Vec<String> {
        d.stale().into_iter().map(|h| h.name).collect()
    }

    #[test]
    fn a_loop_blocked_past_the_threshold_is_stale_and_beating_again_heals_it() {
        let d = Watchdog::new(T);
        let books = d.heart("books");
        books.beat("learning a book");
        assert!(d.stale().is_empty());
        std::thread::sleep(T + Duration::from_millis(150));
        assert_eq!(stale_names(&d), ["books"]);
        let h = &d.health()[0];
        assert_eq!((h.state.as_str(), h.doing.as_str()), ("working", "learning a book"));
        assert_eq!(d.check().len(), 1);
        books.beat("learned it");
        assert!(d.stale().is_empty());
        assert!(d.health()[0].longest_s == 0, "under a second");
    }

    #[test]
    fn a_deliberate_wait_is_alive_until_it_is_due_and_done_is_never_stale() {
        let d = Watchdog::new(T);
        let books = d.heart("books");
        let shelves = d.heart("shelves");
        books.sleeping_until(Duration::from_secs(3600), "waiting for the next download");
        shelves.done("nothing to do");
        std::thread::sleep(T + Duration::from_millis(150));
        assert!(d.stale().is_empty());
        let states: Vec<String> = d.health().into_iter().map(|h| h.state).collect();
        assert_eq!(states, ["sleeping", "done"]);
        // Overslept by more than the threshold: stale.
        books.sleeping_until(Duration::from_millis(10), "a short wait");
        std::thread::sleep(T + Duration::from_millis(150));
        assert_eq!(stale_names(&d), ["books"]);
    }

    #[test]
    fn waiting_for_a_lock_is_alive_only_while_another_loop_works() {
        let d = Watchdog::new(T);
        let books = d.heart("books");
        let shelves = d.heart("shelves");
        let start = Instant::now();
        while start.elapsed() < T * 2 {
            shelves.beat("learning a batch");
            books.waiting("waiting for the store writer");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(d.stale().is_empty(), "behind a working loop");
        assert_eq!(d.health()[0].state, "waiting");
        // Both waiting (each behind the other, or behind a stuck holder): both go stale.
        let start = Instant::now();
        while start.elapsed() < T * 2 {
            shelves.waiting("waiting for the background threads");
            books.waiting("waiting for the store writer");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(stale_names(&d), ["books", "shelves"]);
    }

    #[test]
    fn lock_patiently_beats_its_threads_loop_while_it_waits() {
        let d = Watchdog::new(T);
        let books = d.heart("books");
        let shelves = d.heart("shelves");
        let m = Arc::new(Mutex::new(0));
        let held = m.lock().unwrap();
        let (m2, b2) = (Arc::clone(&m), books.clone());
        let waiter = std::thread::spawn(move || with_heart(Some(&b2), || *lock_patiently(&m2, "waiting for the store writer") + 1));
        for _ in 0..12 {
            shelves.beat("learning");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(d.health()[0].state, "waiting");
        assert!(d.stale().is_empty());
        drop(held);
        assert_eq!(waiter.join().unwrap(), 1);
        assert!(current().is_none(), "only on that thread");
    }

    #[test]
    fn a_zero_threshold_turns_it_off() {
        let d = Watchdog::new(Duration::ZERO);
        d.heart("books").beat("x");
        std::thread::sleep(Duration::from_millis(20));
        assert!(d.check().is_empty());
    }
}
