//! Knowledge store timings on a real store (ignored; needs `SAGE_PERF_STORE`, a copy of a
//! `knowledge.bin` it may modify, e.g. one extracted from an Observatory backup):
//!
//! ```text
//! SAGE_PERF_STORE=/tmp/x/knowledge.bin cargo test --release --test store_perf -- --ignored --nocapture
//! ```
//!
//! Prints: load, the old whole-file save (a rewrite), appends of a 10-document batch and a
//! 500-passage book, load of base + log, refresh, compaction, and the process's RSS.

use std::path::PathBuf;
use std::time::Instant;

use sage::knowledge::store::{log_path_for, CompactionPolicy, KnowledgeStore, WriteLock};
use sage::knowledge::types::{Chunk, Document};

fn rss_mb() -> (f64, f64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0
    };
    (field("VmRSS:"), field("VmHWM:"))
}

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let r = f();
    let (rss, peak) = rss_mb();
    eprintln!("  {what:<58} {:>9.3} s   RSS {rss:>7.0} MB (peak {peak:>7.0} MB)", t.elapsed().as_secs_f64());
    r
}

fn document(name: &str, passages: usize, dim: usize, seed: u64) -> (Document, Vec<Chunk>, Vec<Vec<f32>>) {
    let d = Document { source: name.into(), title: name.into(), format: "markdown".into(), sections: vec![], content_hash: format!("perf-{seed}") };
    let chunks = (0..passages)
        .map(|i| Chunk { heading_path: vec!["Perf".into()], text: format!("{name} passage {i}: {}", "lorem ipsum dolor sit amet ".repeat(30)), embed_text: String::new(), ordinal: i as u32 })
        .collect();
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let vecs = (0..passages)
        .map(|_| {
            (0..dim)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
                })
                .collect()
        })
        .collect();
    (d, chunks, vecs)
}

#[test]
#[ignore = "needs SAGE_PERF_STORE (a knowledge.bin it may modify)"]
fn store_timings_on_a_real_store() {
    let path = PathBuf::from(std::env::var("SAGE_PERF_STORE").expect("SAGE_PERF_STORE"));
    let log = log_path_for(&path);
    let _ = std::fs::remove_file(&log);
    let mb = |p: &PathBuf| std::fs::metadata(p).map(|m| m.len() as f64 / 1e6).unwrap_or(0.0);
    eprintln!("store {} ({:.1} MB)", path.display(), mb(&path));
    let lock = WriteLock::acquire(&path).unwrap();
    let mut s = timed("open (format 1 base, as written by 0.8.x)", || KnowledgeStore::open(&path).unwrap());
    eprintln!("  {} memories, {} sources, dim {}", s.len(), s.source_records().len(), s.dim());
    s.set_compaction_policy(CompactionPolicy::manual());
    timed("whole-file save (the 0.8 save; converts to format 2)", || s.save(&path).unwrap());
    timed("whole-file save again (compact with nothing to fold)", || {
        s.record_access(&[s.chunks()[0].id], 1);
        s.compact(&path).unwrap()
    });
    let dim = s.dim();

    let batch: Vec<_> = (0..10).map(|i| document(&format!("perf/batch/doc-{i}.md"), 8, dim, i)).collect();
    timed("upsert a 10-document batch (80 passages; novelty scan)", || {
        for (d, c, v) in batch {
            s.upsert_document(&d, c, v).unwrap();
        }
    });
    timed("save: append the 10-document batch", || s.save(&path).unwrap());
    eprintln!("    log now {:.3} MB", mb(&log));
    let (d, c, v) = document("perf/book.md", 500, dim, 99);
    timed("upsert a 500-passage book (novelty scan)", || s.upsert_document(&d, c, v).unwrap());
    timed("save: append the 500-passage book", || s.save(&path).unwrap());
    eprintln!("    log now {:.3} MB", mb(&log));
    let srcs: Vec<String> = (0..20).map(|i| s.source_records()[i * 7].source.clone()).collect();
    timed("forget 20 sources (in memory)", || {
        for src in &srcs {
            s.remove_source(src);
        }
    });
    timed("save: append the 20 forgets", || s.save(&path).unwrap());
    let mut ms = Vec::new();
    for i in 0..10 {
        let (d, c, v) = document(&format!("perf/note-{i}.md"), 1, dim, 1000 + i);
        s.upsert_document(&d, c, v).unwrap();
        let t = Instant::now();
        s.save(&path).unwrap();
        ms.push(t.elapsed().as_secs_f64() * 1e3);
    }
    ms.sort_by(f64::total_cmp);
    eprintln!("  save: append one note, 10 times: min {:.2} ms, median {:.2} ms, max {:.2} ms", ms[0], ms[5], ms[9]);
    eprintln!("    log now {:.3} MB, {} records", mb(&log), s.disk_state().unwrap().log_records);
    drop(s);
    let mut r = timed("open (base + log of 13 records)", || KnowledgeStore::open(&path).unwrap());
    timed("refresh with nothing new (a writer's begin_write)", || r.refresh(&path).unwrap());
    let report = timed("compact (fold the log into a new base)", || r.compact(&path).unwrap());
    eprintln!("    {report:?}");
    drop(r);
    let mut r = timed("open (base, empty log)", || KnowledgeStore::open(&path).unwrap());
    // A second handle (twice the memory from here on) appends; the first catches up.
    let mut w = r.clone();
    let (d, c, v) = document("perf/other-writer.md", 8, dim, 5);
    w.upsert_document(&d, c, v).unwrap();
    w.save(&path).unwrap();
    timed("refresh after another handle appended a record", || r.refresh(&path).unwrap());
    drop(lock);
}
