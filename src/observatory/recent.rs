//! `GET /api/recent`: what the brain learned lately, with a few passages of each source and
//! where the original lives (its URL, licence and who to credit), plus how much each shelf
//! took in over the window. Read-only and public: it shows only what the page and search
//! already show (titles, origins, passages, the original's link), never a server path.
//!
//! Made for the social poster (`tools/social/` on `feature/social-poster`): "Today I learned"
//! quotes a sentence of a passage with its credit and link, and "what I read this week" counts
//! per shelf.
//!
//! # Query
//!
//! | parameter  | default            | range                     | meaning                               |
//! |------------|--------------------|---------------------------|---------------------------------------|
//! | `since`    | now − [`DEFAULT_WINDOW`] | ≥ now − [`MAX_WINDOW`] | Unix seconds: sources learned at or after |
//! | `until`    | none               | ≥ `since`                 | Unix seconds: and before (exclusive)  |
//! | `shelf`    | every shelf        | comma-separated shelves   | list only these shelves' sources (`encyclopedia,courses`); the window's counts stay whole |
//! | `limit`    | [`DEFAULT_LIMIT`]  | 1 ..= [`MAX_LIMIT`]       | sources listed, newest first          |
//! | `passages` | [`DEFAULT_PASSAGES`] | 0 ..= [`MAX_PASSAGES`]  | passages per listed source            |
//!
//! # Response
//!
//! ```json
//! { "schema": 1, "at": 1797133118, "since": 1796528318, "until": null, "memories": 682021,
//!   "window": { "sources": 412, "memories": 9133,
//!               "by_shelf": { "encyclopedia": { "sources": 300, "memories": 7000 }, … } },
//!   "sources": [ { "title": "Cave painting", "origin": "wikipedia:Cave_painting",
//!                  "shelf": "encyclopedia", "learned_at": 1797133094, "chunks": 404,
//!                  "doc": { "url": "https://en.wikipedia.org/wiki/Cave_painting",
//!                           "license": "CC BY-SA 4.0", "license_url": "…", "attribution": "…" },
//!                  "passages": [ { "id": 1, "ordinal": 0, "heading": "Overview", "text": "…" } ] } ] }
//! ```
//!
//! Sources whose origin is unknown (not a feed book or a shelf's document) are never listed or
//! counted. The window is counted over every source in it; `sources` lists at most `limit`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::knowledge::KnowledgeStore;

pub const SCHEMA: u32 = 1;
/// Default window: the last week.
pub const DEFAULT_WINDOW: u64 = 7 * 24 * 3600;
/// Furthest back `since` may reach: two weeks.
pub const MAX_WINDOW: u64 = 14 * 24 * 3600;
pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 100;
pub const DEFAULT_PASSAGES: usize = 3;
pub const MAX_PASSAGES: usize = 8;
/// Longest passage text returned, in characters (cut at a word, with "…").
pub const MAX_PASSAGE_CHARS: usize = 1200;
/// Passages shorter than this are skipped when a longer one is available (headings, captions).
const MIN_PASSAGE_CHARS: usize = 80;
/// `Cache-Control` for the response: it changes once a book, at most.
pub const CACHE_CONTROL: &str = "public, max-age=120";

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RecentQuery {
    pub since: Option<u64>,
    pub until: Option<u64>,
    pub limit: Option<usize>,
    pub passages: Option<usize>,
    pub shelf: Option<String>,
}

/// The query with defaults filled in and every value clamped to its range, at `now`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub since: u64,
    /// Exclusive; `None`: up to now.
    pub until: Option<u64>,
    pub limit: usize,
    pub passages: usize,
    /// List only these shelves' sources; empty: every shelf.
    pub shelves: Vec<String>,
}

impl RecentQuery {
    pub fn window(&self, now: u64) -> Window {
        let earliest = now.saturating_sub(MAX_WINDOW);
        let since = self.since.unwrap_or_else(|| now.saturating_sub(DEFAULT_WINDOW)).clamp(earliest, now);
        let shelves = self
            .shelf
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .take(16)
            .collect();
        Window {
            since,
            until: self.until.map(|u| u.max(since)),
            limit: self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT),
            passages: self.passages.unwrap_or(DEFAULT_PASSAGES).min(MAX_PASSAGES),
            shelves,
        }
    }
}

/// Recent answers, so a public, unmetered route stays cheap (see `recent_api` in the server):
/// keyed by the clamped query, the minute and the snapshot generation; only the current
/// minute's are kept, at most [`Cache::MAX`].
#[derive(Default)]
pub struct Cache {
    entries: Vec<(Window, u64, u64, axum::body::Bytes)>,
}

impl Cache {
    /// Seconds the clock is rounded down to (and an answer is reused for).
    pub const TTL: u64 = 60;
    pub const MAX: usize = 32;

    /// `now` rounded down to the minute: every request within it sees the same window.
    pub fn minute(now: u64) -> u64 {
        now / Self::TTL * Self::TTL
    }

    pub fn get(&self, w: &Window, minute: u64, generation: u64) -> Option<axum::body::Bytes> {
        self.entries.iter().find(|(ew, m, g, _)| ew == w && *m == minute && *g == generation).map(|e| e.3.clone())
    }

    pub fn put(&mut self, w: Window, minute: u64, generation: u64, body: axum::body::Bytes) {
        self.entries.retain(|(_, m, g, _)| *m == minute && *g == generation);
        if self.entries.len() >= Self::MAX {
            self.entries.remove(0);
        }
        self.entries.push((w, minute, generation, body));
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The response body for `w` over `store` (see the module docs). `origin_of` and `doc_of` are
/// [`super::guard::origin_of_source`] and [`super::sources::doc_info`] in the server.
pub fn recent(
    store: &KnowledgeStore,
    w: Window,
    now: u64,
    origin_of: impl Fn(&str) -> String,
    doc_of: impl Fn(&str) -> Value,
) -> Value {
    let mut in_window: Vec<(&crate::knowledge::store::SourceRecord, String)> = store
        .source_records()
        .iter()
        .filter(|r| r.learned_at >= w.since && w.until.is_none_or(|u| r.learned_at < u) && !r.is_note())
        .map(|r| (r, origin_of(&r.source)))
        .filter(|(_, o)| o != "unknown")
        .collect();
    let mut by_shelf: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
    let mut memories = 0usize;
    for (r, origin) in &in_window {
        let e = by_shelf.entry(shelf_of(origin)).or_default();
        e.0 += 1;
        e.1 += r.chunk_ids.len();
        memories += r.chunk_ids.len();
    }
    // Newest first; learning order breaks ties (later learned first).
    in_window.reverse();
    in_window.sort_by_key(|(r, _)| std::cmp::Reverse(r.learned_at));
    let sources: Vec<Value> = in_window
        .iter()
        .filter(|(_, origin)| w.shelves.is_empty() || w.shelves.iter().any(|s| s == shelf_of(origin)))
        .take(w.limit)
        .map(|(r, origin)| {
            let mut doc = doc_of(&r.source);
            if let Some(o) = doc.as_object_mut() {
                o.remove("shelf");
            }
            json!({
                "title": r.display_title(),
                "origin": origin,
                "shelf": shelf_of(origin),
                "learned_at": r.learned_at,
                "chunks": r.chunk_ids.len(),
                "doc": doc,
                "passages": pick_passages(store, &r.chunk_ids, w.passages)
                    .into_iter()
                    .map(|c| {
                        let heading: Vec<&str> =
                            c.heading_path.iter().map(String::as_str).filter(|h| !h.is_empty() && *h != r.title).collect();
                        json!({ "id": c.id, "ordinal": c.ordinal, "heading": heading.join(" › "), "text": cap(&c.text, MAX_PASSAGE_CHARS) })
                    })
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let by_shelf: serde_json::Map<String, Value> = by_shelf
        .into_iter()
        .map(|(k, (s, m))| (k.to_string(), json!({ "sources": s, "memories": m })))
        .collect();
    json!({
        "schema": SCHEMA,
        "at": now,
        "since": w.since,
        "until": w.until,
        "memories": store.len(),
        "window": { "sources": in_window.len(), "memories": memories, "by_shelf": by_shelf },
        "sources": sources,
    })
}

/// The shelf of an origin (`wikipedia:…` → `encyclopedia`), `other` when unknown.
pub fn shelf_of(origin: &str) -> &'static str {
    super::sources::kind_of_origin(origin).map_or("other", |k| k.shelf())
}

/// Up to `n` passages of a source: its first passage of real prose (an article's lead), then
/// passages spread evenly over the rest, skipping very short ones while longer ones remain.
fn pick_passages<'a>(store: &'a KnowledgeStore, ids: &[u64], n: usize) -> Vec<&'a crate::knowledge::store::StoredChunk> {
    if n == 0 || ids.is_empty() {
        return Vec::new();
    }
    let chunks: Vec<&crate::knowledge::store::StoredChunk> = ids.iter().filter_map(|&id| store.chunk(id)).collect();
    let long: Vec<&crate::knowledge::store::StoredChunk> =
        chunks.iter().copied().filter(|c| c.text.trim().chars().count() >= MIN_PASSAGE_CHARS).collect();
    let pool = if long.is_empty() { chunks } else { long };
    if pool.len() <= n {
        return pool;
    }
    // Index 0, then evenly spaced: i * len / n.
    (0..n).map(|i| pool[i * pool.len() / n]).collect()
}

/// `s` trimmed, at most `max` characters, cut at a word with "…" when longer.
fn cap(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if i > cut.len() / 2 => cut[..i].trim_end().to_string(),
        _ => cut,
    };
    format!("{cut}…")
}

/// [`recent`] for the server's store in `data_dir`.
pub fn for_server(store: &KnowledgeStore, data_dir: &Path, w: Window, now: u64) -> Value {
    recent(store, w, now, super::guard::origin_of_source, |s| super::sources::doc_info(data_dir, s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_is_clamped() {
        let now = 10_000_000;
        let w = RecentQuery::default().window(now);
        let none = Vec::<String>::new();
        assert_eq!(w, Window { since: now - DEFAULT_WINDOW, until: None, limit: DEFAULT_LIMIT, passages: DEFAULT_PASSAGES, shelves: none.clone() });
        let w = RecentQuery { since: Some(0), limit: Some(0), passages: Some(99), ..Default::default() }.window(now);
        assert_eq!(w, Window { since: now - MAX_WINDOW, until: None, limit: 1, passages: MAX_PASSAGES, shelves: none.clone() });
        let w = RecentQuery { since: Some(now + 50), until: Some(3), limit: Some(10_000), passages: Some(0), shelf: Some(" Encyclopedia,,courses ".into()) }
            .window(now);
        assert_eq!(w, Window { since: now, until: Some(now), limit: MAX_LIMIT, passages: 0, shelves: vec!["encyclopedia".into(), "courses".into()] });
        // Early clocks don't underflow.
        assert_eq!(RecentQuery::default().window(5).since, 0);
    }

    #[test]
    fn the_cache_keeps_this_minute_and_generation_only() {
        let w = |since| Window { since, until: None, limit: 1, passages: 0, shelves: vec![] };
        let b = |s: &'static str| axum::body::Bytes::from_static(s.as_bytes());
        assert_eq!(Cache::minute(119), 60);
        assert_eq!(Cache::minute(120), 120);
        let mut c = Cache::default();
        c.put(w(1), 60, 7, b("a"));
        assert_eq!(c.get(&w(1), 60, 7), Some(b("a")));
        assert_eq!(c.get(&w(2), 60, 7), None, "another query");
        assert_eq!(c.get(&w(1), 120, 7), None, "the next minute");
        assert_eq!(c.get(&w(1), 60, 8), None, "the brain changed");
        c.put(w(2), 120, 7, b("b"));
        assert_eq!(c.len(), 1, "older minutes are dropped");
        for i in 0..(Cache::MAX as u64 + 10) {
            c.put(w(100 + i), 120, 7, b("x"));
        }
        assert_eq!(c.len(), Cache::MAX, "bounded");
    }

    #[test]
    fn long_passages_are_cut_at_a_word() {
        assert_eq!(cap("  short  ", 10), "short");
        let s = "alpha beta gamma delta epsilon";
        let c = cap(s, 14);
        assert!(c.ends_with('…') && c.chars().count() <= 14, "{c}");
        assert_eq!(c, "alpha beta…");
        assert_eq!(cap("ééééééééééé", 5).chars().count(), 5, "char boundaries, not bytes");
    }

    #[test]
    fn shelves_by_origin() {
        assert_eq!(shelf_of("wikipedia:Cave_painting"), "encyclopedia");
        assert_eq!(shelf_of("gutenberg:11"), "books");
        assert_eq!(shelf_of("wikibooks:Cookbook"), "courses");
        assert_eq!(shelf_of("unknown"), "other");
        assert_eq!(shelf_of("wikipediax:Foo"), "other");
    }

    /// On a real store (a copy: it is only read): `SAGE_RECENT_STORE=/tmp/copy cargo test
    /// --features observatory --lib recent_on_a_real_store -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn recent_on_a_real_store() {
        let Ok(dir) = std::env::var("SAGE_RECENT_STORE") else { return };
        let dir = std::path::PathBuf::from(dir);
        let sage = crate::app::Sage::open_at(&dir).unwrap().with_config(super::super::server::public_config());
        let store = sage.store().unwrap().expect("a store");
        let newest = store.source_records().iter().map(|r| r.learned_at).max().unwrap_or(0);
        let w = RecentQuery {
            since: Some(newest.saturating_sub(DEFAULT_WINDOW)),
            limit: Some(5),
            passages: Some(2),
            shelf: std::env::var("SAGE_RECENT_SHELF").ok(),
            ..Default::default()
        }
        .window(newest);
        let started = std::time::Instant::now();
        let v = for_server(store, &dir, w, newest);
        eprintln!("{} in {:?}", serde_json::to_string_pretty(&v).unwrap(), started.elapsed());
        assert!(v["sources"].as_array().is_some_and(|a| !a.is_empty()));
    }
}
