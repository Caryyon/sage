//! End-to-end tests of the cube through `Sage` (hash:v1 embedder, a scripted reranker, a
//! `HomeGuard` sandbox): I1, I2, I4, CORR and a bridge insertion, the dream's determinism and
//! idempotence, and error handling for damaged cube files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::super::{search_json, AskOptions, LearnOptions, Sage, SearchOptions};
use super::{cube_search_json, Arm, CubeOptions, Detector, DreamOptions, Gate};
use crate::config::{self, SageConfig};
use crate::embed::{self, EmbedError, Reranker};
use crate::paths;

/// Scores a passage by the first marker it contains; jina's id, so its calibration applies.
struct ScriptedRr(Vec<(&'static str, f32)>);

impl Reranker for ScriptedRr {
    fn id(&self) -> &str {
        embed::DEFAULT_RERANKER
    }
    fn score(&self, _q: &str, ps: &[&str]) -> Result<Vec<f32>, EmbedError> {
        Ok(ps.iter().map(|p| self.0.iter().find(|(m, _)| p.contains(m)).map(|(_, s)| *s).unwrap_or(-4.0)).collect())
    }
}

fn sage_with(rr: Option<ScriptedRr>) -> Sage {
    // Research arms run with the product's corrections off, so plain output is v0.7's (A0).
    let cfg = SageConfig { llm: config::LlmConfig::none(), memory: config::MemoryConfig { corrections: false }, ..SageConfig::default() };
    let mut s = Sage::open().unwrap().with_config(cfg);
    if let Some(rr) = rr {
        s.reranker = OnceLock::from(Some(Arc::new(rr) as Arc<dyn Reranker>));
    }
    s
}

fn write_corpus(dir: &Path) -> Vec<PathBuf> {
    let docs = dir.join("docs");
    fs::create_dir_all(&docs).unwrap();
    let mut out = vec![];
    for i in 0..30 {
        let p = docs.join(format!("filler-{i:02}.txt"));
        fs::write(&p, format!("Tomatoes and compost in bed {i} need water before the frost arrives this season.\n")).unwrap();
        out.push(p);
    }
    let board = docs.join("board.md");
    fs::write(
        &board,
        "# Board minutes\n\n## Budget\n\nHugo Brannigan, the finance director of Larkspur, signed the annual budget on Tuesday.\n\n\
         ## Staffing\n\nThe finance director of Larkspur hired two analysts for the staffing review.\n\n\
         ## Travel\n\nTravel for the board is booked through Larkspur.\n",
    )
    .unwrap();
    out.push(board);
    let news = docs.join("news.txt");
    fs::write(&news, "Hugo is training hard for the Kestrel marathon this October with the running club.\n").unwrap();
    out.push(news);
    out
}

fn hash_learn() -> LearnOptions {
    LearnOptions { embedder: Some(embed::HASH_V1.into()), ..LearnOptions::default() }
}

const QUERY: &str = "Which race does the finance director of Larkspur do?";

fn bridge_rr() -> ScriptedRr {
    ScriptedRr(vec![
        ("marathon", -4.5), // checked below for the key, which also holds "Larkspur"
        ("signed the annual budget", 0.5),
        ("staffing review", -0.5),
        ("booked through Larkspur", -1.0),
    ])
}

/// The key holds both halves: score it high; anything else as `bridge_rr`.
struct KeyRr;

impl Reranker for KeyRr {
    fn id(&self) -> &str {
        embed::DEFAULT_RERANKER
    }
    fn score(&self, q: &str, ps: &[&str]) -> Result<Vec<f32>, EmbedError> {
        let base = bridge_rr();
        Ok(ps
            .iter()
            .map(|p| if p.contains("marathon") && p.contains("Larkspur") { 3.0 } else { base.score(q, &[p]).unwrap()[0] })
            .collect())
    }
}

fn plain_json(sage: &Sage, q: &str, k: usize) -> serde_json::Value {
    let mut v = search_json(&sage.search(q, &SearchOptions { limit: k, lexical_only: false }).unwrap());
    v["elapsed_ms"] = serde_json::json!(0);
    v
}

fn ids(r: &crate::knowledge::RetrievalResult) -> Vec<u64> {
    r.hits.iter().map(|h| h.chunk_id).collect()
}

#[test]
fn plain_output_is_unchanged_by_cube_files_and_a_dream_and_the_dream_leaves_the_store_alone() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let files = write_corpus(dir.path());
    let mut sage = sage_with(None);
    sage.learn(&files, &hash_learn()).unwrap();
    let queries = [QUERY, "compost frost", "Who signed the budget?", "Kestrel marathon"];
    let before: Vec<_> = queries.iter().map(|q| plain_json(&sage, q, 5)).collect();
    // The dreamless bridge arm equals plain retrieval (BRIDGE's "before" phase = A0).
    for q in queries {
        let c = sage.search_cube(q, &SearchOptions::default(), &CubeOptions { arm: Arm::Bridge, ..CubeOptions::default() }).unwrap();
        assert_eq!(ids(&c.result), ids(&sage.search(q, &SearchOptions::default()).unwrap()), "{q}");
        assert_eq!(c.info["dreams"], 0);
    }
    let kb = fs::read(home.join("knowledge.bin")).unwrap();
    // cube.index.bin, then a dream.
    let mut sage = sage_with(None);
    let i = sage.cube_index_update(None).unwrap();
    assert!(i.concepts > 0 && i.chunks > 30, "{i:?}");
    let sage = sage_with(None);
    let d = sage.dream_cube(&DreamOptions::default()).unwrap();
    assert_eq!(d["dream"], 1);
    assert_eq!(d["extractor"]["index_check"]["equal"], true);
    assert_eq!(fs::read(home.join("knowledge.bin")).unwrap(), kb, "I1: knowledge.bin is byte-identical");
    let sage = sage_with(None);
    let after: Vec<_> = queries.iter().map(|q| plain_json(&sage, q, 5)).collect();
    assert_eq!(before, after, "I2: plain output is the same with cube files and after a dream");
    // Idempotence: a second dream rebuilds the same bridge set, and --cube output is the same.
    let c1 = sage.search_cube(QUERY, &SearchOptions::default(), &CubeOptions::default()).unwrap();
    let d2 = sage.dream_cube(&DreamOptions::default()).unwrap();
    assert_eq!(d2["dream"], 2);
    assert_eq!(d2["bridges"]["set_hash"], d["bridges"]["set_hash"]);
    assert_eq!((d2["bridges"]["new"].as_u64(), d2["bridges"]["removed"].as_u64()), (Some(0), Some(0)));
    let sage = sage_with(None);
    let c2 = sage.search_cube(QUERY, &SearchOptions::default(), &CubeOptions::default()).unwrap();
    let strip = |v: serde_json::Value| {
        let mut v = v;
        v["elapsed_ms"] = serde_json::json!(0);
        for f in ["cube_ms", "load_ms", "dreams"] {
            v["cube"][f] = serde_json::json!(0);
        }
        v
    };
    assert_eq!(strip(cube_search_json(&c1)), strip(cube_search_json(&c2)));
    // The dreams log has one line per dream; status reports it without opening cube.bin.
    let log = fs::read_to_string(home.join("cube.dreams.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 2);
    assert_eq!(sage.cube_status()["dreams"], 2);
}

#[test]
fn a_bridge_is_inserted_end_to_end_and_rank_one_never_changes() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let files = write_corpus(dir.path());
    let mut sage = sage_with(Some(bridge_rr()));
    sage.learn(&files, &hash_learn()).unwrap();
    let k3 = SearchOptions { limit: 3, lexical_only: false };
    let plain = sage.search(QUERY, &k3).unwrap();
    let texts: Vec<&str> = plain.hits.iter().map(|h| h.text.as_str()).collect();
    assert!(texts[0].contains("signed the annual budget") && texts[2].contains("booked through"), "{texts:?}");
    let d = sage.dream_cube(&DreamOptions::default()).unwrap();
    assert!(d["bridges"]["made"].as_u64().unwrap() >= 1, "{d}");
    let mut sage = sage_with(None);
    sage.reranker = OnceLock::from(Some(Arc::new(KeyRr) as Arc<dyn Reranker>));
    let c = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Bridge, gate: Gate::Registered, trace: true }).unwrap();
    assert_eq!(c.info["bridge"]["decision"], "inserted", "{}", c.info);
    assert_eq!(c.result.hits[0].chunk_id, plain.hits[0].chunk_id);
    assert_eq!(c.result.hits[1].chunk_id, plain.hits[1].chunk_id);
    assert!(c.result.hits[2].text.contains("Kestrel marathon"));
    assert_eq!(c.result.confidence, plain.confidence);
    assert_eq!(c.hit_info.iter().filter(|h| h.via.is_some()).count(), 1);
    let j = cube_search_json(&c);
    assert_eq!(j["hits"][2]["via"]["kind"], "bridge");
    assert_eq!(j["hits"][2]["via"]["partner"], plain.hits[0].chunk_id);
    assert!(j["hits"][0]["rerank_score"].is_number() && j["hits"][2]["rerank_score"].is_null());
    assert!(j["cube"]["bridge"]["fused"].is_array(), "--cube-trace adds the fused keys");
    // The tight gate needs r* ≥ ℓ_max + 1.5 = 2.0: 3.0 still passes.
    let t = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Bridge, gate: Gate::Tight, trace: false }).unwrap();
    assert_eq!(t.info["bridge"]["decision"], "inserted");
    // The NULL arm: a dream without bridges changes nothing.
    let d0 = sage.dream_cube(&DreamOptions { bridges: false, ..DreamOptions::default() }).unwrap();
    assert_eq!(d0["bridges"]["made"], 0);
    let n = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Bridge, ..CubeOptions::default() }).unwrap();
    assert_eq!(ids(&n.result), ids(&plain));
}

#[test]
fn corrections_reorder_a_returned_pair_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let ops = dir.path().join("ops.txt");
    fs::write(&ops, "The Kestrel gateway for the running club listens on port 8443 behind the north firewall proxy.\n").unwrap();
    let rr = || ScriptedRr(vec![("8443", 1.0), ("9443", 0.2)]);
    let mut sage = sage_with(Some(rr()));
    let (_, i) = sage.learn_cube(&[ops], &hash_learn(), Detector::V1).unwrap();
    assert_eq!(i.records, 0);
    std::thread::sleep(std::time::Duration::from_millis(1100)); // learned_at has 1 s resolution
    let mut sage = sage_with(Some(rr()));
    let (_, i) = sage.remember_cube("The Kestrel gateway for the running club now listens on port 9443 behind the north firewall proxy.", false, Detector::V1).unwrap();
    assert_eq!((i.new_records, i.confirmed), (1, 1), "{i:?}");
    let sage = sage_with(Some(rr()));
    let q = "Which port does the Kestrel gateway use?";
    let plain = sage.search(q, &SearchOptions::default()).unwrap();
    assert!(plain.hits[0].text.contains("8443"));
    let c = sage.search_cube(q, &SearchOptions::default(), &CubeOptions { arm: Arm::Corr, ..CubeOptions::default() }).unwrap();
    assert!(c.result.hits[0].text.contains("9443") && c.result.hits[1].text.contains("8443"), "{}", c.info);
    assert_eq!(c.hit_info[1].superseded_by, Some(c.result.hits[0].chunk_id));
    let mut a = ids(&c.result);
    let mut b = ids(&plain);
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b, "nothing deleted or inserted");
    let j = cube_search_json(&c);
    assert_eq!(j["hits"][1]["superseded_by"], c.result.hits[0].chunk_id);
    assert_eq!(j["cube"]["corrections"]["applied"].as_array().unwrap().len(), 1);
    // The bridge arm doesn't read supersession records.
    let b = sage.search_cube(q, &SearchOptions::default(), &CubeOptions { arm: Arm::Bridge, ..CubeOptions::default() }).unwrap();
    assert_eq!(ids(&b.result), ids(&plain));
}

#[test]
fn empty_homes_and_damaged_cube_files() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let sage = sage_with(None);
    let d = sage.dream_cube(&DreamOptions::default()).unwrap();
    assert!(d["dream"].is_null(), "nothing learned: nothing to do, not an error");
    let r = sage.search_cube("anything", &SearchOptions::default(), &CubeOptions::default()).unwrap();
    assert!(r.result.hits.is_empty());
    let files = write_corpus(dir.path());
    let mut sage = sage_with(None);
    sage.learn(&files[..3], &hash_learn()).unwrap();
    fs::write(home.join("cube.bin"), b"SAGECB garbage that is long enough to be read").unwrap();
    let sage = sage_with(None);
    let e = sage.search_cube("compost", &SearchOptions::default(), &CubeOptions::default()).expect_err("damaged cube.bin");
    assert!(e.to_string().contains("cube"), "{e}");
    assert!(sage.dream_cube(&DreamOptions::default()).is_err(), "a damaged cube.bin is an error, never silently replaced");
    // Plain search never opens it (I10).
    assert!(!sage.search("compost", &SearchOptions::default()).unwrap().hits.is_empty());
}

// ── A5 (§20) ────────────────────────────────────────────────────────────────────────────────

/// The key holds both halves: score it `key`; anything else as `bridge_rr`.
struct KeyAt(f32);

impl Reranker for KeyAt {
    fn id(&self) -> &str {
        embed::DEFAULT_RERANKER
    }
    fn score(&self, q: &str, ps: &[&str]) -> Result<Vec<f32>, EmbedError> {
        let base = bridge_rr();
        Ok(ps
            .iter()
            .map(|p| if p.contains("marathon") && p.contains("Larkspur") { self.0 } else { base.score(q, &[p]).unwrap()[0] })
            .collect())
    }
}

#[test]
fn the_a5_gate_inserts_a_key_that_beats_the_hit_it_displaces_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let files = write_corpus(dir.path());
    let mut sage = sage_with(Some(bridge_rr()));
    sage.learn(&files, &hash_learn()).unwrap();
    let k3 = SearchOptions { limit: 3, lexical_only: false };
    let plain = sage.search(QUERY, &k3).unwrap();
    sage.dream_cube(&DreamOptions::default()).unwrap();
    let mut sage = sage_with(None);
    // r = 0.2: under A3's gate 0.2 < ℓ_max (0.5) + 0.5; under GB5′ the insertion removes the
    // travel chunk (−1.0), and 0.2 ≥ −1.0 + 0.5.
    sage.reranker = OnceLock::from(Some(Arc::new(KeyAt(0.2)) as Arc<dyn Reranker>));
    let a3 = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Bridge, gate: Gate::Registered, trace: false }).unwrap();
    assert_eq!(a3.info["bridge"]["decision"], "below_margin", "{}", a3.info);
    assert_eq!(ids(&a3.result), ids(&plain));
    let a5 = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Bridge, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(a5.info["bridge"]["decision"], "inserted", "{}", a5.info);
    assert_eq!(a5.info["gate"], "a5");
    assert_eq!(a5.info["bridge"]["judged"], a3.info["bridge"]["judged"], "same keys, same r (K14 c)");
    assert_eq!(a5.result.hits[0].chunk_id, plain.hits[0].chunk_id, "rank 1 never changes");
    assert!(a5.result.hits[2].text.contains("Kestrel marathon"));
    assert!(plain.hits[2].text.contains("booked through"), "the displaced hit is the travel chunk");
    assert_eq!(a5.result.confidence, plain.confidence);
    let j = cube_search_json(&a5);
    assert_eq!(j["cube"]["bridge"]["key_rank"], 1);
    assert!(j["cube"]["bridge"]["tried"].is_array());
    assert_ne!(j["cube"]["params_hash"], cube_search_json(&a3)["cube"]["params_hash"]);
    // a5-tight: 0.2 clears the 0.0 floor but not −1.0 + 1.5.
    let t = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Bridge, gate: Gate::A5Tight, trace: false }).unwrap();
    assert_eq!(t.info["bridge"]["decision"], "below_margin");
    assert_eq!(ids(&t.result), ids(&plain));
}

#[test]
fn detector_v2_end_to_end_learn_remember_search_and_review() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let ops = dir.path().join("ops.txt");
    fs::write(&ops, "The Kestrel gateway for the running club listens on port 8443 behind the north firewall proxy.\n").unwrap();
    let rr = || ScriptedRr(vec![("8443", 1.0), ("9443", 0.2)]);
    let mut sage = sage_with(Some(rr()));
    let (_, i) = sage.learn_cube(&[ops], &hash_learn(), Detector::V2).unwrap();
    assert_eq!((i.records, i.detector), (0, 2));
    std::thread::sleep(std::time::Duration::from_millis(1100)); // learned_at has 1 s resolution
    let mut sage = sage_with(Some(rr()));
    let (_, i) = sage
        .remember_cube("The Kestrel gateway for the running club now listens on port 9443 behind the north firewall proxy.", false, Detector::V2)
        .unwrap();
    assert_eq!((i.new_records, i.confirmed, i.detector), (1, 1, 2), "{i:?}");
    let sage = sage_with(Some(rr()));
    let q = "Which port does the Kestrel gateway use?";
    let plain = sage.search(q, &SearchOptions::default()).unwrap();
    let c = sage.search_cube(q, &SearchOptions::default(), &CubeOptions { arm: Arm::Corr, ..CubeOptions::default() }).unwrap();
    assert!(c.result.hits[0].text.contains("9443") && c.result.hits[1].text.contains("8443"), "{}", c.info);
    assert_eq!(c.info["detector"], 2);
    let mut a = ids(&c.result);
    let mut b = ids(&plain);
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b, "nothing deleted or inserted");
    // The record, as `sage cube review --json` lists it.
    let r = sage.cube_review(true).unwrap();
    assert_eq!((r["confirmed"].as_u64(), r["index"]["detector"].as_u64()), (Some(1), Some(2)), "{r}");
    let rec = &r["records"][0];
    assert_eq!((rec["detector"].as_u64(), rec["vtype"].as_str(), rec["cue_pos"].as_str()), (Some(2), Some("port"), Some("sentence")), "{rec}");
    assert!(rec["cosine"].as_f64().unwrap() >= 0.75, "{rec}");
    assert!(rec["new_sentence"].as_str().unwrap().contains("9443") && rec["old_sentence"].as_str().unwrap().contains("8443"));
    assert_eq!(rec["new_source"].as_str().map(|s| s.starts_with("note:")), Some(true));
    // forget --cube keeps the recorded detector.
    let mut sage = sage_with(None);
    let (_, i) = sage.forget_cube(rec["new_source"].as_str().unwrap()).unwrap();
    assert_eq!((i.detector, i.records), (2, 0));
}

// ── A7 (docs/research/amendment-A7-llm-dream.md) through a loopback mock of Ollama ─────────

const A7_STATEMENT: &str = "Hugo Brannigan, the finance director of Larkspur, is training hard for the Kestrel marathon.";

/// A mock Ollama: `qwen2.5:7b` on the "GPU"; the dream gets a statement for the budget/news pair,
/// NONE otherwise, YES to every verification; LLMQ gets `llmq` (`"500"`: an HTTP error); answers
/// get a cited sentence.
fn ollama_a7(llmq: &'static str) -> crate::inference::openai_compat::mock_server::MockServer {
    use crate::cube::infer::{DREAM_SYSTEM, LLMQ_SYSTEM};
    use crate::inference::openai_compat::mock_server::{MockServer, Reply};
    MockServer::start(move |req| match req.path.as_str() {
        "/api/tags" => Reply::json(200, r#"{"models":[{"name":"qwen2.5:7b","size":4683087332,"digest":"845dbda0ea48"}]}"#),
        "/api/show" => Reply::json(200, r#"{"capabilities":["completion"]}"#),
        "/api/ps" => Reply::json(200, r#"{"models":[{"name":"qwen2.5:7b","model":"qwen2.5:7b","size":10,"size_vram":10}]}"#),
        "/api/chat" => {
            let b = req.json();
            let system = b["messages"][0]["content"].as_str().unwrap_or("").to_string();
            let user = b["messages"][1]["content"].as_str().unwrap_or("").to_string();
            let text = if system == DREAM_SYSTEM {
                if user.contains("\n\nStatement: ") {
                    "YES".to_string()
                } else if user.contains("signed the annual budget") && user.contains("Kestrel marathon") {
                    format!("STATEMENT: {A7_STATEMENT}")
                } else {
                    "NONE".to_string()
                }
            } else if system == LLMQ_SYSTEM {
                llmq.to_string()
            } else {
                "He is training for the Kestrel marathon [3].".to_string()
            };
            if text == "500" {
                return Reply::json(500, r#"{"error":"model runner has unexpectedly stopped"}"#);
            }
            let body = serde_json::json!({"message": {"role": "assistant", "content": text}, "done": true, "prompt_eval_count": 50, "eval_count": 5});
            Reply::json(200, &body.to_string())
        }
        _ => Reply::json(404, "{}"),
    })
}

/// The A7 `[llm]` (temperature 0, seed 20261201) at `url`, corrections off.
fn sage_a7(url: &str, rr: Arc<dyn Reranker>) -> Sage {
    let llm = config::LlmConfig {
        provider: config::LlmProvider::Ollama,
        base_url: Some(url.into()),
        model: Some("qwen2.5:7b".into()),
        temperature: 0.0,
        seed: Some(20261201),
        ..config::LlmConfig::default()
    };
    let cfg = SageConfig { llm, memory: config::MemoryConfig { corrections: false }, ..SageConfig::default() };
    let mut s = Sage::open().unwrap().with_config(cfg);
    s.reranker = OnceLock::from(Some(rr));
    s
}

fn chats(server: &crate::inference::openai_compat::mock_server::MockServer) -> Vec<serde_json::Value> {
    server.requests().into_iter().filter(|r| r.path == "/api/chat").map(|r| r.json()).collect()
}

/// The statement (it holds "marathon" and "Larkspur") at 3.0; with a question about the marathon,
/// a marathon passage at 1.0; anything else as `bridge_rr`.
struct A7Rr;

impl Reranker for A7Rr {
    fn id(&self) -> &str {
        embed::DEFAULT_RERANKER
    }
    fn score(&self, q: &str, ps: &[&str]) -> Result<Vec<f32>, EmbedError> {
        let base = bridge_rr();
        Ok(ps
            .iter()
            .map(|p| {
                if p.contains("marathon") && p.contains("Larkspur") {
                    3.0
                } else if q.contains("marathon") && p.contains("marathon") {
                    1.0
                } else {
                    base.score(q, &[p]).unwrap()[0]
                }
            })
            .collect())
    }
}

#[test]
fn a7_end_to_end_dream_search_ask_llmq_and_both_against_a_mock_ollama() {
    use crate::cube::infer::{DREAM_SYSTEM, LLMQ_SYSTEM};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let files = write_corpus(dir.path());
    let server = ollama_a7("QUERY: Hugo Kestrel marathon");
    let mut sage = sage_a7(&server.url, Arc::new(A7Rr));
    sage.learn(&files, &hash_learn()).unwrap();
    let queries = [QUERY, "compost frost", "Who signed the budget?", "Kestrel marathon"];
    let before: Vec<_> = queries.iter().map(|q| plain_json(&sage, q, 5)).collect();
    let kb = fs::read(home.join("knowledge.bin")).unwrap();
    let k3 = SearchOptions { limit: 3, lexical_only: false };
    let plain = sage.search(QUERY, &k3).unwrap();
    // The dreamless infer arm is the plain list (DREAM-LLM's "before" phase = A0).
    let c0 = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Infer, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(ids(&c0.result), ids(&plain));
    assert_eq!(c0.info["inference"]["decision"], "none_eligible");

    // The dream: every request carries the seed, temperature 0 and its num_predict.
    let opts = DreamOptions { bridges: false, llm: true, infer: true, ..DreamOptions::default() };
    let d = sage.dream_cube(&opts).unwrap();
    let inf = &d["inference"];
    assert_eq!(inf["memories"]["total"], 1, "{inf}");
    assert_eq!((inf["model"].as_str(), inf["model_digest"].as_str()), (Some("qwen2.5:7b"), Some("845dbda0ea48")));
    assert_eq!(inf["device"]["first_call"]["device"], "gpu");
    assert_eq!(inf["tokens"]["prompt"].as_u64(), Some(50 * inf["calls"]["total"].as_u64().unwrap()));
    let dream_chats = chats(&server);
    assert_eq!(dream_chats.len() as u64, inf["calls"]["total"].as_u64().unwrap());
    for c in &dream_chats {
        assert_eq!(c["messages"][0]["content"], DREAM_SYSTEM);
        assert_eq!((c["options"]["seed"].as_u64(), c["options"]["temperature"].as_f64()), (Some(20261201), Some(0.0)), "{c}");
        assert!([120, 4].contains(&c["options"]["num_predict"].as_u64().unwrap()));
        assert_eq!(c["stream"], false);
    }
    assert_eq!(fs::read(home.join("knowledge.bin")).unwrap(), kb, "knowledge.bin is byte-identical");
    let sage = sage_a7(&server.url, Arc::new(A7Rr));
    let after: Vec<_> = queries.iter().map(|q| plain_json(&sage, q, 5)).collect();
    assert_eq!(before, after, "plain output is unchanged after the dream");
    let listing = sage.cube_inferences(true).unwrap();
    let m = &listing["inferences"][0];
    assert_eq!((m["statement"].as_str(), m["route"].as_str(), m["group"].as_str()), (Some(A7_STATEMENT), Some("concept"), Some("Hugo Brannigan")));
    assert!(m["a_passage"].as_str().unwrap().starts_with("Board minutes › Budget\n"), "{m}");
    // A second dream: no LLM call.
    let n = chats(&server).len();
    let d2 = sage.dream_cube(&opts).unwrap();
    assert_eq!((d2["inference"]["calls"]["total"].as_u64(), chats(&server).len()), (Some(0), n));
    assert_eq!(d2["inference"]["memories"]["set_hash"], inf["memories"]["set_hash"]);

    // Search: the memory inserts the news chunk; rank 1 and confidence hold.
    let c = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Infer, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(c.info["inference"]["decision"], "inserted", "{}", c.info);
    assert_eq!(c.result.hits[0].chunk_id, plain.hits[0].chunk_id);
    assert!(c.result.hits[2].text.contains("Kestrel marathon"));
    assert_eq!(c.result.confidence, plain.confidence);
    let j = cube_search_json(&c);
    assert_eq!((j["hits"][2]["via"]["kind"].as_str(), j["hits"][2]["via"]["statement"].as_str()), (Some("inference"), Some(A7_STATEMENT)));
    assert_eq!(j["cube"]["inferences"], 1);
    assert_eq!(j["cube"]["params_hash"], cube_search_json(&c0)["cube"]["params_hash"]);
    assert_ne!(j["cube"]["params_hash"], format!("{:016x}", crate::cube::params_hash(Gate::A5, Detector::V1)), "A7's arms add their parameters");

    // Ask: the note goes into the answer prompt, with the sources' numbers.
    let n = chats(&server).len();
    let ask = AskOptions { no_llm: false, top_k: 3, lexical_only: false, record_access: false };
    let (a, r) = sage.ask_cube(QUERY, &ask, &CubeOptions { arm: Arm::Infer, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(r.info["inference"]["note"], "added", "{}", r.info);
    assert!(a.text.contains("Kestrel marathon"));
    let answer_chat = &chats(&server)[n];
    let user = answer_chat["messages"][1]["content"].as_str().unwrap();
    assert!(
        user.contains(&format!("\n\nSAGE inferred while dreaming (from [1] and [3]): {A7_STATEMENT}\nThis is SAGE's own inference from sources [1] and [3], not a source; if you use it, cite [1] and [3].\n\nQuestion: ")),
        "{user}"
    );
    assert_eq!((answer_chat["options"]["seed"].as_u64(), answer_chat["options"]["num_predict"].as_u64()), (Some(20261201), Some(400)));

    // LLMQ: one follow-up query, its new hit inserted; the dream's memories aren't read.
    let n = chats(&server).len();
    let l = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Llmq, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(l.info["llmq"]["decision"], "inserted", "{}", l.info);
    assert_eq!(l.info["llmq"]["q2"], "Hugo Kestrel marathon");
    assert!(l.info.get("inference").is_none());
    let lj = cube_search_json(&l);
    assert_eq!((lj["hits"][2]["via"]["kind"].as_str(), lj["hits"][2]["via"]["query"].as_str()), (Some("llmq"), Some("Hugo Kestrel marathon")));
    assert_eq!(l.result.hits[0].chunk_id, plain.hits[0].chunk_id);
    let q = &chats(&server)[n];
    assert_eq!((q["messages"][0]["content"].as_str(), q["options"]["num_predict"].as_u64()), (Some(LLMQ_SYSTEM), Some(48)));
    assert!(q["messages"][1]["content"].as_str().unwrap().starts_with(&format!("Question: {QUERY}\n\nThe search found these passages:\n\n[1] Board minutes › Budget\n")));

    // BOTH: the memory acts, so LLMQ makes no call.
    let n = chats(&server).len();
    let b = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::InferLlmq, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!((b.info["inference"]["decision"].as_str(), b.info["llmq"]["decision"].as_str()), (Some("inserted"), Some("skipped")));
    assert_eq!(chats(&server).len(), n);

    // An LLM error in LLMQ leaves the plain list.
    let failing = ollama_a7("500");
    let sage = sage_a7(&failing.url, Arc::new(A7Rr));
    let e = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Llmq, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(e.info["llmq"]["decision"], "llm_error", "{}", e.info);
    assert_eq!(ids(&e.result), ids(&plain));
}

#[test]
fn a7_null_dream_stores_nothing_and_infer_needs_llm_and_an_llm() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let files = write_corpus(dir.path());
    let server = ollama_a7("NONE");
    let mut sage = sage_a7(&server.url, Arc::new(A7Rr));
    sage.learn(&files, &hash_learn()).unwrap();
    let k3 = SearchOptions { limit: 3, lexical_only: false };
    let plain = sage.search(QUERY, &k3).unwrap();
    let d = sage.dream_cube(&DreamOptions { bridges: false, llm: true, infer: true, infer_store: false, ..DreamOptions::default() }).unwrap();
    assert_eq!((d["inference"]["stored"].as_bool(), d["inference"]["memories"]["kept"].as_u64()), (Some(false), Some(1)));
    let c = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Infer, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(c.info["inference"]["decision"], "none_eligible");
    assert_eq!(ids(&c.result), ids(&plain), "NULL: every retrieval delta is 0");
    assert_eq!(sage.cube_inferences(false).unwrap()["inferences"].as_array().unwrap().len(), 0);
    let e = sage.dream_cube(&DreamOptions { infer: true, llm: false, ..DreamOptions::default() }).unwrap_err();
    assert!(e.to_string().contains("--infer needs --llm"), "{e}");
    let none = Sage::open().unwrap().with_config(SageConfig { llm: config::LlmConfig::none(), ..SageConfig::default() });
    let e = none.dream_cube(&DreamOptions { infer: true, llm: true, ..DreamOptions::default() }).unwrap_err();
    assert!(e.to_string().contains("--infer needs an LLM"), "{e}");
}

// ── A9 (docs/research/amendment-A9-llm-dream-v2.md): a prompt set through a mock Ollama ────

/// A mock Ollama with a thinking model (`qwen3:14b`): the dream's generation gets a statement for
/// the budget/news pair (JSON, as the set's schema asks), "no" otherwise; every verification
/// "yes"; LLMQ a follow-up query. Calls are told apart by their system message.
fn ollama_a9(set: &crate::cube::prompts::PromptSet) -> crate::inference::openai_compat::mock_server::MockServer {
    use crate::inference::openai_compat::mock_server::{MockServer, Reply};
    let (gen, ver) = (set.generation.system.clone(), set.verification.system.clone());
    MockServer::start(move |req| match req.path.as_str() {
        "/api/tags" => Reply::json(200, r#"{"models":[{"name":"qwen3:14b","size":9276198565,"digest":"bdbd181c33f2"}]}"#),
        "/api/show" => Reply::json(200, r#"{"capabilities":["completion","tools","thinking"]}"#),
        "/api/ps" => Reply::json(200, r#"{"models":[{"name":"qwen3:14b","model":"qwen3:14b","size":10,"size_vram":10}]}"#),
        "/api/chat" => {
            let b = req.json();
            let system = b["messages"][0]["content"].as_str().unwrap_or("").to_string();
            let n = b["messages"].as_array().map_or(0, |m| m.len());
            let user = b["messages"][n - 1]["content"].as_str().unwrap_or("").to_string();
            let text = if system == gen {
                if user.contains("signed the annual budget") && user.contains("Kestrel marathon") {
                    serde_json::json!({"mention_a": "Hugo", "mention_b": "Hugo Brannigan", "same": "yes", "statement": A7_STATEMENT}).to_string()
                } else {
                    r#"{"mention_a":"","mention_b":"","same":"no","statement":""}"#.to_string()
                }
            } else if system == ver {
                r#"{"supported":"yes"}"#.to_string()
            } else if user.starts_with("Search: ") {
                r#"{"entity":"Hugo","query":"Hugo Kestrel marathon"}"#.to_string()
            } else {
                "He is training for the Kestrel marathon [3].".to_string()
            };
            let body = serde_json::json!({"message": {"role": "assistant", "content": text}, "done": true, "prompt_eval_count": 50, "eval_count": 5});
            Reply::json(200, &body.to_string())
        }
        _ => Reply::json(404, "{}"),
    })
}

#[test]
fn a9_prompt_set_through_sage_sends_turns_format_and_think_false_and_names_the_set() {
    use crate::cube::prompts::PromptSet;
    let set = Arc::new(PromptSet::from_bytes(include_bytes!("../../../eval/research2/a9-prompts/a9-p1.json"), "a9-p1.json").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let _g = paths::HomeGuard::new(&home);
    let files = write_corpus(dir.path());
    let server = ollama_a9(&set);
    let llm = config::LlmConfig {
        provider: config::LlmProvider::Ollama,
        base_url: Some(server.url.clone()),
        model: Some("qwen3:14b".into()),
        temperature: 0.0,
        seed: Some(20261201),
        ..config::LlmConfig::default()
    };
    let cfg = SageConfig { llm, memory: config::MemoryConfig { corrections: false }, ..SageConfig::default() };
    let mut sage = Sage::open().unwrap().with_config(cfg.clone()).with_llm_prompts(Some(set.clone()));
    sage.reranker = OnceLock::from(Some(Arc::new(A7Rr) as Arc<dyn Reranker>));
    sage.learn(&files, &hash_learn()).unwrap();
    let kb = fs::read(home.join("knowledge.bin")).unwrap();
    let d = sage.dream_cube(&DreamOptions { bridges: false, llm: true, infer: true, ..DreamOptions::default() }).unwrap();
    let inf = &d["inference"];
    assert_eq!((inf["prompt_set"]["sha256"].as_str(), inf["prompts_sha256"].as_str()), (Some(set.sha256.as_str()), Some(set.sha256.as_str())));
    assert_eq!(inf["memories"]["total"], 1, "{inf}");
    assert_eq!(fs::read(home.join("knowledge.bin")).unwrap(), kb, "knowledge.bin is byte-identical");
    let dream_chats = chats(&server);
    assert_eq!(dream_chats.len() as u64, inf["calls"]["total"].as_u64().unwrap());
    for c in &dream_chats {
        assert_eq!(c["think"], false, "a thinking model gets think: false");
        let system = c["messages"][0]["content"].as_str().unwrap();
        let (k, turns) = if system == set.generation.system { (&set.generation, 8) } else { (&set.verification, 4) };
        assert_eq!(c["format"], serde_json::from_str::<serde_json::Value>(k.schema.get()).unwrap());
        assert_eq!(c["messages"].as_array().unwrap().len(), 2 + 2 * turns);
        assert_eq!(c["options"]["num_predict"].as_u64(), Some(k.num_predict as u64));
        assert_eq!((c["options"]["seed"].as_u64(), c["options"]["temperature"].as_f64()), (Some(20261201), Some(0.0)));
    }
    // The format's key order is kept in the bytes sent.
    let raw = server.requests().into_iter().find(|r| r.path == "/api/chat").unwrap().body;
    assert!(raw.contains(&format!(r#""think":false,"format":{}}}"#, set.generation.schema.get())), "{raw}");
    // Search: the memory inserts the news chunk; LLMQ with the set sends its schema and names it.
    let k3 = SearchOptions { limit: 3, lexical_only: false };
    let c = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Infer, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!(c.info["inference"]["decision"], "inserted", "{}", c.info);
    assert_eq!(c.info["prompt_set"]["sha256"], set.sha256);
    let n = chats(&server).len();
    let l = sage.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Llmq, gate: Gate::A5, trace: false }).unwrap();
    assert_eq!((l.info["llmq"]["q2"].as_str(), l.info["llmq"]["prompt_set"]["sha256"].as_str()), (Some("Hugo Kestrel marathon"), Some(set.sha256.as_str())), "{}", l.info);
    let q = &chats(&server)[n];
    assert_eq!(q["format"], serde_json::from_str::<serde_json::Value>(set.llmq.schema.get()).unwrap());
    assert_eq!(q["messages"].as_array().unwrap().len(), 2 + 2 * 4);
    assert!(q["messages"][9]["content"].as_str().unwrap().starts_with(&format!("Search: {QUERY}\n\nPassages found:\n\n[1] ")));
    // Without the set: A7's prompts, and another params_hash.
    let mut a7 = Sage::open().unwrap().with_config(cfg);
    a7.reranker = OnceLock::from(Some(Arc::new(A7Rr) as Arc<dyn Reranker>));
    let n = chats(&server).len();
    let l7 = a7.search_cube(QUERY, &k3, &CubeOptions { arm: Arm::Llmq, gate: Gate::A5, trace: false }).unwrap();
    assert_ne!(l7.info["params_hash"], l.info["params_hash"]);
    assert!(l7.info.get("prompt_set").is_none());
    let q7 = &chats(&server)[n];
    assert!(q7.get("format").is_none() && q7["messages"].as_array().unwrap().len() == 2);
    assert_eq!(q7["messages"][0]["content"], crate::cube::infer::LLMQ_SYSTEM);
    // A prompt set without --infer is refused.
    let e = sage.dream_cube(&DreamOptions { bridges: false, ..DreamOptions::default() }).unwrap_err();
    assert!(e.to_string().contains("needs --infer"), "{e}");
}
