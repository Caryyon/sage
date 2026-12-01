//! Performance of the corrections update at the scale of the user's legacy brain (85k chunks).
//!
//! ```text
//! CARGO_TARGET_DIR=… cargo test --release --lib corrections::perf -- --ignored --nocapture
//! ```
//!
//! An 85,000-chunk synthetic store (as `knowledge::perf`) whose `cube.index.bin` is current, then
//! one small document (3 chunks) learned into it: the plain write (upsert + save) against the
//! corrections update that follows it in the same `learn` (read the index, rebuild the concept
//! index, check the 3 new chunks, write the index). Target (release): the update costs no more
//! than the plain write, so an incremental learn stays within about 2× of v0.7's at this size.

use std::time::{Duration, Instant};

use super::concepts::ConceptIndex;
use super::correct::Detector;
use super::index;
use super::update::{self, Scope};
use crate::knowledge::chunk::chunk_document;
use crate::knowledge::store::{KnowledgeStore, MemoryMeta, SourceRecord, StoreHeader, StoredChunk};
use crate::knowledge::testing::BowEmbedder;
use crate::knowledge::types::{Document, Section};

const N: usize = 85_000;
const DIM: usize = 384;
const WORDS: usize = 120;
const PER_SOURCE: usize = 100;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn zipf(&mut self, vocab: usize) -> usize {
        ((vocab as f32).powf(self.unit()) as usize).saturating_sub(1).min(vocab - 1)
    }
}

fn word(rank: usize) -> String {
    const SYL: [&str; 16] = ["ka", "lo", "mi", "ren", "tas", "vo", "qui", "zan", "bel", "dor", "fy", "gu", "hal", "jo", "nex", "pra"];
    let mut s = String::new();
    let mut r = rank + 1;
    while r > 0 {
        s.push_str(SYL[r % 16]);
        r /= 16;
    }
    s
}

/// Synthetic prose: sentences of Zipf words with a capitalised name, an identifier, a number and
/// a version, as in real notes (so the concept index has names, identifiers and numbers).
fn text(rng: &mut Rng, i: usize) -> String {
    let mut words: Vec<String> = (0..WORDS).map(|_| word(rng.zipf(30_000))).collect();
    words[7] = format!("KST-{}", i % 5000);
    words[20] = {
        let w = word(rng.zipf(2_000));
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(w)
    };
    words[40] = format!("{}", rng.next() % 65536);
    words[80] = format!("v{}.{}", i % 7, i % 13);
    for k in [15, 35, 60, 90, 110] {
        words[k].push('.');
    }
    let mut t = words.join(" ");
    t.push('.');
    t
}

fn time<T>(label: &str, f: impl FnOnce() -> T) -> (T, Duration) {
    let t = Instant::now();
    let out = f();
    let d = t.elapsed();
    eprintln!("  {label:<52} {:>9.1} ms", d.as_secs_f64() * 1000.0);
    (out, d)
}

#[test]
#[ignore = "perf: run in release with --ignored --nocapture"]
fn perf_incremental_learn_into_85k_chunks() {
    let release = !cfg!(debug_assertions);
    let dir = tempfile::tempdir().unwrap();
    let _home = crate::paths::HomeGuard::new(dir.path());
    eprintln!("\ncorrections perf: {N} chunks, ~{WORDS} words each ({})", if release { "release" } else { "debug" });
    let emb = BowEmbedder::with_id("test:perf", DIM);
    let mut rng = Rng(7);
    let (mut store, _) = time("generate synthetic store", || {
        let mut chunks = Vec::with_capacity(N);
        let mut embeddings = Vec::with_capacity(N * DIM);
        let mut sources = Vec::new();
        for i in 0..N {
            let src = format!("/corpus/book{}.txt", i / PER_SOURCE);
            if i % PER_SOURCE == 0 {
                sources.push(SourceRecord {
                    source: src.clone(),
                    title: format!("Book {}", i / PER_SOURCE),
                    format: "text".into(),
                    content_hash: format!("{:064x}", i),
                    learned_at: 1_700_000_000 + (i / PER_SOURCE) as u64,
                    chunk_ids: Vec::new(),
                });
            }
            sources.last_mut().unwrap().chunk_ids.push(i as u64);
            let t = text(&mut rng, i);
            embeddings.extend(emb.vector(&t));
            chunks.push(StoredChunk {
                id: i as u64,
                source: src,
                ordinal: (i % PER_SOURCE) as u32,
                heading_path: vec![format!("Chapter {}", (i % PER_SOURCE) / 10 + 1)],
                text: t,
                meta: MemoryMeta { learned_at: 1_700_000_000, novelty: Some(0.5), ..Default::default() },
            });
        }
        let header = StoreHeader {
            embedder_id: "test:perf".into(),
            dim: DIM as u32,
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
            next_id: N as u64,
        };
        KnowledgeStore::from_parts(header, sources, chunks, embeddings).unwrap()
    });
    let path = dir.path().join("knowledge.bin");
    // The index as `learn` leaves it: everything covered (no records in this synthetic store).
    let (idx, _) = time("ConceptIndex::build (85k)", || ConceptIndex::build(&store));
    eprintln!("  {:<52} {:>9}", "concepts", idx.concepts.len());
    time("write cube.index.bin", || index::write_index(dir.path(), &store, &idx, &[], Detector::V2).unwrap());
    let size = std::fs::metadata(dir.path().join(super::format::INDEX_FILE)).unwrap().len();
    eprintln!("  {:<52} {:>9.1} MB", "cube.index.bin size", size as f64 / 1e6);
    drop(idx);

    // One small document learned into it, later: the plain write, then the corrections update.
    let d = Document {
        source: "/new/ops-note.md".into(),
        title: "Ops note".into(),
        format: "markdown".into(),
        sections: vec![Section {
            heading_path: vec!["Access".into()],
            text: format!(
                "The {} gateway now listens on port 9443 for KST-42. {}\n\n{}",
                word(3),
                text(&mut rng, 42),
                text(&mut rng, 43)
            ),
        }],
        content_hash: "new".into(),
    };
    let chunks = chunk_document(&d, 256);
    let n_new = chunks.len();
    let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
    let embs: Vec<Vec<f32>> = texts.iter().map(|t| emb.vector(t)).collect();
    let new_from = store.header().next_id;
    let (_, t_upsert) = time(&format!("plain: upsert {n_new} chunks (novelty scan)"), || {
        store.upsert_document_at(&d, chunks, embs, 1_800_000_000).unwrap()
    });
    let (_, t_save) = time("plain: save knowledge.bin", || store.save(&path).unwrap());
    let (r, t_update) = time("corrections update (read, index, check, write)", || {
        update::update_index(dir.path(), &store, Some(&emb), Scope::Learned { new_from, backlog_limit: update::LEARN_BACKLOG_LIMIT })
            .unwrap()
    });
    eprintln!("  {:<52} {:?}", "update phases (ms)", r.timings_ms);
    eprintln!(
        "  {:<52} checked {} chunks, {} plain routes, {} sentences embedded",
        "", r.checked, r.plain_routes, r.sentences_embedded
    );
    assert_eq!((r.checked, r.unchecked), (n_new, 0));
    let plain = t_upsert + t_save;
    eprintln!(
        "  {:<52} {:>9.2}×",
        "learn time with corrections / without (store write only)",
        (plain + t_update).as_secs_f64() / plain.as_secs_f64()
    );
    if release {
        assert!(t_update < Duration::from_secs(10), "update took {t_update:?}");
    }
}
