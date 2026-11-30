//! The continuous learner: seed the public brain, then learn the next book on the reading
//! list every `--feed-interval`.
//!
//! - **Seed**: when the store is empty, the `pg<id>.txt` books of `--seed-corpus` are learned
//!   one by one. Without a seed corpus, the first `--bootstrap` books of the feed are fetched
//!   back to back instead (one download at a time, [`BOOTSTRAP_SPACING`] apart).
//! - **Feed**: then one book per interval, at most one download per interval. A failed
//!   download is skipped and retried later with exponential backoff (an unreachable server
//!   also stretches the interval, up to 4×); a book that can't work (404, not a Gutenberg
//!   text) is given up on.
//! - **Resume**: `observatory.state.json` (next feed time, failures) and the provenance file
//!   survive restarts. Books already learned are skipped; a book that was downloaded but not
//!   learned (a crash mid-learn) is learned from its file without downloading again.
//!
//! Every book is learned through [`Sage::learn`] (locked, atomic save) with a
//! [`ProgressSink`] that turns each embedding batch into a `learn` event with the new points.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::events::{flat_positions, LastLearned, LearnEvent, LearnPhase, Learning, ObsEvent, SourceRef};
use super::feed::{self, DownloadError, Feed, FeedEntry, PUBLIC_DIR};
use super::guard::{origin_of_source, write_atomic, Provenance, ProvenanceItem};
use super::layout::{MapLayout, PcaBasis};
use super::server::{public_config, Shared};
use super::snapshot::source_color;
use super::{log, now_secs, ObserveConfig};
use crate::app::{FileOutcome, LearnOptions, LearnProgress, PathFilter, ProgressSink, Sage};

/// Feed state next to the store.
pub const STATE_FILE: &str = "observatory.state.json";
/// Minimum time between two downloads while bootstrapping.
pub const BOOTSTRAP_SPACING: Duration = Duration::from_secs(10);
/// A book is given up on after this many failed attempts.
pub const MAX_ATTEMPTS: u32 = 6;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FeedState {
    /// Unix seconds of the next feed attempt.
    pub next_feed_at: Option<u64>,
    /// Failed attempts in a row (any book): stretches the interval.
    pub consecutive_failures: u32,
    pub failures: BTreeMap<u64, Failure>,
    pub last_learned: Option<LastLearned>,
    /// The seed corpus (or the bootstrap books) has been gone through once.
    #[serde(default)]
    pub seeded: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    pub attempts: u32,
    /// Unix seconds; not tried before then.
    pub retry_at: u64,
    /// Never retried.
    pub permanent: bool,
    pub reason: String,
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
    pub fn failed(&mut self, id: u64, reason: &str, permanent: bool, interval: Duration, now: u64) {
        let f = self.failures.entry(id).or_insert(Failure { attempts: 0, retry_at: 0, permanent: false, reason: String::new() });
        f.attempts += 1;
        f.reason = reason.chars().take(300).collect();
        f.permanent = permanent || f.attempts >= MAX_ATTEMPTS;
        // 2, 4, 8, … intervals.
        f.retry_at = now + interval.as_secs().saturating_mul(1 << f.attempts.min(10));
        self.consecutive_failures += 1;
    }

    /// When to try next after an attempt: one interval, stretched up to 4× while attempts keep
    /// failing (the server is probably down).
    pub fn schedule_next(&mut self, interval: Duration, now: u64) -> u64 {
        let factor = 1u64 << self.consecutive_failures.min(2);
        let at = now + interval.as_secs().max(1) * factor;
        self.next_feed_at = Some(at);
        at
    }
}

/// The next book to learn: the first on the list that isn't learned yet and isn't waiting out
/// a failure. `learned` says whether an id is in the store.
pub fn next_book<'a>(entries: &'a [FeedEntry], state: &FeedState, learned: &dyn Fn(u64) -> bool, now: u64) -> Option<&'a FeedEntry> {
    entries.iter().find(|e| {
        !learned(e.id) && state.failures.get(&e.id).is_none_or(|f| !f.permanent && f.retry_at <= now)
    })
}

/// Books on the list not learned yet and not given up on.
pub fn remaining(entries: &[FeedEntry], state: &FeedState, learned: &dyn Fn(u64) -> bool) -> usize {
    entries.iter().filter(|e| !learned(e.id) && !state.failures.get(&e.id).is_some_and(|f| f.permanent)).count()
}

struct Learner {
    shared: Arc<Shared>,
    cfg: ObserveConfig,
    feed: Feed,
    writer: Arc<Mutex<Sage>>,
    state: FeedState,
    client: reqwest::Client,
}

/// Run the learner until the task is aborted.
pub async fn run(shared: Arc<Shared>, cfg: ObserveConfig, feed: Feed) {
    let writer = Sage::open_at(&cfg.data_dir)
        .expect("opening a Sage never fails")
        .with_config(public_config())
        .with_reranking(false)
        .with_lock_wait(Duration::from_secs(60))
        .with_notice_sink(log);
    let state = FeedState::load(&cfg.data_dir);
    let mut l = Learner { shared, cfg, feed, writer: Arc::new(Mutex::new(writer)), state, client: feed::http_client() };
    l.publish_progress();
    l.fetch_reranker().await;
    l.seed().await;
    loop {
        let now = now_secs();
        let at = match l.state.next_feed_at {
            Some(at) => at,
            None => l.state.schedule_next(l.cfg.feed_interval, now),
        };
        l.publish_progress();
        if at > now {
            tokio::time::sleep(Duration::from_secs(at - now)).await;
        }
        let now = now_secs();
        let learned = l.learned_ids();
        let Some(entry) = next_book(l.feed.entries(), &l.state, &|id| learned.contains(&id), now).cloned() else {
            if remaining(l.feed.entries(), &l.state, &|id| learned.contains(&id)) == 0 {
                log("the reading list is done; nothing more to learn");
                l.state.next_feed_at = None;
                l.publish_progress();
                std::future::pending::<()>().await;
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
        let ok = l.learn_entry(&entry, origin).await;
        let now = now_secs();
        if ok {
            l.state.consecutive_failures = 0;
            l.state.failures.remove(&entry.id);
        }
        l.state.schedule_next(l.cfg.feed_interval, now);
        l.state.save(&l.cfg.data_dir);
    }
}

impl Learner {
    fn data_dir(&self) -> &Path {
        &self.cfg.data_dir
    }

    fn book_path(&self, id: u64) -> PathBuf {
        self.data_dir().join(PUBLIC_DIR).join(format!("pg{id}.txt"))
    }

    /// Ids of the feed books in the store.
    fn learned_ids(&self) -> std::collections::HashSet<u64> {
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
                let s = Arc::clone(&self.shared);
                let _ = tokio::task::spawn_blocking(move || s.refresh()).await;
            }
            Ok(Err(e)) => log(&format!("warning: no reranker, search ranks without it: {e}")),
            Err(e) => log(&format!("warning: reranker download failed: {e}")),
        }
    }

    /// Learn the seed corpus (or bootstrap from the feed) when the store is empty, and finish
    /// a seed that a restart interrupted: books already learned are skipped.
    async fn seed(&mut self) {
        let empty = self.shared.reader().store().ok().flatten().is_none_or(|s| s.is_empty());
        if self.state.seeded && !empty {
            return;
        }
        let learned_before = self.learned_ids();
        if let Some(dir) = self.cfg.seed_corpus.clone() {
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
                    Ok(staged) => {
                        if self.learn_file(&staged, &entry).await {
                            learned += 1;
                        }
                    }
                    Err(e) => log(&format!("seed: skipped {}: {e}", path.display())),
                }
            }
            log(&format!("seeded {learned} books"));
            self.state.seeded = true;
            self.state.save(self.data_dir());
            return;
        }
        if self.cfg.bootstrap == 0 {
            return;
        }
        let entries: Vec<FeedEntry> =
            self.feed.entries().iter().take(self.cfg.bootstrap).filter(|e| !learned_before.contains(&e.id)).cloned().collect();
        log(&format!("bootstrap: fetching {} of the first {} books of the feed", entries.len(), self.cfg.bootstrap));
        let origin = if matches!(self.feed, Feed::Dir { .. }) { "feed-dir" } else { "feed" };
        for (i, entry) in entries.iter().enumerate() {
            if i > 0 && matches!(self.feed, Feed::List { .. }) {
                tokio::time::sleep(BOOTSTRAP_SPACING).await;
            }
            self.learn_entry(entry, origin).await;
        }
        self.state.consecutive_failures = 0;
        self.state.seeded = true;
        self.state.save(self.data_dir());
    }

    /// Get one feed book onto disk (download, or copy from the feed directory, or the file a
    /// crash left behind) and learn it. Records failures in the state.
    async fn learn_entry(&mut self, entry: &FeedEntry, origin: &str) -> bool {
        let now = now_secs();
        let interval = self.cfg.feed_interval;
        let staged = match self.staged_unlearned(entry.id) {
            Some(p) => Ok(p),
            None => match self.feed.clone() {
                Feed::Dir { dir, .. } => self.stage_local(&dir.join(format!("pg{}.txt", entry.id)), entry, origin).map_err(|e| (e, true)),
                Feed::List { base, .. } => {
                    log(&format!("downloading {} (Gutenberg #{})", entry.display_title(), entry.id));
                    match feed::download(&self.client, &base, entry.id).await {
                        Ok(raw) => self.stage_bytes(entry, &raw, origin).map_err(|e| (e, true)),
                        Err(DownloadError::Transient(e)) => Err((e, false)),
                        Err(DownloadError::Permanent(e)) => Err((e, true)),
                    }
                }
            },
        };
        match staged {
            Ok(path) => {
                if self.learn_file(&path, entry).await {
                    true
                } else {
                    self.state.failed(entry.id, "could not be learned", false, interval, now);
                    false
                }
            }
            Err((reason, permanent)) => {
                log(&format!("feed: skipped Gutenberg #{}: {reason}", entry.id));
                self.state.failed(entry.id, &reason, permanent, interval, now);
                false
            }
        }
    }

    /// A book file already staged and vouched for, but not in the store (a crash mid-learn).
    fn staged_unlearned(&self, id: u64) -> Option<PathBuf> {
        let path = self.book_path(id);
        let bytes = std::fs::read(&path).ok()?;
        let prov = Provenance::load(self.data_dir()).ok()?;
        (prov.books.get(&id)?.sha256 == crate::ingest::content_hash(&bytes)).then_some(path)
    }

    fn stage_local(&self, path: &Path, entry: &FeedEntry, origin: &str) -> Result<PathBuf, String> {
        let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.stage_bytes(entry, &raw, origin)
    }

    /// Check a book ([`feed::prepare_book`]), write it to `public/gutenberg/pg<id>.txt` and
    /// record its provenance.
    fn stage_bytes(&self, entry: &FeedEntry, raw: &[u8], origin: &str) -> Result<PathBuf, String> {
        let listed = feed::builtin().into_iter().find(|e| e.id == entry.id).or_else(|| Some(entry.clone()));
        let bytes = feed::prepare_book(entry.id, raw, listed.as_ref())?;
        let path = self.book_path(entry.id);
        write_atomic(&path, &bytes)?;
        let mut prov = Provenance::load(self.data_dir())?;
        prov.version = 1;
        prov.books.insert(
            entry.id,
            ProvenanceItem {
                id: entry.id,
                title: entry.display_title(),
                origin: origin.to_string(),
                url: entry.url(),
                sha256: crate::ingest::content_hash(&bytes),
                added_at: now_secs(),
            },
        );
        prov.save(self.data_dir())?;
        Ok(path)
    }

    /// Learn one staged book with live events. True when it is in the store.
    async fn learn_file(&mut self, path: &Path, entry: &FeedEntry) -> bool {
        let shared = Arc::clone(&self.shared);
        let watch = Arc::new(Watch::new(Arc::clone(&shared), entry.display_title()));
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
        let file = path.to_path_buf();
        let started = std::time::Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            let mut w = writer.lock().unwrap_or_else(|p| p.into_inner());
            w.learn(&[file], &opts)
        })
        .await;
        let report = match result {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                log(&format!("learning {} failed: {e}", entry.display_title()));
                watch.finish_failed();
                return false;
            }
            Err(e) => {
                log(&format!("learning {} panicked: {e}", entry.display_title()));
                watch.finish_failed();
                return false;
            }
        };
        let Some(file) = report.files.first() else {
            watch.finish_failed();
            return false;
        };
        let chunks = match &file.outcome {
            FileOutcome::Added { chunks } | FileOutcome::Replaced { chunks, .. } => *chunks,
            FileOutcome::Unchanged => 0,
            FileOutcome::Skipped { reason } | FileOutcome::Failed { reason } => {
                log(&format!("{} was not learned: {reason}", entry.display_title()));
                watch.finish_failed();
                return false;
            }
        };
        let s = Arc::clone(&self.shared);
        let _ = tokio::task::spawn_blocking(move || s.refresh()).await;
        let title = file.title.clone().unwrap_or_else(|| entry.display_title());
        log(&format!("learned {title}: {chunks} memories in {:.1} s", started.elapsed().as_secs_f64()));
        let last = LastLearned { title, origin: format!("gutenberg:{}", entry.id), chunks, at: now_secs() };
        self.state.last_learned = Some(last.clone());
        self.state.save(self.data_dir());
        {
            let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
            live.learning = None;
            live.last_learned = Some(last);
        }
        watch.finish_done(chunks);
        self.publish_progress();
        true
    }
}

/// Turns [`LearnProgress`] into `learn` events and the status panel's "currently learning".
struct Watch {
    shared: Arc<Shared>,
    fallback_title: String,
    inner: Mutex<WatchInner>,
}

#[derive(Default)]
struct WatchInner {
    source: Option<SourceRef>,
    total: usize,
    done: usize,
    /// Points embedded before the layout had a basis (the very first book): placed once the
    /// provisional basis is fitted.
    unplaced: Vec<(u64, Vec<f32>)>,
}

/// Rows needed to fit a provisional basis for the very first book.
const PROVISIONAL_ROWS: usize = 48;

impl Watch {
    fn new(shared: Arc<Shared>, fallback_title: String) -> Self {
        Watch { shared, fallback_title, inner: Mutex::new(WatchInner::default()) }
    }

    fn on(&self, p: &LearnProgress<'_>) {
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
        let index = sources.iter().position(|s| s.source == source).unwrap_or(sources.len());
        let title = if title.trim().is_empty() { self.fallback_title.clone() } else { title.to_string() };
        let src = SourceRef { index, title: title.clone(), color: source_color(index), origin: origin_of_source(source) };
        let now = now_secs();
        {
            let mut w = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            *w = WatchInner { source: Some(src.clone()), total: chunks, done: 0, unplaced: Vec::new() };
        }
        {
            let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
            live.learning = Some(Learning { title: title.clone(), origin: src.origin.clone(), done: 0, total: chunks, started_at: now });
        }
        log(&format!("learning {title}: {chunks} passages"));
        self.shared.emit(ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Start,
            source: src,
            ids: Vec::new(),
            positions: Vec::new(),
            done: 0,
            total: chunks,
            at: now,
        }));
        self.shared.emit_status();
    }

    fn embedded(&self, ids: &[u64], vectors: &[Vec<f32>], done: usize, total: usize) {
        let normalised: Vec<Vec<f32>> = vectors
            .iter()
            .map(|v| {
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if n > 0.0 { v.iter().map(|x| x / n).collect() } else { v.clone() }
            })
            .collect();
        let mut w = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        w.done = done;
        w.total = total;
        let Some(src) = w.source.clone() else { return };

        let has_basis = self.shared.layout.read().unwrap_or_else(|p| p.into_inner()).basis().is_some();
        let mut batch: Vec<(u64, Vec<f32>)> = ids.iter().copied().zip(normalised).collect();
        if !has_basis {
            w.unplaced.append(&mut batch);
            if w.unplaced.len() < PROVISIONAL_ROWS && done < total {
                self.update_learning(done, total);
                return;
            }
            let dim = w.unplaced[0].1.len();
            let rows: Vec<f32> = w.unplaced.iter().flat_map(|(_, v)| v.iter().copied()).collect();
            let embedder = self.shared.reader().embedder_id().ok().flatten().unwrap_or("provisional").to_string();
            if let Some(b) = PcaBasis::fit(&rows, dim, &embedder) {
                self.shared.layout.write().unwrap_or_else(|p| p.into_inner()).set_provisional(b);
            }
            batch = std::mem::take(&mut w.unplaced);
        }
        let layout = self.shared.layout.read().unwrap_or_else(|p| p.into_inner());
        let points: Vec<[f32; 3]> = batch.iter().map(|(_, v)| layout.place(v).unwrap_or([0.5, 0.5, 0.5])).collect();
        drop(layout);
        drop(w);
        self.update_learning(done, total);
        self.shared.emit(ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Batch,
            source: src,
            ids: batch.iter().map(|(id, _)| *id).collect(),
            positions: flat_positions(&points),
            done,
            total,
            at: now_secs(),
        }));
    }

    fn update_learning(&self, done: usize, total: usize) {
        let mut live = self.shared.live.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(l) = live.learning.as_mut() {
            l.done = done;
            l.total = total;
        }
    }

    fn finish(&self, phase: LearnPhase, chunks: usize) {
        let w = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let Some(src) = w.source.clone() else { return };
        let total = if phase == LearnPhase::Done { chunks } else { w.total };
        let done = if phase == LearnPhase::Done { chunks } else { w.done };
        drop(w);
        if phase == LearnPhase::Failed {
            self.shared.live.lock().unwrap_or_else(|p| p.into_inner()).learning = None;
        }
        // Points of a stored book are in the next snapshot with exactly these ids.
        self.shared.emit(ObsEvent::Learn(LearnEvent { phase, source: src, ids: Vec::new(), positions: Vec::new(), done, total, at: now_secs() }));
        self.shared.emit_status();
    }

    fn finish_done(&self, chunks: usize) {
        self.finish(LearnPhase::Done, chunks);
    }

    fn finish_failed(&self) {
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
        st.failed(2, "HTTP 503", false, iv, 100);
        assert_eq!(st.failures[&2].retry_at, 100 + 120, "first retry after two intervals");
        assert_eq!(next_book(&e, &st, &learned, 100).unwrap().id, 3, "2 waits out its backoff");
        assert_eq!(next_book(&e, &st, &learned, 220).unwrap().id, 2, "then it's retried");
        st.failed(3, "HTTP 404", true, iv, 100);
        assert_eq!(next_book(&e, &st, &|id| id <= 2, 10_000).unwrap().id, 4, "3 is given up on");
        assert_eq!(remaining(&e, &st, &learned), 2);
        assert!(next_book(&e, &st, &|id| id != 3, 10_000).is_none());
    }

    #[test]
    fn repeated_failures_back_off_and_give_up() {
        let mut st = FeedState::default();
        let iv = Duration::from_secs(10);
        let mut last = 0;
        for i in 0..MAX_ATTEMPTS {
            st.failed(7, "down", false, iv, 1000);
            let f = &st.failures[&7];
            assert!(f.retry_at > last, "backoff grows");
            last = f.retry_at;
            assert_eq!(f.permanent, i + 1 >= MAX_ATTEMPTS);
        }
        // The interval stretches while everything fails, up to 4×.
        assert_eq!(st.schedule_next(iv, 0), 40);
        st.consecutive_failures = 0;
        assert_eq!(st.schedule_next(iv, 0), 10);
    }

    #[test]
    fn state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = FeedState::default();
        st.schedule_next(Duration::from_secs(7200), 50);
        st.failed(9, "x", false, Duration::from_secs(7200), 50);
        st.last_learned = Some(LastLearned { title: "T".into(), origin: "gutenberg:1".into(), chunks: 3, at: 4 });
        st.save(dir.path());
        assert_eq!(FeedState::load(dir.path()), st);
        assert_eq!(FeedState::load(&dir.path().join("missing")), FeedState::default());
    }
}
