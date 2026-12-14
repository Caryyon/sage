//! `GET /api/events`: what the public brain is doing, as Server-Sent Events.
//!
//! Every event is one SSE message whose `event:` name is the kind and whose `data:` is one
//! JSON object. Schema version [`SCHEMA`] (in every `status`):
//!
//! | event    | when                                   | data                                                    |
//! |----------|----------------------------------------|---------------------------------------------------------|
//! | `learn`  | a book starts, per embedding batch, done/failed; on connect mid-book, a replay | [`LearnEvent`]: `phase`, `source` (with the `mirror` that served a downloaded book), `ids`, `positions`, `done`, `total`, `memories`, `replay` |
//! | `recall` | someone searched                       | [`RecallEvent`]: hit ids and the overall confidence. **Never the query text.** |
//! | `status` | on connect, every 15 s, after each book| [`StatusEvent`]: counts, what is being learned, last learned (each with its download `mirror`), next feed time |
//! | `layout` | every position changed (refit) or a viewer fell behind | [`LayoutEvent`]: re-fetch `/api/snapshot?g=<generation>` |
//! | `dream`  | reserved: consolidation links (Memory Cube "sleep"); not emitted yet | [`DreamEvent`]: `links` |
//!
//! Positions are flat `[x0, y0, z0, x1, …]` in `[0, 1]`, rounded to 4 decimals; `ids[i]` is
//! the chunk id of the point at `positions[3i..3i+3]` (the ids the snapshot's `ids` runs use).

use serde::{Deserialize, Serialize};

/// Event schema version.
pub const SCHEMA: u32 = 1;

/// A book, as events name it (index into the snapshot's `sources` once stored).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceRef {
    pub index: usize,
    pub title: String,
    pub color: String,
    pub origin: String,
    /// The download mirror that served the book (its host, e.g. `gutenberg.pglaf.org`).
    /// Absent for books from the seed corpus or a feed directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LearnPhase {
    /// Read and chunked; embedding starts. `total` is the number of passages.
    Start,
    /// One embedding batch: `ids` / `positions` are new points.
    Batch,
    /// Stored: every point of the book is in the next snapshot.
    Done,
    /// Not stored (the points sent for it are gone).
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LearnEvent {
    pub phase: LearnPhase,
    pub source: SourceRef,
    #[serde(default)]
    pub ids: Vec<u64>,
    #[serde(default)]
    pub positions: Vec<f32>,
    pub done: usize,
    pub total: usize,
    /// Memories in the brain, counting this book's passages so far (`start`, `batch`), after
    /// it was stored (`done`), or without it (`failed`): the page's counter follows batches.
    #[serde(default)]
    pub memories: usize,
    /// Unix seconds.
    pub at: u64,
    /// Sent to a viewer who connected while the book was being read: its `start` and one
    /// `batch` with every passage embedded so far (already in place, not arriving). Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replay: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecallEvent {
    /// Chunk ids of the hits, best first.
    pub hits: Vec<u64>,
    /// `none` | `low` | `medium` | `high`.
    pub confidence: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Learning {
    pub title: String,
    pub origin: String,
    pub done: usize,
    pub total: usize,
    pub started_at: u64,
    /// The download mirror that served it, as in [`SourceRef::mirror`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LastLearned {
    pub title: String,
    pub origin: String,
    pub chunks: usize,
    pub at: u64,
    /// The download mirror that served it, as in [`SourceRef::mirror`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatusEvent {
    pub schema: u32,
    pub memories: usize,
    pub sources: usize,
    /// The snapshot generation: fetch `/api/snapshot?g=<generation>` when it differs from
    /// the one you have.
    pub generation: u64,
    pub layout: String,
    pub learning: Option<Learning>,
    pub last_learned: Option<LastLearned>,
    /// Unix seconds of the next feed download (`None`: not scheduled, e.g. the list is done).
    pub next_feed_at: Option<u64>,
    /// Books on the reading list not learned yet.
    pub feed_remaining: usize,
    pub viewers: usize,
    pub uptime_s: u64,
    pub version: String,
    pub at: u64,
    /// The learning loops' heartbeats (watchdog): how long since each showed life.
    #[serde(default)]
    pub loops: Vec<super::watchdog::LoopHealth>,
    /// The store's files as searches see them (`None`: nothing learned yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<StoreFiles>,
    /// What visitors' unanswered questions made it read ([`super::curiosity`]): counts only,
    /// never a topic (`None`: curiosity is off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curiosity: Option<super::curiosity::CuriosityStatus>,
}

/// The knowledge store on disk: the base (`knowledge.bin`, rewritten only by a compaction) and
/// the log of saves since (`knowledge.log`, appended to by every learned book and forget).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreFiles {
    pub base_bytes: u64,
    /// 0: no log (just compacted, or never saved since).
    pub log_bytes: u64,
    /// Saves in the log (one per book learned, forget or access fold).
    pub log_records: u64,
    /// The last save's sequence number; a compaction keeps it.
    pub generation: u64,
}

impl From<crate::knowledge::store::DiskState> for StoreFiles {
    fn from(d: crate::knowledge::store::DiskState) -> Self {
        StoreFiles { base_bytes: d.base_bytes, log_bytes: d.log_bytes, log_records: d.log_records, generation: d.generation }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutEvent {
    pub generation: u64,
    /// `refit` (new basis) or `resync` (this viewer missed events).
    pub reason: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DreamLink {
    pub a: u64,
    pub b: u64,
    /// In [0, 1].
    pub strength: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DreamEvent {
    /// e.g. `consolidation`.
    pub kind: String,
    pub links: Vec<DreamLink>,
    pub at: u64,
}

/// One event, ready for the wire.
#[derive(Clone, Debug, PartialEq)]
pub enum ObsEvent {
    Learn(LearnEvent),
    Recall(RecallEvent),
    Status(StatusEvent),
    Layout(LayoutEvent),
    Dream(DreamEvent),
}

impl ObsEvent {
    /// The SSE `event:` name.
    pub fn name(&self) -> &'static str {
        match self {
            ObsEvent::Learn(_) => "learn",
            ObsEvent::Recall(_) => "recall",
            ObsEvent::Status(_) => "status",
            ObsEvent::Layout(_) => "layout",
            ObsEvent::Dream(_) => "dream",
        }
    }

    /// The SSE `data:` payload (one line of JSON).
    pub fn data(&self) -> String {
        let v = match self {
            ObsEvent::Learn(e) => serde_json::to_string(e),
            ObsEvent::Recall(e) => serde_json::to_string(e),
            ObsEvent::Status(e) => serde_json::to_string(e),
            ObsEvent::Layout(e) => serde_json::to_string(e),
            ObsEvent::Dream(e) => serde_json::to_string(e),
        };
        v.expect("events serialise")
    }

    /// The whole SSE message, as written on the wire.
    pub fn to_sse(&self) -> String {
        format!("event: {}\ndata: {}\n\n", self.name(), self.data())
    }
}

/// Flatten positions for the wire, rounded to 4 decimals (0.1 mm in a 1 m cube; ~40% fewer bytes).
pub fn flat_positions(points: &[[f32; 3]]) -> Vec<f32> {
    points.iter().flat_map(|p| p.map(|x| (x * 10_000.0).round() / 10_000.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn src() -> SourceRef {
        SourceRef { index: 2, title: "Dracula by Bram Stoker".into(), color: "#aabbcc".into(), origin: "gutenberg:345".into(), mirror: None }
    }

    fn parse(e: &ObsEvent) -> (String, Value) {
        let wire = e.to_sse();
        assert!(wire.ends_with("\n\n"), "one message: {wire:?}");
        let mut lines = wire.trim_end().lines();
        let name = lines.next().unwrap().strip_prefix("event: ").unwrap().to_string();
        let data = lines.next().unwrap().strip_prefix("data: ").unwrap();
        assert!(lines.next().is_none(), "data is a single line");
        (name, serde_json::from_str(data).unwrap())
    }

    #[test]
    fn learn_events_carry_ids_and_flat_positions() {
        let e = ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Batch,
            source: src(),
            ids: vec![7, 8],
            positions: flat_positions(&[[0.123_456, 0.5, 1.0], [0.0, 0.25, 0.999_99]]),
            done: 2,
            total: 10,
            memories: 1002,
            at: 1,
            replay: false,
        });
        let (name, v) = parse(&e);
        assert_eq!(name, "learn");
        assert_eq!(v["memories"], 1002);
        assert_eq!(v["phase"], "batch");
        assert_eq!(v["ids"], serde_json::json!([7, 8]));
        assert_eq!(v["positions"].as_array().unwrap().len(), 6);
        assert!((v["positions"][0].as_f64().unwrap() - 0.1235).abs() < 1e-6);
        assert_eq!(v["source"]["origin"], "gutenberg:345");
        assert_eq!(v["source"]["index"], 2);
        assert!(v["source"].get("mirror").is_none(), "no mirror key for a book that wasn't downloaded");
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys.len(), 8, "{keys:?}");
    }

    #[test]
    fn downloaded_books_name_their_mirror() {
        let mut s = src();
        s.mirror = Some("gutenberg.pglaf.org".into());
        let e = ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Start,
            source: s,
            ids: vec![],
            positions: vec![],
            done: 0,
            total: 10,
            memories: 5,
            at: 1,
            replay: false,
        });
        let (_, v) = parse(&e);
        assert_eq!(v["source"]["mirror"], "gutenberg.pglaf.org");
        let last = LastLearned { title: "T".into(), origin: "gutenberg:74".into(), chunks: 3, at: 4, mirror: Some("aleph.pglaf.org".into()) };
        let v = serde_json::to_value(&last).unwrap();
        assert_eq!(v["mirror"], "aleph.pglaf.org");
        // Older state files (no mirror) still load.
        let old: LastLearned = serde_json::from_str(r#"{"title":"T","origin":"gutenberg:1","chunks":3,"at":4}"#).unwrap();
        assert_eq!(old.mirror, None);
    }

    #[test]
    fn recall_events_hold_hit_ids_and_confidence_only() {
        let e = ObsEvent::Recall(RecallEvent { hits: vec![3, 1, 4], confidence: "high".into(), at: 9 });
        let (name, v) = parse(&e);
        assert_eq!(name, "recall");
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, vec!["at", "confidence", "hits"], "no query text, ever");
        // And the type can't grow one by accident: unknown fields are rejected.
        assert!(serde_json::from_str::<RecallEvent>(r#"{"hits":[],"confidence":"low","at":1,"query":"x"}"#).is_err());
    }

    #[test]
    fn status_layout_and_dream_have_their_names_and_fields() {
        let status = ObsEvent::Status(StatusEvent {
            schema: SCHEMA,
            memories: 10,
            sources: 2,
            generation: 4,
            layout: "pca-3d".into(),
            learning: Some(Learning {
                title: "Emma by Jane Austen".into(),
                origin: "gutenberg:158".into(),
                done: 64,
                total: 900,
                started_at: 5,
                mirror: Some("gutenberg.pglaf.org".into()),
            }),
            last_learned: None,
            next_feed_at: Some(100),
            feed_remaining: 150,
            viewers: 3,
            uptime_s: 60,
            version: "0.7.0".into(),
            at: 6,
            loops: Vec::new(),
            store: Some(StoreFiles { base_bytes: 900, log_bytes: 140, log_records: 2, generation: 7 }),
            curiosity: Some(crate::observatory::curiosity::CuriosityStatus { topics_pending: 3, learned_today: 1, learned: 9, per_day: 50 }),
        });
        let (name, v) = parse(&status);
        assert_eq!(name, "status");
        assert_eq!(v["schema"], SCHEMA);
        assert_eq!(v["learning"]["total"], 900);
        assert_eq!(v["curiosity"], serde_json::json!({ "topics_pending": 3, "learned_today": 1, "learned": 9, "per_day": 50 }));
        assert_eq!(v["learning"]["mirror"], "gutenberg.pglaf.org");
        assert!(v["last_learned"].is_null());
        assert_eq!((v["store"]["base_bytes"].as_u64(), v["store"]["log_bytes"].as_u64()), (Some(900), Some(140)));

        let (name, v) = parse(&ObsEvent::Layout(LayoutEvent { generation: 5, reason: "refit".into(), at: 1 }));
        assert_eq!((name.as_str(), v["generation"].as_u64()), ("layout", Some(5)));

        let dream = ObsEvent::Dream(DreamEvent { kind: "consolidation".into(), links: vec![DreamLink { a: 1, b: 2, strength: 0.5 }], at: 1 });
        let (name, v) = parse(&dream);
        assert_eq!(name, "dream");
        assert_eq!(v["links"][0]["b"], 2);
    }

    #[test]
    fn titles_with_newlines_stay_on_one_data_line() {
        let mut s = src();
        s.title = "Line one\nline two\r\nthree".into();
        let e = ObsEvent::Learn(LearnEvent {
            phase: LearnPhase::Start,
            source: s,
            ids: vec![],
            positions: vec![],
            done: 0,
            total: 1,
            memories: 0,
            at: 1,
            replay: true,
        });
        let (_, v) = parse(&e);
        assert_eq!(v["source"]["title"], "Line one\nline two\r\nthree");
        assert_eq!(v["replay"], true, "replays say so (and other events carry no `replay` key)");
    }
}
