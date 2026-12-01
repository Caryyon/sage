//! Hermetic tests of amendment A9 (`docs/research/amendment-A9-llm-dream-v2.md` §A9.5): prompt
//! sets as JSON files, their structured parsers, the request bytes (A7's unchanged; A9's with
//! example turns, `format` and `think`), a reply with thinking rejected, the dream and LLMQ with a
//! set, and a different set invalidating the pair cache. A child of the A7 tests, so it uses their
//! fake LLM, fixtures and helpers. No models, no network (a loopback mock where a server is needed).

use serde_json::value::RawValue;

use super::*;
use crate::cube::prompts::{self, minify, PromptSet};
use crate::inference::ollama::OllamaEngine;

const P1: &str = include_str!("../../../eval/research2/a9-prompts/a9-p1.json");

fn p1() -> PromptSet {
    PromptSet::from_bytes(P1.as_bytes(), "a9-p1.json").unwrap()
}

/// A small valid set: generation with one positive and one negative example (as turns), a
/// verification and an LLMQ kind without examples.
fn tiny_set(extra: &str) -> String {
    format!(
        r#"{{"id": "tiny{extra}",
  "generation": {{"system": "gen system", "user": "A: {{A}}\nB: {{B}}",
    "examples": [
      {{"vars": {{"A": "Ivo walks.", "B": "Ivo Brask sings."}},
        "reply": {{"mention_a": "Ivo", "mention_b": "Ivo Brask", "same": "yes", "statement": "Ivo Brask walks and sings."}}}},
      {{"vars": {{"A": "Soup.", "B": "Tyres."}}, "reply": {{"mention_a": "", "mention_b": "", "same": "no", "statement": ""}}}}
    ],
    "schema": {{"type": "object", "properties": {{"mention_a": {{"type": "string"}}, "mention_b": {{"type": "string"}},
      "same": {{"type": "string", "enum": ["yes", "no"]}}, "statement": {{"type": "string"}}}},
      "required": ["mention_a", "mention_b", "same", "statement"]}},
    "num_predict": 200, "decision_field": "same", "text_field": "statement"}},
  "verification": {{"system": "ver system", "user": "A: {{A}}\nB: {{B}}\nS: {{statement}}",
    "schema": {{"type": "object", "properties": {{"reason": {{"type": "string"}}, "supported": {{"type": "string", "enum": ["yes", "no"]}}}},
      "required": ["supported"]}},
    "num_predict": 32, "decision_field": "supported"}},
  "llmq": {{"system": "lq system", "user": "Search: {{q}}\n\n{{sources}}",
    "schema": {{"type": "object", "properties": {{"entity": {{"type": "string"}}, "query": {{"type": "string"}}}}, "required": ["entity", "query"]}},
    "num_predict": 64, "text_field": "query"}}
}}"#
    )
}

fn tiny() -> PromptSet {
    PromptSet::from_bytes(tiny_set("").as_bytes(), "tiny.json").unwrap()
}

// ── Loading a set ───────────────────────────────────────────────────────────────────────────

#[test]
fn a9_p1_loads_hashes_its_bytes_and_keeps_the_schema_order() {
    let s = p1();
    assert_eq!(s.id, "a9-p1");
    assert_eq!(s.sha256, sha256_hex(P1.as_bytes()), "the set's identity is the sha256 of the file's bytes");
    // The schema is minified with its key order kept (serde_json::Value would sort it).
    assert!(s.generation.schema.get().starts_with(r#"{"type":"object","properties":{"mention_a":{"type":"string"},"mention_b":"#), "{}", s.generation.schema.get());
    assert_eq!(s.generation.fields, ["mention_a", "mention_b", "same", "statement"]);
    assert_eq!(s.llmq.fields, ["entity", "query"]);
    assert_eq!((s.generation.turns.len(), s.verification.turns.len(), s.llmq.turns.len()), (8, 4, 4));
    // Each example turn: the template filled with the example, and the reply in the schema's order.
    let (u, a) = &s.generation.turns[0];
    assert!(u.starts_with("Passage A:\nAllotment society › Committee\n") && u.contains("\n\nPassage B:\nChoir notes"), "{u}");
    assert!(a.starts_with(r#"{"mention_a":"Oswin Treharne","mention_b":"Oswin Treharne","same":"yes","statement":"#), "{a}");
    assert!(s.generation.num_predict <= prompts::MAX_NUM_PREDICT_GEN);
    assert!(s.verification.num_predict <= prompts::MAX_NUM_PREDICT_VERIFY);
    assert!(s.llmq.num_predict <= prompts::MAX_NUM_PREDICT_LLMQ);
    // §A9.4 principle 7: the system message and the examples within 6,000 characters per kind.
    for k in [&s.generation, &s.verification, &s.llmq] {
        assert!(k.instruction_chars() <= 6000, "{:?}: {}", k.kind, k.instruction_chars());
    }
    // The record and the params string name the set.
    assert_eq!(s.record()["sha256"], s.sha256);
    assert!(s.params_string().contains(&s.sha256));
}

#[test]
fn a_set_that_breaks_the_structure_is_refused() {
    let base = tiny_set("");
    PromptSet::from_bytes(base.as_bytes(), "t").unwrap();
    let bad = |from: &str, to: &str| {
        let s = base.replacen(from, to, 1);
        assert_ne!(s, base, "{from}");
        PromptSet::from_bytes(s.as_bytes(), "t").unwrap_err().to_string()
    };
    assert!(bad("A: {A}\\nB: {B}\"", "A: {A}\"").contains("{B}"));
    assert!(bad("\"num_predict\": 200", "\"num_predict\": 400").contains("num_predict"));
    assert!(bad("\"num_predict\": 32", "\"num_predict\": 49").contains("num_predict"));
    assert!(bad("\"enum\": [\"yes\", \"no\"]}, \"statement\"", "\"enum\": [\"yes\", \"maybe\"]}, \"statement\"").contains("enum"));
    // The statement must come right after the decision, last.
    assert!(bad(r#""same": {"type": "string", "enum": ["yes", "no"]}, "statement": {"type": "string"}"#,
                r#""statement": {"type": "string"}, "same": {"type": "string", "enum": ["yes", "no"]}"#)
        .contains("statement"));
    // An example whose reply doesn't fit the schema, or gives the fields out of order.
    assert!(bad(r#""same": "no", "statement": """#, r#""same": "perhaps", "statement": """#).contains("doesn't fit"));
    assert!(bad(r#""mention_a": "", "mention_b": """#, r#""mention_b": "", "mention_a": """#).contains("order"));
    assert!(bad("\"id\": \"tiny\"", "\"id\": \"tiny\", \"extra\": 1").contains("unknown field"));
    assert!(PromptSet::load(std::path::Path::new("/nonexistent/set.json")).unwrap_err().to_string().contains("could not read"));
}

#[test]
fn minify_keeps_strings_and_order() {
    assert_eq!(minify("{ \"b\" : 1,\n \"a\": \"x y\\\" z\" }"), r#"{"b":1,"a":"x y\" z"}"#);
}

// ── The structured parsers ──────────────────────────────────────────────────────────────────

#[test]
fn the_generation_parser_is_robust_to_formatting_and_strict_about_the_schema() {
    let s = tiny();
    let g = &s.generation;
    let st = "Ivo Brask walks every day and sings in the choir.";
    let yes = format!(r#"{{"mention_a":"Ivo","mention_b":"Ivo Brask","same":"yes","statement":"{st}"}}"#);
    let p = |r: &str| prompts::parse_generation(g, r).0;
    assert_eq!(p(&yes), Generated::Statement(st.into()));
    assert_eq!(p(&format!("```json\n{yes}\n```")), Generated::Statement(st.into()), "a code fence");
    assert_eq!(p(&format!("Here you go: {yes} Hope that helps.")), Generated::Statement(st.into()), "text around it");
    assert_eq!(p(&format!("  \n{yes}\n")), Generated::Statement(st.into()));
    assert_eq!(p(&yes.replace("\"yes\"", "\" Yes \"")), Generated::Statement(st.into()), "enum values trimmed, any case");
    assert_eq!(p(&yes.replace(st, &format!("\u{201C}{st}\u{201D}"))), Generated::Statement(st.into()), "one pair of quotes removed");
    assert_eq!(p(r#"{"mention_a":"","mention_b":"","same":"no","statement":""}"#), Generated::None);
    assert_eq!(p(r#"{"mention_a":"x","mention_b":"y","same":"no","statement":"Ivo Brask walks every day."}"#), Generated::None);
    assert_eq!(p(r#"{"mention_a":"Ivo","mention_b":"Ivo Brask","same":"yes","statement":"  "}"#), Generated::NoStatement);
    assert_eq!(p(r#"{"mention_a":"Ivo","mention_b":"Ivo Brask","same":"yes","statement":"Ivo walks."}"#), Generated::Unparsed, "under 4 words");
    let long = vec!["word"; 61].join(" ");
    assert_eq!(p(&yes.replace(st, &long)), Generated::Unparsed, "over 60 words");
    assert_eq!(p(r#"{"mention_a":"Ivo","same":"yes","statement":"Ivo Brask walks every day."}"#), Generated::Unparsed, "a required field missing");
    assert_eq!(p(r#"{"mention_a":"Ivo","mention_b":"Ivo","same":"maybe","statement":""}"#), Generated::Unparsed, "not in the enum");
    assert_eq!(p(r#"{"mention_a":1,"mention_b":"Ivo","same":"no","statement":""}"#), Generated::Unparsed, "not a string");
    assert_eq!(p("NONE"), Generated::Unparsed);
    assert_eq!(p("STATEMENT: Ivo Brask walks every day."), Generated::Unparsed, "A7's format is not A9's");
    assert_eq!(p(r#"{"mention_a":"Ivo","mention_b":"#), Generated::Unparsed, "cut off at num_predict");
    let (_, fields) = prompts::parse_generation(g, &yes);
    assert_eq!(fields.unwrap()["mention_b"], "Ivo Brask");
}

#[test]
fn the_verification_and_llmq_parsers_read_the_schema_fields() {
    let s = tiny();
    let v = |r: &str| prompts::parse_verification(&s.verification, r).0;
    assert_eq!(v(r#"{"reason":"first name","supported":"yes"}"#), Verdict::Yes);
    assert_eq!(v(r#"{"supported":"no"}"#), Verdict::No);
    assert_eq!(v(r#"{"supported":"NO"}"#), Verdict::No);
    assert_eq!(v(r#"{"reason":"x"}"#), Verdict::Unparsed);
    assert_eq!(v("YES"), Verdict::Unparsed);
    let q = "Which instrument does Ivo play?";
    let l = |r: &str| prompts::parse_follow_up(&s.llmq, r, q).0;
    assert_eq!(l(r#"{"entity":"Ivo Brask","query":"Ivo Brask instrument"}"#), FollowUp::Query("Ivo Brask instrument".into()));
    assert_eq!(l(r#"{"entity":"","query":""}"#), FollowUp::None);
    assert_eq!(l(r#"{"entity":"Ivo","query":"which instrument does Ivo play"}"#), FollowUp::Unparsed, "the question itself");
    let long = vec!["w"; 21].join(" ");
    assert_eq!(l(&format!(r#"{{"entity":"Ivo","query":"{long}"}}"#)), FollowUp::Unparsed, "over 20 words");
    assert_eq!(l(r#"{"query":"Ivo Brask"}"#), FollowUp::Unparsed, "a required field missing");
    assert_eq!(l("QUERY: Ivo Brask instrument"), FollowUp::Unparsed);
}

// ── Request bytes ───────────────────────────────────────────────────────────────────────────

#[test]
fn a7_request_bytes_are_unchanged_and_a9_requests_carry_turns_format_and_think() {
    let engine = OllamaEngine::new(Some("qwen2.5:7b".into()), Some("http://127.0.0.1:9".into())).with_temperature(0.0).with_seed(Some(infer::A7_SEED));
    let llm = OllamaLlm::new(engine);
    // A7's bytes, exactly as A7's code sent them (what a7_rebuild_requests.py rebuilds).
    let a7 = llm.request_body("sys", "user text", 120);
    assert_eq!(
        String::from_utf8(a7.clone()).unwrap(),
        r#"{"model":"qwen2.5:7b","messages":[{"role":"system","content":"sys"},{"role":"user","content":"user text"}],"stream":false,"options":{"temperature":0.0,"num_predict":120,"num_ctx":8192,"seed":20261201}}"#
    );
    assert_eq!(llm.request_body_with("sys", &[], "user text", 120, None), a7, "no turns, no format: A7's bytes");
    // A9: example turns between the system message and the user message, and the schema as
    // `format`, key order kept.
    let s = tiny();
    let g = &s.generation;
    let body = llm.request_body_with(&g.system, &g.turns, &g.user_message(&[("A", "pa"), ("B", "pb")]), g.num_predict, Some(&g.schema));
    let text = String::from_utf8(body.clone()).unwrap();
    assert!(text.ends_with(&format!(r#""format":{}}}"#, g.schema.get())), "{text}");
    assert!(text.contains(r#""format":{"type":"object","properties":{"mention_a":{"type":"string"},"mention_b":"#), "{text}");
    let v: Value = serde_json::from_slice(&body).unwrap();
    let roles: Vec<&str> = v["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "user", "assistant", "user"]);
    assert_eq!(v["messages"][2]["content"], g.turns[0].1);
    assert_eq!(v["messages"][5]["content"], "A: pa\nB: pb");
    assert_eq!(v["options"]["num_predict"], 200);
    assert!(v.get("think").is_none(), "qwen2.5 has no thinking mode: no think field");
    // A thinking model: `think: false` in the bytes.
    let q3 = OllamaLlm::new(
        OllamaEngine::new(Some("qwen3:14b".into()), Some("http://127.0.0.1:9".into())).with_temperature(0.0).with_seed(Some(infer::A7_SEED)).with_think(Some(false)),
    );
    let b3 = String::from_utf8(q3.request_body_with(&g.system, &[], "u", 10, Some(&g.schema))).unwrap();
    assert!(b3.contains(r#""think":false,"format":{"#), "{b3}");
}

#[test]
fn a_reply_with_thinking_content_is_rejected() {
    use crate::inference::openai_compat::mock_server::{MockServer, Reply};
    let server = MockServer::start(|req| match req.path.as_str() {
        "/api/chat" if req.body.contains("\"think\":false") => Reply::json(
            200,
            r#"{"message":{"role":"assistant","content":"{\"supported\":\"yes\"}","thinking":"Let me think about it."},"done":true,"prompt_eval_count":5,"eval_count":3}"#,
        ),
        "/api/chat" => Reply::json(200, r#"{"message":{"role":"assistant","content":"{\"supported\":\"yes\"}"},"done":true,"prompt_eval_count":5,"eval_count":3}"#),
        _ => Reply::json(404, "{}"),
    });
    let s = tiny();
    let k = &s.verification;
    let plain = OllamaLlm::new(OllamaEngine::new(Some("m".into()), Some(server.url.clone())).with_temperature(0.0));
    let r = infer::call_kind(&plain, k, &[("A", "a"), ("B", "b"), ("statement", "s")]).unwrap();
    assert_eq!(prompts::parse_verification(k, &r.text).0, Verdict::Yes);
    assert_eq!(r.request_sha256, sha256_hex(server.requests()[0].body.as_bytes()));
    let thinking = OllamaLlm::new(OllamaEngine::new(Some("m".into()), Some(server.url.clone())).with_temperature(0.0).with_think(Some(false)));
    let e = infer::call_kind(&thinking, k, &[("A", "a"), ("B", "b"), ("statement", "s")]).unwrap_err();
    assert!(e.contains("thinking content"), "{e}");
}

// ── The dream and LLMQ with a set ───────────────────────────────────────────────────────────

/// A fake that speaks A9: records (system, turns, user, num_predict, format) and replies with
/// `reply(system, user)`.
struct FakeA9 {
    reply: Box<dyn Fn(&str, &str) -> String>,
    calls: RefCell<Vec<(String, usize, String, usize, Option<String>)>>,
}

impl FakeA9 {
    fn new(reply: impl Fn(&str, &str) -> String + 'static) -> Self {
        FakeA9 { reply: Box::new(reply), calls: RefCell::new(vec![]) }
    }
}

impl A7Llm for FakeA9 {
    fn model(&self) -> String {
        "qwen2.5:14b".into()
    }
    fn model_digest(&self) -> Option<String> {
        Some("sha256:fake14".into())
    }
    fn options(&self) -> Value {
        json!({"temperature": 0.0, "seed": 20261201, "num_ctx": 8192})
    }
    fn device(&self) -> Value {
        json!({"device": "gpu", "size": 1, "size_vram": 1})
    }
    fn call(&self, _: &str, _: &str, _: usize) -> Result<LlmReply, String> {
        panic!("an A9 run makes no A7 call")
    }
    fn call_with(&self, system: &str, turns: &[(String, String)], user: &str, np: usize, format: Option<&RawValue>) -> Result<LlmReply, String> {
        self.calls.borrow_mut().push((system.into(), turns.len(), user.into(), np, format.map(|f| f.get().to_string())));
        Ok(LlmReply {
            text: (self.reply)(system, user),
            prompt_tokens: Some(200),
            generated_tokens: Some(30),
            ms: 1,
            request_sha256: sha256_hex(format!("{system}\0{}\0{user}\0{np}", turns.len()).as_bytes()),
        })
    }
}

/// The A9 dream's scripted replies (tiny set): a statement for the club/staff pair, `same = "yes"`
/// with no statement for the staff/office pair, "no" otherwise; every verification "yes".
fn a9_dream_reply(system: &str, user: &str) -> String {
    if system == "ver system" {
        return r#"{"reason":"first name","supported":"yes"}"#.into();
    }
    assert_eq!(system, "gen system");
    if user.contains("coaches the junior squad") && user.contains("Quillon Marrable") {
        format!(r#"{{"mention_a":"Quillon","mention_b":"Quillon Marrable","same":"yes","statement":"{STATEMENT}"}}"#)
    } else if user.contains("Quillon Marrable works at Thornpike") && user.contains("office of Thornpike") {
        r#"{"mention_a":"Thornpike Software","mention_b":"Thornpike Software","same":"yes","statement":""}"#.into()
    } else {
        r#"{"mention_a":"","mention_b":"","same":"no","statement":""}"#.into()
    }
}

fn dream_set(home: &std::path::Path, store: &KnowledgeStore, emb: &BowEmbedder, llm: &dyn A7Llm, set: Option<&PromptSet>) -> Value {
    dream_with(home, store, emb, None, Some(A7Dream { llm, reranker: None, prompts: set }), &a7_opts()).unwrap()
}

#[test]
fn the_a9_dream_sends_the_set_counts_no_statement_and_a_new_set_reads_every_pair_again() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &a7_corpus());
    let dir = tempfile::tempdir().unwrap();
    let set = tiny();
    let llm = FakeA9::new(a9_dream_reply);
    let g = dream_set(dir.path(), &store, &emb, &llm, Some(&set));
    let inf = &g["inference"];
    assert_eq!(inf["prompts_sha256"], set.sha256);
    assert_eq!((inf["prompt_set"]["id"].as_str(), inf["prompt_set"]["sha256"].as_str()), (Some("tiny"), Some(set.sha256.as_str())));
    assert_eq!((inf["outcomes"]["kept"].as_u64(), inf["outcomes"]["no_statement"].as_u64()), (Some(1), Some(1)), "{inf}");
    assert_eq!(inf["memories"]["total"], 1);
    // Every call carries the set's turns, num_predict and schema.
    let calls = llm.calls.borrow().clone();
    assert_eq!(calls.len() as u64, inf["calls"]["total"].as_u64().unwrap());
    for (system, turns, _, np, format) in &calls {
        if system == "gen system" {
            assert_eq!((*turns, *np, format.as_deref()), (2, 200, Some(set.generation.schema.get())));
        } else {
            assert_eq!((*turns, *np, format.as_deref()), (0, 32, Some(set.verification.schema.get())));
        }
    }
    let cube = load_cube(dir.path(), &store).unwrap().unwrap();
    assert_eq!(cube.inferences.mems[0].statement, STATEMENT);
    // The side file records the parsed fields.
    let log = std::fs::read_to_string(dir.path().join(infer::INFER_LOG)).unwrap();
    let kept: Vec<Value> = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|v| v["outcome"] == "kept").collect();
    assert_eq!(kept[0]["generate"]["fields"]["mention_b"], "Quillon Marrable");
    assert_eq!(kept[0]["verify"]["fields"]["supported"], "yes");
    // The same set again: every pair from the cache, no call.
    let again = FakeA9::new(|_, _| panic!("a second dream with the same set must not call the LLM"));
    let g2 = dream_set(dir.path(), &store, &emb, &again, Some(&set));
    assert_eq!(g2["inference"]["calls"]["total"], 0);
    assert_eq!(g2["inference"]["memories"]["set_hash"], inf["memories"]["set_hash"]);
    // A different set (one byte differs): another params_hash, every pair read again.
    let other = PromptSet::from_bytes(tiny_set("2").as_bytes(), "tiny2.json").unwrap();
    assert_ne!(other.sha256, set.sha256);
    let l3 = FakeA9::new(a9_dream_reply);
    let g3 = dream_set(dir.path(), &store, &emb, &l3, Some(&other));
    assert_eq!(g3["inference"]["calls"]["cached_pairs"], 0);
    assert_eq!(g3["inference"]["calls"]["generate"], inf["calls"]["generate"]);
    assert_ne!(g3["inference"]["params_hash"], inf["params_hash"]);
    // Back to A7's prompts: read again too, through A7's call (the A7 fake), with A7's hash.
    let l4 = FakeLlm::new("qwen2.5:14b", dream_reply);
    let g4 = dream_set(dir.path(), &store, &emb, &l4, None);
    assert_eq!(g4["inference"]["calls"]["cached_pairs"], 0);
    assert_eq!(g4["inference"]["prompt_set"], Value::Null);
    assert_eq!(g4["inference"]["prompts_sha256"], infer::dream_prompts_sha256());
    assert_ne!(g4["inference"]["params_hash"], g3["inference"]["params_hash"]);
}

#[test]
fn llmq_with_a_set_sends_its_turns_and_schema_and_parses_the_query_field() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, Q);
    let id = |n: &str| id_of_text(&store, n);
    let rr = ScriptedRr(vec![]);
    let plain = four_hits(&store);
    let set = tiny();
    let retrieve = |_: &str| Ok(second(&store, &[("Alpha one", 2.0), ("Bravo", 1.0), ("Delta", 0.8)]));
    let run = |reply: &'static str| {
        let llm = || {
            Ok(Some(Box::new(FakeA9::new(move |system, user| {
                assert_eq!(system, "lq system");
                assert!(user.starts_with("Search: Which race words\n\n[1] A › one\nAlpha one budget words here."), "{user}");
                reply.to_string()
            })) as Box<dyn A7Llm>))
        };
        let a7 = A7Inputs { inferences: None, llmq: Some(Llmq { llm: &llm, retrieve: &retrieve, prompts: Some(&set) }) };
        run_a7(&store, &rr, &qn, plain.clone(), 4, Arm::Llmq, Gate::A5, &a7, Q)
    };
    let out = run(r#"{"entity":"Bravo","query":"Bravo marathon"}"#);
    let l = &out.info["llmq"];
    assert_eq!((l["decision"].as_str(), l["q2"].as_str()), (Some("inserted"), Some("Bravo marathon")), "{}", out.info);
    assert_eq!(l["prompt_set"]["sha256"], set.sha256);
    assert_eq!(l["call"]["fields"]["entity"], "Bravo");
    assert_eq!(chunk_ids(&out.result), vec![id("Alpha one"), id("Alpha two"), id("Charlie"), id("Bravo")]);
    let none = run(r#"{"entity":"","query":""}"#);
    assert_eq!((none.info["llmq"]["decision"].as_str(), none.info["llmq"]["q2"].as_str()), (Some("none"), Some("none")));
    assert_eq!(chunk_ids(&none.result), chunk_ids(&plain));
    let bad = run("QUERY: Bravo marathon");
    assert_eq!(bad.info["llmq"]["decision"], "unparsed");
    // The search's params string names the set; A7's is unchanged without one.
    assert_ne!(infer::recall_params_string("llmq", Some(&set)), infer::recall_params_string("llmq", None));
    assert!(infer::recall_params_string("llmq", Some(&set)).starts_with(&infer::recall_params_string("llmq", None)));
    assert!(!infer::recall_params_string("llmq", None).contains("a9"));
}
