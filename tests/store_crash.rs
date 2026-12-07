//! Crash safety of the knowledge store (SAGE 1.0 gate 2, docs/STORE_FORMAT.md).
//!
//! - `kill_during_learn_forget_save_and_compact`: a child process learns, forgets, records
//!   accesses and importance, saves after every batch (a log append) and compacts now and then,
//!   until it is killed with SIGKILL at a random moment. Then the store must load (checksums
//!   verified), hold exactly the batches whose save returned — plus at most the one whose save
//!   was returning when the kill came, nothing half-applied — and answer a search; the next
//!   child carries on from there. `SAGE_CRASH_ITERS` sets the number of kills (default 12;
//!   the 1.0 gate run is `SAGE_CRASH_ITERS=100`), `SAGE_CRASH_SEED` the random seed.
//! - `a_log_cut_at_any_byte_loads_the_committed_prefix`: a property test over torn writes: the
//!   log truncated at any byte, with or without garbage after the cut, loads exactly the frames
//!   before the cut, and the next save appends cleanly after them.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use proptest::prelude::*;
use sage::knowledge::dense::DenseIndex;
use sage::knowledge::store::{log_path_for, CompactionPolicy, KnowledgeStore, WriteLock};
use sage::knowledge::types::{Chunk, Document};

const DIM: usize = 96;
const T0: u64 = 1_700_000_000;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn vector(seed: u64) -> Vec<f32> {
    let mut r = Rng(seed);
    (0..DIM).map(|_| (r.next() >> 40) as f32 / (1u64 << 24) as f32 - 0.5).collect()
}

/// Batch `b` of the workload (1–3 changes): the same in every process.
fn apply_batch(s: &mut KnowledgeStore, b: u64) {
    let mut r = Rng(b.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ 0xABCD);
    for k in 0..1 + r.below(3) {
        let n_doc = r.below(48);
        let source = format!("doc-{n_doc}");
        match r.below(10) {
            0..=5 => {
                // Mostly notes and short documents, now and then a book.
                let n = if r.below(12) == 0 { 120 + r.below(200) } else { 1 + r.below(24) };
                let d = Document {
                    source: source.clone(),
                    title: format!("Doc {n_doc}"),
                    format: "text".into(),
                    sections: vec![],
                    content_hash: format!("h-{b}-{k}"),
                };
                let chunks = (0..n)
                    .map(|i| Chunk {
                        heading_path: vec![format!("Part {}", i / 8)],
                        text: format!("batch {b} change {k} passage {i} of {source}"),
                        embed_text: String::new(),
                        ordinal: i as u32,
                    })
                    .collect();
                let vecs = (0..n).map(|i| vector(b << 32 | k << 24 | i)).collect();
                s.upsert_document_at(&d, chunks, vecs, T0 + b).unwrap();
            }
            6 | 7 => {
                s.remove_source(&source);
            }
            8 => {
                let next = s.header().next_id.max(1);
                let ids: Vec<u64> = (0..4).map(|_| r.below(next)).collect();
                s.record_access(&ids, T0 + b);
            }
            _ => {
                s.set_source_importance(&source, Some(r.below(100) as f32 / 100.0));
            }
        }
    }
}

/// Same contents (embeddings bit for bit). Header timestamps aside: forgetting stamps the
/// wall clock.
fn same(a: &KnowledgeStore, b: &KnowledgeStore) -> bool {
    a.header().next_id == b.header().next_id
        && a.embedder_id() == b.embedder_id()
        && a.source_records() == b.source_records()
        && a.chunks() == b.chunks()
        && a.embedding_matrix().iter().map(|x| x.to_bits()).eq(b.embedding_matrix().iter().map(|x| x.to_bits()))
}

fn search_works(s: &KnowledgeStore) {
    if s.is_empty() {
        return;
    }
    let index = DenseIndex::build(s.embedding_matrix(), s.dim());
    for row in [0, s.len() / 2, s.len() - 1] {
        let top = index.top_k(s.embedding_matrix(), s.embedding_row(row), 1);
        assert!(top[0].1 > 0.999, "a stored passage finds itself");
    }
}

fn say(tag: &str, b: u64) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "@{tag} {b}");
    let _ = out.flush();
}

/// The child: runs batches from `SAGE_CRASH_START` until killed. Not a test on its own.
#[test]
fn crash_child() {
    let Ok(dir) = std::env::var("SAGE_CRASH_CHILD") else { return };
    let path = Path::new(&dir).join("knowledge.bin");
    let start: u64 = std::env::var("SAGE_CRASH_START").unwrap().parse().unwrap();
    let lock = WriteLock::acquire(&path).unwrap();
    KnowledgeStore::remove_stale_temp_files(&path, &lock);
    let mut s = KnowledgeStore::open(&path).unwrap();
    // Compactions often, so that kills land in them too; every few of them inside `save`.
    let policy = CompactionPolicy { auto: false, max_log_ratio: 0.5, min_log_bytes: 32 << 10, max_records: 9 };
    s.set_compaction_policy(policy);
    for b in start..u64::MAX {
        s.set_compaction_policy(CompactionPolicy { auto: b % 3 == 0, ..policy });
        say("S", b);
        apply_batch(&mut s, b);
        say("W", b);
        s.save(&path).unwrap();
        say("C", b);
        if s.log_over_limit() || b % 5 == 0 {
            say("P", b);
            s.compact(&path).unwrap();
            say("Q", b);
        }
    }
}

#[cfg(unix)]
#[test]
fn kill_during_learn_forget_save_and_compact() {
    let iters: usize = std::env::var("SAGE_CRASH_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
    let seed: u64 = std::env::var("SAGE_CRASH_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0x5A6E);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("knowledge.bin");
    let mut model = KnowledgeStore::new("test:crash", DIM);
    model.clone().save(&path).unwrap();
    let mut done = 0u64; // batches in the store (and the model)
    let mut rng = Rng(seed);
    let exe = std::env::current_exe().unwrap();
    let (mut mid_change, mut mid_save, mut mid_compaction, mut between) = (0, 0, 0, 0);
    let (mut one_more, mut torn, mut temps) = (0, 0, 0);
    let started = Instant::now();
    for it in 0..iters {
        let mut child = Command::new(&exe)
            .args(["crash_child", "--exact", "--nocapture", "--test-threads=1"])
            .env("SAGE_CRASH_CHILD", dir.path())
            .env("SAGE_CRASH_START", (done + 1).to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if line.starts_with('@') && tx.send(line).is_err() {
                    break;
                }
            }
        });
        // Kill at a random moment after the child got going; every other time, aim at a save
        // or a compaction: a random moment shortly after one starts.
        let wait = Duration::from_secs(60);
        let mut lines = vec![rx.recv_timeout(wait).expect("the child starts")];
        match it % 4 {
            2 | 3 => {
                let (tag, window) = if it % 4 == 2 { ("@W", 1_000) } else { ("@P", 8_000) };
                let mut skip = rng.below(3);
                loop {
                    let line = rx.recv_timeout(wait).expect("the child runs");
                    let hit = line.starts_with(tag);
                    lines.push(line);
                    if hit {
                        if skip == 0 {
                            break;
                        }
                        skip -= 1;
                    }
                }
                std::thread::sleep(Duration::from_micros(rng.below(window)));
            }
            _ => std::thread::sleep(Duration::from_micros(rng.below(250_000))),
        }
        child.kill().unwrap(); // SIGKILL
        child.wait().unwrap();
        reader.join().unwrap();
        lines.extend(rx.try_iter());
        let committed = lines.iter().filter_map(|l| l.strip_prefix("@C ")).map(|b| b.parse::<u64>().unwrap()).max().unwrap_or(done);
        match lines.last().map(|l| &l[..2]) {
            Some("@S") => mid_change += 1,
            Some("@W") => mid_save += 1,
            Some("@P") => mid_compaction += 1,
            _ => between += 1,
        }
        let log = log_path_for(&path);
        let log_len = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
        temps += std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .count();

        let disk = KnowledgeStore::open(&path).unwrap_or_else(|e| panic!("kill {it}: the store must load: {e}"));
        if disk.disk_state().unwrap().log_bytes < log_len {
            torn += 1;
        }
        while done < committed {
            done += 1;
            apply_batch(&mut model, done);
        }
        if !same(&disk, &model) {
            // The save of the next batch may have returned just before the kill.
            let mut next = model.clone();
            apply_batch(&mut next, done + 1);
            assert!(
                same(&disk, &next),
                "kill {it}: the store is neither the {done} committed batches nor one more (last line {:?})",
                lines.last()
            );
            model = next;
            done += 1;
            one_more += 1;
        }
        search_works(&disk);
    }
    eprintln!(
        "{iters} kills in {:.1} s: {done} batches committed, {} chunks; killed while changing the store in memory \
         {mid_change}, mid-save (append, or compaction in save) {mid_save}, mid-compaction {mid_compaction}, between \
         {between}; store held one batch past the last reported {one_more}, \
         torn log tails {torn}, temp files left {temps}; all loaded with exactly the committed batches",
        started.elapsed().as_secs_f64(),
        model.len()
    );
    assert!(done > 0);
}

/// A store with a log of `saves` frames; returns the log's length and the store after each
/// (index 0: the base alone, at the header's end).
fn store_with_log(dir: &Path, saves: u64) -> Vec<(u64, KnowledgeStore)> {
    let path = dir.join("knowledge.bin");
    let mut s = KnowledgeStore::new("test:crash", DIM);
    s.set_compaction_policy(CompactionPolicy::manual());
    apply_batch(&mut s, 1);
    s.save(&path).unwrap();
    let mut states = vec![(40, s.clone())];
    for b in 2..2 + saves {
        apply_batch(&mut s, b);
        s.save(&path).unwrap();
        states.push((s.disk_state().unwrap().log_bytes, s.clone()));
    }
    states
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    #[test]
    fn a_log_cut_at_any_byte_loads_the_committed_prefix(
        saves in 1u64..12,
        cut in 0.0f64..=1.0,
        garbage in proptest::collection::vec(any::<u8>(), 0..300),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let states = store_with_log(dir.path(), saves);
        let path = dir.path().join("knowledge.bin");
        let log = log_path_for(&path);
        let bytes = std::fs::read(&log).unwrap();
        let cut = ((bytes.len() as f64) * cut) as usize;
        let mut torn = bytes[..cut].to_vec();
        // Logs are created whole (by rename): garbage can only follow a complete header.
        if cut >= 40 {
            torn.extend_from_slice(&garbage);
        }
        std::fs::write(&log, &torn).unwrap();
        let mut back = KnowledgeStore::open(&path).unwrap();
        let (_, want) = states.iter().rev().find(|(end, _)| *end as usize <= cut.max(40)).unwrap();
        prop_assert!(same(&back, want));
        search_works(&back);
        // The next save cuts the torn tail off and appends after the committed frames.
        apply_batch(&mut back, 1000);
        back.save(&path).unwrap();
        let again = KnowledgeStore::open(&path).unwrap();
        prop_assert!(same(&again, &back));
        prop_assert_eq!(std::fs::metadata(&log).unwrap().len(), again.disk_state().unwrap().log_bytes);
    }
}

/// Exhaustively: a small log cut at every byte.
#[test]
fn a_small_log_cut_at_every_byte_loads_the_committed_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("knowledge.bin");
    let mut s = KnowledgeStore::new("test:crash", DIM);
    let d = Document { source: "a".into(), title: "A".into(), format: "text".into(), sections: vec![], content_hash: "h".into() };
    let chunks = (0..3).map(|i| Chunk { heading_path: vec![], text: format!("a{i}"), embed_text: String::new(), ordinal: i }).collect();
    s.upsert_document_at(&d, chunks, (0..3).map(vector).collect(), T0).unwrap();
    s.save(&path).unwrap();
    let ids: Vec<u64> = s.chunks().iter().map(|c| c.id).collect();
    let mut states = vec![(40u64, s.clone())];
    for i in 0..6u64 {
        s.record_access(&[ids[i as usize % ids.len()]], T0 + i);
        if i % 2 == 1 {
            s.set_source_importance(&s.source_records()[0].source.clone(), Some(i as f32));
        }
        s.save(&path).unwrap();
        states.push((s.disk_state().unwrap().log_bytes, s.clone()));
    }
    let log = log_path_for(&path);
    let bytes = std::fs::read(&log).unwrap();
    for cut in 0..=bytes.len() {
        std::fs::write(&log, &bytes[..cut]).unwrap();
        let back = KnowledgeStore::open(&path).unwrap_or_else(|e| panic!("cut at {cut}: {e}"));
        let (_, want) = states.iter().rev().find(|(end, _)| *end as usize <= cut.max(40)).unwrap();
        assert!(same(&back, want), "cut at {cut} of {}", bytes.len());
    }
}

/// What a reader can tell apart: the stored contents (header timestamps aside, as in `same`).
fn fingerprint(s: &KnowledgeStore) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.header().next_id.hash(&mut h);
    format!("{:?}", s.source_records()).hash(&mut h);
    format!("{:?}", s.chunks()).hash(&mut h);
    s.embedding_matrix().iter().for_each(|x| x.to_bits().hash(&mut h));
    h.finish()
}

/// Readers without the lock, opening the store again and again or keeping one and refreshing
/// it, while a writer saves, compacts often and now and then leaves a torn tail (as a killed
/// save does) that its next save cuts off under the readers: every store a reader gets is one
/// the writer committed, never an error, a mix or a half-applied refresh.
#[test]
fn readers_racing_a_writer_only_ever_see_committed_stores() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let batches: u64 = std::env::var("SAGE_RACE_BATCHES").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("knowledge.bin");
    let mut w = KnowledgeStore::new("test:crash", DIM);
    apply_batch(&mut w, 0);
    w.save(&path).unwrap();
    let committed = Arc::new(Mutex::new(std::collections::HashSet::from([fingerprint(&w)])));
    let stop = Arc::new(AtomicBool::new(false));
    let mut readers = vec![];
    for kind in 0..3 {
        let (path, committed, stop) = (path.clone(), committed.clone(), stop.clone());
        readers.push(std::thread::spawn(move || {
            let mut kept = KnowledgeStore::open(&path).unwrap();
            let mut reads = 0u64;
            while !stop.load(Ordering::Relaxed) {
                let s = if kind == 0 {
                    kept.refresh(&path).unwrap_or_else(|e| panic!("refresh failed: {e}"));
                    &kept
                } else {
                    kept = KnowledgeStore::open(&path).unwrap_or_else(|e| panic!("open failed: {e}"));
                    &kept
                };
                // Committed before its save returned: the writer records a state before saving it.
                assert!(committed.lock().unwrap().contains(&fingerprint(s)), "a reader saw a state that was never committed");
                reads += 1;
            }
            reads
        }));
    }
    let policy = CompactionPolicy { auto: true, max_log_ratio: 0.5, min_log_bytes: 16 << 10, max_records: 7 };
    w.set_compaction_policy(policy);
    let mut rng = Rng(0xFEED);
    for b in 1..=batches {
        apply_batch(&mut w, b);
        committed.lock().unwrap().insert(fingerprint(&w));
        w.save(&path).unwrap();
        if rng.below(6) == 0 {
            if let Ok(mut log) = std::fs::OpenOptions::new().append(true).open(log_path_for(&path)) {
                let junk: Vec<u8> = (0..1 + rng.below(3000)).map(|_| rng.next() as u8).collect();
                log.write_all(&junk).unwrap();
            }
        }
        if rng.below(15) == 0 {
            w.compact(&path).unwrap();
        }
    }
    stop.store(true, Ordering::Relaxed);
    let reads: Vec<u64> = readers.into_iter().map(|r| r.join().unwrap()).collect();
    assert!(same(&KnowledgeStore::open(&path).unwrap(), &w));
    println!("{batches} batches; reads by refresh / open / open: {reads:?}");
    assert!(reads.iter().all(|&n| n > 0));
}
