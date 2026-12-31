//! Performance check at the scale of the user's legacy brain (85k chunks × 384 dims).
//!
//! ```text
//! CARGO_TARGET_DIR=… cargo test --release --lib knowledge::perf -- --ignored --nocapture
//! ```
//!
//! Targets (release): load < 1.5 s, lexical index < 1.5 s, retrieve (excluding query
//! embedding) < 100 ms, legacy migration < 10 s. Timings are asserted only in release builds.

use std::time::{Duration, Instant};

use crate::hdc::HdcStore;
use crate::knowledge::lexical::LexicalIndex;
use crate::knowledge::migrate::import_legacy_hdc;
use crate::knowledge::retrieve::{RetrieveOptions, Retriever};
use crate::knowledge::store::{KnowledgeStore, MemoryMeta, SourceRecord, StoreHeader, StoredChunk};
use crate::knowledge::testing::BowEmbedder;
use crate::knowledge::types::{Chunk, Document, Section};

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
    /// Roughly Zipf-distributed word rank in [0, vocab).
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

fn text(rng: &mut Rng, i: usize) -> String {
    let mut words: Vec<String> = (0..WORDS).map(|_| word(rng.zipf(30_000))).collect();
    // Identifiers and numbers, as in real notes.
    words[7] = format!("KST-{}", i % 5000);
    words[40] = format!("{}", rng.next() % 65536);
    words[80] = format!("v{}.{}", i % 7, i % 13);
    let mut t = words.join(" ");
    t.push('.');
    t
}

fn vector(rng: &mut Rng) -> Vec<f32> {
    (0..DIM).map(|_| rng.unit() * 2.0 - 1.0).collect()
}

fn time<T>(label: &str, f: impl FnOnce() -> T) -> (T, Duration) {
    let t = Instant::now();
    let out = f();
    let d = t.elapsed();
    eprintln!("  {label:<44} {:>9.1} ms", d.as_secs_f64() * 1000.0);
    (out, d)
}

#[test]
#[ignore = "perf: run in release with --ignored --nocapture"]
fn perf_85k_chunks() {
    let release = !cfg!(debug_assertions);
    let dir = tempfile::tempdir().unwrap();
    let _home = crate::paths::HomeGuard::new(dir.path());
    eprintln!("\nknowledge perf: {N} chunks × {DIM} dims, ~{WORDS} words each ({})", if release { "release" } else { "debug" });

    // Synthetic store, assembled directly (upsert's novelty scan is measured separately below).
    let mut rng = Rng(42);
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
                    learned_at: 1_700_000_000,
                    chunk_ids: Vec::new(),
                });
            }
            sources.last_mut().unwrap().chunk_ids.push(i as u64);
            chunks.push(StoredChunk {
                id: i as u64,
                source: src,
                ordinal: (i % PER_SOURCE) as u32,
                heading_path: vec![format!("Chapter {}", (i % PER_SOURCE) / 10 + 1)],
                text: text(&mut rng, i),
                meta: MemoryMeta { learned_at: 1_700_000_000, novelty: Some(0.5), ..Default::default() },
            });
            embeddings.extend(vector(&mut rng));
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

    let (bytes, _) = time("serialize to memory (no I/O)", || {
        let mut v = Vec::new();
        store.write_to(&mut v).unwrap();
        v
    });
    let raw = dir.path().join("raw.bin");
    time("plain write of those bytes + fsync", || {
        use std::io::Write;
        let mut f = std::fs::File::create(&raw).unwrap();
        f.write_all(&bytes).unwrap();
        f.sync_all().unwrap();
    });
    std::fs::remove_file(&raw).unwrap();
    drop(bytes);
    let (_, t_save) = time("save (temp + fsync + rename + dir fsync)", || store.save(&path).unwrap());
    let size = std::fs::metadata(&path).unwrap().len();
    eprintln!("  {:<44} {:>9.1} MB", "file size", size as f64 / 1e6);
    let sample_texts: Vec<String> = (0..20).map(|i| store.chunks()[i * 4001].text.clone()).collect();
    drop(store);

    let (store, t_load) = time("open (load + validate)", || KnowledgeStore::open(&path).unwrap());
    assert_eq!(store.len(), N);

    let (idx, t_index) = time("LexicalIndex::build", || LexicalIndex::build(&store));
    eprintln!("  {:<44} {:>9}", "vocabulary", idx.vocabulary_size());
    drop(idx);

    let emb = BowEmbedder::with_id("test:perf", DIM);
    let (retriever, t_new) = time("Retriever::new (incl. index)", || Retriever::new(&store, Some(&emb)).unwrap());

    // Queries: a few words from stored chunks plus an identifier; random query vectors.
    let opts = RetrieveOptions { context_window: 1, ..Default::default() };
    let mut times = Vec::new();
    for t in &sample_texts {
        let words: Vec<&str> = t.split_whitespace().collect();
        let q = format!("{} {} {} {}", words[3], words[10], words[7], words[25]);
        let qv = vector(&mut rng);
        let start = Instant::now();
        let trace = retriever.retrieve_embedded(&q, Some(&qv), &opts).unwrap();
        times.push(start.elapsed());
        assert!(!trace.result.hits.is_empty());
        // The chunk the query words came from is the lexical #1 (random query vectors make
        // the dense list noise, so it may tie with the dense #1 rather than lead).
        let lex1 = trace.candidates.iter().find(|c| c.bm25_rank == Some(1)).unwrap();
        assert!(store.chunk(lex1.chunk_id).unwrap().text.contains(words[7]));
        assert!(trace.result.hits.iter().any(|h| h.text.contains(words[7])), "identifier query should find its chunk");
    }
    times.sort();
    let median = times[times.len() / 2];
    let max = *times.last().unwrap();
    eprintln!("  {:<44} {:>9.1} ms (max {:.1} ms)", "retrieve, excl. query embedding (median)", median.as_secs_f64() * 1000.0, max.as_secs_f64() * 1000.0);
    let start = Instant::now();
    retriever.retrieve_embedded("KST-4321 kalo", None, &opts).unwrap();
    eprintln!("  {:<44} {:>9.1} ms", "retrieve, lexical-only", start.elapsed().as_secs_f64() * 1000.0);
    drop(retriever);

    // One 50-chunk document upserted into the full store (novelty scan + append).
    let mut big = store;
    let d = Document {
        source: "/new.txt".into(),
        title: "New".into(),
        format: "text".into(),
        sections: vec![Section { heading_path: vec![], text: String::new() }],
        content_hash: "new".into(),
    };
    let chunks: Vec<Chunk> = (0..50)
        .map(|i| Chunk { heading_path: vec![], text: format!("new chunk {i}"), embed_text: String::new(), ordinal: i })
        .collect();
    let embs: Vec<Vec<f32>> = (0..50).map(|_| vector(&mut rng)).collect();
    time("upsert 50 chunks into 85k (novelty)", || big.upsert_document(&d, chunks, embs).unwrap());
    drop(big);

    // Legacy migration of 85k entries.
    let legacy_path = dir.path().join("hdc_store.bin");
    {
        let mut legacy = HdcStore::new(DIM);
        for i in 0..N {
            let body = text(&mut rng, i);
            let t = if i % 10 == 9 { body } else { format!("Title: Book {} Author: Author {}\n\n{body}", i / 1000, i / 3000) };
            legacy.insert(&vector(&mut rng), &t, 0.9);
        }
        legacy.save(&legacy_path).unwrap();
    }
    let legacy_size = std::fs::metadata(&legacy_path).unwrap().len();
    eprintln!("  {:<44} {:>9.1} MB", "legacy hdc_store.bin size", legacy_size as f64 / 1e6);
    let (migrated, t_migrate) = time("import_legacy_hdc (85k entries)", || import_legacy_hdc(&legacy_path).unwrap());
    assert_eq!(migrated.len(), N);
    assert_eq!(migrated.embedder_id(), "fastembed:all-minilm-l6-v2");

    if release {
        assert!(t_load < Duration::from_millis(1500), "load took {t_load:?}");
        assert!(t_index < Duration::from_millis(1500), "index took {t_index:?}");
        assert!(t_new < Duration::from_millis(1500), "Retriever::new took {t_new:?}");
        assert!(median < Duration::from_millis(100), "retrieve took {median:?}");
        assert!(t_migrate < Duration::from_secs(10), "migration took {t_migrate:?}");
        let _ = t_save;
    }
}

/// Copy `k` of source `s`: `…/pg<id>.txt` becomes `…/pg<id + k·10⁸>.txt`, any other file
/// `…/name.ext` becomes `…/name~c<k>.ext` (so an Observatory provenance file can vouch for it).
fn copy_source(s: &str, k: usize) -> String {
    let (dir, name) = s.rsplit_once('/').unwrap_or(("", s));
    if let Some(id) = name.strip_prefix("pg").and_then(|n| n.strip_suffix(".txt")).and_then(|n| n.parse::<u64>().ok()) {
        return format!("{dir}/pg{}.txt", id + k as u64 * 100_000_000);
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) => format!("{dir}/{stem}~c{k}.{ext}"),
        None => format!("{dir}/{name}~c{k}"),
    }
}

/// A large store for scale tests: `SAGE_SYNTH_SRC` (a `knowledge.bin`) plus `SAGE_SYNTH_COPIES`
/// (default 7) copies of every source under a new source id ([`copy_source`]), each embedding
/// perturbed (noise σ = 0.02 per dimension, cosine ≈ 0.93 to the original), saved to
/// `SAGE_SYNTH_DST`.
///
/// ```text
/// SAGE_SYNTH_SRC=…/knowledge.bin SAGE_SYNTH_DST=/tmp/big/knowledge.bin \
///   cargo test --release --lib knowledge::perf::synthetic_scale_store -- --ignored --nocapture
/// ```
#[test]
#[ignore]
fn synthetic_scale_store() {
    let (Some(src), Some(dst)) = (std::env::var_os("SAGE_SYNTH_SRC"), std::env::var_os("SAGE_SYNTH_DST")) else {
        eprintln!("set SAGE_SYNTH_SRC and SAGE_SYNTH_DST");
        return;
    };
    let copies: usize = std::env::var("SAGE_SYNTH_COPIES").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let (mut store, t_open) = time("open", || KnowledgeStore::open(std::path::Path::new(&src)).unwrap());
    let original = KnowledgeStore::open(std::path::Path::new(&src)).unwrap();
    let dim = original.dim();
    let mut rng = Rng(42);
    let sources = original.sources();
    for k in 1..=copies {
        for s in &sources {
            let rec = original.source(&s.source).unwrap();
            let doc = Document {
                source: copy_source(&s.source, k),
                title: s.title.clone(),
                format: s.format.clone(),
                sections: Vec::new(),
                content_hash: s.content_hash.clone(),
            };
            let mut chunks = Vec::with_capacity(rec.chunk_ids.len());
            let mut embeddings = Vec::with_capacity(rec.chunk_ids.len());
            for &id in &rec.chunk_ids {
                let c = original.chunk(id).unwrap();
                chunks.push(Chunk {
                    heading_path: c.heading_path.clone(),
                    text: c.text.clone(),
                    embed_text: String::new(),
                    ordinal: c.ordinal,
                });
                let e = original.embedding(id).unwrap();
                // Roughly normal noise: the sum of four uniforms, scaled to σ = 0.02.
                embeddings.push((0..dim).map(|d| e[d] + 0.02 * 3f32.sqrt() * ((0..4).map(|_| rng.unit()).sum::<f32>() - 2.0)).collect());
            }
            store.upsert_document_at(&doc, chunks, embeddings, s.learned_at).unwrap();
        }
        eprintln!("copy {k}: {} memories", store.len());
    }
    let (_, t_save) = time("save", || store.save(std::path::Path::new(&dst)).unwrap());
    let (big, t_load) = time("load", || KnowledgeStore::open(std::path::Path::new(&dst)).unwrap());
    let (lex, t_lex) = time("lexical index", || LexicalIndex::build(&big));
    eprintln!(
        "{} memories, {} sources: open source {t_open:?}, save {t_save:?}, load {t_load:?}, lexical index {t_lex:?} ({} terms)",
        big.len(),
        big.sources().len(),
        lex.vocabulary_size()
    );
}

/// A real-data store of a given size for scale tests (gate 7): the first sources of
/// `SAGE_SUBSET_SRC` (a `knowledge.bin`, read only), in the store's source order, until at least
/// `SAGE_SUBSET_N` memories (default 500,000), with their chunks, metadata and embeddings
/// unchanged, saved to `SAGE_SUBSET_DST`.
///
/// ```text
/// SAGE_SUBSET_SRC=…/knowledge.bin SAGE_SUBSET_DST=/tmp/sub/knowledge.bin \
///   cargo test --release --lib knowledge::perf::subset_store -- --ignored --nocapture
/// ```
#[test]
#[ignore]
fn subset_store() {
    let (Some(src), Some(dst)) = (std::env::var_os("SAGE_SUBSET_SRC"), std::env::var_os("SAGE_SUBSET_DST")) else {
        eprintln!("set SAGE_SUBSET_SRC and SAGE_SUBSET_DST");
        return;
    };
    let n: usize = std::env::var("SAGE_SUBSET_N").ok().and_then(|v| v.parse().ok()).unwrap_or(500_000);
    let (original, _) = time("open", || KnowledgeStore::open(std::path::Path::new(&src)).unwrap());
    let dim = original.dim();
    let mut keep = std::collections::HashSet::new();
    let mut sources = Vec::new();
    let mut count = 0usize;
    for s in original.source_records() {
        if count >= n {
            break;
        }
        count += s.chunk_ids.len();
        keep.insert(s.source.clone());
        sources.push(s.clone());
    }
    let mut chunks = Vec::with_capacity(count);
    let mut embeddings = Vec::with_capacity(count * dim);
    for (row, c) in original.chunks().iter().enumerate() {
        if keep.contains(&c.source) {
            chunks.push(c.clone());
            embeddings.extend_from_slice(original.embedding_row(row));
        }
    }
    let header = original.header().clone();
    drop(original);
    let mut store = KnowledgeStore::from_parts(header, sources, chunks, embeddings).unwrap();
    let (_, t_save) = time("save", || store.save(std::path::Path::new(&dst)).unwrap());
    eprintln!("{} memories, {} sources, save {t_save:?}", store.len(), store.sources().len());
}
