//! Corrections through `Sage` (hash:v1 embedder, no reranker, `HomeGuard` sandboxes, no LLM):
//! `[memory] corrections` off (the default) and on, learning into a store from before v0.8, the
//! annotation in search JSON and in the grounded prompt, status, forget, and `sage dream`.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::super::{search_json, LearnOptions, Sage, SearchOptions};
use crate::answer::{grounded_messages_with, AnswerOptions};
use crate::config::{LlmConfig, MemoryConfig, SageConfig};
use crate::corrections::format::{CUBE_FILE, DREAMS_LOG, INDEX_FILE};
use crate::embed::{Embedder, HashEmbedder};
use crate::knowledge::chunk::chunk_document;
use crate::knowledge::testing::doc;
use crate::knowledge::{Document, KnowledgeStore};
use crate::paths::HomeGuard;

struct Env {
    dir: tempfile::TempDir,
    _home: HomeGuard,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = HomeGuard::new(dir.path().join("data"));
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("docs")).unwrap();
        Env { dir, _home: home }
    }
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.dir.path().join("docs").join(name);
        fs::write(&p, text).unwrap();
        p
    }
}

fn sage(corrections: bool) -> (Sage, Arc<Mutex<Vec<String>>>) {
    let notices = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&notices);
    // v0.8's corrections (CORR5, detector v2) when on; the default detector is v4 since A8.
    let memory =
        MemoryConfig { corrections, corrections_detector: crate::config::CorrectionsDetector::V2, ..MemoryConfig::default() };
    let cfg = SageConfig { llm: LlmConfig::none(), memory, ..SageConfig::default() };
    let s = Sage::open().unwrap().with_config(cfg).with_notice_sink(move |m| sink.lock().unwrap().push(m.to_string()));
    (s, notices)
}

/// A knowledge store as v0.7 left it (no `cube.index.bin`), its documents learned at t = 100.
fn old_store(env: &Env) {
    let e = HashEmbedder::new();
    let mut store = KnowledgeStore::new(e.id(), e.dim());
    let mut docs: Vec<Document> = vec![
        doc(
            "/docs/kestrel.md",
            "Kestrel gateway",
            &[(&["Access"][..], "The Kestrel gateway listens on port 8443 behind the north proxy for the admin console.")],
        ),
        doc("/docs/crew.md", "Kestrel crew", &[(&[][..], "The Kestrel crew meets on Tuesday in the north room with the gateway team.")]),
    ];
    for i in 0..8 {
        docs.push(doc(
            &format!("/docs/garden-{i}.md"),
            &format!("Garden diary {i}"),
            &[(&[][..], &format!("Tomatoes and compost in bed {i} need water before the frost arrives this season."))],
        ));
    }
    for d in &docs {
        let chunks = chunk_document(d, e.max_tokens());
        let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
        let embs = e.embed_documents(&texts).unwrap();
        store.upsert_document_at(d, chunks, embs, 100).unwrap();
    }
    store.save(&env.data().join("knowledge.bin")).unwrap();
}

const CORRECTION: &str = "# Kestrel gateway\n\n## Access\n\nThe Kestrel gateway now listens on port 9443 behind the north proxy for the admin console.\n";
const QUERY: &str = "Which port does the Kestrel gateway admin console listen on?";

fn ids(r: &crate::knowledge::RetrievalResult) -> Vec<u64> {
    r.hits.iter().map(|h| h.chunk_id).collect()
}

#[test]
fn learning_a_correction_ranks_it_above_the_older_passage_and_marks_the_older_one() {
    let env = Env::new();
    old_store(&env);
    let (mut s, notices) = sage(true);
    let report = s.learn(&[env.write("kestrel-update.md", CORRECTION)], &LearnOptions::default()).unwrap();
    let c = report.corrections.as_ref().expect("the corrections check ran");
    assert_eq!((c.new_confirmed, c.confirmed, c.unchecked, c.detector), (1, 1, 0, 2), "{c:?}");
    assert_eq!(c.checked, c.chunks, "a small store from before v0.8 is checked whole on its first learn");
    assert!(env.data().join(INDEX_FILE).exists());
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());

    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    let new = r.hits.iter().position(|h| h.text.contains("9443")).expect("the correction is returned");
    let old = r.hits.iter().position(|h| h.text.contains("8443")).expect("the older passage is still returned");
    assert!(new < old, "newer first: {:?}", r.hits.iter().map(|h| &h.text).collect::<Vec<_>>());
    let sb = r.hits[old].superseded_by.as_ref().expect("the older passage is marked");
    assert_eq!(sb.chunk_id, r.hits[new].chunk_id);
    assert!(sb.statement.contains("now listens on port 9443") && sb.updates.contains("port 8443"), "{sb:?}");
    assert!(r.hits[new].superseded_by.is_none());

    // The same search with corrections off returns the same set, in plain order, unmarked.
    let (plain_sage, _) = sage(false);
    let p = plain_sage.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    let mut a = ids(&r);
    let mut b = ids(&p);
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b, "the same passages: nothing inserted or removed");
    assert_eq!(r.confidence, p.confidence);
    assert!(p.hits.iter().all(|h| h.superseded_by.is_none()));

    // JSON: every hit has its chunk id; the older one says which passage is newer and where.
    let j = search_json(&r);
    let h = &j["hits"][old];
    assert_eq!(h["chunk_id"], r.hits[old].chunk_id);
    let sj = &h["superseded_by"];
    let mut keys: Vec<&str> = sj.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["chunk_id", "learned_at", "rank", "source", "statement", "title", "updates"]);
    assert_eq!(sj["chunk_id"], r.hits[new].chunk_id);
    assert_eq!(sj["rank"], new + 1);
    assert!(sj["source"].as_str().unwrap().ends_with("kestrel-update.md"));
    assert_eq!(sj["title"], "Kestrel gateway");
    assert!(sj["learned_at"].as_u64().unwrap() > 100);
    assert!(j["hits"][new].get("superseded_by").is_none());
    // The human line names the newer passage by its rank.
    let note = super::superseded_note(&r, old).unwrap();
    assert!(note.starts_with(&format!("newer information in [{}] Kestrel gateway, learned ", new + 1)), "{note}");
    assert!(note.contains("“The Kestrel gateway now listens on port 9443"), "{note}");
    // When the newer passage isn't among the results, JSON keeps superseded_by (rank null) but
    // there is no human note: the changed statement may be unrelated to the question.
    let mut only_old = r.clone();
    only_old.hits.retain(|h| h.chunk_id != r.hits[new].chunk_id);
    let i = only_old.hits.iter().position(|h| h.text.contains("8443")).unwrap();
    assert!(super::superseded_note(&only_old, i).is_none());
    assert_eq!(search_json(&only_old)["hits"][i]["superseded_by"]["rank"], Value::Null);

    // The grounded prompt says which numbered source is newer, once; the plain prompt doesn't.
    let msgs = grounded_messages_with(QUERY, &r, &[], &AnswerOptions::default());
    let user = &msgs.last().unwrap().content;
    let line = format!("Source [{}] (learned ", new + 1);
    assert_eq!(user.matches(&line).count(), 1, "{user}");
    assert!(user.contains(&format!("is newer than source [{}] and updates it; where they disagree, use [{}].", old + 1, new + 1)), "{user}");
    let plain_msgs = grounded_messages_with(QUERY, &p, &[], &AnswerOptions::default());
    assert!(!plain_msgs.last().unwrap().content.contains("is newer than"), "no pair, no note");

    // Status.
    let st = s.status().corrections;
    assert!(st.enabled && st.active);
    assert_eq!((st.supersessions, st.unchecked, st.dreams), (1, 0, 0));
    assert_eq!(st.params_hash, "f19d411e95325ef6");
}

#[test]
fn with_corrections_off_nothing_is_written_and_the_dream_reports_candidates() {
    let env = Env::new();
    old_store(&env);
    // corrections = false (only the LLM turned off besides), with v0.8's detector, which the
    // dream then runs.
    let notices = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&notices);
    let memory = MemoryConfig { corrections: false, corrections_detector: crate::config::CorrectionsDetector::V2, ..MemoryConfig::default() };
    let mut s = Sage::open()
        .unwrap()
        .with_config(SageConfig { llm: LlmConfig::none(), memory, ..SageConfig::default() })
        .with_notice_sink(move |m| sink.lock().unwrap().push(m.to_string()));
    assert!(!s.corrections_enabled());
    let p = env.write("kestrel-update.md", CORRECTION);
    let report = s.learn(std::slice::from_ref(&p), &LearnOptions::default()).unwrap();
    assert!(report.corrections.is_none(), "no corrections work when learning");
    assert!(s.remember("The north proxy is looked after by the network team.", false).unwrap().corrections.is_none());
    assert!(!env.data().join(INDEX_FILE).exists(), "no index with corrections off");
    let opts = SearchOptions { limit: 5, lexical_only: false };
    let plain = s.search(QUERY, &opts).unwrap();
    assert!(plain.hits.iter().all(|h| h.superseded_by.is_none()));
    let st = s.status().corrections;
    assert!(!st.enabled && !st.active);

    // The dream does its work anyway and reports candidates; search doesn't change.
    let kb = fs::read(env.data().join("knowledge.bin")).unwrap();
    let d = s.dream().unwrap();
    assert_eq!(d["dream"], 1);
    assert_eq!(d["corrections"]["enabled"], false);
    assert_eq!(d["corrections"]["confirmed"], 1, "{d:#}");
    assert_eq!(d["index"]["reason"], "missing");
    let digest: Vec<&str> = d["digest"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert!(digest.contains(&"SAGE noticed 1 place where newer information may update older information:"), "{digest:#?}");
    assert!(digest.iter().any(|l| l.contains(") may update Kestrel gateway: “The Kestrel gateway now listens on port 9443")), "{digest:#?}");
    let config = env.data().join("config.toml");
    assert_eq!(
        digest.last().unwrap().to_string(),
        format!(
            "Corrections are off: this candidate doesn't affect search until you set [memory] corrections = true in {}.",
            config.display()
        )
    );
    assert!(env.data().join(INDEX_FILE).exists() && env.data().join(CUBE_FILE).exists());
    assert_eq!(fs::read(env.data().join("knowledge.bin")).unwrap(), kb, "the dream never writes knowledge.bin");
    let after = s.search(QUERY, &opts).unwrap();
    assert_eq!(search_json(&after)["hits"], search_json(&plain)["hits"], "search is unchanged by the candidates");
    assert_eq!(after.confidence, plain.confidence);
    assert!(!s.status().corrections.active);

    // Forget writes nothing either (the dream's files are left as they are).
    let index = fs::read(env.data().join(INDEX_FILE)).unwrap();
    assert!(s.forget("Garden diary 3").unwrap().corrections.is_none());
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index);
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());

    // Turned on, search uses what the dream found.
    let (on, _) = sage(true);
    let r = on.search(QUERY, &opts).unwrap();
    assert!(r.hits.iter().any(|h| h.superseded_by.is_some()));
    assert!(on.status().corrections.active);
}

#[test]
fn a_store_from_before_v0_8_gets_its_index_from_the_dream_and_read_only_commands_never_build_it() {
    let env = Env::new();
    old_store(&env);
    // The correction arrives with corrections off (the index stays absent), at a later time.
    {
        let (mut s, _) = sage(false);
        s.learn(&[env.write("kestrel-update.md", CORRECTION)], &LearnOptions::default()).unwrap();
    }
    let kb = fs::read(env.data().join("knowledge.bin")).unwrap();
    let (mut s, _) = sage(true);
    // Read-only commands: no file is created, nothing is applied, status says so.
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(r.hits.iter().all(|h| h.superseded_by.is_none()));
    let st = s.status().corrections;
    assert!(st.enabled && !st.active);
    assert_eq!(st.unchecked, s.store().unwrap().unwrap().len());
    assert!(!env.data().join(INDEX_FILE).exists() && !env.data().join(CUBE_FILE).exists());

    // The dream builds the index, checks every passage, and runs the store-wide pass.
    let d1 = s.dream().unwrap();
    assert_eq!(d1["dream"], 1);
    assert_eq!(d1["index"]["updated"], true);
    assert_eq!(d1["index"]["reason"], "missing");
    assert_eq!(d1["index"]["checked"], s.store().unwrap().unwrap().len());
    assert_eq!(d1["corrections"]["confirmed"], 1, "{d1:#}");
    assert_eq!(d1["params_hash"], "f19d411e95325ef6");
    assert_eq!(d1["offline"], true);
    assert!(d1["digest"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("updates Kestrel gateway")), "{d1:#}");
    assert_eq!(fs::read(env.data().join("knowledge.bin")).unwrap(), kb, "the dream never writes knowledge.bin");
    let index_bytes = fs::read(env.data().join(INDEX_FILE)).unwrap();
    let cont = section(&env, b"CONT");

    // A second dream: the index is current (not rewritten), the records are the same.
    let d2 = s.dream().unwrap();
    assert_eq!(d2["dream"], 2);
    assert_eq!(d2["index"]["updated"], false);
    assert_eq!(d2["index"]["check"]["equal"], true, "I11");
    assert_eq!(d2["corrections"]["new_since_last"], 0);
    assert_eq!(d2["store"]["new_since_last"], 0);
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index_bytes);
    assert_eq!(section(&env, b"CONT"), cont);
    assert_eq!(fs::read(env.data().join("knowledge.bin")).unwrap(), kb);
    assert_eq!(fs::read_to_string(env.data().join(DREAMS_LOG)).unwrap().lines().count(), 2);

    // Search now applies the record; nothing was deleted.
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(r.hits.iter().any(|h| h.superseded_by.is_some()));
    assert_eq!(s.sources().unwrap().len(), 11);
    let st = s.status().corrections;
    assert!(st.active && st.supersessions == 1 && st.dreams == 2 && st.unchecked == 0, "{st:?}");
}

fn section(env: &Env, tag: &[u8; 4]) -> Vec<u8> {
    let f: crate::corrections::format::CubeFile<crate::corrections::dream::CubeHeader> =
        crate::corrections::format::read_file(&env.data().join(CUBE_FILE), crate::corrections::format::CUBE_MAGIC).unwrap().unwrap();
    f.section(tag).unwrap().to_vec()
}

#[test]
fn forgetting_the_correction_drops_its_record_and_unmarks_the_older_passage() {
    let env = Env::new();
    old_store(&env);
    let (mut s, _) = sage(true);
    let p = env.write("kestrel-update.md", CORRECTION);
    s.learn(std::slice::from_ref(&p), &LearnOptions::default()).unwrap();
    let f = s.forget(&p.to_string_lossy()).unwrap();
    let c = f.corrections.expect("the index was updated");
    assert_eq!((c.checked, c.records, c.confirmed), (0, 0, 0), "{c:?}");
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(r.hits.iter().all(|h| h.superseded_by.is_none()));
    assert_eq!(s.status().corrections.supersessions, 0);
}

#[test]
fn a_damaged_index_never_breaks_search_and_the_dream_rebuilds_it() {
    let env = Env::new();
    old_store(&env);
    let (mut s, notices) = sage(true);
    s.learn(&[env.write("kestrel-update.md", CORRECTION)], &LearnOptions::default()).unwrap();
    fs::write(env.data().join(INDEX_FILE), b"damaged").unwrap();
    let (s2, n2) = sage(true);
    let r = s2.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(!r.hits.is_empty() && r.hits.iter().all(|h| h.superseded_by.is_none()));
    s2.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    let warned: Vec<String> = n2.lock().unwrap().clone();
    assert_eq!(warned.len(), 1, "one notice, not one per search: {warned:?}");
    assert!(warned[0].contains("search runs without corrections"), "{warned:?}");
    if !cfg!(feature = "cube") {
        // The product has no `learn --cube`: the hint names what it does have.
        assert!(!warned[0].contains("--cube") && warned[0].contains("`sage dream` rebuilds it"), "{warned:?}");
    }
    assert!(s2.status().corrections.problem.is_some());
    drop(notices);
    let d = s.dream().unwrap();
    assert_eq!(d["index"]["updated"], true, "{d:#}");
    assert_eq!(d["index"]["reason"], "unreadable", "a damaged file is not reported as missing: {d:#}");
    assert_eq!(d["corrections"]["confirmed"], 1);
    let v: Value = serde_json::to_value(s.status()).unwrap();
    assert_eq!(v["corrections"]["supersessions"], 1);
}

// ── Detector v3 (CORR6, design §21; `[memory] corrections_detector = "v3"`) ─────────────────

fn sage_v3(application: Option<crate::config::CorrectionsApplication>) -> (Sage, Arc<Mutex<Vec<String>>>) {
    let notices = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&notices);
    let memory = MemoryConfig {
        corrections: true,
        corrections_detector: crate::config::CorrectionsDetector::V3,
        corrections_application: application,
    };
    let cfg = SageConfig { llm: LlmConfig::none(), memory, ..SageConfig::default() };
    let s = Sage::open().unwrap().with_config(cfg).with_notice_sink(move |m| sink.lock().unwrap().push(m.to_string()));
    (s, notices)
}

#[test]
fn detector_v3_records_a_correction_remembered_in_the_same_second_and_applies_it_only_when_asked() {
    let env = Env::new();
    // A store of the hash embedder with garden notes only (no model is loaded).
    {
        let e = HashEmbedder::new();
        let mut store = KnowledgeStore::new(e.id(), e.dim());
        for i in 0..8 {
            let d = doc(
                &format!("/docs/garden-{i}.md"),
                &format!("Garden diary {i}"),
                &[(&[][..], &format!("Tomatoes and compost in bed {i} need water before the frost arrives this season."))],
            );
            let chunks = chunk_document(&d, e.max_tokens());
            let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
            let embs = e.embed_documents(&texts).unwrap();
            store.upsert_document_at(&d, chunks, embs, 100).unwrap();
        }
        store.save(&env.data().join("knowledge.bin")).unwrap();
    }
    let (mut s, notices) = sage_v3(None);
    // Two remembers, one after the other (usually in the same second): two writes.
    let a = s.remember("The Kestrel gateway admin console listens on port 8443 behind the north proxy.", false).unwrap();
    let b = s.remember("The Kestrel gateway admin console now listens on port 9443 behind the north proxy.", false).unwrap();
    let (ca, cb) = (a.corrections.unwrap(), b.corrections.unwrap());
    assert_eq!((ca.detector, cb.detector, cb.new_confirmed, cb.plain_routes), (3, 3, 1, 0), "{cb:?}");
    assert!(cb.write.is_some());
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());
    let st = s.status().corrections;
    assert_eq!((st.detector, st.application, st.supersessions), (3, "query-aware", 1), "{st:?}");
    assert_eq!(st.params_hash, format!("{:016x}", crate::corrections::params::detector_params_hash(crate::corrections::Detector::V3)));

    // A question about the port: the newer passage first, the older one marked.
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    let new = r.hits.iter().position(|h| h.text.contains("9443")).unwrap();
    let old = r.hits.iter().position(|h| h.text.contains("8443")).unwrap();
    assert!(new < old);
    let sb = r.hits[old].superseded_by.as_ref().expect("marked");
    assert!(sb.statement.contains("now listens on port 9443") && sb.updates.contains("port 8443"), "{sb:?}");
    // The same with a lexical-only search.
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: true }).unwrap();
    assert!(r.hits.iter().any(|h| h.superseded_by.is_some()));
    // A question that asks for no port (when: a date, time or weekday): plain order, no mark.
    let q = "When does the Kestrel gateway admin console listen behind the north proxy?";
    let r = s.search(q, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    let (plain, _) = sage(false);
    let p = plain.search(q, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert_eq!(ids(&r), ids(&p), "untargeted: the plain order");
    assert!(r.hits.iter().all(|h| h.superseded_by.is_none()));
    // CORR6s (static): every record acts.
    let (st_sage, _) = sage_v3(Some(crate::config::CorrectionsApplication::Static));
    let r = st_sage.search(q, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(r.hits.iter().any(|h| h.superseded_by.is_some()));
    // Detector v2's configuration doesn't apply detector-v3 records.
    let (v2, _) = sage(true);
    let r = v2.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(r.hits.iter().all(|h| h.superseded_by.is_none()));
    assert_eq!(v2.status().corrections.supersessions, 0);

    // The read-only listing: every record with its slots; nothing written.
    let before = fs::read(env.data().join(INDEX_FILE)).unwrap();
    let l = s.list_corrections().unwrap();
    assert_eq!(l["detector_in_use"], 3);
    let recs = l["records"].as_array().unwrap();
    assert_eq!(recs.len(), 1, "{l:#}");
    assert_eq!((recs[0]["file"].as_str(), recs[0]["detector"].as_u64(), recs[0]["live"].as_bool()), (Some(INDEX_FILE), Some(3), Some(true)));
    let slot = &recs[0]["slots"][0];
    assert_eq!((slot["vtype"].as_str(), slot["old_value"].as_str(), slot["new_value"].as_str()), (Some("port"), Some("8443"), Some("9443")));
    assert_eq!(l["files"][INDEX_FILE]["extra"]["wseq"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), before);
    assert!(!env.data().join(CUBE_FILE).exists());
}

#[test]
fn detector_v3_dreams_deterministically_and_rechecks_a_detector_v2_store() {
    let env = Env::new();
    old_store(&env);
    // Learned with detector v2 first (CORR5's index, format 2).
    {
        let (mut s, _) = sage(true);
        s.learn(&[env.write("kestrel-update.md", CORRECTION)], &LearnOptions::default()).unwrap();
    }
    let kb = fs::read(env.data().join("knowledge.bin")).unwrap();
    let (mut s, _) = sage_v3(None);
    // Its records are another detector's: not applied until the store is checked again.
    assert_eq!(s.status().corrections.supersessions, 0);
    let d1 = s.dream().unwrap();
    assert_eq!((d1["index"]["updated"].as_bool(), d1["index"]["reason"].as_str()), (Some(true), Some("another detector")), "{d1:#}");
    assert_eq!(d1["corrections"]["detector"], 3);
    assert_eq!(d1["params_hash"], format!("{:016x}", crate::corrections::params::detector_params_hash(crate::corrections::Detector::V3)));
    assert_eq!(d1["corrections"]["confirmed"], 1, "{d1:#}");
    let index_bytes = fs::read(env.data().join(INDEX_FILE)).unwrap();
    let cont = section(&env, b"CONT");
    let d2 = s.dream().unwrap();
    assert_eq!(d2["index"]["updated"], false);
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index_bytes);
    assert_eq!(section(&env, b"CONT"), cont, "idempotent");
    assert_eq!(fs::read(env.data().join("knowledge.bin")).unwrap(), kb, "the dream never writes knowledge.bin");
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(r.hits.iter().any(|h| h.superseded_by.is_some()));
}

// ── Detector v4 (CORR8, design §22; `[memory] corrections_detector = "v4"`) ─────────────────

fn sage_v4() -> (Sage, Arc<Mutex<Vec<String>>>) {
    let notices = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&notices);
    let memory =
        MemoryConfig { corrections: true, corrections_detector: crate::config::CorrectionsDetector::V4, corrections_application: None };
    let cfg = SageConfig { llm: LlmConfig::none(), memory, ..SageConfig::default() };
    let s = Sage::open().unwrap().with_config(cfg).with_notice_sink(move |m| sink.lock().unwrap().push(m.to_string()));
    (s, notices)
}

#[test]
fn detector_v4_rechecks_a_detector_v3_store_and_applies_only_its_own_records() {
    let env = Env::new();
    old_store(&env);
    // Learned with detector v3 first (CORR6's index, format 3).
    {
        let (mut s, _) = sage_v3(None);
        let r = s.learn(&[env.write("kestrel-update.md", CORRECTION)], &LearnOptions::default()).unwrap();
        assert_eq!(r.corrections.unwrap().detector, 3);
    }
    let kb = fs::read(env.data().join("knowledge.bin")).unwrap();
    let (mut s, notices) = sage_v4();
    let st = s.status().corrections;
    assert_eq!((st.detector, st.application, st.supersessions), (4, "query-aware", 0), "v3's records are another detector's: {st:?}");
    assert_eq!(st.params_hash, format!("{:016x}", crate::corrections::params::detector_params_hash(crate::corrections::Detector::V4)));
    let d1 = s.dream().unwrap();
    assert_eq!((d1["index"]["updated"].as_bool(), d1["index"]["reason"].as_str()), (Some(true), Some("another detector")), "{d1:#}");
    assert_eq!(d1["corrections"]["detector"], 4);
    assert_eq!(d1["corrections"]["confirmed"], 1, "{d1:#}");
    assert_eq!(fs::read(env.data().join("knowledge.bin")).unwrap(), kb, "the dream never writes knowledge.bin");
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert!(r.hits.iter().any(|h| h.superseded_by.is_some()));
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());
    // Detector v3's configuration doesn't apply detector-v4 records.
    let (v3s, _) = sage_v3(None);
    assert_eq!(v3s.status().corrections.supersessions, 0);
    let l = s.list_corrections().unwrap();
    assert_eq!(l["detector_in_use"], 4);
    assert!(l["records"].as_array().unwrap().iter().all(|r| r["detector"] == 4), "{l:#}");
    assert!(l["files"][INDEX_FILE]["extra"]["statement_vectors"].as_u64().unwrap() > 0, "SVEC holds the record's statements: {l:#}");
}

// ── The embedder of the records (format 4): reindex, learn and dream ────────────────────────

/// A store of the hash embedder with the garden notes only, then (detector v4) the Kestrel port
/// and its correction remembered: one supersession, found online.
fn kestrel_v4(env: &Env) -> Sage {
    {
        let e = HashEmbedder::new();
        let mut store = KnowledgeStore::new(e.id(), e.dim());
        for i in 0..8 {
            let d = doc(
                &format!("/docs/garden-{i}.md"),
                &format!("Garden diary {i}"),
                &[(&[][..], &format!("Tomatoes and compost in bed {i} need water before the frost arrives this season."))],
            );
            let chunks = chunk_document(&d, e.max_tokens());
            let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
            let embs = e.embed_documents(&texts).unwrap();
            store.upsert_document_at(&d, chunks, embs, 100).unwrap();
        }
        store.save(&env.data().join("knowledge.bin")).unwrap();
    }
    let (mut s, _) = sage_v4();
    s.remember("The Kestrel gateway admin console listens on port 8443 behind the north proxy.", false).unwrap();
    let b = s.remember("The Kestrel gateway admin console now listens on port 9443 behind the north proxy.", false).unwrap();
    assert_eq!(b.corrections.unwrap().new_confirmed, 1);
    s
}

fn sage_v4_static() -> Sage {
    let memory = MemoryConfig {
        corrections: true,
        corrections_detector: crate::config::CorrectionsDetector::V4,
        corrections_application: Some(crate::config::CorrectionsApplication::Static),
    };
    Sage::open().unwrap().with_config(SageConfig { llm: LlmConfig::none(), memory, ..SageConfig::default() })
}

fn sage_v4_off() -> Sage {
    let memory = MemoryConfig { corrections: false, ..MemoryConfig::default() };
    Sage::open().unwrap().with_config(SageConfig { llm: LlmConfig::none(), memory, ..SageConfig::default() })
}

/// The embedder `cube.index.bin` or `cube.bin` names (`None`: none), and its format.
fn file_embedder(env: &Env, name: &str) -> (u32, Option<String>) {
    use crate::corrections::format::{self, CorrEmbedder, CEMB};
    let p = env.data().join(name);
    let (version, cemb) = if name == INDEX_FILE {
        let f = format::read_file::<crate::corrections::index::IndexHeader>(&p, format::INDEX_MAGIC).unwrap().unwrap();
        (f.version, f.section(&CEMB).map(<[u8]>::to_vec))
    } else {
        let f = format::read_file::<crate::corrections::dream::CubeHeader>(&p, format::CUBE_MAGIC).unwrap().unwrap();
        (f.version, f.section(&CEMB).map(<[u8]>::to_vec))
    };
    (version, cemb.map(|b| format::dec::<CorrEmbedder>(&p, "CEMB", &b).unwrap().id))
}

/// The search of `QUERY` (hybrid or lexical-only): its chunk ids, and the ids of the marked hits.
fn searched(s: &Sage, lexical_only: bool) -> (Vec<u64>, Vec<u64>) {
    let r = s.search(QUERY, &SearchOptions { limit: 5, lexical_only }).unwrap();
    (ids(&r), r.hits.iter().filter(|h| h.superseded_by.is_some()).map(|h| h.chunk_id).collect())
}

/// Every statement vector the index stores is `emb`'s vector of its sentence passage.
fn assert_index_vectors_of(env: &Env, s: &Sage, emb: &dyn Embedder) {
    let store = s.store().unwrap().unwrap();
    let f = crate::corrections::index::read_index(&env.data(), store).unwrap().unwrap();
    assert!(!f.svec.is_empty());
    for &(id, a, l) in &f.svec.keys {
        let p = crate::corrections::v3::passage(store, store.row_of(id).unwrap(), a as usize, l as usize);
        let want = emb.embed_documents(&[&p]).unwrap().remove(0);
        let got = f.svec.get(id, (a, l)).unwrap();
        assert!(got.iter().zip(&want).all(|(x, y)| (x - y).abs() < 1e-6), "({id}, {a}, {l}) is not {}'s", emb.id());
    }
}

#[test]
fn a_store_moved_to_another_embedder_of_the_same_dimension_uses_none_of_the_old_records() {
    let env = Env::new();
    let mut s = kestrel_v4(&env);
    s.dream().unwrap();
    assert_eq!(searched(&s, false).1.len(), 1, "the older passage is marked before the move");
    let records_before = s.list_corrections().unwrap()["records"].clone();

    // The store moves to an embedder of the same dimension with corrections off: the corrections
    // files stay as they were (as an earlier SAGE's `sage reindex` left them, corrections on).
    let (index, cube) = (fs::read(env.data().join(INDEX_FILE)).unwrap(), fs::read(env.data().join(CUBE_FILE)).unwrap());
    let r = sage_v4_off().reindex(crate::embed::HASH_PERMUTED, &super::super::ReindexOptions::default()).unwrap();
    assert_eq!((r.corrections.as_ref(), r.dream), (None, None));
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index);
    assert_eq!(fs::read(env.data().join(CUBE_FILE)).unwrap(), cube);

    // Corrections on: the records were found with hash:v1, the store's vectors are the permuted
    // embedder's. The older passage is a single sentence, so query-aware application would act on
    // any statement vector of the right dimension: none of the old records act, on any search.
    let (s2, notices) = sage_v4();
    let why = "records found with hash:v1; the store now uses test:hash-permuted";
    let st = s2.status().corrections;
    assert!(st.enabled && !st.active, "{st:?}");
    assert_eq!((st.out_of_date.as_deref(), st.dream_out_of_date.as_deref()), (Some(why), Some(why)));
    assert_eq!((st.supersessions, st.unchecked), (0, s2.store().unwrap().unwrap().len()));
    let plain = sage_v4_off();
    for lexical in [false, true] {
        let (ids_on, marked) = searched(&s2, lexical);
        assert_eq!((ids_on, marked), (searched(&plain, lexical).0, vec![]), "lexical only: {lexical}");
        assert!(searched(&sage_v4_static(), lexical).1.is_empty(), "static application: no record acts either");
    }
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());
    let l = s2.list_corrections().unwrap();
    assert_eq!((l["files"][INDEX_FILE]["embedder"].as_str(), l["files"][INDEX_FILE]["out_of_date"].as_str()), (Some("hash:v1"), Some(why)));
    assert_eq!(l["files"][CUBE_FILE]["out_of_date"].as_str(), Some(why));
    assert_eq!(l["records"], records_before, "the listing still shows every record");

    // The next learn checks every passage again with the store's embedder.
    let (mut s3, _) = sage_v4();
    let report = s3.learn(&[env.write("crew.md", "# Kestrel crew\n\nThe Kestrel crew meets on Tuesday in the north room.\n")], &LearnOptions::default()).unwrap();
    let c = report.corrections.expect("the corrections update ran");
    assert_eq!((c.out_of_date.as_deref(), c.checked, c.confirmed), (Some(why), c.chunks, 1), "{c:?}");
    assert_eq!(file_embedder(&env, INDEX_FILE), (4, Some("test:hash-permuted".into())));
    assert_index_vectors_of(&env, &s3, &crate::embed::PermutedHashEmbedder);
    let st = s3.status().corrections;
    assert!(st.active && st.out_of_date.is_none() && st.supersessions == 1, "{st:?}");
    assert_eq!(st.dream_out_of_date.as_deref(), Some(why), "the dream's file is the next dream's to replace");
    assert_eq!(searched(&s3, false).1.len(), 1, "the rebuilt record acts");
    // ... and the next dream replaces the dream's file; the index is current.
    let d = s3.dream().unwrap();
    assert_eq!(d["index"]["updated"], false, "{d:#}");
    assert_eq!(file_embedder(&env, CUBE_FILE), (4, Some("test:hash-permuted".into())));
    let st = s3.status().corrections;
    assert!(st.active && st.out_of_date.is_none() && st.dream_out_of_date.is_none(), "{st:?}");
}

#[test]
fn reindex_rebuilds_the_corrections_in_its_own_write_and_dreams_again() {
    let env = Env::new();
    let mut s = kestrel_v4(&env);
    s.dream().unwrap();
    let records_before: Vec<(Value, Value, Value)> = s.list_corrections().unwrap()["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["old"]["chunk_id"].clone(), r["new"]["chunk_id"].clone(), r["slots"].clone()))
        .collect();
    let (_, marked_before) = searched(&s, false);
    let (mut s, notices) = sage_v4();
    let r = s.reindex(crate::embed::HASH_PERMUTED, &super::super::ReindexOptions::default()).unwrap();
    let c = r.corrections.as_ref().expect("the index is rebuilt in the same write");
    assert_eq!(
        (c.out_of_date.as_deref(), c.checked, c.unchecked, c.confirmed),
        (Some("records found with hash:v1; the store now uses test:hash-permuted"), r.chunks, 0, 1),
        "{c:?}"
    );
    assert_eq!(r.dream, Some(2), "the last dream's file was the old embedder's: a dream replaces it");
    assert_eq!(file_embedder(&env, INDEX_FILE), (4, Some("test:hash-permuted".into())));
    assert_eq!(file_embedder(&env, CUBE_FILE), (4, Some("test:hash-permuted".into())));
    assert_index_vectors_of(&env, &s, &crate::embed::PermutedHashEmbedder);
    let st = s.status().corrections;
    assert!(st.active && st.out_of_date.is_none() && st.dream_out_of_date.is_none(), "{st:?}");
    assert_eq!((st.supersessions, st.unchecked, st.dreams), (1, 0, 2));
    // The same records (the two embedders' cosines are equal), acting on the same searches.
    let records_after: Vec<(Value, Value, Value)> = s.list_corrections().unwrap()["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["old"]["chunk_id"].clone(), r["new"]["chunk_id"].clone(), r["slots"].clone()))
        .collect();
    let strip = |v: &[(Value, Value, Value)]| -> Vec<(Value, Value)> { v.iter().map(|(a, b, _)| (a.clone(), b.clone())).collect() };
    assert_eq!(strip(&records_after), strip(&records_before));
    assert_eq!(searched(&s, false).1, marked_before);
    assert_eq!(searched(&s, true).1, marked_before);
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());

    // And back: consistent again with hash:v1, nothing left of the permuted embedder.
    let r = s.reindex(crate::embed::HASH_V1, &super::super::ReindexOptions::default()).unwrap();
    assert_eq!((r.corrections.map(|c| c.confirmed), r.dream), (Some(1), Some(3)));
    assert_eq!(file_embedder(&env, INDEX_FILE).1.as_deref(), Some("hash:v1"));
    assert_index_vectors_of(&env, &s, &HashEmbedder::new());
    let st = s.status().corrections;
    assert!(st.active && st.out_of_date.is_none() && st.dream_out_of_date.is_none() && st.supersessions == 1, "{st:?}");
    // Re-embedding with the store's own embedder (nothing dated to re-embed) leaves them alone.
    let index = fs::read(env.data().join(INDEX_FILE)).unwrap();
    let r = s.reindex(crate::embed::HASH_V1, &super::super::ReindexOptions::default()).unwrap();
    assert!(r.already && r.corrections.is_none());
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index);
}

/// `cube.index.bin` as SAGE wrote it before it recorded the embedder: format 3, no `CEMB`.
fn index_as_format_3(env: &Env) {
    use crate::corrections::format;
    let p = env.data().join(INDEX_FILE);
    let f = format::read_file::<crate::corrections::index::IndexHeader>(&p, format::INDEX_MAGIC).unwrap().unwrap();
    let sections: Vec<(format::Tag, Vec<u8>)> = f.sections.iter().filter(|(t, _)| **t != format::CEMB).map(|(t, b)| (*t, b.clone())).collect();
    fs::write(&p, format::encode_file(format::INDEX_MAGIC, format::FORMAT_V3, &f.header, &sections)).unwrap();
}

#[test]
fn an_index_of_the_old_format_is_out_of_date_until_learn_or_dream_rebuild_it() {
    let env = Env::new();
    let mut s = kestrel_v4(&env);
    let crew = env.write("crew.md", "# Kestrel crew\n\nThe Kestrel crew meets on Tuesday in the north room.\n");
    s.learn(std::slice::from_ref(&crew), &LearnOptions::default()).unwrap();
    let (on_ids, marked) = searched(&s, false);
    assert_eq!(marked.len(), 1);
    let plain_ids = searched(&sage_v4_off(), false).0;
    assert_ne!(on_ids, plain_ids, "the record moves the newer passage up");
    index_as_format_3(&env);
    assert_eq!(file_embedder(&env, INDEX_FILE), (3, None));
    let why = "written before SAGE recorded which embedder found its records; the store uses hash:v1";
    let (mut s, _) = sage_v4();
    let st = s.status().corrections;
    assert_eq!((st.active, st.out_of_date.as_deref(), st.supersessions), (false, Some(why), 0), "{st:?}");
    assert_eq!(searched(&s, false), (plain_ids.clone(), vec![]), "no record of an unknown embedder acts");

    // Learning the unchanged file again (nothing to save) rebuilds it.
    let report = s.learn(std::slice::from_ref(&crew), &LearnOptions::default()).unwrap();
    assert_eq!(report.unchanged, 1);
    let c = report.corrections.expect("the stale index was rebuilt");
    assert_eq!((c.out_of_date.as_deref(), c.checked, c.confirmed), (Some(why), c.chunks, 1));
    assert_eq!(file_embedder(&env, INDEX_FILE), (4, Some("hash:v1".into())));
    assert!(s.status().corrections.active);
    assert_eq!(searched(&s, false), (on_ids.clone(), marked.clone()));
    // A current index isn't rewritten by such a learn.
    let index = fs::read(env.data().join(INDEX_FILE)).unwrap();
    assert!(s.learn(std::slice::from_ref(&crew), &LearnOptions::default()).unwrap().corrections.is_none());
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index);

    // So does a dream.
    index_as_format_3(&env);
    let (mut s, _) = sage_v4();
    let d = s.dream().unwrap();
    assert_eq!((d["index"]["updated"].as_bool(), d["index"]["reason"].as_str()), (Some(true), Some("embedder not recorded")), "{d:#}");
    assert!(d["digest"][1].as_str().unwrap().starts_with("Concept index: rebuilt (embedder not recorded;"), "{d:#}");
    assert_eq!(file_embedder(&env, INDEX_FILE), (4, Some("hash:v1".into())));
    let st = s.status().corrections;
    assert!(st.active && st.out_of_date.is_none() && st.supersessions == 1, "{st:?}");
    assert_eq!(searched(&s, false), (on_ids, marked));
}

#[test]
fn reindex_to_the_stores_own_embedder_rebuilds_an_out_of_date_index() {
    // `sage reindex` to the embedder the store already uses, with nothing to re-embed: an index of
    // an unrecorded embedder (format 3) is rebuilt all the same, a current one left alone.
    let env = Env::new();
    let mut s = kestrel_v4(&env);
    let crew = env.write("crew.md", "# Kestrel crew\n\nThe Kestrel crew meets on Tuesday in the north room.\n");
    s.learn(std::slice::from_ref(&crew), &LearnOptions::default()).unwrap();
    s.dream().unwrap();
    let on = searched(&s, false);
    assert_eq!(on.1.len(), 1);
    index_as_format_3(&env);
    let why = "written before SAGE recorded which embedder found its records; the store uses hash:v1";
    let (mut s, notices) = sage_v4();
    assert_eq!(s.status().corrections.out_of_date.as_deref(), Some(why));
    let r = s.reindex(crate::embed::HASH_V1, &super::super::ReindexOptions::default()).unwrap();
    assert!(r.already && r.notes_undated == 0, "{r:?}");
    let c = r.corrections.as_ref().expect("the out-of-date index is rebuilt");
    assert_eq!((c.out_of_date.as_deref(), c.checked, c.unchecked, c.confirmed), (Some(why), c.chunks, 0, 1), "{c:?}");
    assert_eq!(r.dream, None, "cube.bin is the store's embedder's: no dream");
    assert_eq!(file_embedder(&env, INDEX_FILE), (4, Some("hash:v1".into())));
    let st = s.status().corrections;
    assert!(st.active && st.out_of_date.is_none() && st.dream_out_of_date.is_none() && st.supersessions == 1, "{st:?}");
    assert_eq!(searched(&s, false), on);
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());

    // Current now: the next such reindex does nothing.
    let index = fs::read(env.data().join(INDEX_FILE)).unwrap();
    let r = s.reindex(crate::embed::HASH_V1, &super::super::ReindexOptions::default()).unwrap();
    assert!(r.already && r.corrections.is_none() && r.dream.is_none(), "{r:?}");
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index);

    // With corrections off it leaves the out-of-date index alone.
    index_as_format_3(&env);
    let index = fs::read(env.data().join(INDEX_FILE)).unwrap();
    let r = sage_v4_off().reindex(crate::embed::HASH_V1, &super::super::ReindexOptions::default()).unwrap();
    assert!(r.already && r.corrections.is_none(), "{r:?}");
    assert_eq!(fs::read(env.data().join(INDEX_FILE)).unwrap(), index);
}
