//! Import a pre-v0.7 `hdc_store.bin` ([`crate::hdc::HdcStore`]) into a [`KnowledgeStore`].
//!
//! The legacy file is only read, never written. The caller decides whether to save the result.
//!
//! - Entries built by `sage-hdc-brain` start with `"Title: {title} Author: {author}\n\n"`
//!   (see `chunk_text` in `src/bin/sage_hdc_brain.rs`). They are grouped by (title, author) into
//!   sources named `legacy:{title}` (`legacy:{title} by {author}` if two authors share a
//!   title; `legacy:untitled by {author}` without a title), with the prefix stripped from the
//!   chunk text and the author kept in the source title (`"{title} by {author}"`).
//! - All other entries go to `legacy:unsorted`.
//! - Ordinals follow insertion order within each source; `learned_at` is the entry timestamp
//!   (a source's `learned_at` is its earliest entry). Heading paths are empty.
//! - The embedder is inferred from the dimension: 384 → `fastembed:all-minilm-l6-v2`,
//!   768 → `ollama:nomic-embed-text`; anything else is an error.
//! - `novelty` is `None` (unknown: the insert-time context is gone, and recomputing it would be
//!   quadratic). `content_hash` is empty, so re-learning a file never counts as unchanged.

use std::collections::HashMap;
use std::path::Path;

use crate::hdc::HdcStore;

use super::store::{KnowledgeStore, MemoryMeta, SourceRecord, StoreError, StoreHeader, StoredChunk};

/// Embedder id of legacy 384-dim stores (fastembed all-MiniLM-L6-v2).
pub const LEGACY_384_EMBEDDER: &str = "fastembed:all-minilm-l6-v2";
/// Embedder id of legacy 768-dim stores (Ollama nomic-embed-text).
pub const LEGACY_768_EMBEDDER: &str = "ollama:nomic-embed-text";

/// Source name for legacy entries without a title prefix.
pub const UNSORTED_SOURCE: &str = "legacy:unsorted";

/// The embedder a legacy store of this dimension was built with.
pub fn legacy_embedder_for_dim(dim: usize) -> Option<&'static str> {
    match dim {
        384 => Some(LEGACY_384_EMBEDDER),
        768 => Some(LEGACY_768_EMBEDDER),
        _ => None,
    }
}

/// Parse a `"Title: X Author: Y\n\n"` prefix. Returns (title, author, body offset).
fn parse_prefix(text: &str) -> Option<(&str, &str, usize)> {
    let rest = text.strip_prefix("Title:")?;
    let line_end = rest.find("\n\n")?;
    let line = &rest[..line_end];
    if line.contains('\n') {
        return None;
    }
    // The writer emits "Title: {t} Author: {a}"; the last " Author:" is the separator, so a
    // title containing "Author:" still parses.
    let sep = line.rfind(" Author:")?;
    let title = line[..sep].trim();
    let author = line[sep + " Author:".len()..].trim();
    let body = "Title:".len() + line_end + 2;
    // Skip any extra blank lines before the body.
    let body = body + (text[body..].len() - text[body..].trim_start().len());
    if text[body..].trim().is_empty() {
        return None;
    }
    Some((title, author, body))
}

struct Group {
    title: String,
    author: String,
    entries: Vec<usize>,
}

/// Read a legacy HDC store from `path` (read-only) and convert it.
pub fn import_legacy_hdc(path: &Path) -> Result<KnowledgeStore, StoreError> {
    let legacy = HdcStore::load(path).map_err(|reason| StoreError::Legacy { path: path.to_path_buf(), reason })?;
    import_hdc_store(legacy).map_err(|reason| StoreError::Legacy { path: path.to_path_buf(), reason })
}

/// Convert an in-memory legacy store (consumed to keep peak memory down).
pub fn import_hdc_store(mut legacy: HdcStore) -> Result<KnowledgeStore, String> {
    let dim = match legacy.entries.first() {
        Some(e) => e.embedding.len(),
        None => legacy.dim,
    };
    let embedder = legacy_embedder_for_dim(dim).ok_or_else(|| {
        format!("cannot tell which embedder made {dim}-dimensional vectors (expected 384 or 768)")
    })?;
    if let Some((i, e)) = legacy.entries.iter().enumerate().find(|(_, e)| e.embedding.len() != dim) {
        return Err(format!("entry {i} has {} dimensions but the store uses {dim}", e.embedding.len()));
    }
    if let Some(i) = legacy.entries.iter().position(|e| e.embedding.iter().any(|x| !x.is_finite())) {
        return Err(format!("entry {i} has non-finite embedding values"));
    }

    // Group entries, in first-appearance order.
    let mut groups: Vec<Group> = Vec::new();
    let mut by_key: HashMap<(String, String), usize> = HashMap::new();
    let mut unsorted: Option<usize> = None;
    let mut body_offset: Vec<usize> = vec![0; legacy.entries.len()];
    for (i, e) in legacy.entries.iter().enumerate() {
        let g = match parse_prefix(&e.text) {
            Some((title, author, body)) => {
                body_offset[i] = body;
                let key = (title.to_string(), author.to_string());
                *by_key.entry(key).or_insert_with(|| {
                    groups.push(Group { title: title.to_string(), author: author.to_string(), entries: Vec::new() });
                    groups.len() - 1
                })
            }
            None => *unsorted.get_or_insert_with(|| {
                groups.push(Group { title: String::new(), author: String::new(), entries: Vec::new() });
                groups.len() - 1
            }),
        };
        groups[g].entries.push(i);
    }

    // Name sources; disambiguate a title shared by several authors.
    let mut title_count: HashMap<&str, usize> = HashMap::new();
    for (gi, g) in groups.iter().enumerate() {
        if Some(gi) != unsorted && !g.title.is_empty() {
            *title_count.entry(g.title.as_str()).or_default() += 1;
        }
    }
    let mut used: HashMap<String, usize> = HashMap::new();
    let names: Vec<(String, String)> = groups
        .iter()
        .enumerate()
        .map(|(gi, g)| {
            let (mut source, display) = if Some(gi) == unsorted {
                (UNSORTED_SOURCE.to_string(), "Legacy memories (unsorted)".to_string())
            } else {
                let display = match (g.title.is_empty(), g.author.is_empty()) {
                    (false, false) => format!("{} by {}", g.title, g.author),
                    (false, true) => g.title.clone(),
                    (true, _) => format!("Untitled by {}", g.author),
                };
                let source = if g.title.is_empty() {
                    format!("legacy:untitled by {}", g.author)
                } else if title_count[g.title.as_str()] > 1 && !g.author.is_empty() {
                    format!("legacy:{} by {}", g.title, g.author)
                } else {
                    format!("legacy:{}", g.title)
                };
                (source, display)
            };
            let n = used.entry(source.clone()).or_default();
            *n += 1;
            if *n > 1 {
                source = format!("{source} ({n})");
            }
            (source, display)
        })
        .collect();

    // Build chunks group by group (ids increase with ordinal within each source).
    let n = legacy.entries.len();
    let mut chunks: Vec<StoredChunk> = Vec::with_capacity(n);
    let mut embeddings: Vec<f32> = Vec::with_capacity(n * dim);
    let mut sources: Vec<SourceRecord> = Vec::with_capacity(groups.len());
    let mut next_id: u64 = 0;
    let mut newest = 0u64;
    let mut oldest = u64::MAX;
    for (g, (source, title)) in groups.iter().zip(names) {
        let mut ids = Vec::with_capacity(g.entries.len());
        let mut learned_at = u64::MAX;
        for (ordinal, &i) in g.entries.iter().enumerate() {
            let e = &mut legacy.entries[i];
            let mut text = std::mem::take(&mut e.text);
            if body_offset[i] > 0 {
                text.drain(..body_offset[i]);
            }
            let text = if text.len() == text.trim_end().len() { text } else { text.trim_end().to_string() };
            embeddings.extend_from_slice(&e.embedding);
            e.embedding = Vec::new();
            learned_at = learned_at.min(e.timestamp);
            newest = newest.max(e.timestamp);
            oldest = oldest.min(e.timestamp);
            ids.push(next_id);
            chunks.push(StoredChunk {
                id: next_id,
                source: source.clone(),
                ordinal: ordinal as u32,
                heading_path: Vec::new(),
                text,
                meta: MemoryMeta { learned_at: e.timestamp, ..MemoryMeta::default() },
            });
            next_id += 1;
        }
        sources.push(SourceRecord {
            source,
            title,
            format: "legacy".into(),
            content_hash: String::new(),
            learned_at: if learned_at == u64::MAX { 0 } else { learned_at },
            chunk_ids: ids,
        });
    }
    drop(legacy);

    let now = super::store::now_secs();
    let header = StoreHeader {
        embedder_id: embedder.to_string(),
        dim: dim as u32,
        created_at: if oldest == u64::MAX { now } else { oldest },
        updated_at: if n == 0 { now } else { newest },
        next_id,
    };
    KnowledgeStore::from_parts(header, sources, chunks, embeddings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(dim: usize, i: usize) -> Vec<f32> {
        let mut v = vec![0.0; dim];
        v[i % dim] = 2.0; // not normalised on purpose
        v
    }

    #[test]
    fn prefix_parsing() {
        assert_eq!(
            parse_prefix("Title: Pride and Prejudice Author: Jane Austen\n\nIt is a truth."),
            Some(("Pride and Prejudice", "Jane Austen", 48))
        );
        let t = "Title: Anon Book Author: \n\nBody text";
        let (title, author, body) = parse_prefix(t).unwrap();
        assert_eq!((title, author, &t[body..]), ("Anon Book", "", "Body text"));
        let t = "Title:  Author: Homer\n\nSing, O goddess";
        let (title, author, body) = parse_prefix(t).unwrap();
        assert_eq!((title, author, &t[body..]), ("", "Homer", "Sing, O goddess"));
        let t = "Title: The Author: A Memoir Author: Someone\n\nText";
        assert_eq!(parse_prefix(t).map(|p| (p.0, p.1)), Some(("The Author: A Memoir", "Someone")));
        // Not prefixes.
        assert_eq!(parse_prefix("Some note about Title: things"), None);
        assert_eq!(parse_prefix("Title: no separator line\nAuthor: x\n\nbody"), None);
        assert_eq!(parse_prefix("Title: X Author: Y"), None);
        assert_eq!(parse_prefix("Title: X Author: Y\n\n   "), None);
    }

    fn legacy_fixture(dim: usize) -> HdcStore {
        let mut h = HdcStore::new(dim);
        let rows = [
            ("Title: Pride and Prejudice Author: Jane Austen\n\nIt is a truth universally acknowledged.", 1000),
            ("a loose note about kestrel ports", 1100),
            ("Title: Emma Author: Jane Austen\n\nEmma Woodhouse, handsome, clever, and rich.", 1200),
            ("Title: Pride and Prejudice Author: Jane Austen\n\nMr. Bennet was among the earliest.", 900),
            ("Title: Poems Author: Emily Dickinson\n\nBecause I could not stop for Death.", 1300),
            ("Title: Poems Author: Walt Whitman\n\nI celebrate myself, and sing myself.", 1400),
            ("another loose note", 1500),
            ("Title: Pride and Prejudice Author: Jane Austen\n\nThe end of the volume.", 1600),
        ];
        for (i, (text, ts)) in rows.iter().enumerate() {
            assert!(h.insert(&axis(dim, i), text, 0.9));
            h.entries[i].timestamp = *ts;
        }
        h
    }

    #[test]
    fn migration_groups_strips_and_infers_embedder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hdc_store.bin");
        legacy_fixture(384).save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();

        let mut s = import_legacy_hdc(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before, "legacy file untouched");
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing written next to it");

        assert_eq!((s.embedder_id(), s.dim(), s.len()), ("fastembed:all-minilm-l6-v2", 384, 8));
        let src: Vec<(String, String, usize, u64)> =
            s.sources().into_iter().map(|x| (x.source, x.title, x.chunks, x.learned_at)).collect();
        assert_eq!(
            src,
            vec![
                ("legacy:Pride and Prejudice".into(), "Pride and Prejudice by Jane Austen".into(), 3, 900),
                ("legacy:unsorted".into(), "Legacy memories (unsorted)".into(), 2, 1100),
                ("legacy:Emma".into(), "Emma by Jane Austen".into(), 1, 1200),
                ("legacy:Poems by Emily Dickinson".into(), "Poems by Emily Dickinson".into(), 1, 1300),
                ("legacy:Poems by Walt Whitman".into(), "Poems by Walt Whitman".into(), 1, 1400),
            ]
        );
        let pp = s.source("legacy:Pride and Prejudice").unwrap();
        let texts: Vec<(&str, u32, u64)> = pp
            .chunk_ids
            .iter()
            .map(|&id| {
                let c = s.chunk(id).unwrap();
                (c.text.as_str(), c.ordinal, c.meta.learned_at)
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                ("It is a truth universally acknowledged.", 0, 1000),
                ("Mr. Bennet was among the earliest.", 1, 900),
                ("The end of the volume.", 2, 1600),
            ]
        );
        // Neighbours follow insertion order within a source.
        let mid = pp.chunk_ids[1];
        assert_eq!(s.neighbors(mid).prev.unwrap().text, "It is a truth universally acknowledged.");
        // Unsorted entries keep their full text.
        let un = s.source("legacy:unsorted").unwrap();
        assert_eq!(s.chunk(un.chunk_ids[0]).unwrap().text, "a loose note about kestrel ports");
        // Embeddings travel with their entries and are normalised.
        let first_unsorted = s.embedding(un.chunk_ids[0]).unwrap();
        assert_eq!(first_unsorted[1], 1.0);
        assert!(s.chunks().iter().all(|c| c.meta.novelty.is_none() && c.meta.access_count == 0));
        assert!(!s.is_unchanged("legacy:Emma", ""));
        assert_eq!((s.header().created_at, s.header().updated_at), (900, 1600));

        // The migrated store saves and reopens.
        let kp = dir.path().join("knowledge.bin");
        s.save(&kp).unwrap();
        let mut t = KnowledgeStore::open(&kp).unwrap();
        assert_eq!(t.chunks(), s.chunks());
        // As a format-2 store: later saves append to its log and replay to the same store.
        let first = t.source_records()[0].source.clone();
        assert!(t.remove_source(&first) > 0);
        t.record_access(&[t.chunks()[0].id], 1700);
        t.save(&kp).unwrap();
        assert!(crate::knowledge::store::log_path_for(&kp).exists());
        let u = KnowledgeStore::open(&kp).unwrap();
        assert_eq!((u.chunks(), u.source_records(), u.header()), (t.chunks(), t.source_records(), t.header()));
    }

    #[test]
    fn embedder_inferred_from_dimension() {
        let s = import_hdc_store(legacy_fixture(768)).unwrap();
        assert_eq!(s.embedder_id(), "ollama:nomic-embed-text");
        let e = import_hdc_store(legacy_fixture(512)).unwrap_err();
        assert!(e.contains("512-dimensional"), "{e}");
        let empty = import_hdc_store(HdcStore::new(768)).unwrap();
        assert_eq!((empty.len(), empty.embedder_id()), (0, "ollama:nomic-embed-text"));
    }

    #[test]
    fn unreadable_legacy_store_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hdc_store.bin");
        std::fs::write(&path, b"not bincode").unwrap();
        let e = import_legacy_hdc(&path).unwrap_err();
        assert!(matches!(e, StoreError::Legacy { .. }));
        assert!(e.to_string().contains("not modified"), "{e}");
        assert_eq!(std::fs::read(&path).unwrap(), b"not bincode");

        let mut mixed = HdcStore::new(384);
        mixed.insert(&axis(384, 0), "a", 1.0);
        mixed.entries.push(crate::hdc::HdcEntry { embedding: vec![1.0; 3], text: "b".into(), confidence: 1.0, timestamp: 0 });
        assert!(import_hdc_store(mixed).unwrap_err().contains("entry 1 has 3 dimensions"));
    }
}
