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
    let cfg = SageConfig { llm: LlmConfig::none(), memory: MemoryConfig { corrections }, ..SageConfig::default() };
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
fn by_default_corrections_are_off_nothing_is_written_and_the_dream_reports_candidates() {
    let env = Env::new();
    old_store(&env);
    // The default configuration (only the LLM turned off): corrections are experimental, off.
    let notices = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&notices);
    let mut s = Sage::open()
        .unwrap()
        .with_config(SageConfig { llm: LlmConfig::none(), ..SageConfig::default() })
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
            "Corrections are off (experimental): this candidate doesn't affect search until you set [memory] corrections = true in {}.",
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
