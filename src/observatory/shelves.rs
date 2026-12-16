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
use super::sources::{self, about, arxiv, docs, doc_key_of_source, doc_path, govnews, history, wiki, DocRecord, Http, Kind, NewDoc};
use super::curiosity::{self, Curiosity};
use super::watchdog::{self, Heart};
use super::{background, learner, log, now_secs};
use crate::app::{FileOutcome, LearnOptions, PathFilter, ProgressSink, Sage};

pub const STATE_FILE: &str = "observatory.shelves.json";
/// The longest a failing shelf waits before trying again.
pub const MAX_BACKOFF: u64 = 6 * 3600;
pub const FIRST_DELAY: Duration = Duration::from_secs(60);
/// A shelf with nothing left to read looks again this often (news: `--news-check`).
pub const IDLE_RECHECK: u64 = 24 * 3600;
/// The rolling shelves (US-government news, arXiv) list what is new this often.
pub const ROLLING_REFRESH: u64 = 24 * 3600;
/// With curiosity on, an Encyclopedia shelf with nothing to read looks again this often (for
/// topics visitors asked about).
pub const CURIOSITY_RECHECK: u64 = 3600;

#[derive(Clone, Debug)]
pub struct Endpoints {
    pub wikipedia: String,
    pub wikinews: String,
    pub wikibooks: String,
    pub codeload: String,
    /// About SAGE: the site.
    pub about: String,
    pub wikisource: String,
    /// arXiv's RSS feeds.
    pub arxiv: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            wikipedia: wiki::WIKIPEDIA_API.into(),
            wikinews: wiki::WIKINEWS_API.into(),
            wikibooks: wiki::WIKIBOOKS_API.into(),
            codeload: docs::CODELOAD.into(),
            about: about::SITE.into(),
            wikisource: history::WIKISOURCE_API.into(),
            arxiv: arxiv::RSS.into(),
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
    /// `--curiosity-per-day`: Wikipedia articles learned a day at most because visitors asked
    /// about their subject ([`curiosity`]; 0: off). Only with the Encyclopedia shelf on.
    pub curiosity_per_day: usize,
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
            curiosity_per_day: curiosity::DEFAULT_PER_DAY,
        }
    }
}

/// Documents of a kind learned at most (`--source-cap`).
pub fn default_cap(kind: Kind) -> usize {
    match kind {
        Kind::Gutenberg => usize::MAX,
        // The explainers (~350), the reading list's companion articles (~1,500), the Vital
        // Articles of level 3 (~1,000), of level 4 (~8,700 more) and a batch of level 5
        // (~16,500 more).
        Kind::Wikipedia => 29_000,
        // The newest 200, then back through the archive (Wikinews closed in May 2026).
        Kind::Wikinews => 2000,
        // The featured books (~1,450 chapters), then the other completed books (~2,700 learned),
        // then the books nearing completion (~250 books, up to 40 chapters each).
        Kind::Wikibooks => 10_000,
        // The first three collections (~2,500 pages), seven more (~1,550) and three of guides
        // (~400; guides are learned first, so the cap only ever leaves out reference pages).
        Kind::Docs => 4200,
        Kind::About => about::CAP,
        // Withdrawn (sources::withdrawn): never read.
        Kind::Openstax => 0,
        // The rolling ones: the cap is shared out evenly, a window per agency / category (seven
        // agencies, the newest 60 of each).
        Kind::Govnews => 420,
        Kind::Arxiv => 2100,
        Kind::Wikisource => 100,
    }
}

/// Whether a shelf keeps only its newest documents (per agency or category), forgetting the
/// oldest as new ones come ([`prune`]).
pub fn rolling(kind: Kind) -> bool {
    matches!(kind, Kind::Govnews | Kind::Arxiv)
}

/// A rolling shelf's window: how many documents each of its groups (agencies, categories) keeps.
pub fn window(cfg: &ShelvesConfig, kind: Kind) -> usize {
    let groups = match kind {
        Kind::Govnews => govnews::builtin_agencies().len(),
        Kind::Arxiv => arxiv::CATEGORIES.len(),
        _ => 1,
    };
    cfg.cap(kind).div_ceil(groups.max(1)).max(1)
}

/// Documents per batch: abstracts are short, so arXiv takes five times as many.
pub fn batch_size(cfg: &ShelvesConfig, kind: Kind) -> usize {
    if kind == Kind::Arxiv { (cfg.batch * 5).min(100) } else { cfg.batch }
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
            // A withdrawn source's cap changes nothing (it is never read): accepted, ignored.
            if sources::withdrawn(kind).is_none() {
                c.caps.insert(kind, n);
            }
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
    /// US-government news: the article's link.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// Written and recorded when it was listed (its text came with the listing): learned as is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub staged: bool,
    /// Docs: a tutorial, guide or introduction (learned before the other pages).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guide: bool,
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
    /// Courses: Wikibooks' completed books (after the featured ones) have been listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more_books: bool,
    /// Courses: Wikibooks' books nearing completion (after the completed ones) have been listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nearly_done_books: bool,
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
    /// Forget documents (by key) from the store, saving once: the memories removed.
    pub forget: Box<dyn Fn(Vec<String>) -> futures::future::BoxFuture<'static, Result<usize, String>> + Send + Sync>,
    /// What visitors asked about and the brain couldn't answer ([`curiosity`]): read first on
    /// the Encyclopedia shelf.
    pub curiosity: Option<Arc<Curiosity>>,
}

fn api(cfg: &ShelvesConfig, kind: Kind) -> &str {
    match kind {
        Kind::Wikinews => &cfg.endpoints.wikinews,
        Kind::Wikibooks => &cfg.endpoints.wikibooks,
        Kind::Wikisource => &cfg.endpoints.wikisource,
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
                // Once the queue is read, a check lists back through the archive, up to the cap
                // (Wikinews closed to new articles in May 2026: its archive is what is left).
                let read = !st.queue.iter().any(|i| !known_done(st, have, &i.key));
                let limit = if first { wiki::NEWS_INITIAL.min(ctx.cfg.cap(kind)) } else if read { ctx.cfg.cap(kind) } else { 50 };
                let api = api(&ctx.cfg, kind).to_string();
                let items = wiki::published_news(&mut ctx.http, &api, wiki::NEWS_CATEGORY, limit).await?;
                let mut fresh: Vec<Item> = Vec::new();
                for n in items {
                    let key = wiki::wikinews_key(&n);
                    if !known(st, &key) {
                        fresh.push(Item { key, title: n.title, date: n.published, book: n.pageid.to_string(), ..Default::default() });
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
            // The featured books read: Wikibooks' other completed books, once.
            if st.books.is_empty() && !st.more_books && !st.queue.iter().any(|i| !known_done(st, have, &i.key)) {
                let featured: HashSet<String> = wiki::category_members(&mut ctx.http, &api, wiki::FEATURED_BOOKS, false, 500).await?.into_iter().map(|b| b.title).collect();
                let more = wiki::category_members(&mut ctx.http, &api, wiki::MORE_BOOKS, false, 2000).await?;
                st.books = more.into_iter().map(|b| b.title).filter(|t| !featured.contains(t)).collect();
                st.more_books = true;
                log(&format!("courses: {} more completed books to read", st.books.len()));
            }
            // Those read too: the books nearing completion, once.
            if st.books.is_empty() && st.more_books && !st.nearly_done_books && !st.queue.iter().any(|i| !known_done(st, have, &i.key)) {
                let mut done: HashSet<String> = HashSet::new();
                for cat in [wiki::FEATURED_BOOKS, wiki::MORE_BOOKS] {
                    done.extend(wiki::category_members(&mut ctx.http, &api, cat, false, 2000).await?.into_iter().map(|b| b.title));
                }
                let more = wiki::category_members(&mut ctx.http, &api, wiki::NEARLY_DONE_BOOKS, false, 2000).await?;
                st.books = more.into_iter().map(|b| b.title).filter(|t| !done.contains(t)).collect();
                st.nearly_done_books = true;
                log(&format!("courses: {} books nearing completion to read", st.books.len()));
            }
            while !st.queue.iter().any(|i| !known_done(st, have, &i.key)) && !st.books.is_empty() {
                let book = st.books[0].clone();
                match wiki::book_chapters(&mut ctx.http, &api, &book).await {
                    Ok(chapters) => {
                        st.books.remove(0);
                        for (n, ch) in chapters.iter().enumerate() {
                            let key = wiki::wikibooks_key(&book, n, ch);
                            if !known(st, &key) {
                                st.queue.push(Item { key, title: ch.clone(), book: book.clone(), n, ..Default::default() });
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
        Kind::Govnews | Kind::Arxiv => {
            if st.listed_at.is_none_or(|at| now >= at + ROLLING_REFRESH) {
                let win = window(&ctx.cfg, kind);
                let (fresh, staged_docs) = if kind == Kind::Govnews { list_govnews(ctx, st, have, win).await? } else { list_arxiv(ctx, st, have, win).await? };
                let staged = stage(&ctx.data_dir, &staged_docs, now).map_err(DownloadError::Transient)?;
                let mut fresh = fresh;
                for (_, r, key) in staged {
                    fresh.push(Item { key, title: r.title, date: r.published.unwrap_or_default(), book: r.item, staged: true, ..Default::default() });
                }
                if !fresh.is_empty() {
                    log(&format!("{}: {} new to read", kind.shelf(), fresh.len()));
                }
                fresh.append(&mut st.queue);
                // Newest first.
                fresh.sort_by(|a, b| b.date.cmp(&a.date));
                st.queue = fresh;
                st.listed_at = Some(now);
            }
        }
        _ => {}
    }
    Ok(())
}

/// The newest articles of each agency, at most `win` each: those whose text is in the feed as
/// documents to stage, the others as items to read.
async fn list_govnews(ctx: &mut Ctx, st: &mut ShelfState, have: &HashSet<String>, win: usize) -> Result<(Vec<Item>, Vec<NewDoc>), DownloadError> {
    let (mut items, mut docs) = (Vec::new(), Vec::new());
    let agencies = govnews::builtin_agencies();
    let mut failed: Option<DownloadError> = None;
    let mut listed_any = false;
    for agency in &agencies {
        let listed = match govnews::list(&mut ctx.http, agency).await {
            Ok(l) => l,
            Err(e) if !transient(&e) => {
                log(&format!("news: {} not listed: {e}", agency.title));
                continue;
            }
            // One agency's site failing (a block, an outage) does not hold up the others' news;
            // only when every agency fails is the listing tried again later.
            Err(e) => {
                log(&format!("news: {} not listed now: {e}", agency.title));
                failed.get_or_insert(e);
                continue;
            }
        };
        listed_any = true;
        for it in listed.into_iter().take(win) {
            let key = govnews::news_key(agency, &it.date, &it.title);
            if have.contains(&key) || st.skipped.contains_key(&key) || st.queue.iter().any(|i| i.key == key) || items.iter().any(|i: &Item| i.key == key) {
                continue;
            }
            if agency.mode == govnews::Mode::Feed {
                match govnews::feed_doc(agency, &it, &agency.feeds[0]) {
                    Ok(d) if !docs.iter().any(|x: &NewDoc| x.key == d.key) => docs.push(d),
                    Ok(_) => {}
                    Err(why) => {
                        st.skipped.insert(key, why);
                    }
                }
            } else {
                items.push(Item { key, title: it.title, date: it.date, book: agency.id.clone(), url: it.link, ..Default::default() });
            }
        }
    }
    match failed {
        Some(e) if !listed_any => Err(e),
        _ => Ok((items, docs)),
    }
}

/// Each category's new submissions, at most `win` each, as documents to stage.
async fn list_arxiv(ctx: &mut Ctx, st: &mut ShelfState, have: &HashSet<String>, win: usize) -> Result<(Vec<Item>, Vec<NewDoc>), DownloadError> {
    let mut docs: Vec<NewDoc> = Vec::new();
    let base = ctx.cfg.endpoints.arxiv.clone();
    for (cat, _) in arxiv::CATEGORIES {
        let papers = arxiv::list(&mut ctx.http, &base, cat).await?;
        for p in papers.iter().take(win) {
            let key = arxiv::paper_key(cat, p);
            if have.contains(&key) || st.skipped.contains_key(&key) || st.queue.iter().any(|i| i.key == key) {
                continue;
            }
            // Listed in two categories' feeds as new: once is enough.
            if docs.iter().any(|d| d.url == format!("https://arxiv.org/abs/{}", p.id)) || have.iter().any(|k| k.ends_with(&format!("-{}.md", p.id.replace(['.', '/'], "-")))) {
                continue;
            }
            match arxiv::paper_doc(cat, p, &arxiv::feed_url(&base, cat)) {
                Ok(d) => docs.push(d),
                Err(why) => {
                    st.skipped.insert(key, why);
                }
            }
        }
    }
    Ok((Vec::new(), docs))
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
    let heart = ctx.http.heart.clone();
    let read = tokio::task::spawn_blocking(move || watchdog::with_heart(heart.as_ref(), || background::run(move || docs::pages_from_tarball(&path, &coll, &from)))).await;
    ctx.http.beat("read a docs tarball");
    let _ = std::fs::remove_file(&tmp);
    let (pages, n_guides, short) = match read {
        Ok(Ok(p)) => (p.docs, p.guides, p.skipped),
        Ok(Err(e)) => {
            log(&format!("docs: {} not read: {e}", c.title));
            st.skipped.insert(format!("docs/{}", c.id), e);
            return Ok(());
        }
        Err(e) => return Err(DownloadError::Transient(format!("reading the tarball: {e}"))),
    };
    let now = now_secs();
    let guides: HashSet<&str> = pages[..n_guides].iter().map(|d| d.key.as_str()).collect();
    let staged = stage(&ctx.data_dir, &pages, now).map_err(DownloadError::Transient)?;
    let items: Vec<Item> = staged
        .iter()
        .map(|(_, r, key)| Item { key: key.clone(), title: r.title.clone(), book: c.id.clone(), guide: guides.contains(key.as_str()), ..Default::default() })
        .collect();
    log(&format!(
        "docs: {}: {} pages ready, {n_guides} of them guides ({} MiB in {:.0} s; {short} too short or about the documentation)",
        c.title,
        items.len(),
        size / 1024 / 1024,
        started.elapsed().as_secs_f64()
    ));
    st.queue = queue_docs(std::mem::take(&mut st.queue), items);
    st.collections.insert(c.id.clone(), c.commit.clone());
    Ok(())
}

/// The docs queue with a collection's pages added: every collection's guides (taken in turn)
/// before any other page (taken in turn).
pub fn queue_docs(queue: Vec<Item>, items: Vec<Item>) -> Vec<Item> {
    let (old_guides, old_rest): (Vec<Item>, Vec<Item>) = queue.into_iter().partition(|i| i.guide);
    let (new_guides, new_rest): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| i.guide);
    let mut out = interleave(old_guides, new_guides);
    out.extend(interleave(old_rest, new_rest));
    out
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
        return wiki::wikipedia_reading_list(books, &wiki::builtin_companions(), wiki::builtin_explainers(), wiki::builtin_wikipedia())
            .into_iter()
            .map(|e| Item { key: wiki::wikipedia_key(&e.title), title: e.title, book: e.section, ..Default::default() })
            .filter(|i| !known_done(st, have, &i.key))
            .take(n)
            .collect();
    }
    if kind == Kind::Wikisource {
        return history::builtin_documents()
            .into_iter()
            .map(|d| Item { key: history::doc_key(&d), title: d.page.clone(), book: d.id.clone(), date: d.date.clone(), ..Default::default() })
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
    match kind {
        Kind::Govnews => {
            let Some(agency) = govnews::builtin_agencies().into_iter().find(|a| a.id == item.book) else { return Ok(Err("its agency is no longer listed".into())) };
            return govnews::fetch(&mut ctx.http, &agency, &item.title, &item.date, &item.url).await;
        }
        Kind::Wikisource => {
            let Some(d) = history::builtin_documents().into_iter().find(|d| d.id == item.book) else { return Ok(Err("no longer listed".into())) };
            let api = ctx.cfg.endpoints.wikisource.clone();
            return history::fetch(&mut ctx.http, &api, &d).await;
        }
        Kind::Arxiv | Kind::Docs | Kind::About | Kind::Gutenberg => return Ok(Err("its text should have been staged when it was listed".into())),
        Kind::Openstax => return Ok(Err("its source is withdrawn".into())),
        _ => {}
    }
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

/// Curiosity's articles to read now ([`curiosity`]): ripe topics resolved first (at most
/// [`curiosity::RESOLVE_PER_BATCH`], within the daily cap; a failed request ends the resolving
/// and the batch backs off), then what is queued, as Encyclopedia items in section
/// [`curiosity::SECTION`]. A resolved article that is in the store, on the shelf's skip list or
/// already curiosity's is refused.
async fn curious_items(ctx: &mut Ctx, c: &Arc<Curiosity>, st: &ShelfState, have: &HashSet<String>) -> Result<Vec<Item>, DownloadError> {
    let due = c.due(curiosity::RESOLVE_PER_BATCH);
    let (mut queued, mut refused) = (0, 0);
    let api = ctx.cfg.endpoints.wikipedia.clone();
    for topic in &due {
        let to = match wiki::resolve_topic(&mut ctx.http, &api, topic).await {
            Ok(r) => r,
            Err(e) if transient(&e) => {
                // The batch backs off; a topic that fails again and again is refused in time.
                c.lookup_failed(topic, &e.to_string());
                return Err(e);
            }
            Err(e) => Err(e.to_string()),
        };
        let to = to.and_then(|title| {
            let key = wiki::wikipedia_key(&title);
            if have.contains(&key) || st.skipped.contains_key(&key) || c.known(&key) {
                Err("already read".to_string())
            } else {
                Ok((title, key))
            }
        });
        if to.is_ok() { queued += 1 } else { refused += 1 }
        c.resolved(topic, to);
    }
    if !due.is_empty() {
        // Counts only: a topic is never logged.
        log(&format!("curiosity: {} topic{} looked up on Wikipedia, {queued} queued, {refused} not", due.len(), if due.len() == 1 { "" } else { "s" }));
    }
    let mut items = Vec::new();
    for q in c.queued() {
        if have.contains(&q.key) {
            // Learned by the reading list meanwhile.
            c.finished(&q.key, Ok(()));
        } else if let Some(why) = st.skipped.get(&q.key) {
            c.finished(&q.key, Err(why.clone()));
        } else {
            items.push(Item { key: q.key, title: q.title, book: curiosity::SECTION.to_string(), ..Default::default() });
        }
    }
    Ok(items)
}

/// One batch of shelf `kind`. `Err`: a failure that isn't a document's (the shelf backs off);
/// what was fetched before it is still learned.
pub async fn run_batch(ctx: &mut Ctx, kind: Kind, st: &mut ShelfState) -> Result<Batch, String> {
    let now = now_secs();
    if sources::withdrawn(kind).is_some() {
        return Ok(Batch { idle: true, ..Default::default() });
    }
    if kind == Kind::About {
        return about_batch(ctx, st, now).await;
    }
    let have: HashSet<String> = (ctx.learned_keys)().into_iter().filter(|k| k.starts_with(&format!("{}/", kind.name()))).collect();
    st.learned = have.len();
    // Encyclopedia: the articles visitors' questions asked for come first, and don't count
    // against the shelf's cap (the daily cap bounds them).
    let curious = match (kind, ctx.curiosity.clone()) {
        (Kind::Wikipedia, Some(c)) => curious_items(ctx, &c, st, &have).await.map_err(|e| e.to_string())?,
        _ => Vec::new(),
    };
    let listed = match (kind, &ctx.curiosity) {
        (Kind::Wikipedia, Some(c)) => {
            let by_curiosity = c.learned_keys();
            have.iter().filter(|k| !by_curiosity.contains(*k)).count()
        }
        _ => have.len(),
    };
    // A rolling shelf always takes what is new (its window is kept by forgetting the oldest).
    if listed >= ctx.cfg.cap(kind) && !rolling(kind) && curious.is_empty() {
        return Ok(Batch { idle: true, ..Default::default() });
    }
    if listed < ctx.cfg.cap(kind) || rolling(kind) {
        discover(ctx, kind, st, &have, now).await.map_err(|e| e.to_string())?;
    }
    let room = if rolling(kind) { usize::MAX } else { ctx.cfg.cap(kind).saturating_sub(listed) };
    let books = if kind == Kind::Wikipedia { learned_books(&ctx.data_dir) } else { Vec::new() };
    let size = batch_size(&ctx.cfg, kind);
    let mut items: Vec<Item> = curious.into_iter().take(size).collect();
    let taken: HashSet<String> = items.iter().map(|i| i.key.clone()).collect();
    let from_list = (size - items.len()).min(room);
    items.extend(pending(kind, st, &have, &books, from_list + taken.len()).into_iter().filter(|i| !taken.contains(&i.key)).take(from_list));
    if items.is_empty() {
        // Nothing new: a rolling shelf's window is still kept (a smaller cap, a restart).
        if rolling(kind) {
            let forgotten = prune(ctx, kind, st).await?;
            st.learned -= forgotten.min(st.learned);
        }
        let more = kind == Kind::Docs && docs::builtin_docs().iter().any(|c| st.collections.get(&c.id) != Some(&c.commit) && !st.skipped.contains_key(&format!("docs/{}", c.id)));
        return Ok(Batch { idle: !more, ..Default::default() });
    }
    let mut batch = Batch::default();
    let mut failure: Option<String> = None;
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    let mut learned_now: HashSet<String> = HashSet::new();
    let (staged, to_fetch): (Vec<&Item>, Vec<&Item>) = items.iter().partition(|i| i.staged || kind == Kind::Docs);
    // Staged when they were listed (docs: when their collection was read).
    files.extend(staged.iter().map(|i| (doc_path(&ctx.data_dir, &i.key), i.key.clone())).filter(|(p, _)| p.is_file()));
    for i in staged.iter().filter(|i| !doc_path(&ctx.data_dir, &i.key).is_file()) {
        st.skipped.insert(i.key.clone(), "its staged file is gone".into());
    }
    {
        let mut fetched = Vec::new();
        // News: an agency whose site fails (a block, an outage) does not hold up the others: its
        // article goes to the back of the queue, its other articles wait for the next batch, and
        // the batch goes on with the other agencies' (still reported as a failure, to back off).
        let mut failed_agencies: Vec<String> = Vec::new();
        let mut to_back: Vec<String> = Vec::new();
        for item in to_fetch {
            if failed_agencies.contains(&item.book) {
                continue;
            }
            match fetch(ctx, kind, item).await {
                Ok(Ok(doc)) => fetched.push(doc),
                Ok(Err(why)) => {
                    st.skipped.insert(item.key.clone(), why);
                    batch.skipped += 1;
                }
                Err(e) if kind == Kind::Govnews => {
                    log(&format!("news: {} not read now: {e}", item.title));
                    failure.get_or_insert(e.to_string());
                    failed_agencies.push(item.book.clone());
                    to_back.push(item.key.clone());
                }
                Err(e) => {
                    failure = Some(e.to_string());
                    break;
                }
            }
        }
        for key in to_back {
            if let Some(at) = st.queue.iter().position(|i| i.key == key) {
                let it = st.queue.remove(at);
                st.queue.push(it);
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
                    learned_now.insert(key.clone());
                }
                Err(why) => {
                    st.skipped.insert(key.clone(), why);
                    batch.skipped += 1;
                }
            }
        }
    }
    if let Some(c) = ctx.curiosity.as_ref().filter(|_| kind == Kind::Wikipedia) {
        let mut read = 0;
        for i in items.iter().filter(|i| i.book == curiosity::SECTION) {
            if learned_now.contains(&i.key) {
                c.finished(&i.key, Ok(()));
                read += 1;
            } else if let Some(why) = st.skipped.get(&i.key) {
                c.finished(&i.key, Err(why.clone()));
            }
        }
        if read > 0 {
            log(&format!("curiosity: learned {read} article{} visitors asked about", if read == 1 { "" } else { "s" }));
        }
    }
    let done: HashSet<&str> = files.iter().map(|(_, k)| k.as_str()).collect();
    st.queue.retain(|i| !done.contains(i.key.as_str()) && !st.skipped.contains_key(&i.key));
    st.learned = have.len() + batch.learned;
    if rolling(kind) {
        let forgotten = prune(ctx, kind, st).await?;
        st.learned -= forgotten.min(st.learned);
    }
    match failure {
        Some(e) => Err(e),
        None => Ok(batch),
    }
}

/// A rolling shelf's window kept: in each group (agency, category) only the newest
/// [`window`] documents, counting what is learned and what is queued; the older ones forgotten
/// from the store (one save), their files and records removed, their queue entries dropped.
/// Returns how many documents were forgotten.
pub async fn prune(ctx: &mut Ctx, kind: Kind, st: &mut ShelfState) -> Result<usize, String> {
    let win = window(&ctx.cfg, kind);
    let prefix = format!("{}/", kind.name());
    let have: HashSet<String> = (ctx.learned_keys)().into_iter().filter(|k| k.starts_with(&prefix)).collect();
    let mut groups: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for k in &have {
        groups.entry(k.split('/').nth(1).unwrap_or("").to_string()).or_default().push((k.clone(), true));
    }
    for i in st.queue.iter().filter(|i| !have.contains(&i.key)) {
        groups.entry(i.key.split('/').nth(1).unwrap_or("").to_string()).or_default().push((i.key.clone(), false));
    }
    let (mut forget, mut drop) = (Vec::new(), Vec::new());
    for list in groups.values_mut() {
        // Keys hold the date first: the newest sort last.
        list.sort_by(|a, b| b.0.cmp(&a.0));
        for (key, learned) in list.iter().skip(win) {
            if *learned { forget.push(key.clone()) } else { drop.push(key.clone()) }
        }
    }
    if !forget.is_empty() {
        let memories = (ctx.forget)(forget.clone()).await?;
        log(&format!("{}: forgot the {} oldest ({} memories), keeping the newest {win} of each", kind.shelf(), forget.len(), memories));
    }
    let gone: HashSet<&String> = forget.iter().chain(drop.iter()).collect();
    if !gone.is_empty() {
        st.queue.retain(|i| !gone.contains(&i.key));
        for key in &gone {
            let _ = std::fs::remove_file(doc_path(&ctx.data_dir, key));
        }
        update_provenance(&ctx.data_dir, |prov| {
            for key in &gone {
                prov.documents.remove(*key);
            }
        })?;
    }
    Ok(forget.len())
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

// ── Withdrawn sources ───────────────────────────────────────────────────────────────────────

/// What [`forget_withdrawn`] did for one withdrawn kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Withdrawn {
    pub kind: Kind,
    /// Documents forgotten from the store.
    pub documents: usize,
    /// Their memories.
    pub memories: usize,
    /// Provenance records removed (documents written but never learned included).
    pub records: usize,
}

/// Forget everything learned from a withdrawn source ([`sources::withdrawn`]): its documents
/// forgotten from the store in one save (through `ctx.forget`, as a rolling shelf's oldest are),
/// then their provenance records, their files and the shelf's state (its queue) removed, so it
/// is never queued again. Runs at every start, before any learning: a no-op (no save, nothing
/// logged) once nothing of it is left. Safe if interrupted: the store is forgotten first (one
/// atomic save) and the records only after, so the guard still vouches for whatever the store
/// holds; the next start finishes what is left.
pub async fn forget_withdrawn(ctx: &Ctx) -> Result<Vec<Withdrawn>, String> {
    let mut out = Vec::new();
    let mut state = ShelvesState::load(&ctx.data_dir);
    for kind in Kind::ALL.into_iter().filter(|k| sources::withdrawn(*k).is_some()) {
        let prefix = format!("{}/", kind.name());
        let keys: Vec<String> = (ctx.learned_keys)().into_iter().filter(|k| k.starts_with(&prefix)).collect();
        let recorded = super::guard::Provenance::load(&ctx.data_dir)?.documents.iter().any(|(k, d)| d.kind == kind || k.starts_with(&prefix));
        let dir = kind.dir(&ctx.data_dir);
        if keys.is_empty() && !recorded && !dir.exists() && !state.shelves.contains_key(&kind) {
            continue;
        }
        let memories = if keys.is_empty() { 0 } else { (ctx.forget)(keys.clone()).await? };
        let records = update_provenance(&ctx.data_dir, |prov| {
            let before = prov.documents.len();
            prov.documents.retain(|k, d| d.kind != kind && !k.starts_with(&prefix));
            before - prov.documents.len()
        })?;
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        if state.shelves.remove(&kind).is_some() {
            state.save(&ctx.data_dir);
        }
        log(&format!(
            "{} withdrawn: forgot {} document{} ({memories} memories) learned from it, removed {records} record{} and its shelf's queue; it is never read again",
            kind.name(),
            keys.len(),
            if keys.len() == 1 { "" } else { "s" },
            if records == 1 { "" } else { "s" },
        ));
        out.push(Withdrawn { kind, documents: keys.len(), memories, records });
    }
    Ok(out)
}

/// [`forget_withdrawn`] with the shared writer, at start (before the books and the shelves
/// learn). A failure is logged; the next start tries again.
pub(crate) async fn forget_withdrawn_at_start(shared: Arc<Shared>, writer: Arc<Mutex<Sage>>, data_dir: PathBuf, heart: Heart) {
    let reader = Arc::clone(&shared);
    let ctx = Ctx {
        data_dir,
        cfg: ShelvesConfig::default(),
        http: Http::new(feed::http_client(), Duration::from_secs(1)),
        learn: Box::new(|_, _| Box::pin(async { Err("not learning while forgetting a withdrawn source".to_string()) })),
        learned_keys: Box::new(move || store_doc_keys(&reader)),
        forget: Box::new(move |keys| Box::pin(forget_docs(Arc::clone(&shared), Arc::clone(&writer), keys, heart.clone()))),
        curiosity: None,
    };
    let started = std::time::Instant::now();
    match forget_withdrawn(&ctx).await {
        Ok(done) if !done.is_empty() => log(&format!("withdrawn sources forgotten in {:.1} s", started.elapsed().as_secs_f64())),
        Ok(_) => {}
        Err(e) => log(&format!("forgetting a withdrawn source failed: {e}; trying again at the next start")),
    }
}

/// The doc keys the store holds.
fn store_doc_keys(shared: &Shared) -> HashSet<String> {
    shared.reader().sources().unwrap_or_default().iter().filter_map(|s| doc_key_of_source(&s.source).map(|(_, k)| k)).collect()
}

// ── The task ────────────────────────────────────────────────────────────────────────────────

/// Learn `paths` (all of one shelf) with the shared writer, saving once, with live events.
pub(crate) async fn learn_files(
    shared: Arc<Shared>,
    writer: Arc<Mutex<Sage>>,
    embedder: Option<String>,
    data_dir: PathBuf,
    paths: Vec<PathBuf>,
    kind: Kind,
    heart: Heart,
) -> Result<Vec<(PathBuf, Result<usize, String>)>, String> {
    let watch = Arc::new(learner::Watch::new(Arc::clone(&shared), kind.shelf_title().to_string(), None, Some(heart.clone())));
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
    let h = heart.clone();
    heart.beat(&format!("learning a {} batch", kind.shelf()));
    let result = tokio::task::spawn_blocking(move || watchdog::with_heart(Some(&h), || {
        // Take the writer BEFORE entering the background pool. A pool thread that waits inside a
        // parallel loop may run another queued pool job; if that job blocked on this lock (not
        // reentrant), held further up the same thread, both learners would hang for good.
        // Waiting behind the books' learning counts as alive (the watchdog).
        let mut guard = watchdog::lock_patiently(&writer, "waiting for the store writer");
        let w: &mut crate::app::Sage = &mut guard;
        background::run(move || {
            let id = learner::embedder_id(&*w, embedder.as_deref());
            if let Some(e) = learner::learner_embedder(&s, &id) {
                w.use_embedder(e);
            }
            w.learn(&files, &opts)
        })
    }))
    .await;
    heart.beat(&format!("learned and saved a {} batch", kind.shelf()));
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
    shared.refresh_for(&heart).await;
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

/// Forget the documents `keys` from the store (one save), then refresh what readers see.
async fn forget_docs(shared: Arc<Shared>, writer: Arc<Mutex<Sage>>, keys: Vec<String>, heart: Heart) -> Result<usize, String> {
    let want: HashSet<String> = keys.into_iter().collect();
    let s = Arc::clone(&shared);
    let h = heart.clone();
    let r = tokio::task::spawn_blocking(move || watchdog::with_heart(Some(&h), || {
        let sources: Vec<String> =
            s.reader().sources().unwrap_or_default().into_iter().map(|i| i.source).filter(|src| doc_key_of_source(src).is_some_and(|(_, k)| want.contains(&k))).collect();
        if sources.is_empty() {
            return Ok(0);
        }
        let mut w = watchdog::lock_patiently(&writer, "waiting for the store writer");
        w.forget_sources(&sources).map_err(|e| format!("forgetting: {e}"))
    }))
    .await
    .map_err(|e| format!("forgetting panicked: {e}"))?;
    heart.beat("forgot documents");
    shared.refresh_for(&heart).await;
    r
}

/// Run the shelves until the task is aborted. Never returns an error: failures are logged,
/// recorded and backed off from.
pub async fn run(shared: Arc<Shared>, writer: Arc<Mutex<Sage>>, data_dir: PathBuf, embedder: Option<String>, cfg: ShelvesConfig) {
    let mut kinds = cfg.kinds.clone();
    kinds.retain(|k| sources::withdrawn(*k).is_none());
    if kinds.is_empty() {
        return;
    }
    // About SAGE first: its pages are checked first after every start.
    kinds.sort_by_key(|k| *k != Kind::About);
    let mut names: Vec<&str> = kinds.iter().map(|k| k.shelf()).collect();
    // Two kinds can share a shelf (Courses, News): name each shelf once.
    let mut seen = HashSet::new();
    names.retain(|n| seen.insert(*n));
    log(&format!("shelves on besides books: {}", names.join(", ")));
    let heart = shared.watchdog.heart("shelves");
    let (learn_heart, forget_heart) = (heart.clone(), heart.clone());
    let mut state = ShelvesState::load(&data_dir);
    let reader = Arc::clone(&shared);
    let learn_shared = Arc::clone(&shared);
    let learn_dir = data_dir.clone();
    let forget_shared = Arc::clone(&shared);
    let forget_writer = Arc::clone(&writer);
    let mut ctx = Ctx {
        data_dir: data_dir.clone(),
        http: {
            let mut http = Http::new(feed::http_client(), cfg.gap);
            http.heart = Some(heart.clone());
            http
        },
        learn: Box::new(move |paths, kind| {
            Box::pin(learn_files(Arc::clone(&learn_shared), Arc::clone(&writer), embedder.clone(), learn_dir.clone(), paths, kind, learn_heart.clone()))
        }),
        learned_keys: Box::new(move || store_doc_keys(&reader)),
        forget: Box::new(move |keys| Box::pin(forget_docs(Arc::clone(&forget_shared), Arc::clone(&forget_writer), keys, forget_heart.clone()))),
        curiosity: shared.curiosity.get().cloned(),
        cfg,
    };
    let start = now_secs() + ctx.cfg.first_delay.as_secs();
    if kinds.contains(&Kind::About) {
        let first = kinds.iter().filter_map(|k| state.shelves.get(k)?.next_at).min().unwrap_or(start).min(start);
        state.shelves.entry(Kind::About).or_default().next_at = Some(first);
    }
    let mut last: Option<Kind> = None;
    loop {
        let Some((kind, at)) = next_shelf(&kinds, &state, last, start) else {
            heart.done("no shelf is scheduled");
            return;
        };
        let now = now_secs();
        if at > now {
            heart.sleeping_until(Duration::from_secs(at - now), &format!("waiting for the next {} batch", kind.shelf()));
            tokio::time::sleep(Duration::from_secs(at - now)).await;
        }
        heart.beat(&format!("starting a {} batch", kind.shelf()));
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
            k if rolling(k) => st.listed_at.map(|at| (at + ROLLING_REFRESH).saturating_sub(now)).unwrap_or(ROLLING_REFRESH).max(60),
            Kind::Wikipedia if ctx.curiosity.is_some() => CURIOSITY_RECHECK,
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
        heart.beat(&format!("finished a {} batch", kind.shelf()));
    }
}

#[cfg(test)]
mod tests;
