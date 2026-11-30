//! End-to-end tests of the cube through `Sage` (hash:v1 embedder, a scripted reranker, a
//! `HomeGuard` sandbox): I1, I2, I4, CORR and a bridge insertion, the dream's determinism and
//! idempotence, and error handling for damaged cube files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::super::{search_json, LearnOptions, Sage, SearchOptions};
use super::{cube_search_json, Arm, CubeOptions, DreamOptions, Gate};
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
    let mut s = Sage::open().unwrap().with_config(SageConfig { llm: config::LlmConfig::none(), ..SageConfig::default() });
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
    let i = sage.cube_index_update().unwrap();
    assert!(i.concepts > 0 && i.chunks > 30, "{i:?}");
    let sage = sage_with(None);
    let d = sage.dream(&DreamOptions::default()).unwrap();
    assert_eq!(d["dream"], 1);
    assert_eq!(d["extractor"]["index_check"]["equal"], true);
    assert_eq!(fs::read(home.join("knowledge.bin")).unwrap(), kb, "I1: knowledge.bin is byte-identical");
    let sage = sage_with(None);
    let after: Vec<_> = queries.iter().map(|q| plain_json(&sage, q, 5)).collect();
    assert_eq!(before, after, "I2: plain output is the same with cube files and after a dream");
    // Idempotence: a second dream rebuilds the same bridge set, and --cube output is the same.
    let c1 = sage.search_cube(QUERY, &SearchOptions::default(), &CubeOptions::default()).unwrap();
    let d2 = sage.dream(&DreamOptions::default()).unwrap();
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
    let d = sage.dream(&DreamOptions::default()).unwrap();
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
    let d0 = sage.dream(&DreamOptions { bridges: false, ..DreamOptions::default() }).unwrap();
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
    let (_, i) = sage.learn_cube(&[ops], &hash_learn()).unwrap();
    assert_eq!(i.records, 0);
    std::thread::sleep(std::time::Duration::from_millis(1100)); // learned_at has 1 s resolution
    let mut sage = sage_with(Some(rr()));
    let (_, i) = sage.remember_cube("The Kestrel gateway for the running club now listens on port 9443 behind the north firewall proxy.", false).unwrap();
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
    let d = sage.dream(&DreamOptions::default()).unwrap();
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
    assert!(sage.dream(&DreamOptions::default()).is_err(), "a damaged cube.bin is an error, never silently replaced");
    // Plain search never opens it (I10).
    assert!(!sage.search("compost", &SearchOptions::default()).unwrap().hits.is_empty());
}
