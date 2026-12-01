//! Hermetic tests of amendment A7 (`docs/research/amendment-A7-llm-dream.md` §A7.13 step 2): a
//! scripted fake LLM, bag-of-words embeddings, scripted rerankers, temp dirs, and a loopback mock
//! of Ollama for the real client. No models, no network.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use serde_json::{json, Value};

use super::*;
use crate::cube::dream::{dream_with, load_cube, A7Dream};
use crate::cube::infer::{
    self, c3_ok, c4_ok, candidates, generation_prompt, parse_follow_up, parse_generation, parse_verification, render_passage,
    run_di, tokens_cased, truncate_chars, verification_prompt, DiInputs, FollowUp, Generated, Inference, InferenceMemory,
    PairCache, Route, Verdict, IFEM, IFLX, INFR, IPRS,
};
use crate::cube::llm::{sha256_hex, A7Llm, LlmReply, OllamaLlm};
use crate::cube::recall::{A7Inputs, Llmq};

// ── A fake LLM ──────────────────────────────────────────────────────────────────────────────

type ReplyFn = Box<dyn Fn(&str, &str, usize) -> Result<String, String>>;

/// Replies with `reply(system, user, num_predict)` and records every call.
struct FakeLlm {
    model: String,
    reply: ReplyFn,
    calls: RefCell<Vec<(String, String, usize)>>,
}

impl FakeLlm {
    fn new(model: &str, reply: impl Fn(&str, &str, usize) -> Result<String, String> + 'static) -> Self {
        FakeLlm { model: model.into(), reply: Box::new(reply), calls: RefCell::new(vec![]) }
    }
    fn calls(&self) -> Vec<(String, String, usize)> {
        self.calls.borrow().clone()
    }
}

impl A7Llm for FakeLlm {
    fn model(&self) -> String {
        self.model.clone()
    }
    fn model_digest(&self) -> Option<String> {
        Some("sha256:fake".into())
    }
    fn options(&self) -> Value {
        json!({"temperature": 0.0, "seed": 20261201, "num_ctx": 8192})
    }
    fn device(&self) -> Value {
        json!({"device": "gpu", "size": 1, "size_vram": 1})
    }
    fn call(&self, system: &str, user: &str, num_predict: usize) -> Result<LlmReply, String> {
        self.calls.borrow_mut().push((system.into(), user.into(), num_predict));
        let text = (self.reply)(system, user, num_predict)?;
        Ok(LlmReply {
            text,
            prompt_tokens: Some(100),
            generated_tokens: Some(10),
            ms: 1,
            request_sha256: sha256_hex(format!("{system}\0{user}\0{num_predict}").as_bytes()),
        })
    }
}

const STATEMENT: &str = "Quillon Marrable, a backend developer at Thornpike Software, coaches the junior squad.";

/// The dream's scripted LLM: a statement for the club/staff pair, NONE for every other pair, YES to
/// every verification.
fn dream_reply(system: &str, user: &str, np: usize) -> Result<String, String> {
    assert_eq!(system, infer::DREAM_SYSTEM);
    if user.contains("\n\nStatement: ") {
        assert_eq!(np, infer::NUM_PREDICT_VERIFY);
        return Ok("YES".into());
    }
    assert_eq!(np, infer::NUM_PREDICT_GEN);
    if user.contains("coaches the junior squad") && user.contains("Quillon Marrable") {
        Ok(format!("STATEMENT: {STATEMENT}"))
    } else {
        Ok("NONE".into())
    }
}

fn a7_corpus() -> Vec<(Document, u64)> {
    let mut v: Vec<(Document, u64)> = fillers(40).into_iter().map(|d| (d, 10)).collect();
    v.push((
        doc("/notes/club.md", "Rowing club", &[(&[][..], "On Saturday mornings Quillon coaches the junior squad at the boathouse.")]),
        20,
    ));
    v.push((doc("/docs/staff.md", "Staff list", &[(&[][..], "The backend developer Quillon Marrable works at Thornpike Software.")]), 30));
    v.push((doc("/docs/office.md", "Office", &[(&[][..], "The office of Thornpike Software is above the bakery on Fennel Street.")]), 40));
    v
}

fn a7_opts() -> DreamOptions {
    DreamOptions { bridges: false, llm: true, infer: true, ..DreamOptions::default() }
}

fn a7_sections(home: &std::path::Path) -> HashMap<[u8; 4], Vec<u8>> {
    let f = format::read_file::<dream::CubeHeader>(&home.join(CUBE_FILE), CUBE_MAGIC).unwrap().unwrap();
    f.sections.into_iter().filter(|(t, _)| [INFR, IFEM, IFLX, IPRS].contains(t)).collect()
}

fn dream_a7(home: &std::path::Path, store: &KnowledgeStore, emb: &BowEmbedder, llm: &dyn A7Llm, opts: &DreamOptions) -> Value {
    dream_with(home, store, emb, None, Some(A7Dream { llm, reranker: None, prompts: None }), opts).unwrap()
}

// ── Prompts ─────────────────────────────────────────────────────────────────────────────────

/// Every fenced code block of a Markdown text, dedented by its fence's indentation.
fn code_blocks(md: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur: Option<(usize, Vec<String>)> = None;
    for line in md.lines() {
        let indent = line.len() - line.trim_start().len();
        let fence = line.trim_start().starts_with("```");
        match (&mut cur, fence) {
            (None, true) => cur = Some((indent, vec![])),
            (Some((ind, lines)), true) if indent == *ind => {
                out.push(lines.join("\n"));
                cur = None;
            }
            (Some((ind, lines)), _) => lines.push(line.get(*ind..).unwrap_or("").to_string()),
            (None, false) => {}
        }
    }
    out
}

#[test]
fn the_prompts_and_the_note_are_verbatim_from_the_amendment() {
    let blocks = code_blocks(include_str!("../../../docs/research/amendment-A7-llm-dream.md"));
    for (name, p) in [
        ("dream system", infer::DREAM_SYSTEM),
        ("generation", infer::GEN_TEMPLATE),
        ("verification", infer::VERIFY_TEMPLATE),
        ("llmq system", infer::LLMQ_SYSTEM),
        ("llmq user", infer::LLMQ_TEMPLATE),
    ] {
        assert!(blocks.iter().any(|b| b == p), "the {name} prompt is not verbatim in the amendment");
    }
    let note = crate::answer::inference_note_lines(1, 2, "{statement}").join("\n").replace("[1]", "[a]").replace("[2]", "[b]");
    assert!(blocks.contains(&note), "{note}");
    // Placeholders are filled once each, and passage text is never rescanned.
    let g = generation_prompt("text with {B} inside", "second");
    assert!(g.starts_with("Passage A:\ntext with {B} inside\n\nPassage B:\nsecond\n\nDo passages A and B"), "{g}");
    let v = verification_prompt("a", "b", "S {A}");
    assert!(v.contains("\n\nStatement: S {A}\n\nIs the statement supported"), "{v}");
    assert!(infer::llmq_prompt("  Who?  ", "[1] T\nbody").starts_with("Question: Who?\n\nThe search found these passages:\n\n[1] T\nbody\n\nIf the"));
}

// ── C1, C3, C4, V, LLMQ parsing ─────────────────────────────────────────────────────────────

#[test]
fn c1_parses_none_statement_and_unparsed_replies() {
    let st = |s: &str| Generated::Statement(s.into());
    assert_eq!(parse_generation("NONE"), Generated::None);
    assert_eq!(parse_generation("  none.\n"), Generated::None);
    assert_eq!(parse_generation("\n\nNone\nSTATEMENT: a b c d"), Generated::None, "the first non-empty line decides");
    assert_eq!(parse_generation("STATEMENT: The red kettle sits on the stove."), st("The red kettle sits on the stove."));
    assert_eq!(parse_generation("Sure.\n  statement: \"The red kettle sits on the stove.\"  "), st("The red kettle sits on the stove."));
    assert_eq!(parse_generation("STATEMENT: “The red kettle sits here.”"), st("The red kettle sits here."));
    assert_eq!(parse_generation("STATEMENT: Too few words"), Generated::Unparsed, "3 words");
    assert_eq!(parse_generation("STATEMENT: one two three four"), st("one two three four"), "4 words");
    let sixty = vec!["w"; 60].join(" ");
    assert_eq!(parse_generation(&format!("STATEMENT: {sixty}")), st(&sixty));
    assert_eq!(parse_generation(&format!("STATEMENT: {sixty} w")), Generated::Unparsed, "61 words");
    assert_eq!(parse_generation("The kettle is red and sits on the stove."), Generated::Unparsed, "no STATEMENT line");
    assert_eq!(parse_generation("NONE OF THESE"), Generated::Unparsed);
    assert_eq!(parse_generation(""), Generated::Unparsed);
    let long = format!("STATEMENT: {}", vec!["Pneumonoultramicroscopicsilicovolcanoconiosis"; 14].join(" "));
    assert_eq!(parse_generation(&long), Generated::Unparsed, "over INFR's 600 bytes");
}

#[test]
fn the_verification_parse_reads_the_first_alphabetic_run() {
    assert_eq!(parse_verification("YES"), Verdict::Yes);
    assert_eq!(parse_verification(" yes."), Verdict::Yes);
    assert_eq!(parse_verification("**Yes**, supported"), Verdict::Yes);
    assert_eq!(parse_verification("No"), Verdict::No);
    assert_eq!(parse_verification("NOPE"), Verdict::Unparsed);
    assert_eq!(parse_verification("Maybe"), Verdict::Unparsed);
    assert_eq!(parse_verification("1. YES"), Verdict::Yes);
    assert_eq!(parse_verification(""), Verdict::Unparsed);
}

#[test]
fn c3_rejects_new_names_and_values_and_c4_needs_a_term_from_each_side() {
    let a = "Garden club › Rota\nOn Mondays Ottoline waters the greenhouse at 7 am.";
    let b = "Ottoline Feverfew teaches chemistry at the Brackwater school.";
    assert!(c3_ok("Ottoline Feverfew, who teaches chemistry, waters the greenhouse at 7 am.", a, b));
    assert!(c3_ok("Every name is known: Garden club, Rota and Brackwater.", a, b), "title and heading tokens count");
    assert!(!c3_ok("Ottoline Feverfew waters the greenhouse at 8 am.", a, b), "a new value");
    assert!(!c3_ok("Ottoline Feverfew waters the greenhouse in Pellingham.", a, b), "a new name");
    assert!(c3_ok("Watering happens at 7 am at the greenhouse and school.", a, b), "the first token may be capitalised");
    assert!(c3_ok("Ottoline Féverfew teaches chemistry.", a, b), "accents are stripped");
    assert!(c3_ok("The 1,320 pots and Ottoline.", "1320 pots", "Ottoline"), "thousands separators are dropped");
    assert!(c3_ok("Ottoline is a teacher at a school.", a, b), "a one-letter capital is not a name");
    // C4: one content term from A only and one from B only.
    assert!(c4_ok("Ottoline Feverfew teaches chemistry and waters the greenhouse.", a, b));
    assert!(!c4_ok("Ottoline Feverfew teaches chemistry at the school.", a, b), "only B's terms (Ottoline is in both)");
    assert!(!c4_ok("Ottoline waters the greenhouse on Mondays.", a, b), "only A's terms");
}

#[test]
fn llmq_parses_a_query_none_or_unparsed() {
    let q = "Which race does the finance director run?";
    assert_eq!(parse_follow_up("NONE", q), FollowUp::None);
    assert_eq!(parse_follow_up("none.", q), FollowUp::None);
    assert_eq!(parse_follow_up("QUERY: Hugo marathon", q), FollowUp::Query("Hugo marathon".into()));
    assert_eq!(parse_follow_up("Here it is\nquery: \"Hugo Brannigan race\"", q), FollowUp::Query("Hugo Brannigan race".into()));
    assert_eq!(parse_follow_up("QUERY: which race does the finance director run", q), FollowUp::Unparsed, "the same query normalised");
    assert_eq!(parse_follow_up("QUERY: ", q), FollowUp::Unparsed, "no words");
    assert_eq!(parse_follow_up(&format!("QUERY: {}", vec!["w"; 21].join(" ")), q), FollowUp::Unparsed, "21 words");
    assert_eq!(parse_follow_up("Try searching for Hugo.", q), FollowUp::Unparsed);
}

#[test]
fn tokens_and_passages_follow_the_harness_and_the_answer_prompt() {
    assert_eq!(tokens_cased("Café-Noir, 1,250 Ⅻ ﬁne"), vec!["Cafe", "Noir", "1250", "XII", "fine"]);
    assert_eq!(infer::norm("  Who IS Hugo?? "), "who is hugo");
    let s = "word ".repeat(400);
    let t = truncate_chars(&s, infer::PASSAGE_CHARS);
    assert!(t.chars().count() <= infer::PASSAGE_CHARS && t.ends_with('…') && !t.contains("wor…"), "cut at a word end");
    let emb = BowEmbedder::new(64);
    let store = store_at(&emb, &[(doc("/x.md", "Title X", &[(&["Part", " "][..], "  Body text here.  ")]), 1)]);
    assert_eq!(render_passage(&store, store.chunks()[0].id).unwrap(), "Title X › Part\nBody text here.");
    assert_eq!(render_passage(&store, 999_999), None);
}

// ── Candidates ──────────────────────────────────────────────────────────────────────────────

#[test]
fn candidates_take_concept_pairs_by_group_idf_and_cosine_capped_at_12_then_dense_pairs() {
    let emb = BowEmbedder::new(512);
    let mut docs: Vec<(Document, u64)> = fillers(64).into_iter().map(|d| (d, 10)).collect();
    let things = ["kayak", "lantern", "compass", "teapot", "ladder", "violin"];
    for (i, t) in things.iter().enumerate() {
        docs.push((
            doc(&format!("/notes/z{i}.md"), &format!("Log {i}"), &[(&[][..], &format!("Yesterday the mechanic Zephyrine Ostrava fixed the {t} for us."))]),
            20 + i as u64,
        ));
    }
    docs.push((doc("/notes/b1.md", "Ferry", &[(&[][..], "The ferry captain Brumley Okonkwo sails at dawn.")]), 40));
    docs.push((doc("/notes/b2.md", "Pier", &[(&[][..], "Our pier is painted by Brumley Okonkwo every spring.")]), 41));
    let store = store_at(&emb, &docs);
    let idx = ConceptIndex::build(&store);
    let c = candidates(&store, &idx);
    let src = |id: u64| store.chunk(id).unwrap().source.clone();
    // Every pair: a < b, different sources, read once.
    let mut seen = HashSet::new();
    for p in &c.pairs {
        assert!(p.a < p.b && src(p.a) != src(p.b), "{p:?}");
        assert!(seen.insert((p.a, p.b)), "a pair is read once: {p:?}");
    }
    assert_eq!(c.pairs.len(), c.concept + c.dense);
    // Concept pairs first, then dense pairs by cosine.
    let first_dense = c.pairs.iter().position(|p| p.route == Route::Dense).unwrap_or(c.pairs.len());
    assert_eq!(first_dense, c.concept);
    assert!(c.pairs[first_dense..].iter().all(|p| p.route == Route::Dense && p.group.is_none()));
    assert!(c.pairs[first_dense..].windows(2).all(|w| w[0].cos >= w[1].cos));
    let q90 = c.q90.unwrap();
    assert!(c.pairs[first_dense..].iter().all(|p| p.cos >= q90));
    // The six-source group: 15 cross-source pairs, the best 12 by cosine; the two-source group
    // (higher IDF) comes first.
    let z: Vec<usize> = (0..c.concept).filter(|&i| c.pairs[i].group_display.as_deref() == Some("Zephyrine Ostrava")).collect();
    let b: Vec<usize> = (0..c.concept).filter(|&i| c.pairs[i].group_display.as_deref() == Some("Brumley Okonkwo")).collect();
    assert_eq!((z.len(), b.len()), (12, 1), "{:?}", c.pairs.iter().map(|p| &p.group_display).collect::<Vec<_>>());
    assert!(c.capped_per_group >= 3);
    assert!(b[0] < z[0], "groups in decreasing IDF");
    assert!(z.windows(2).all(|w| w[1] == w[0] + 1), "a group's pairs are contiguous");
    assert!(z.windows(2).all(|w| c.pairs[w[0]].cos >= c.pairs[w[1]].cos), "by cosine within a group");
    // Deterministic.
    let again = candidates(&store, &ConceptIndex::build(&store));
    assert_eq!(again.pairs, c.pairs);
}

// ── DI: budget, cache, determinism, storage ─────────────────────────────────────────────────

#[test]
fn the_budget_binds_and_the_next_dream_continues_down_the_same_list() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &a7_corpus());
    let idx = ConceptIndex::build(&store);
    let total = candidates(&store, &idx).pairs.len();
    assert!(total > 8, "{total}");
    let llm = FakeLlm::new("m", |_, _, _| Ok("NONE".into()));
    let di = |prev: Option<&PairCache>, budget: usize| {
        run_di(&DiInputs {
            store: &store,
            idx: &idx,
            embedder: &emb,
            reranker: None,
            llm: &llm,
            prev_memory: None,
            prev_cache: prev,
            base_hash: 1,
            store_memories: true,
            budget,
            prompts: None,
        })
        .unwrap()
    };
    let d1 = di(None, 3);
    let g = &d1.digest;
    assert_eq!((g["calls"]["generate"].as_u64(), g["calls"]["verify"].as_u64()), (Some(3), Some(0)));
    assert_eq!(g["budget"]["pairs_left"].as_u64(), Some(total as u64 - 3));
    assert_eq!(g["budget"]["bound"], true);
    assert_eq!(g["outcomes"]["none"], 3);
    assert_eq!(d1.cache.pairs.len(), 3);
    let d2 = di(Some(&d1.cache), 3);
    let g = &d2.digest;
    assert_eq!((g["calls"]["generate"].as_u64(), g["calls"]["cached_pairs"].as_u64()), (Some(3), Some(3)));
    assert_eq!(g["budget"]["pairs_left"].as_u64(), Some(total as u64 - 6));
    assert_eq!(&d2.cache.pairs[..3], &d1.cache.pairs[..], "the cached pairs come first, in list order");
    assert_eq!(llm.calls().len(), 6);
    // The six pairs read are the list's first six.
    let c = candidates(&store, &idx);
    let read: Vec<(u64, u64)> = d2.cache.pairs.iter().map(|p| (p.a, p.b)).collect();
    assert_eq!(read, c.pairs[..6].iter().map(|p| (p.a, p.b)).collect::<Vec<_>>());
    let d3 = di(Some(&d2.cache), infer::GEN_BUDGET);
    assert_eq!(d3.digest["budget"]["bound"], false);
    assert_eq!(d3.digest["calls"]["generate"].as_u64(), Some(total as u64 - 6));
}

#[test]
fn the_infer_dream_is_deterministic_idempotent_and_pointer_only() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &a7_corpus());
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (l1, l2) = (FakeLlm::new("qwen2.5:7b", dream_reply), FakeLlm::new("qwen2.5:7b", dream_reply));
    let g1 = dream_a7(d1.path(), &store, &emb, &l1, &a7_opts());
    let g2 = dream_a7(d2.path(), &store, &emb, &l2, &a7_opts());
    // Two dreams from one state send identical requests and write identical sections.
    assert!(!l1.calls().is_empty());
    assert_eq!(l1.calls(), l2.calls(), "identical request bytes, in the same order");
    let s1 = a7_sections(d1.path());
    assert_eq!(s1.len(), 4);
    assert_eq!(s1, a7_sections(d2.path()));
    // The digest: one JSON object, with the inference object.
    let inf = &g1["inference"];
    assert!(g1.is_object() && inf.is_object() && g1["offline"] == false, "{g1}");
    assert_eq!(inf["memories"]["total"], 1, "{inf}");
    assert_eq!(inf["outcomes"]["kept"], 1);
    assert_eq!(inf["calls"]["verify"], 1);
    assert_eq!(inf["calls"]["generate"].as_u64().unwrap() + 1, inf["calls"]["total"].as_u64().unwrap());
    assert_eq!(inf["stored"], true);
    assert_eq!(inf["device"]["first_call"]["device"], "gpu");
    assert_eq!(inf["params_hash"], g2["inference"]["params_hash"]);
    assert!(g1["digest"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().starts_with("Inferred 1 statement ")), "{g1}");
    // The memory: two chunk ids (a < b) and SAGE's sentence; no passage text in cube.bin.
    let cube = load_cube(d1.path(), &store).unwrap().unwrap();
    let m: &Inference = &cube.inferences.mems[0];
    assert_eq!((m.id, m.statement.as_str(), m.route), (0, STATEMENT, Route::Concept.as_u8()));
    let (club, staff) = (id_of_text(&store, "junior squad"), id_of_text(&store, "Quillon Marrable"));
    assert_eq!((m.a, m.b), (club.min(staff), club.max(staff)));
    assert_eq!(cube.inferences.emb.len(), store.dim());
    let bytes = std::fs::read(d1.path().join(CUBE_FILE)).unwrap();
    let has = |s: &str| bytes.windows(s.len()).any(|w| w == s.as_bytes());
    assert!(has(STATEMENT));
    assert!(!has("boathouse") && !has("Saturday mornings") && !has("Thornpike Software is above"), "pointer-only");
    // The side file: one line per pair read with calls.
    let log = std::fs::read_to_string(d1.path().join(infer::INFER_LOG)).unwrap();
    assert_eq!(log.lines().count() as u64, inf["calls"]["generate"].as_u64().unwrap());
    let kept: Vec<Value> = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|v| v["outcome"] == "kept").collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["verify"]["reply"], "YES");
    assert!(kept[0]["generate"]["request_sha256"].as_str().unwrap().len() == 64);
    // A second dream with no new input: no LLM call, byte-identical sections.
    let l3 = FakeLlm::new("qwen2.5:7b", |_, _, _| panic!("a second dream must not call the LLM"));
    let g3 = dream_a7(d1.path(), &store, &emb, &l3, &a7_opts());
    assert_eq!(g3["inference"]["calls"]["total"], 0);
    assert_eq!(g3["inference"]["calls"]["cached_pairs"], inf["calls"]["pairs_read"]);
    assert_eq!((g3["inference"]["memories"]["new"].as_u64(), g3["inference"]["memories"]["removed"].as_u64()), (Some(0), Some(0)));
    assert_eq!(a7_sections(d1.path()), s1);
    assert_eq!(g3["inference"]["memories"]["set_hash"], inf["memories"]["set_hash"]);
    assert_eq!(std::fs::read_to_string(d1.path().join(infer::INFER_LOG)).unwrap(), "", "the side file holds the last dream's calls");
}

#[test]
fn a_changed_passage_or_a_changed_model_is_read_again() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &a7_corpus());
    let dir = tempfile::tempdir().unwrap();
    let l1 = FakeLlm::new("qwen2.5:7b", dream_reply);
    let g1 = dream_a7(dir.path(), &store, &emb, &l1, &a7_opts());
    let pairs = g1["inference"]["calls"]["pairs_read"].as_u64().unwrap();
    // Pretend the kept pair's passage A was different when it was read: only that pair is read
    // again (generation and verification).
    let path = dir.path().join(CUBE_FILE);
    let f = format::read_file::<dream::CubeHeader>(&path, CUBE_MAGIC).unwrap().unwrap();
    let mut cache: PairCache = format::dec(&path, "IPRS", f.section(&IPRS).unwrap()).unwrap();
    let kept = cache.pairs.iter().position(|p| p.kept.is_some()).unwrap();
    cache.pairs[kept].hash_a ^= 1;
    let sections: Vec<([u8; 4], Vec<u8>)> =
        f.sections.iter().map(|(t, b)| (*t, if *t == IPRS { format::enc(&cache) } else { b.clone() })).collect();
    std::fs::write(&path, format::encode_file(CUBE_MAGIC, f.version, &f.header, &sections)).unwrap();
    let l2 = FakeLlm::new("qwen2.5:7b", dream_reply);
    let g2 = dream_a7(dir.path(), &store, &emb, &l2, &a7_opts());
    assert_eq!((g2["inference"]["calls"]["generate"].as_u64(), g2["inference"]["calls"]["verify"].as_u64()), (Some(1), Some(1)));
    assert_eq!(g2["inference"]["calls"]["cached_pairs"].as_u64(), Some(pairs - 1));
    assert_eq!(g2["inference"]["memories"]["set_hash"], g1["inference"]["memories"]["set_hash"]);
    // Another model (or digest, options, prompt): the params_hash differs and every pair is read.
    let l3 = FakeLlm::new("qwen2.5:14b", dream_reply);
    let g3 = dream_a7(dir.path(), &store, &emb, &l3, &a7_opts());
    assert_eq!(g3["inference"]["calls"]["generate"].as_u64(), Some(pairs));
    assert_eq!(g3["inference"]["calls"]["cached_pairs"], 0);
    assert_ne!(g3["inference"]["params_hash"], g1["inference"]["params_hash"]);
}

#[test]
fn infer_no_store_makes_every_call_and_stores_nothing() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &a7_corpus());
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (l1, l2) = (FakeLlm::new("m", dream_reply), FakeLlm::new("m", dream_reply));
    let stored = dream_a7(d1.path(), &store, &emb, &l1, &a7_opts());
    let null = dream_a7(d2.path(), &store, &emb, &l2, &DreamOptions { infer_store: false, ..a7_opts() });
    assert_eq!(l1.calls(), l2.calls(), "the same calls");
    assert_eq!(stored["inference"]["outcomes"], null["inference"]["outcomes"]);
    assert_eq!(null["inference"]["stored"], false);
    assert_eq!((null["inference"]["memories"]["kept"].as_u64(), null["inference"]["memories"]["total"].as_u64()), (Some(1), Some(0)));
    assert!(a7_sections(d2.path()).is_empty(), "no INFR, IFEM, IFLX or IPRS");
    let cube = load_cube(d2.path(), &store).unwrap().unwrap();
    assert!(cube.inferences.is_empty() && cube.pair_cache.is_none());
}

#[test]
fn an_llm_error_stops_the_dream_and_nothing_is_saved_and_infer_needs_an_llm() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &a7_corpus());
    let dir = tempfile::tempdir().unwrap();
    let n = Cell::new(0);
    let llm = FakeLlm::new("m", move |_, _, _| {
        n.set(n.get() + 1);
        if n.get() == 2 {
            Err("Ollama error: model runner has unexpectedly stopped".into())
        } else {
            Ok("NONE".into())
        }
    });
    let e = dream_with(dir.path(), &store, &emb, None, Some(A7Dream { llm: &llm, reranker: None, prompts: None }), &a7_opts()).unwrap_err();
    assert!(e.to_string().contains("unexpectedly stopped"), "{e}");
    assert!(!dir.path().join(CUBE_FILE).exists(), "no cube.bin");
    let e = dream_with(dir.path(), &store, &emb, None, None, &a7_opts()).unwrap_err();
    assert!(e.to_string().contains("--infer needs an LLM"), "{e}");
    // Without --infer, the dream writes no inference section and calls nothing.
    dream_with(dir.path(), &store, &emb, None, None, &DreamOptions { bridges: false, ..DreamOptions::default() }).unwrap();
    assert!(a7_sections(dir.path()).is_empty());
}

// ── Inference recall (§A7.4) ────────────────────────────────────────────────────────────────

/// Memories over chunk pairs named by text, each embedded as the query itself (so GI3 passes).
fn inference_memory(store: &KnowledgeStore, items: &[(&str, &str, &str)], qn: &[f32]) -> InferenceMemory {
    let mut mems = vec![];
    for (i, (a, b, s)) in items.iter().enumerate() {
        let (x, y) = (id_of_text(store, a), id_of_text(store, b));
        mems.push(Inference { id: i as u32, a: x.min(y), b: x.max(y), route: 0, group: None, statement: s.to_string() });
    }
    let texts: Vec<String> = mems.iter().map(|m| m.statement.clone()).collect();
    let emb = mems.iter().flat_map(|_| qn.iter().copied()).collect();
    InferenceMemory { mems, emb, dim: qn.len(), lex: key_lexicon(&texts) }
}

const Q: &str = "Which race words";

#[allow(clippy::too_many_arguments)]
fn run_a7(
    store: &KnowledgeStore,
    rr: &dyn Reranker,
    qn: &[f32],
    plain: RetrievalResult,
    k: usize,
    arm: Arm,
    gate: Gate,
    a7: &A7Inputs,
    query: &str,
) -> recall::Recalled {
    let lex = LexicalIndex::build(store);
    let idx = LazyIndex::ready(ConceptIndex::build(store));
    let inp = Inputs { store, lexical: &lex, reranker: Some(rr), query, qn: Some(qn), k, records: &[], bridges: None, index: &idx };
    recall::recall_with(&inp, a7, plain, &CubeOptions { arm, gate, trace: false })
}

fn vias(out: &recall::Recalled) -> Vec<&Value> {
    out.hit_info.iter().filter_map(|h| h.via.as_ref()).collect()
}

#[test]
fn a_memory_that_beats_the_hit_it_displaces_is_inserted_and_rank_one_and_confidence_hold() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, Q);
    let mem = inference_memory(&store, &[("Alpha one", "Bravo", "Alpha one joins the Bravo marathon target.")], &qn);
    let rr = ScriptedRr(vec![("Bravo marathon target", 0.0)]);
    let plain = four_hits(&store);
    let id = |n: &str| id_of_text(&store, n);
    let a7 = A7Inputs { inferences: Some(&mem), llmq: None };
    let out = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Infer, Gate::A5, &a7, Q);
    let i = &out.info["inference"];
    assert_eq!(i["decision"], "inserted", "{}", out.info);
    assert_eq!(chunk_ids(&out.result), vec![id("Alpha one"), id("Alpha two"), id("Charlie"), id("Bravo")]);
    assert_eq!((i["key_rank"].as_u64(), i["l_ref"].as_f64()), (Some(1), Some(-1.0)));
    assert_eq!(i["removed"][0]["chunk_id"], id("Alpha three"));
    assert_eq!(i["acted"]["statement"], "Alpha one joins the Bravo marathon target.");
    let v = vias(&out);
    assert_eq!(v.len(), 1);
    assert_eq!((v[0]["kind"].as_str(), v[0]["memory"].as_u64(), v[0]["partner"].as_u64()), (Some("inference"), Some(0), Some(id("Alpha one"))));
    assert_eq!(v[0]["statement"], "Alpha one joins the Bravo marathon target.");
    assert_i5_prime_a7(&plain, &out);
    let h = out.result.hits.last().unwrap();
    assert!(h.rerank_score.is_none() && h.relevance <= plain.confidence && h.score <= out.result.hits[2].score);
    // a5-tight: the floor (0.0) passes, the margin (−1.0 + 1.5) doesn't.
    let t = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Infer, Gate::A5Tight, &a7, Q);
    assert_eq!(t.info["inference"]["decision"], "below_margin");
    assert_eq!(chunk_ids(&t.result), chunk_ids(&plain));
    // Below the floor: nothing.
    let low = ScriptedRr(vec![("Bravo marathon target", -2.0)]);
    let f = run_a7(&store, &low, &qn, plain.clone(), 4, Arm::Infer, Gate::A5, &a7, Q);
    assert_eq!(f.info["inference"]["decision"], "below_floor");
    assert_eq!(chunk_ids(&f.result), chunk_ids(&plain));
    // A free place needs only the floor.
    let three = result(plain.hits[..3].to_vec());
    let free = run_a7(&store, &low, &qn, three.clone(), 4, Arm::Infer, Gate::A5, &a7, Q);
    assert_eq!(free.info["inference"]["decision"], "below_floor");
    let ok = run_a7(&store, &ScriptedRr(vec![("Bravo marathon target", -1.5)]), &qn, three.clone(), 4, Arm::Infer, Gate::A5, &a7, Q);
    assert_eq!(ok.info["inference"]["decision"], "inserted", "{}", ok.info);
    assert_eq!(ok.result.hits.len(), 4);
}

/// I5′(b′) for A7: rank 1 unchanged, one mechanism acted at most, at most two hits removed (each an
/// unprotected redundant-source hit below `medium`), the rest in plain order, inserted chunks at
/// the end, confidence copied.
fn assert_i5_prime_a7(plain: &RetrievalResult, out: &recall::Recalled) {
    let got = chunk_ids(&out.result);
    let at: Vec<usize> = out.hit_info.iter().enumerate().filter(|(_, c)| c.via.is_some()).map(|(i, _)| i).collect();
    assert!(at.len() <= 2);
    let kinds: HashSet<String> = at.iter().map(|&i| out.hit_info[i].via.as_ref().unwrap()["kind"].to_string()).collect();
    assert!(kinds.len() <= 1);
    let kept: Vec<u64> = got.iter().enumerate().filter(|(i, _)| !at.contains(i)).map(|(_, id)| *id).collect();
    assert!(at.iter().all(|&i| i >= kept.len()), "inserted chunks are appended at the end");
    let plain_kept: Vec<u64> = plain.hits.iter().map(|h| h.chunk_id).filter(|id| kept.contains(id)).collect();
    assert_eq!(kept, plain_kept);
    assert_eq!(got.first(), plain.hits.first().map(|h| h.chunk_id).as_ref(), "rank 1 never changes");
    for h in plain.hits.iter().filter(|h| !kept.contains(&h.chunk_id)) {
        let pos = plain.hits.iter().position(|x| x.chunk_id == h.chunk_id).unwrap();
        assert!(pos > 0 && h.relevance < Confidence::Medium);
        assert!(plain.hits[..pos].iter().any(|x| x.source == h.source));
    }
    assert_eq!(out.result.confidence, plain.confidence, "I3");
}

#[test]
fn both_chunks_returned_gives_a_note_and_no_slot_falls_through_and_one_memory_acts_at_most() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, Q);
    let id = |n: &str| id_of_text(&store, n);
    // Both chunks returned: a note, nothing inserted, the trial ends.
    let mem = inference_memory(
        &store,
        &[("Alpha one", "Charlie", "Alpha one meets the Charlie unique source."), ("Alpha one", "Bravo", "Alpha one joins the Bravo marathon.")],
        &qn,
    );
    let rr = ScriptedRr(vec![("Charlie unique", 1.0), ("Bravo marathon", 0.9)]);
    let plain = four_hits(&store);
    let a7 = A7Inputs { inferences: Some(&mem), llmq: None };
    let out = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Infer, Gate::A5, &a7, Q);
    let i = &out.info["inference"];
    assert_eq!(i["decision"], "noted", "{}", out.info);
    assert_eq!((i["acted"]["a"].as_u64(), i["acted"]["b"].as_u64()), (Some(id("Alpha one").min(id("Charlie"))), Some(id("Alpha one").max(id("Charlie")))));
    assert_eq!(chunk_ids(&out.result), chunk_ids(&plain), "a note inserts nothing");
    assert!(vias(&out).is_empty());
    // No slot: (Bravo, Delta) needs two slots and finds one; the next memory takes it.
    let three = result(vec![
        hit(&store, "Alpha one", 0.5, Confidence::Medium),
        hit(&store, "Charlie", -0.8, Confidence::Low),
        hit(&store, "Alpha two", -0.5, Confidence::Low),
    ]);
    let mem = inference_memory(
        &store,
        &[("Bravo", "Delta", "Bravo marathon target meets Delta second target."), ("Alpha one", "Bravo", "Alpha one joins the Bravo marathon.")],
        &qn,
    );
    let rr = ScriptedRr(vec![("Delta second", 2.0), ("Alpha one joins", 1.0)]);
    let a7 = A7Inputs { inferences: Some(&mem), llmq: None };
    let out = run_a7(&store, &rr, &qn, three.clone(), 3, Arm::Infer, Gate::A5, &a7, Q);
    let i = &out.info["inference"];
    assert_eq!(i["decision"], "inserted", "{}", out.info);
    assert_eq!((i["tried"][0]["reason"].as_str(), i["tried"][1]["reason"].as_str()), (Some("no_slot"), Some("inserted")));
    assert_eq!(i["key_rank"], 2);
    assert_eq!(chunk_ids(&out.result), vec![id("Alpha one"), id("Charlie"), id("Bravo")]);
    assert_i5_prime_a7(&three, &out);
    // Two memories that would both pass: only the first in r order acts.
    let mem = inference_memory(
        &store,
        &[("Alpha one", "Bravo", "Alpha one joins the Bravo marathon."), ("Alpha one", "Delta", "Alpha one meets the Delta second target.")],
        &qn,
    );
    let rr = ScriptedRr(vec![("Bravo marathon", 1.0), ("Delta second", 2.0)]);
    let a7 = A7Inputs { inferences: Some(&mem), llmq: None };
    let out = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Infer, Gate::A5, &a7, Q);
    assert_eq!(out.info["inference"]["decision"], "inserted");
    assert_eq!(vias(&out).len(), 1, "at most one memory acts per query");
    assert_eq!(out.result.hits.last().unwrap().chunk_id, id("Delta"));
    assert_i5_prime_a7(&plain, &out);
}

#[test]
fn inference_recall_keeps_the_preconditions_and_the_plain_path() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, Q);
    let mem = inference_memory(&store, &[("Alpha one", "Bravo", "Alpha one joins the Bravo marathon target.")], &qn);
    let rr = ScriptedRr(vec![("Bravo marathon target", 3.0)]);
    let a7 = A7Inputs { inferences: Some(&mem), llmq: None };
    // GI0 (I4): confidence none.
    let mut none = four_hits(&store);
    none.confidence = Confidence::None;
    let out = run_a7(&store, &rr, &qn, none.clone(), 4, Arm::Infer, Gate::A5, &a7, Q);
    assert_eq!(out.info["inference"]["decision"], "gated");
    assert_eq!(chunk_ids(&out.result), chunk_ids(&none));
    // GI1: topic intent.
    let out = run_a7(&store, &rr, &qn, four_hits(&store), 4, Arm::Infer, Gate::A5, &a7, "Tell me about Alpha");
    assert_eq!(out.info["inference"]["decision"], "gated");
    // No memories (a dreamless store, or --infer-no-store): the plain list.
    let empty = InferenceMemory::default();
    let a7e = A7Inputs { inferences: Some(&empty), llmq: None };
    let out = run_a7(&store, &rr, &qn, four_hits(&store), 4, Arm::Infer, Gate::A5, &a7e, Q);
    assert_eq!(out.info["inference"]["decision"], "none_eligible");
    assert_eq!(chunk_ids(&out.result), chunk_ids(&four_hits(&store)));
    // The old arms ignore A7's inputs.
    let out = run_a7(&store, &rr, &qn, four_hits(&store), 4, Arm::Corr, Gate::A5, &a7, Q);
    assert!(out.info.get("inference").is_none() && out.info.get("llmq").is_none());
    assert_eq!(chunk_ids(&out.result), chunk_ids(&four_hits(&store)));
}

// ── LLMQ (§A7.5) and BOTH (§A7.6) ───────────────────────────────────────────────────────────

fn llmq_reply(reply: &'static str) -> FakeLlm {
    FakeLlm::new("m", move |system, _, np| {
        assert_eq!((system, np), (infer::LLMQ_SYSTEM, infer::NUM_PREDICT_LLMQ));
        Ok(reply.to_string())
    })
}

/// A follow-up retrieval: the named chunks with these logits.
fn second(store: &KnowledgeStore, hits: &[(&str, f32)]) -> RetrievalResult {
    result(hits.iter().map(|(n, l)| hit(store, n, *l, if *l >= 0.0 { Confidence::Medium } else { Confidence::Low })).collect())
}

#[test]
fn llmq_inserts_one_new_hit_of_the_follow_up_query_at_most() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, Q);
    let id = |n: &str| id_of_text(&store, n);
    let rr = ScriptedRr(vec![]);
    let plain = four_hits(&store);
    let made = Cell::new(0);
    let asked: RefCell<Vec<String>> = RefCell::new(vec![]);
    let llm = || {
        made.set(made.get() + 1);
        Ok(Some(Box::new(llmq_reply("QUERY: Bravo marathon")) as Box<dyn A7Llm>))
    };
    let retrieve = |q2: &str| {
        asked.borrow_mut().push(q2.to_string());
        Ok(second(&store, &[("Alpha one", 2.0), ("Bravo", 1.0), ("Delta", 0.8)]))
    };
    let a7 = A7Inputs { inferences: None, llmq: Some(Llmq { llm: &llm, retrieve: &retrieve, prompts: None }) };
    let out = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Llmq, Gate::A5, &a7, Q);
    let l = &out.info["llmq"];
    assert_eq!(l["decision"], "inserted", "{}", out.info);
    assert_eq!(l["q2"], "Bravo marathon");
    assert_eq!(*asked.borrow(), vec!["Bravo marathon".to_string()], "the second retrieval runs q2");
    assert_eq!(l["candidates"].as_array().unwrap().len(), 2, "returned hits are not candidates");
    assert_eq!(chunk_ids(&out.result), vec![id("Alpha one"), id("Alpha two"), id("Charlie"), id("Bravo")]);
    let v = vias(&out);
    assert_eq!(v.len(), 1, "one insertion at most");
    assert_eq!((v[0]["kind"].as_str(), v[0]["query"].as_str(), v[0]["logit2"].as_f64()), (Some("llmq"), Some("Bravo marathon"), Some(1.0)));
    assert_i5_prime_a7(&plain, &out);
    assert!(l["call"]["sources"].as_array().unwrap().len() == 4);
    // The prompt: the current list as the answer prompt renders it.
    let llm2 = || Ok(Some(Box::new(FakeLlm::new("m", |_, user, _| {
        assert!(user.starts_with("Question: Which race words\n\nThe search found these passages:\n\n[1] A › one\nAlpha one budget words here.\n\n[2] A › two"), "{user}");
        Ok("NONE".into())
    })) as Box<dyn A7Llm>));
    let a7 = A7Inputs { inferences: None, llmq: Some(Llmq { llm: &llm2, retrieve: &retrieve, prompts: None }) };
    let out = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Llmq, Gate::A5, &a7, Q);
    assert_eq!((out.info["llmq"]["decision"].as_str(), out.info["llmq"]["q2"].as_str()), (Some("none"), Some("none")));
    assert_eq!(chunk_ids(&out.result), chunk_ids(&plain));
}

#[test]
fn llmq_errors_none_and_gating_leave_the_plain_list() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, Q);
    let rr = ScriptedRr(vec![]);
    let plain = four_hits(&store);
    let retrieve = |_: &str| Ok(second(&store, &[("Bravo", 1.0)]));
    let run = |llm: &dyn Fn() -> Result<Option<Box<dyn A7Llm>>, String>, plain: RetrievalResult, query: &str| {
        let a7 = A7Inputs { inferences: None, llmq: Some(Llmq { llm, retrieve: &retrieve, prompts: None }) };
        run_a7(&store, &rr, &qn, plain, 4, Arm::Llmq, Gate::A5, &a7, query)
    };
    // An LLM error: `llm_error`, the plain list.
    let failing = || Ok(Some(Box::new(FakeLlm::new("m", |_, _, _| Err("Ollama is not reachable".into()))) as Box<dyn A7Llm>));
    let out = run(&failing, plain.clone(), Q);
    assert_eq!((out.info["llmq"]["decision"].as_str(), out.info["llmq"]["q2"].as_str()), (Some("llm_error"), Some("llm_error")));
    assert_eq!(chunk_ids(&out.result), chunk_ids(&plain));
    let unreachable = || Err("LLM unavailable: Ollama is not reachable".to_string());
    assert_eq!(run(&unreachable, plain.clone(), Q).info["llmq"]["decision"], "llm_error");
    // Unparsed counts as none.
    let chatty = || Ok(Some(Box::new(llmq_reply("You could search for Bravo.")) as Box<dyn A7Llm>));
    let out = run(&chatty, plain.clone(), Q);
    assert_eq!(out.info["llmq"]["decision"], "unparsed");
    assert_eq!(chunk_ids(&out.result), chunk_ids(&plain));
    // GI0 and GI1: no LLM is made or called.
    let never = || -> Result<Option<Box<dyn A7Llm>>, String> { panic!("no LLM call when gated") };
    let mut none = plain.clone();
    none.confidence = Confidence::None;
    assert_eq!(run(&never, none, Q).info["llmq"]["decision"], "gated");
    assert_eq!(run(&never, plain.clone(), "What do you know about Alpha?").info["llmq"]["decision"], "gated");
    // No LLM configured.
    let nothing = || Ok(None);
    assert_eq!(run(&nothing, plain.clone(), Q).info["llmq"]["decision"], "gated");
    // q2's own confidence is none.
    let ok = || Ok(Some(Box::new(llmq_reply("QUERY: Bravo")) as Box<dyn A7Llm>));
    let retrieve_none = |_: &str| {
        let mut r = second(&store, &[("Bravo", -3.0)]);
        r.confidence = Confidence::None;
        Ok(r)
    };
    let a7 = A7Inputs { inferences: None, llmq: Some(Llmq { llm: &ok, retrieve: &retrieve_none, prompts: None }) };
    let out = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Llmq, Gate::A5, &a7, Q);
    assert_eq!(out.info["llmq"]["decision"], "q2_none");
    assert_eq!(chunk_ids(&out.result), chunk_ids(&plain));
    // a5-tight: 0.3 passes the 0.0 floor, not −1.0 + 1.5 (at `a5` it is inserted).
    let retrieve_03 = |_: &str| Ok(second(&store, &[("Bravo", 0.3)]));
    let a7 = A7Inputs { inferences: None, llmq: Some(Llmq { llm: &ok, retrieve: &retrieve_03, prompts: None }) };
    let out = run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Llmq, Gate::A5Tight, &a7, Q);
    assert_eq!(out.info["llmq"]["decision"], "below_margin");
    assert_eq!(chunk_ids(&out.result), chunk_ids(&plain));
    assert_eq!(run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Llmq, Gate::A5, &a7, Q).info["llmq"]["decision"], "inserted");
}

#[test]
fn both_runs_the_inference_step_first_and_llmq_only_when_no_memory_acted() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, Q);
    let id = |n: &str| id_of_text(&store, n);
    let plain = four_hits(&store);
    let mem = inference_memory(&store, &[("Alpha one", "Bravo", "Alpha one joins the Bravo marathon target.")], &qn);
    let never = || -> Result<Option<Box<dyn A7Llm>>, String> { panic!("LLMQ must not run after a memory acted") };
    let retrieve = |_: &str| Ok(second(&store, &[("Delta", 1.0)]));
    let a7 = A7Inputs { inferences: Some(&mem), llmq: Some(Llmq { llm: &never, retrieve: &retrieve, prompts: None }) };
    let out = run_a7(&store, &ScriptedRr(vec![("Bravo marathon target", 0.0)]), &qn, plain.clone(), 4, Arm::InferLlmq, Gate::A5, &a7, Q);
    assert_eq!((out.info["inference"]["decision"].as_str(), out.info["llmq"]["decision"].as_str()), (Some("inserted"), Some("skipped")));
    assert_eq!(out.result.hits.last().unwrap().chunk_id, id("Bravo"));
    // The memory below the floor: LLMQ runs on the unchanged list.
    let made = Cell::new(0);
    let llm = || {
        made.set(made.get() + 1);
        Ok(Some(Box::new(llmq_reply("QUERY: Delta target")) as Box<dyn A7Llm>))
    };
    let a7 = A7Inputs { inferences: Some(&mem), llmq: Some(Llmq { llm: &llm, retrieve: &retrieve, prompts: None }) };
    let out = run_a7(&store, &ScriptedRr(vec![("Bravo marathon target", -3.0)]), &qn, plain.clone(), 4, Arm::InferLlmq, Gate::A5, &a7, Q);
    assert_eq!((out.info["inference"]["decision"].as_str(), out.info["llmq"]["decision"].as_str()), (Some("below_floor"), Some("inserted")));
    assert_eq!(made.get(), 1);
    assert_eq!(vias(&out).len(), 1);
    assert_eq!(out.result.hits.last().unwrap().chunk_id, id("Delta"));
    assert_i5_prime_a7(&plain, &out);
}

// ── The real client against a loopback mock of Ollama ───────────────────────────────────────

#[test]
fn the_ollama_client_sends_the_seed_and_temperature_and_records_bytes_tokens_device_and_digest() {
    use crate::inference::openai_compat::mock_server::{MockServer, Reply};
    let server = MockServer::start(|req| match req.path.as_str() {
        "/api/tags" => Reply::json(200, r#"{"models":[{"name":"qwen2.5:7b","size":4683087332,"digest":"845dbda0ea48"}]}"#),
        "/api/show" => Reply::json(200, r#"{"capabilities":["completion","tools"]}"#),
        "/api/ps" => Reply::json(200, r#"{"models":[{"name":"qwen2.5:7b","model":"qwen2.5:7b","size":6000,"size_vram":6000}]}"#),
        "/api/chat" => Reply::json(
            200,
            r#"{"message":{"role":"assistant","content":" STATEMENT: x y z w "},"done":true,"prompt_eval_count":321,"eval_count":9}"#,
        ),
        _ => Reply::json(404, "{}"),
    });
    let cfg = crate::config::LlmConfig {
        provider: crate::config::LlmProvider::Ollama,
        base_url: Some(server.url.clone()),
        model: Some("qwen2.5:7b".into()),
        temperature: 0.0,
        seed: Some(infer::A7_SEED),
        ..crate::config::LlmConfig::default()
    };
    let llm = crate::cube::llm::from_config(&cfg).unwrap().unwrap();
    assert_eq!(llm.model(), "qwen2.5:7b");
    assert_eq!(llm.model_digest().as_deref(), Some("845dbda0ea48"));
    assert_eq!(llm.device()["device"], "gpu");
    let r = llm.call("sys", "user text", infer::NUM_PREDICT_GEN).unwrap();
    assert_eq!((r.text.as_str(), r.prompt_tokens, r.generated_tokens), ("STATEMENT: x y z w", Some(321), Some(9)));
    let chat = server.requests().into_iter().find(|q| q.path == "/api/chat").unwrap();
    let body = chat.json();
    assert_eq!(body["options"]["seed"], infer::A7_SEED);
    assert_eq!(body["options"]["temperature"], 0.0);
    assert_eq!(body["options"]["num_predict"], infer::NUM_PREDICT_GEN);
    assert_eq!(body["options"]["num_ctx"], 8192);
    assert_eq!(body["stream"], false);
    assert_eq!((body["messages"][0]["content"].as_str(), body["messages"][1]["content"].as_str()), (Some("sys"), Some("user text")));
    assert_eq!(r.request_sha256, sha256_hex(chat.body.as_bytes()), "the recorded hash is of the bytes sent");
    let direct = OllamaLlm::new(crate::answer::ollama_engine_concrete(&cfg).unwrap());
    assert_eq!(direct.request_body("sys", "user text", 120), chat.body.as_bytes());
    assert_eq!(crate::cube::llm::device_of(10, 0), "cpu");
    assert_eq!(crate::cube::llm::device_of(10, 4), "split");
    // Without a seed, none is sent (the product's requests are unchanged).
    let plain_cfg = crate::config::LlmConfig { seed: None, ..cfg.clone() };
    let e = crate::answer::ollama_engine_concrete(&plain_cfg).unwrap();
    assert!(e.options_json().get("seed").is_none());
}

// Amendment A9 (src/cube/tests/a9.rs): a child module, so it uses these fakes and fixtures.
#[path = "a9.rs"]
mod a9;
