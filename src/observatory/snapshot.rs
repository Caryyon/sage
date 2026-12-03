//! `GET /api/snapshot`: every memory's position, book and flags in one compact binary body.
//!
//! # Format (version [`FORMAT`], all integers little-endian)
//!
//! ```text
//! offset 0   "SGOB"                     magic
//!        4   u32 format                 = 1
//!        8   u32 header_len
//!        12  header_len bytes           JSON header (UTF-8), see [`Header`]
//!            0–3 zero bytes             padding to a multiple of 4
//!        P   u32 n                      number of points
//!        P+4 n × 3 × f32                x, y, z in [0, 1] (aligned: a Float32Array view works)
//!            n × u16                    source index into header.sources
//!            n × u8                     flags ([`FLAG_RECENT`] | [`FLAG_NOVEL`] | [`FLAG_SECTION_START`])
//! ```
//!
//! That is 15 bytes per point. Point `i`'s chunk id comes from `header.ids`: runs of
//! consecutive ids `[first, count]` in point order (one run per book, typically). Points are in
//! store order (learning order).

use serde::{Deserialize, Serialize};

use super::layout::MapLayout;
use crate::knowledge::KnowledgeStore;

pub const MAGIC: &[u8; 4] = b"SGOB";
pub const FORMAT: u32 = 1;
/// Learned in the last [`RECENT_SECS`].
pub const FLAG_RECENT: u8 = 1;
/// Novel when learned: `MemoryMeta::novelty` ≥ [`NOVEL_AT`] (unlike anything stored before).
pub const FLAG_NOVEL: u8 = 2;
/// The first passage of its section (a chapter opening).
pub const FLAG_SECTION_START: u8 = 4;
pub const RECENT_SECS: u64 = 24 * 3600;
pub const NOVEL_AT: f32 = 0.35;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub format: u32,
    /// Changes whenever the snapshot does; `GET /api/snapshot?g=<generation>` busts caches.
    pub generation: u64,
    pub layout: LayoutInfo,
    pub sources: Vec<SourceEntry>,
    pub stats: Stats,
    /// Chunk ids in point order, as runs `[first_id, count]`.
    pub ids: Vec<[u64; 2]>,
    pub points: usize,
    /// Unix seconds.
    pub generated_at: u64,
    /// SAGE version.
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutInfo {
    pub name: String,
    pub description: String,
    pub generation: u64,
}

/// One book. Never its path on the server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceEntry {
    pub title: String,
    /// `#rrggbb`.
    pub color: String,
    /// Unix seconds.
    pub learned_at: u64,
    pub chunks: usize,
    /// `gutenberg:<ebook id>`.
    pub origin: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub memories: usize,
    pub sources: usize,
    pub embedder: String,
    pub dim: usize,
    pub updated_at: u64,
}

/// The books of `store` as the page shows them, in store order (indexes match the points').
pub fn source_entries(store: &KnowledgeStore, origin_of: impl Fn(&str) -> String) -> Vec<SourceEntry> {
    let sources = store.sources();
    let origins: Vec<String> = sources.iter().map(|s| origin_of(&s.source)).collect();
    set_by_shelf(origins.iter().any(|o| {
        crate::observatory::sources::kind_of_origin(o).is_some_and(|k| k != crate::observatory::sources::Kind::Gutenberg)
    }));
    sources
        .into_iter()
        .zip(origins)
        .enumerate()
        .map(|(i, (s, origin))| SourceEntry {
            title: s.title.clone(),
            color: colour_of(i, &origin),
            learned_at: s.learned_at,
            chunks: s.chunks,
            origin,
        })
        .collect()
}

/// Whether the store holds more than books: then memories are coloured by shelf.
static BY_SHELF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Note whether the store holds more than books (set by each snapshot; see [`colour_of`]).
pub fn set_by_shelf(on: bool) {
    BY_SHELF.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Colour of the `i`-th source, with origin `origin`: a book of a books-only store as before
/// ([`source_color`]); once other shelves are in, a hue family per shelf, each document a
/// shade of it ([`crate::observatory::sources::document_color`]).
pub fn colour_of(i: usize, origin: &str) -> String {
    use crate::observatory::sources::{document_color, kind_of_origin, Kind};
    match kind_of_origin(origin) {
        Some(k) if k != Kind::Gutenberg || BY_SHELF.load(std::sync::atomic::Ordering::Relaxed) => document_color(k, origin),
        _ => source_color(i),
    }
}

/// Build the snapshot of `store` placed by `layout`. Chunks the layout hasn't placed yet sit in
/// the cube's centre.
pub fn build(
    store: &KnowledgeStore,
    layout: &dyn MapLayout,
    generation: u64,
    now: u64,
    origin_of: impl Fn(&str) -> String,
) -> Vec<u8> {
    let sources = source_entries(store, origin_of);
    let source_index: std::collections::HashMap<String, u16> = store
        .sources()
        .into_iter()
        .enumerate()
        .map(|(i, s)| (s.source, i.min(u16::MAX as usize) as u16))
        .collect();
    let n = store.len();
    let mut positions = Vec::with_capacity(n);
    let mut src = Vec::with_capacity(n);
    let mut flags = Vec::with_capacity(n);
    let mut ids: Vec<[u64; 2]> = Vec::new();
    for c in store.chunks() {
        positions.push(layout.position(c.id).unwrap_or([0.5, 0.5, 0.5]));
        src.push(source_index.get(&c.source).copied().unwrap_or(u16::MAX));
        let mut f = 0u8;
        if now.saturating_sub(c.meta.learned_at) < RECENT_SECS {
            f |= FLAG_RECENT;
        }
        if c.meta.novelty.is_some_and(|v| v >= NOVEL_AT) {
            f |= FLAG_NOVEL;
        }
        if c.ordinal == 0 || store.neighbors(c.id).prev.is_none() {
            f |= FLAG_SECTION_START;
        }
        flags.push(f);
        match ids.last_mut() {
            Some(run) if run[0] + run[1] == c.id => run[1] += 1,
            _ => ids.push([c.id, 1]),
        }
    }
    let stats = store.stats();
    let header = Header {
        format: FORMAT,
        generation,
        layout: LayoutInfo {
            name: layout.name().to_string(),
            description: layout.description().to_string(),
            generation: layout.generation(),
        },
        stats: Stats {
            memories: stats.chunks,
            sources: stats.sources,
            embedder: stats.embedder_id,
            dim: stats.dim,
            updated_at: stats.updated_at,
        },
        sources,
        ids,
        points: n,
        generated_at: now,
        version: env!("CARGO_PKG_VERSION").to_string(),
    };
    encode(&header, &positions, &src, &flags)
}

/// The binary body (see the module docs).
pub fn encode(header: &Header, positions: &[[f32; 3]], sources: &[u16], flags: &[u8]) -> Vec<u8> {
    assert!(positions.len() == sources.len() && sources.len() == flags.len(), "one entry per point");
    let json = serde_json::to_vec(header).expect("the header serialises");
    let n = positions.len();
    let mut out = Vec::with_capacity(16 + json.len() + 4 + n * 15);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out.extend_from_slice(&(n as u32).to_le_bytes());
    for p in positions {
        for x in p {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    for s in sources {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out.extend_from_slice(flags);
    out
}

/// A decoded snapshot (tests, tools).
#[derive(Debug, PartialEq)]
pub struct Decoded {
    pub header: Header,
    pub positions: Vec<[f32; 3]>,
    pub sources: Vec<u16>,
    pub flags: Vec<u8>,
}

impl Decoded {
    /// Chunk ids in point order, from the header's runs.
    pub fn ids(&self) -> Vec<u64> {
        self.header.ids.iter().flat_map(|[first, count]| *first..first + count).collect()
    }
}

pub fn decode(bytes: &[u8]) -> Result<Decoded, String> {
    let u32_at = |o: usize| -> Result<u32, String> {
        bytes.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "truncated".to_string())
    };
    if bytes.get(..4) != Some(MAGIC) {
        return Err("not a SAGE Observatory snapshot".into());
    }
    let format = u32_at(4)?;
    if format != FORMAT {
        return Err(format!("snapshot format {format}, expected {FORMAT}"));
    }
    let hlen = u32_at(8)? as usize;
    let json = bytes.get(12..12 + hlen).ok_or("truncated header")?;
    let header: Header = serde_json::from_slice(json).map_err(|e| format!("header: {e}"))?;
    let p = (12 + hlen).div_ceil(4) * 4;
    let n = u32_at(p)? as usize;
    let pos_start = p + 4;
    let src_start = pos_start + n * 12;
    let flag_start = src_start + n * 2;
    if bytes.len() != flag_start + n {
        return Err(format!("{} bytes, expected {}", bytes.len(), flag_start + n));
    }
    let f32_at = |o: usize| f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let positions = (0..n).map(|i| std::array::from_fn(|a| f32_at(pos_start + i * 12 + a * 4))).collect();
    let sources = (0..n).map(|i| u16::from_le_bytes(bytes[src_start + i * 2..src_start + i * 2 + 2].try_into().unwrap())).collect();
    let flags = bytes[flag_start..].to_vec();
    Ok(Decoded { header, positions, sources, flags })
}

// ── Palette ─────────────────────────────────────────────────────────────────────────────────

/// Colour of the `i`-th book: OKLCH hues a golden angle apart, three lightness steps, so
/// neighbours in learning order are always far apart in hue and every colour reads on black.
pub fn source_color(i: usize) -> String {
    let hue = (24.0 + i as f64 * 137.507_764) % 360.0;
    let (l, c) = [(0.78, 0.14), (0.70, 0.16), (0.86, 0.11)][i % 3];
    let [r, g, b] = oklch_to_srgb(l, c, hue);
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub(crate) fn oklch_to_srgb(l: f64, c: f64, hue_deg: f64) -> [u8; 3] {
    let h = hue_deg.to_radians();
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let lin = [
        4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
        -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3,
    ];
    lin.map(|x| {
        let x = x.clamp(0.0, 1.0);
        let v = if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{Chunk, Document, Section};
    use crate::observatory::layout::PcaLayout;

    fn header(points: usize) -> Header {
        Header {
            format: FORMAT,
            generation: 3,
            layout: LayoutInfo { name: "pca-3d".into(), description: "d".into(), generation: 1 },
            sources: vec![SourceEntry { title: "Book".into(), color: source_color(0), learned_at: 1, chunks: points, origin: "gutenberg:1".into() }],
            stats: Stats { memories: points, sources: 1, embedder: "hash:v1".into(), dim: 8, updated_at: 2 },
            ids: vec![[10, points as u64]],
            points,
            generated_at: 5,
            version: "0.7.0-dev".into(),
        }
    }

    #[test]
    fn encodes_15_bytes_per_point_with_aligned_positions() {
        for extra_title in ["", "x", "xy", "xyz"] {
            let mut h = header(3);
            h.sources[0].title.push_str(extra_title);
            let pos = vec![[0.0, 0.5, 1.0], [0.25, 0.75, 0.125], [1.0, 0.0, 0.5]];
            let bytes = encode(&h, &pos, &[0, 0, 0], &[FLAG_RECENT, 0, FLAG_NOVEL | FLAG_SECTION_START]);
            assert_eq!(&bytes[..4], MAGIC);
            let hlen = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
            let p = (12 + hlen).div_ceil(4) * 4;
            assert_eq!(p % 4, 0);
            assert_eq!(bytes.len(), p + 4 + 3 * 15, "15 bytes per point");
            // Little-endian f32 at an aligned offset.
            assert_eq!(f32::from_le_bytes(bytes[p + 4 + 4..p + 4 + 8].try_into().unwrap()), 0.5);
            let d = decode(&bytes).unwrap();
            assert_eq!(d.header, h);
            assert_eq!(d.positions, pos);
            assert_eq!(d.flags, vec![FLAG_RECENT, 0, FLAG_NOVEL | FLAG_SECTION_START]);
            assert_eq!(d.ids(), vec![10, 11, 12]);
        }
    }

    #[test]
    fn decode_rejects_garbage() {
        assert!(decode(b"nope").is_err());
        let bytes = encode(&header(1), &[[0.1, 0.2, 0.3]], &[0], &[0]);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let mut wrong = bytes.clone();
        wrong[4] = 9;
        assert!(decode(&wrong).is_err());
    }

    #[test]
    fn snapshot_of_a_store_has_every_chunk_in_order_with_its_book() {
        let dim = 8;
        let mut store = KnowledgeStore::new("hash:v1", dim);
        for (d, n) in [(0usize, 5usize), (1, 3)] {
            let doc = Document {
                source: format!("/data/public/gutenberg/pg{d}.txt"),
                title: format!("Book {d}"),
                format: "text".into(),
                sections: vec![Section { heading_path: vec![], text: "x".into() }],
                content_hash: format!("{d:064}"),
            };
            let chunks = (0..n)
                .map(|i| Chunk { heading_path: vec![], text: format!("{d}-{i}"), embed_text: String::new(), ordinal: i as u32 })
                .collect();
            let vecs = (0..n).map(|i| (0..dim).map(|j| ((i * 7 + j * 3 + d * 5) % 11) as f32 + 0.1).collect()).collect();
            store.upsert_document(&doc, chunks, vecs).unwrap();
        }
        let mut layout = PcaLayout::in_memory();
        crate::observatory::layout::MapLayout::sync(&mut layout, &store);
        let now = store.stats().updated_at + 10;
        let bytes = build(&store, &layout, 42, now, |s| format!("origin-of:{}", s.rsplit('/').next().unwrap()));
        let d = decode(&bytes).unwrap();
        assert_eq!(d.header.points, 8);
        assert_eq!(d.header.generation, 42);
        assert_eq!(d.ids(), store.chunks().iter().map(|c| c.id).collect::<Vec<_>>());
        assert_eq!(d.header.ids, vec![[0, 8]], "consecutive ids make one run");
        assert_eq!(d.sources, vec![0, 0, 0, 0, 0, 1, 1, 1]);
        assert_eq!(d.header.sources[1].title, "Book 1");
        assert_eq!(d.header.sources[1].origin, "origin-of:pg1.txt");
        assert_eq!(d.header.sources[0].chunks, 5);
        assert!(!serde_json::to_string(&d.header).unwrap().contains("/data/"), "no server paths in the header");
        assert!(d.flags.iter().all(|f| f & FLAG_RECENT != 0), "just learned");
        assert!(d.flags[0] & FLAG_SECTION_START != 0 && d.flags[5] & FLAG_SECTION_START != 0);
        for (c, p) in store.chunks().iter().zip(&d.positions) {
            assert_eq!(Some(*p), crate::observatory::layout::MapLayout::position(&layout, c.id));
        }
    }

    #[test]
    fn palette_colours_are_valid_and_distinct() {
        let colours: Vec<String> = (0..40).map(source_color).collect();
        for c in &colours {
            assert!(c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()), "{c}");
        }
        for w in colours.windows(2) {
            assert_ne!(w[0], w[1]);
        }
        let unique: std::collections::HashSet<_> = colours.iter().collect();
        assert_eq!(unique.len(), colours.len());
    }
}
