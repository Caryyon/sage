//! The shelves besides books (`--source`): Encyclopedia (Wikipedia), News (Wikinews), Courses
//! (Wikibooks) and Docs ([`sources`]), learned in small batches on a task of their own.
//!
//! Books keep their own pace ([`super::learner`]); the shelves take turns, each at most once per
//! its interval (`--source-interval`), a batch of `--source-batch` documents at a time: fetched
//! one request at a time, written to `public/<kind>/…` and recorded in the provenance file, then
//! learned together (one save). Nothing here can stop the server or the books:
//!
//! - a failed request ends the batch (what was fetched is still learned) and the shelf backs off,
//!   doubling up to [`MAX_BACKOFF`]; the other shelves go on;
//! - a document that can't be used (a stub, gone, refused by the learner) is skipped for good,
//!   with why, in `observatory.shelves.json`;
//! - a panic in a batch is caught and counts as a failure;
//! - the first batch waits [`FIRST_DELAY`]: starting never waits on the network.

use std::collections::{BTreeMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use serde::{Deserialize, Serialize};

use super::events::LastLearned;
use super::feed::{self, DownloadError};
use super::guard::{update_provenance, write_atomic};
use super::server::Shared;
use super::sources::{self, about, docs, doc_key_of_source, doc_path, wiki, DocRecord, Http, Kind, NewDoc};
use super::{background, learner, log, now_secs};
use crate::app::{FileOutcome, LearnOptions, PathFilter, ProgressSink, Sage};

pub const STATE_FILE: &str = "observatory.shelves.json";
/// The longest a failing shelf waits before trying again.
pub const MAX_BACKOFF: u64 = 6 * 3600;
pub const FIRST_DELAY: Duration = Duration::from_secs(60);
/// A shelf with nothing left to read looks again this often (news: `--news-check`).
pub const IDLE_RECHECK: u64 = 24 * 3600;

#[derive(Clone, Debug)]
pub struct Endpoints {
    pub wikipedia: String,
    pub wikinews: String,
    pub wikibooks: String,
    pub codeload: String,
    /// About SAGE: the site.
    pub about: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            wikipedia: wiki::WIKIPEDIA_API.into(),
            wikinews: wiki::WIKINEWS_API.into(),
            wikibooks: wiki::WIKIBOOKS_API.into(),
            codeload: docs::CODELOAD.into(),
            about: about::SITE.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ShelvesConfig {
    /// The shelves turned on (never books: they are always on, on their own task).
    pub kinds: Vec<Kind>,
    /// `--source-cap kind=N`: at most N documents of the kind (default [`default_cap`]).
    pub caps: BTreeMap<Kind, usize>,
    /// `--source-cap docs/<collection>=N`: at most N pages of that collection.
    pub collection_caps: BTreeMap<String, usize>,
    /// `--source-interval [kind=]DURATION`: a shelf's batches are at least this far apart.
    pub intervals: BTreeMap<Kind, Duration>,
    pub interval: Duration,
    pub batch: usize,
    pub news_check: Duration,
    pub endpoints: Endpoints,
    pub first_delay: Duration,
    /// Between two requests.
    pub gap: Duration,
}

impl Default for ShelvesConfig {
    fn default() -> Self {
        ShelvesConfig {
            kinds: Vec::new(),
            caps: BTreeMap::new(),
            collection_caps: BTreeMap::new(),
            intervals: BTreeMap::new(),
            interval: Duration::from_secs(120),
            batch: 10,
            news_check: Duration::from_secs(6 * 3600),
            endpoints: Endpoints::default(),
            first_delay: FIRST_DELAY,
            gap: Duration::from_secs(1),
        }
    }
}

/// Documents of a kind learned at most (`--source-cap`).
pub fn default_cap(kind: Kind) -> usize {
    match kind {
        Kind::Gutenberg => usize::MAX,
        // The Vital Articles (~1,000) and the reading list's companion articles (~700).
        Kind::Wikipedia => 2000,
        Kind::Wikinews => 1000,
        Kind::Wikibooks => 1500,
        Kind::Docs => 2500,
        Kind::About => about::CAP,
    }
}

impl ShelvesConfig {
    /// From the flags: `--source`, `--source-cap`, `--source-interval`, `--source-batch`, `--news-check`.
    pub fn from_flags(sources: &[String], caps: &[String], intervals: &[String], batch: usize, news_check: &str) -> Result<Self, String> {
        let mut c = ShelvesConfig { kinds: sources::parse_sources(sources)?.into_iter().filter(|k| *k != Kind::Gutenberg).collect(), ..Default::default() };
        for cap in caps {
            let (k, n) = cap.split_once('=').ok_or_else(|| format!("--source-cap {cap}: use kind=N"))?;
            let n: usize = n.trim().parse().map_err(|_| format!("--source-cap {cap}: N must be a number"))?;
            if let Some(coll) = k.trim().strip_prefix("docs/") {
                c.collection_caps.insert(coll.to_string(), n);
                continue;
            }
            let kind = Kind::from_name(k.trim()).filter(|k| *k != Kind::Gutenberg).ok_or_else(|| format!("--source-cap {cap}: unknown source"))?;
            c.caps.insert(kind, n);
        }
        for iv in intervals {
            match iv.split_once('=') {
                Some((k, d)) => {
                    let kind = Kind::from_name(k.trim()).ok_or_else(|| format!("--source-interval {iv}: unknown source"))?;
                    c.intervals.insert(kind, feed::parse_duration(d.trim()).map_err(|e| format!("--source-interval {iv}: {e}"))?);
                }
                None => c.interval = feed::parse_duration(iv.trim()).map_err(|e| format!("--source-interval {iv}: {e}"))?,
            }
        }
        if batch == 0 || batch > 100 {
            return Err("--source-batch must be 1 to 100".into());
        }
        c.batch = batch;
        c.news_check = feed::parse_duration(news_check).map_err(|e| format!("--news-check: {e}"))?;
        Ok(c)
    }

    pub fn cap(&self, kind: Kind) -> usize {
        self.caps.get(&kind).copied().unwrap_or(default_cap(kind))
    }

    pub fn interval(&self, kind: Kind) -> Duration {
        self.intervals.get(&kind).copied().unwrap_or(self.interval)
    }
}

// ── State ───────────────────────────────────────────────────────────────────────────────────

/// One document to read: its key (path below `public/`) and what fetching it needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub key: String,
    /// The page title to fetch (wikis), or the document's title (docs).
    pub title: String,
    /// News: the publication date.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub date: String,
    /// Courses: the book; news: the page id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub book: String,
    /// Courses: the chapter's place in its book.
    #[serde(default)]
    pub n: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShelfState {
    #[serde(default)]
    pub next_at: Option<u64>,
    #[serde(default)]
    pub failures_in_a_row: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    /// Documents skipped for good, with why.
    #[serde(default)]
    pub skipped: BTreeMap<String, String>,
    /// What is left to read, in order (news, courses, docs).
    #[serde(default)]
    pub queue: Vec<Item>,
    /// When the list was last fetched (news: the newest articles; courses: the featured books).
    #[serde(default)]
    pub listed_at: Option<u64>,
    /// Courses: the featured books whose chapters are still to be listed.
    #[serde(default)]
    pub books: Vec<String>,
    /// Docs: the collections read from their tarball (id → commit).
    #[serde(default)]
    pub collections: BTreeMap<String, String>,
    /// Documents of this shelf in the store (as of the last batch).
    #[serde(default)]
    pub learned: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShelvesState {
    #[serde(default)]
    pub shelves: BTreeMap<Kind, ShelfState>,
}

impl ShelvesState {
    /// The saved state, or a fresh one (an unreadable file is logged and set aside).
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(STATE_FILE);
        match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                log(&format!("{}: {e}; starting the shelves afresh", path.display()));
                let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                ShelvesState::default()
            }),
            Err(_) => ShelvesState::default(),
        }
    }

    pub fn save(&self, data_dir: &Path) {
        let bytes = serde_json::to_vec_pretty(self).unwrap_or_default();
        if let Err(e) = write_atomic(&data_dir.join(STATE_FILE), &bytes) {
            log(&format!("saving the shelves' state: {e}"));
        }
    }
}

/// After a batch of `kind`: when its next one is due. A failure backs off (the interval doubled
/// per failure in a row, at most [`MAX_BACKOFF`]); a shelf with nothing to do rests.
pub fn schedule(st: &mut ShelfState, outcome: &Result<Batch, String>, interval: Duration, idle_wait: u64, now: u64) -> u64 {
    let base = interval.as_secs().max(1);
    let wait = match outcome {
        Ok(b) => {
            st.failures_in_a_row = 0;
            st.last_error = None;
            if b.idle { idle_wait } else { base }
        }
        Err(e) => {
            st.failures_in_a_row = st.failures_in_a_row.saturating_add(1);
            st.last_error = Some(e.chars().take(300).collect());
            base.saturating_mul(1u64 << st.failures_in_a_row.min(16)).min(MAX_BACKOFF).max(base)
        }
    };
    st.next_at = Some(now + wait);
    now + wait
}

/// The shelf to read next: the one due first, ties to the one after `last` (turns).
pub fn next_shelf(kinds: &[Kind], state: &ShelvesState, last: Option<Kind>, start: u64) -> Option<(Kind, u64)> {
    let pos = last.and_then(|l| kinds.iter().position(|k| *k == l)).map(|p| p + 1).unwrap_or(0);
    (0..kinds.len())
        .map(|i| kinds[(pos + i) % kinds.len()])
        .map(|k| (k, state.shelves.get(&k).and_then(|s| s.next_at).unwrap_or(start)))
        .min_by_key(|(_, at)| *at)
}

// ── A batch ─────────────────────────────────────────────────────────────────────────────────

/// What a batch did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    pub learned: usize,
    pub chunks: usize,
    pub skipped: usize,
    /// Nothing to do (cap reached, or everything read).
    pub idle: bool,
}

/// Everything a batch needs.
pub struct Ctx {
    pub data_dir: PathBuf,
    pub cfg: ShelvesConfig,
    pub http: Http,
    /// Learns staged files; `None` in tests that only stage.
    pub learn: Box<dyn Fn(Vec<PathBuf>, Kind) -> futures::future::BoxFuture<'static, Result<Vec<(PathBuf, Result<usize, String>)>, String>> + Send + Sync>,
    /// The doc keys the store holds.
    pub learned_keys: Box<dyn Fn() -> HashSet<String> + Send + Sync>,
}

fn api(cfg: &ShelvesConfig, kind: Kind) -> &str {
    match kind {
        Kind::Wikinews => &cfg.endpoints.wikinews,
        Kind::Wikibooks => &cfg.endpoints.wikibooks,
        _ => &cfg.endpoints.wikipedia,
    }
}

/// Whether `e` is the network's fault (try again later) rather than the document's.
fn transient(e: &DownloadError) -> bool {
    matches!(e, DownloadError::Transient(_))
}

/// Fill the queue where it needs a listing. `Err`: the listing failed (try later).
async fn discover(ctx: &mut Ctx, kind: Kind, st: &mut ShelfState, have: &HashSet<String>, now: u64) -> Result<(), DownloadError> {
    let known = |st: &ShelfState, key: &str| have.contains(key) || st.skipped.contains_key(key) || st.queue.iter().any(|i| i.key == key);
    match kind {
        Kind::Wikinews => {
            let due = st.listed_at.is_none_or(|at| now >= at + ctx.cfg.news_check.as_secs());
            if due {
                let first = st.listed_at.is_none();
                let limit = if first { wiki::NEWS_INITIAL.min(ctx.cfg.cap(kind)) } else { 50 };
                let api = api(&ctx.cfg, kind).to_string();
                let items = wiki::published_news(&mut ctx.http, &api, wiki::NEWS_CATEGORY, limit).await?;
                let mut fresh: Vec<Item> = Vec::new();
                for n in items {
                    let key = wiki::wikinews_key(&n);
                    if !known(st, &key) {
                        fresh.push(Item { key, title: n.title, date: n.published, book: n.pageid.to_string(), n: 0 });
                    }
                }
                if !first && !fresh.is_empty() {
                    log(&format!("news: {} new article{}", fresh.len(), if fresh.len() == 1 { "" } else { "s" }));
                }
                // Newest first.
                fresh.append(&mut st.queue);
                st.queue = fresh;
                st.listed_at = Some(now);
            }
        }
        Kind::Wikibooks => {
            let api = api(&ctx.cfg, kind).to_string();
            if st.listed_at.is_none() {
                let books = wiki::category_members(&mut ctx.http, &api, wiki::FEATURED_BOOKS, false, 500).await?;
                st.books = books.into_iter().map(|b| b.title).collect();
                st.listed_at = Some(now);
                log(&format!("courses: {} featured books to read", st.books.len()));
            }
            while !st.queue.iter().any(|i| !known_done(st, have, &i.key)) && !st.books.is_empty() {
                let book = st.books[0].clone();
                match wiki::book_chapters(&mut ctx.http, &api, &book).await {
                    Ok(chapters) => {
                        st.books.remove(0);
                        for (n, ch) in chapters.iter().enumerate() {
                            let key = wiki::wikibooks_key(&book, n, ch);
                            if !known(st, &key) {
                                st.queue.push(Item { key, title: ch.clone(), date: String::new(), book: book.clone(), n });
                            }
                        }
                    }
                    Err(e) if !transient(&e) => {
                        st.books.remove(0);
                        st.skipped.insert(format!("wikibooks/{}", sources::slug(&book)), e.to_string());
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Kind::Docs => {
            // Every collection is read from its tarball once (one per batch), before any is learned.
            let next = docs::builtin_docs().into_iter().find(|c| st.collections.get(&c.id) != Some(&c.commit) && !st.skipped.contains_key(&format!("docs/{}", c.id)));
            if let Some(c) = next {
                read_collection(ctx, st, c).await?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn known_done(st: &ShelfState, have: &HashSet<String>, key: &str) -> bool {
    have.contains(key) || st.skipped.contains_key(key)
}

/// Download collection `c`'s tarball, write its pages and record them, and queue them
/// (interleaved with what is queued already).
async fn read_collection(ctx: &mut Ctx, st: &mut ShelfState, mut c: docs::Collection) -> Result<(), DownloadError> {
    if let Some(n) = ctx.cfg.collection_caps.get(&c.id) {
        c.max_pages = c.max_pages.min(*n);
    }
    c.max_pages = c.max_pages.min(ctx.cfg.cap(Kind::Docs));
    let url = docs::tarball_url(&ctx.cfg.endpoints.codeload, &c);
    let tmp = ctx.data_dir.join(format!("docs-{}.tar.gz.part", c.id));
    log(&format!("docs: downloading {} ({}, commit {})", c.title, c.repo, &c.commit[..12]));
    let started = std::time::Instant::now();
    let size = match docs::download_to(&mut ctx.http, &url, &tmp, c.max_bytes).await {
        Ok(n) => n,
        Err(e) if !transient(&e) => {
            st.skipped.insert(format!("docs/{}", c.id), e.to_string());
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let (path, coll, from) = (tmp.clone(), c.clone(), url.clone());
    let read = tokio::task::spawn_blocking(move || background::run(move || docs::pages_from_tarball(&path, &coll, &from))).await;
    let _ = std::fs::remove_file(&tmp);
    let (pages, short) = match read {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            log(&format!("docs: {} not read: {e}", c.title));
            st.skipped.insert(format!("docs/{}", c.id), e);
            return Ok(());
        }
        Err(e) => return Err(DownloadError::Transient(format!("reading the tarball: {e}"))),
    };
    let now = now_secs();
    let staged = stage(&ctx.data_dir, &pages, now).map_err(DownloadError::Transient)?;
    let items: Vec<Item> = staged.iter().map(|(_, r, key)| Item { key: key.clone(), title: r.title.clone(), date: String::new(), book: c.id.clone(), n: 0 }).collect();
    log(&format!(
        "docs: {}: {} pages ready ({} MiB in {:.0} s; {short} too short)",
        c.title,
        items.len(),
        size / 1024 / 1024,
        started.elapsed().as_secs_f64()
    ));
    st.queue = interleave(std::mem::take(&mut st.queue), items);
    st.collections.insert(c.id.clone(), c.commit.clone());
    Ok(())
}

/// `a` and `b` taken in turn.
pub fn interleave<T>(a: Vec<T>, b: Vec<T>) -> Vec<T> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut a, mut b) = (a.into_iter(), b.into_iter());
    loop {
        match (a.next(), b.next()) {
            (None, None) => break,
            (x, y) => out.extend(x.into_iter().chain(y)),
        }
    }
    out
}

/// Write documents and record them (one provenance update). Returns (file, record, key).
pub fn stage(data_dir: &Path, docs: &[NewDoc], now: u64) -> Result<Vec<(PathBuf, DocRecord, String)>, String> {
    let mut out = Vec::new();
    for d in docs {
        match d.stage(data_dir, now) {
            Ok((p, r)) => out.push((p, r, d.key.clone())),
            Err(e) => log(&format!("not staged: {e}")),
        }
    }
    update_provenance(data_dir, |prov| {
        for (_, r, key) in &out {
            prov.documents.insert(key.clone(), r.clone());
        }
    })?;
    Ok(out)
}

/// The next items of a shelf to read (not in the store, not skipped), at most `n`.
fn pending(kind: Kind, st: &ShelfState, have: &HashSet<String>, books: &[u64], n: usize) -> Vec<Item> {
    if kind == Kind::Wikipedia {
        return wiki::wikipedia_reading_list(books, &wiki::builtin_companions(), wiki::builtin_wikipedia())
            .into_iter()
            .map(|e| Item { key: wiki::wikipedia_key(&e.title), title: e.title, date: String::new(), book: e.section, n: 0 })
            .filter(|i| !known_done(st, have, &i.key))
            .take(n)
            .collect();
    }
    st.queue.iter().filter(|i| !known_done(st, have, &i.key)).take(n).cloned().collect()
}

/// The books learned so far, in the order they were learned (their companion articles come
/// first on the Encyclopedia shelf).
fn learned_books(data_dir: &Path) -> Vec<u64> {
    let mut books: Vec<(u64, u64)> = super::guard::Provenance::load(data_dir)
        .map(|p| p.books.values().map(|b| (b.added_at, b.id)).collect())
        .unwrap_or_default();
    books.sort();
    books.into_iter().map(|(_, id)| id).collect()
}

/// Fetch one item into a document. `Ok(Err(reason))`: the document can't be used (skip it).
async fn fetch(ctx: &mut Ctx, kind: Kind, item: &Item) -> Result<Result<NewDoc, String>, DownloadError> {
    let api = api(&ctx.cfg, kind).to_string();
    let a = match wiki::fetch_article(&mut ctx.http, &api, &item.title).await {
        Ok(a) => a,
        Err(e) if transient(&e) => return Err(e),
        Err(e) => return Ok(Err(e.to_string())),
    };
    Ok(match kind {
        Kind::Wikipedia => wiki::wikipedia_doc(&wiki::WikiEntry { title: item.title.clone(), section: item.book.clone() }, &a, &api),
        Kind::Wikinews => {
            let n = wiki::NewsItem { title: item.title.clone(), pageid: item.book.parse().unwrap_or_default(), published: item.date.clone() };
            wiki::wikinews_doc(&n, &a, &api)
        }
        Kind::Wikibooks => wiki::wikibooks_doc(&item.book, item.n, &item.title, &a, &api),
        _ => Err("not a wiki shelf".into()),
    })
}

/// One batch of shelf `kind`. `Err`: a failure that isn't a document's (the shelf backs off);
/// what was fetched before it is still learned.
pub async fn run_batch(ctx: &mut Ctx, kind: Kind, st: &mut ShelfState) -> Result<Batch, String> {
    let now = now_secs();
    if kind == Kind::About {
        return about_batch(ctx, st, now).await;
    }
    let have: HashSet<String> = (ctx.learned_keys)().into_iter().filter(|k| k.starts_with(&format!("{}/", kind.name()))).collect();
    st.learned = have.len();
    if have.len() >= ctx.cfg.cap(kind) {
        return Ok(Batch { idle: true, ..Default::default() });
    }
    discover(ctx, kind, st, &have, now).await.map_err(|e| e.to_string())?;
    let room = ctx.cfg.cap(kind) - have.len();
    let books = if kind == Kind::Wikipedia { learned_books(&ctx.data_dir) } else { Vec::new() };
    let items = pending(kind, st, &have, &books, ctx.cfg.batch.min(room));
    if items.is_empty() {
        let more = kind == Kind::Docs && docs::builtin_docs().iter().any(|c| st.collections.get(&c.id) != Some(&c.commit) && !st.skipped.contains_key(&format!("docs/{}", c.id)));
        return Ok(Batch { idle: !more, ..Default::default() });
    }
    let mut batch = Batch::default();
    let mut failure: Option<String> = None;
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    if kind == Kind::Docs {
        // Staged when their collection was read.
        files = items.iter().map(|i| (doc_path(&ctx.data_dir, &i.key), i.key.clone())).filter(|(p, _)| p.is_file()).collect();
        for i in items.iter().filter(|i| !doc_path(&ctx.data_dir, &i.key).is_file()) {
            st.skipped.insert(i.key.clone(), "its staged file is gone".into());
        }
    } else {
        let mut fetched = Vec::new();
        for item in &items {
            match fetch(ctx, kind, item).await {
                Ok(Ok(doc)) => fetched.push(doc),
                Ok(Err(why)) => {
                    st.skipped.insert(item.key.clone(), why);
                    batch.skipped += 1;
                }
                Err(e) => {
                    failure = Some(e.to_string());
                    break;
                }
            }
        }
        for (p, _, key) in stage(&ctx.data_dir, &fetched, now)? {
            files.push((p, key));
        }
    }
    if !files.is_empty() {
        let results = (ctx.learn)(files.iter().map(|(p, _)| p.clone()).collect(), kind).await?;
        for ((_, key), (_, r)) in files.iter().zip(results) {
            match r {
                Ok(chunks) => {
                    batch.learned += 1;
                    batch.chunks += chunks;
                }
                Err(why) => {
                    st.skipped.insert(key.clone(), why);
                    batch.skipped += 1;
                }
            }
        }
    }
    let done: HashSet<&str> = files.iter().map(|(_, k)| k.as_str()).collect();
    st.queue.retain(|i| !done.contains(i.key.as_str()) && !st.skipped.contains_key(&i.key));
    st.learned = have.len() + batch.learned;
    match failure {
        Some(e) => Err(e),
        None => Ok(batch),
    }
}

/// One batch of About SAGE: every page fetched; each one new or changed (its Markdown's SHA-256
/// isn't the recorded one) written, recorded and learned, replacing the old version in the store.
/// A page that can't be used this time keeps its last version. Always idle when it succeeds:
/// the next look is [`about::RECHECK`] (or `--source-interval self=…`) later.
async fn about_batch(ctx: &mut Ctx, st: &mut ShelfState, now: u64) -> Result<Batch, String> {
    let in_store = |ctx: &Ctx| (ctx.learned_keys)().into_iter().filter(|k| k.starts_with("self/")).collect::<HashSet<String>>();
    let have = in_store(ctx);
    let recorded = super::guard::Provenance::load(&ctx.data_dir).map(|p| p.documents).unwrap_or_default();
    let mut batch = Batch { idle: true, ..Default::default() };
    let mut failure: Option<String> = None;
    let mut fetched = Vec::new();
    let base = ctx.cfg.endpoints.about.clone();
    for page in about::PAGES.iter().take(ctx.cfg.cap(Kind::About)) {
        match about::fetch_page(&mut ctx.http, &base, page).await {
            Ok(Ok(doc)) => {
                let hash = crate::ingest::content_hash(doc.markdown.as_bytes());
                let current = recorded.get(&doc.key).filter(|r| r.previous_sha256.is_none() && r.sha256 == hash);
                if !(have.contains(&doc.key) && current.is_some() && doc_path(&ctx.data_dir, &doc.key).is_file()) {
                    fetched.push(doc);
                }
            }
            Ok(Err(why)) => {
                log(&format!("about: {why}; its last version stays"));
                batch.skipped += 1;
            }
            Err(e) => {
                failure = Some(e.to_string());
                break;
            }
        }
    }
    let staged = stage(&ctx.data_dir, &fetched, now)?;
    if !staged.is_empty() {
        // Until the new versions are learned, the store holds the old ones: still vouched for.
        update_provenance(&ctx.data_dir, |prov| {
            for (_, _, key) in &staged {
                let old = recorded.get(key).filter(|_| have.contains(key)).map(|r| r.previous_sha256.clone().unwrap_or_else(|| r.sha256.clone()));
                if let Some(r) = prov.documents.get_mut(key) {
                    r.previous_sha256 = old.filter(|o| *o != r.sha256);
                }
            }
        })?;
        let results = (ctx.learn)(staged.iter().map(|(p, _, _)| p.clone()).collect(), Kind::About).await?;
        let mut learned: Vec<String> = Vec::new();
        for ((_, _, key), (_, r)) in staged.iter().zip(results) {
            match r {
                Ok(chunks) => {
                    batch.learned += 1;
                    batch.chunks += chunks;
                    learned.push(key.clone());
                }
                Err(why) => {
                    log(&format!("about: {key} not learned: {why}"));
                    batch.skipped += 1;
                }
            }
        }
        update_provenance(&ctx.data_dir, |prov| {
            for key in &learned {
                if let Some(r) = prov.documents.get_mut(key) {
                    r.previous_sha256 = None;
                }
            }
        })?;
        if batch.learned > 0 {
            log(&format!("about: {} page{} learned (new or changed)", batch.learned, if batch.learned == 1 { "" } else { "s" }));
        }
    }
    st.learned = in_store(ctx).len();
    match failure {
        Some(e) => Err(e),
        None => Ok(batch),
    }
}

// ── The task ────────────────────────────────────────────────────────────────────────────────

/// Learn `paths` (all of one shelf) with the shared writer, saving once, with live events.
async fn learn_files(shared: Arc<Shared>, writer: Arc<Mutex<Sage>>, embedder: Option<String>, data_dir: PathBuf, paths: Vec<PathBuf>, kind: Kind) -> Result<Vec<(PathBuf, Result<usize, String>)>, String> {
    let watch = Arc::new(learner::Watch::new(Arc::clone(&shared), kind.shelf_title().to_string(), None));
    let sink = {
        let w = Arc::clone(&watch);
        ProgressSink::new(move |p| w.on(p))
    };
    let public = kind.dir(&data_dir);
    let opts = LearnOptions {
        recursive: false,
        embedder: embedder.clone(),
        important: false,
        progress: false,
        // Defence in depth: only ever files of this shelf.
        allow: Some(PathFilter::new(move |p| p.starts_with(&public))),
        on_progress: Some(sink),
    };
    let s = Arc::clone(&shared);
    let files = paths.clone();
    let result = tokio::task::spawn_blocking(move || {
        // Take the writer BEFORE entering the background pool. A pool thread that waits inside a
        // parallel loop may run another queued pool job; if that job blocked on this lock (not
        // reentrant), held further up the same thread, both learners would hang for good.
        let mut guard = writer.lock().unwrap_or_else(|p| p.into_inner());
        let w: &mut crate::app::Sage = &mut guard;
        background::run(move || {
            let id = learner::embedder_id(&*w, embedder.as_deref());
            if let Some(e) = learner::learner_embedder(&s, &id) {
                w.use_embedder(e);
            }
            w.learn(&files, &opts)
        })
    })
    .await;
    let report = match result {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            watch.finish_failed();
            return Err(format!("learning failed: {e}"));
        }
        Err(e) => {
            watch.finish_failed();
            return Err(format!("learning panicked: {e}"));
        }
    };
    let s = Arc::clone(&shared);
    let _ = tokio::task::spawn_blocking(move || s.refresh()).await;
    let mut out = Vec::new();
    let mut last: Option<(String, String, usize)> = None;
    for p in &paths {
        let key = p.to_str().and_then(doc_key_of_source).map(|(_, k)| k);
        let f = report.files.iter().find(|f| key.is_some() && doc_key_of_source(&f.path).map(|(_, k)| k) == key);
        let r = match f.map(|f| &f.outcome) {
            Some(FileOutcome::Added { chunks } | FileOutcome::Replaced { chunks, .. }) => {
                last = Some((f.and_then(|f| f.title.clone()).unwrap_or_default(), key.clone().unwrap_or_default(), *chunks));
                Ok(*chunks)
            }
            Some(FileOutcome::Unchanged) => Ok(0),
            Some(FileOutcome::Skipped { reason } | FileOutcome::Failed { reason }) => Err(reason.clone()),
            None => Err("not in the learn report".into()),
        };
        out.push((p.clone(), r));
    }
    let total: usize = out.iter().filter_map(|(_, r)| r.as_ref().ok()).sum();
    if let Some((title, key, _)) = last {
        let l = LastLearned { title, origin: sources::origin_of_key(&key), chunks: total, at: now_secs(), mirror: None };
        shared.live.lock().unwrap_or_else(|p| p.into_inner()).last_learned = Some(l);
        shared.live.lock().unwrap_or_else(|p| p.into_inner()).learning = None;
    }
    watch.finish_done(out.iter().rev().find_map(|(_, r)| r.as_ref().ok().copied()).unwrap_or(0));
    Ok(out)
}

/// Run the shelves until the task is aborted. Never returns an error: failures are logged,
/// recorded and backed off from.
pub async fn run(shared: Arc<Shared>, writer: Arc<Mutex<Sage>>, data_dir: PathBuf, embedder: Option<String>, cfg: ShelvesConfig) {
    let mut kinds = cfg.kinds.clone();
    if kinds.is_empty() {
        return;
    }
    // About SAGE first: its pages are checked first after every start.
    kinds.sort_by_key(|k| *k != Kind::About);
    let names: Vec<&str> = kinds.iter().map(|k| k.shelf()).collect();
    log(&format!("shelves on besides books: {}", names.join(", ")));
    let mut state = ShelvesState::load(&data_dir);
    let reader = Arc::clone(&shared);
    let learn_shared = Arc::clone(&shared);
    let learn_dir = data_dir.clone();
    let mut ctx = Ctx {
        data_dir: data_dir.clone(),
        http: Http::new(feed::http_client(), cfg.gap),
        learn: Box::new(move |paths, kind| {
            Box::pin(learn_files(Arc::clone(&learn_shared), Arc::clone(&writer), embedder.clone(), learn_dir.clone(), paths, kind))
        }),
        learned_keys: Box::new(move || {
            reader.reader().sources().unwrap_or_default().iter().filter_map(|s| doc_key_of_source(&s.source).map(|(_, k)| k)).collect()
        }),
        cfg,
    };
    let start = now_secs() + ctx.cfg.first_delay.as_secs();
    if kinds.contains(&Kind::About) {
        let first = kinds.iter().filter_map(|k| state.shelves.get(k)?.next_at).min().unwrap_or(start).min(start);
        state.shelves.entry(Kind::About).or_default().next_at = Some(first);
    }
    let mut last: Option<Kind> = None;
    loop {
        let Some((kind, at)) = next_shelf(&kinds, &state, last, start) else { return };
        let now = now_secs();
        if at > now {
            tokio::time::sleep(Duration::from_secs(at - now)).await;
        }
        last = Some(kind);
        let mut st = state.shelves.get(&kind).cloned().unwrap_or_default();
        let outcome = match AssertUnwindSafe(run_batch(&mut ctx, kind, &mut st)).catch_unwind().await {
            Ok(r) => r,
            Err(_) => Err("the batch panicked".to_string()),
        };
        let now = now_secs();
        let idle_wait = match kind {
            Kind::Wikinews => ctx.cfg.news_check.as_secs(),
            Kind::About => ctx.cfg.intervals.get(&kind).copied().unwrap_or(about::RECHECK).as_secs(),
            _ => IDLE_RECHECK,
        };
        let next = schedule(&mut st, &outcome, ctx.cfg.interval(kind), idle_wait, now);
        match &outcome {
            Ok(b) if b.learned + b.skipped > 0 => log(&format!(
                "{}: learned {} document{} ({} memories){}; {} in all",
                kind.shelf(),
                b.learned,
                if b.learned == 1 { "" } else { "s" },
                b.chunks,
                if b.skipped > 0 { format!(", skipped {}", b.skipped) } else { String::new() },
                st.learned
            )),
            Ok(_) => {}
            Err(e) => log(&format!("{}: {e}; trying again in {} min", kind.shelf(), (next - now).div_ceil(60))),
        }
        state.shelves.insert(kind, st);
        state.save(&data_dir);
    }
}

#[cfg(test)]
mod tests;
