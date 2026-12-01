//! Hermetic tests for answering: no network except a loopback mock server, no model
//! downloads, no writes outside temp dirs.

use std::sync::{Arc, Mutex};

use super::fake::FakeEngine;
use super::*;
use crate::inference::openai_compat::mock_server::{closed_port_url, MockServer, Reply};
use crate::inference::ChatRole;

// ── Fixtures ────────────────────────────────────────────────────────────────

fn hit(id: u64, title: &str, headings: &[&str], text: &str, relevance: Confidence) -> Hit {
    Hit {
        chunk_id: id,
        source: format!("/docs/{}.md", title.to_lowercase().replace(' ', "-")),
        title: title.to_string(),
        heading_path: headings.iter().map(|h| h.to_string()).collect(),
        text: text.to_string(),
        context: None,
        dense_score: Some(0.7),
        lexical_score: Some(3.0),
        rerank_score: None,
        score: 1.0 / id as f32,
        relevance,
        superseded_by: None,
    }
}

fn retrieval(query: &str, hits: Vec<Hit>, confidence: Confidence) -> RetrievalResult {
    RetrievalResult {
        query: query.to_string(),
        hits,
        confidence,
        elapsed_ms: 3,
    }
}

/// Three passages about a fictional project, best first.
fn kestrel_hits() -> Vec<Hit> {
    vec![
        hit(
            11,
            "Project Kestrel Charter",
            &["Project Kestrel", "Team"],
            "Project Kestrel is a data platform migration. The project is sponsored by the operations group. \
             Maria Okafor leads the project and chairs the weekly review. \
             The team has nine engineers and two designers.",
            Confidence::High,
        ),
        hit(
            12,
            "Project Kestrel Charter",
            &["Project Kestrel", "Timeline"],
            "The kickoff meeting took place in the main conference room. \
             The migration starts on 3 March 2025 and should finish by the end of June. \
             Weekly reviews happen every Thursday at 10:00.",
            Confidence::Medium,
        ),
        hit(
            13,
            "Kestrel Ops Runbook",
            &["Deployment", "Production"],
            "Production runs on kestrel-prod-01. The service listens on port 8443. \
             The servers are hosted in Oslo, in the Nordvik data centre.",
            Confidence::Medium,
        ),
    ]
}

fn kestrel(query: &str) -> RetrievalResult {
    retrieval(query, kestrel_hits(), Confidence::High)
}

fn user_prompt(messages: &[ChatMessage]) -> &str {
    let last = messages.last().expect("messages");
    assert_eq!(last.role, ChatRole::User);
    &last.content
}

/// The rendered sources section of a grounded prompt.
fn sources_section(prompt: &str) -> &str {
    let start = prompt.find("Sources:\n\n").expect("sources header") + "Sources:\n\n".len();
    let end = prompt.find("\n\nQuestion: ").expect("question");
    &prompt[start..end]
}

// ── Abstention before any LLM call ──────────────────────────────────────────

#[test]
fn confidence_none_abstains_without_calling_engine() {
    let engine = FakeEngine::must_not_be_called();
    let r = retrieval(
        "What is the capital of Peru?",
        kestrel_hits(),
        Confidence::None,
    );
    let a = answer(
        "What is the capital of Peru?",
        &r,
        Some(&engine),
        &AnswerOptions::default(),
    )
    .unwrap();
    assert_eq!(a.mode, AnswerMode::Abstained);
    assert_eq!(a.text, NOTHING_LEARNED);
    assert_eq!(a.text, "I haven't learned anything about that yet.");
    assert!(a.citations.is_empty());
    assert_eq!(a.engine, None);
    assert!(!a.uncited);
}

#[test]
fn no_hits_abstains_without_calling_engine() {
    let engine = FakeEngine::must_not_be_called();
    let r = retrieval("anything", vec![], Confidence::Medium);
    let a = answer("anything", &r, Some(&engine), &AnswerOptions::default()).unwrap();
    assert_eq!(a.mode, AnswerMode::Abstained);
    assert_eq!(a.text, NOTHING_LEARNED);

    // Extractive path too.
    let a = answer("anything", &r, None, &AnswerOptions::default()).unwrap();
    assert_eq!(a.mode, AnswerMode::Abstained);
    assert_eq!(a.text, NOTHING_LEARNED);
}

#[test]
fn streaming_abstention_reports_text_without_calling_engine() {
    let engine = FakeEngine::must_not_be_called();
    let r = retrieval("q", kestrel_hits(), Confidence::None);
    let got = Arc::new(Mutex::new(String::new()));
    let g = Arc::clone(&got);
    let a = answer_streaming(
        "q",
        &r,
        Some(&engine),
        &AnswerOptions::default(),
        &[],
        move |t| g.lock().unwrap().push_str(t),
    )
    .unwrap();
    assert_eq!(a.mode, AnswerMode::Abstained);
    assert_eq!(*got.lock().unwrap(), NOTHING_LEARNED);
}

// ── The grounded prompt ─────────────────────────────────────────────────────

#[test]
fn prompt_has_rules_numbered_sources_and_question() {
    let engine = FakeEngine::replying("Maria Okafor leads it [1].");
    let opts = AnswerOptions::default();
    answer(
        "Who leads Project Kestrel?",
        &kestrel("Who leads Project Kestrel?"),
        Some(&engine),
        &opts,
    )
    .unwrap();

    let calls = engine.calls();
    assert_eq!(calls.len(), 1);
    let (messages, max_tokens) = &calls[0];
    assert_eq!(*max_tokens, 400);
    assert_eq!(messages.len(), 2);

    let system = &messages[0];
    assert_eq!(system.role, ChatRole::System);
    assert!(
        system.content.contains("only the numbered sources"),
        "{}",
        system.content
    );
    assert!(system.content.contains("Do not use outside knowledge"));
    assert!(system.content.contains("[1]"));
    assert!(system
        .content
        .contains("reply exactly: I don't know based on what I've learned."));
    assert!(system.content.contains("brief"));

    let user = user_prompt(messages);
    let sources = sources_section(user);
    assert!(sources.starts_with(
        "[1] Project Kestrel Charter › Project Kestrel › Team\nProject Kestrel is a data platform migration."
    ), "{sources}");
    assert!(sources.contains(
        "\n\n[2] Project Kestrel Charter › Project Kestrel › Timeline\nThe kickoff meeting"
    ));
    assert!(sources.contains("\n\n[3] Kestrel Ops Runbook › Deployment › Production\nProduction runs on kestrel-prod-01."));
    assert!(!sources.contains("[4]"));
    assert!(user.contains("\n\nQuestion: Who leads Project Kestrel?"));
    // Best hit first.
    assert!(sources.find("[1]").unwrap() < sources.find("[2]").unwrap());
}

#[test]
fn prompt_uses_context_when_present_and_respects_budget() {
    let long = |w: &str| format!("{} ", w).repeat(200); // 200 words, 1000+ chars
    let mut hits = vec![
        hit(1, "Doc A", &["One"], &long("alpha"), Confidence::High),
        hit(2, "Doc B", &[], &long("beta"), Confidence::High),
        hit(
            3,
            "Doc C",
            &["Three"],
            "Short gamma passage.",
            Confidence::Medium,
        ),
        hit(4, "Doc D", &[], &long("delta"), Confidence::Low),
    ];
    hits[2].context = Some("Before gamma. Short gamma passage. After gamma.".into());
    let r = retrieval("q", hits, Confidence::High);
    let opts = AnswerOptions {
        max_context_chars: 2500,
        ..AnswerOptions::default()
    };
    let engine = FakeEngine::replying("x [1]");
    answer("q", &r, Some(&engine), &opts).unwrap();
    let calls = engine.calls();
    let sources = sources_section(user_prompt(&calls[0].0));
    assert!(
        sources.chars().count() <= 2500,
        "{} chars",
        sources.chars().count()
    );
    assert!(sources.contains("[1] Doc A › One\nalpha alpha"));
    assert!(sources.contains("[2] Doc B\nbeta"));
    // Doc C fits, with its wider context.
    assert!(sources.contains("[3] Doc C › Three\nBefore gamma. Short gamma passage. After gamma."));
    // Doc D doesn't fit any more.
    assert!(!sources.contains("delta"));
    assert!(!sources.contains("[4]"));
}

#[test]
fn oversized_first_source_is_truncated_not_dropped() {
    let text = "word ".repeat(2000);
    let r = retrieval(
        "q",
        vec![hit(1, "Big", &[], &text, Confidence::High)],
        Confidence::High,
    );
    let opts = AnswerOptions {
        max_context_chars: 1000,
        ..AnswerOptions::default()
    };
    let msgs = grounded_messages_with("q", &r, &[], &opts);
    let sources = sources_section(user_prompt(&msgs));
    assert!(sources.starts_with("[1] Big\nword word"));
    assert!(sources.ends_with('…'));
    assert!(
        sources.chars().count() <= 1000,
        "{}",
        sources.chars().count()
    );
}

#[test]
fn max_sources_and_min_relevance_limit_sources() {
    let hits: Vec<Hit> = (1..=8)
        .map(|i| {
            let rel = if i % 2 == 0 {
                Confidence::Low
            } else {
                Confidence::High
            };
            hit(
                i,
                &format!("Doc {i}"),
                &[],
                &format!("Passage number {i}."),
                rel,
            )
        })
        .collect();
    let r = retrieval("q", hits, Confidence::High);
    let msgs = grounded_messages("q", &r, &[]);
    let sources = sources_section(user_prompt(&msgs));
    assert!(sources.contains("[5] Doc 5"));
    assert!(!sources.contains("[6]"));

    let opts = AnswerOptions {
        min_hit_relevance: Confidence::Medium,
        ..AnswerOptions::default()
    };
    let msgs = grounded_messages_with("q", &r, &[], &opts);
    let sources = sources_section(user_prompt(&msgs));
    assert!(sources.contains("[1] Doc 1\n"));
    assert!(sources.contains("[2] Doc 3\n"), "{sources}");
    assert!(!sources.contains("Doc 2"));
}

#[test]
fn grounded_messages_keep_recent_history_only() {
    let mut history = vec![ChatMessage {
        role: ChatRole::System,
        content: "old system prompt".into(),
    }];
    for i in 0..10 {
        let role = if i % 2 == 0 {
            ChatRole::User
        } else {
            ChatRole::Assistant
        };
        history.push(ChatMessage {
            role,
            content: format!("turn {i}"),
        });
    }
    let msgs = grounded_messages("Where are the servers?", &kestrel("servers"), &history);
    assert_eq!(msgs.len(), 1 + MAX_HISTORY_MESSAGES + 1);
    assert_eq!(msgs[0].role, ChatRole::System);
    assert_eq!(msgs[0].content, system_rules());
    let kept: Vec<&str> = msgs[1..=MAX_HISTORY_MESSAGES]
        .iter()
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(
        kept,
        vec!["turn 4", "turn 5", "turn 6", "turn 7", "turn 8", "turn 9"]
    );
    let last = user_prompt(&msgs);
    assert!(last.contains("[1] Project Kestrel Charter"));
    assert!(last.contains("Question: Where are the servers?"));
    assert!(!msgs.iter().any(|m| m.content.contains("old system prompt")));
}

// ── Reading the reply ───────────────────────────────────────────────────────

#[test]
fn citations_map_to_hits_and_out_of_range_are_dropped() {
    let engine = FakeEngine::replying(
        "Maria Okafor leads it [1], from 3 March 2025 [2][7]; servers in Oslo [1-3].",
    );
    let a = answer("q", &kestrel("q"), Some(&engine), &AnswerOptions::default()).unwrap();
    assert_eq!(a.mode, AnswerMode::Generated);
    assert!(!a.uncited);
    assert_eq!(a.engine.as_deref(), Some("fake"));
    let got: Vec<(usize, u64)> = a.citations.iter().map(|c| (c.n, c.chunk_id)).collect();
    assert_eq!(got, vec![(1, 11), (2, 12), (3, 13)]);
    assert_eq!(a.citations[2].title, "Kestrel Ops Runbook");
    assert_eq!(
        a.citations[2].heading_path,
        vec!["Deployment", "Production"]
    );
    assert_eq!(a.citations[2].source, "/docs/kestrel-ops-runbook.md");
    assert_eq!(
        a.text,
        "Maria Okafor leads it [1], from 3 March 2025 [2][7]; servers in Oslo [1-3]."
    );
}

#[test]
fn citation_numbers_follow_prompt_numbering_not_retrieval_rank() {
    // Hit 2 is filtered out, so the prompt's [2] is the third retrieved hit.
    let mut hits = kestrel_hits();
    hits[1].relevance = Confidence::Low;
    let opts = AnswerOptions {
        min_hit_relevance: Confidence::Medium,
        ..AnswerOptions::default()
    };
    let engine = FakeEngine::replying("Port 8443 [2].");
    let a = answer(
        "q",
        &retrieval("q", hits, Confidence::High),
        Some(&engine),
        &opts,
    )
    .unwrap();
    assert_eq!(a.citations.len(), 1);
    assert_eq!(a.citations[0].n, 2);
    assert_eq!(a.citations[0].chunk_id, 13);
}

#[test]
fn dont_know_replies_become_abstentions() {
    for reply in [
        "I don't know based on what I've learned.",
        "I do not know.",
        "The sources don't mention her phone number.",
        "<think>Nothing about phones.</think>I don't know based on what I've learned.",
    ] {
        let engine = FakeEngine::replying(reply);
        let a = answer(
            "What is Maria's phone number?",
            &kestrel("q"),
            Some(&engine),
            &AnswerOptions::default(),
        )
        .unwrap();
        assert_eq!(a.mode, AnswerMode::Abstained, "{reply}");
        assert_eq!(a.text, DONT_KNOW, "{reply}");
        assert!(a.citations.is_empty());
        assert_eq!(a.engine.as_deref(), Some("fake"), "the engine was asked");
        assert_eq!(engine.calls().len(), 1);
    }
}

#[test]
fn uncited_generated_answer_is_flagged() {
    let engine = FakeEngine::replying("Maria Okafor leads the project.");
    let a = answer(
        "Who leads Project Kestrel?",
        &kestrel("q"),
        Some(&engine),
        &AnswerOptions::default(),
    )
    .unwrap();
    assert_eq!(a.mode, AnswerMode::Generated);
    assert!(a.uncited);
    assert!(a.citations.is_empty());

    // Only out-of-range citations: still uncited.
    let engine = FakeEngine::replying("Maria Okafor leads the project [9].");
    let a = answer("q", &kestrel("q"), Some(&engine), &AnswerOptions::default()).unwrap();
    assert!(a.uncited);
}

#[test]
fn engine_errors_and_empty_replies_are_errors() {
    let engine = FakeEngine::failing("HTTP 500: model crashed");
    let err = answer("q", &kestrel("q"), Some(&engine), &AnswerOptions::default()).unwrap_err();
    match &err {
        AnswerError::Engine(m) => assert!(
            m.contains("HTTP 500: model crashed") && m.contains("fake"),
            "{m}"
        ),
        other => panic!("expected Engine error, got {other:?}"),
    }

    for blank in ["   \n", "<think>out of tokens before answering"] {
        let engine = FakeEngine::replying(blank);
        let err = answer("q", &kestrel("q"), Some(&engine), &AnswerOptions::default()).unwrap_err();
        assert!(
            matches!(err, AnswerError::Engine(ref m) if m.contains("empty")),
            "{err}"
        );
    }
}

#[test]
fn streaming_forwards_tokens_and_parses_final_answer() {
    let engine = FakeEngine::replying("The service listens on port 8443 [3].");
    let got = Arc::new(Mutex::new(Vec::<String>::new()));
    let g = Arc::clone(&got);
    let history = vec![
        ChatMessage {
            role: ChatRole::User,
            content: "Hi".into(),
        },
        ChatMessage {
            role: ChatRole::Assistant,
            content: "Hello.".into(),
        },
    ];
    let a = answer_streaming(
        "Which port does production use?",
        &kestrel("q"),
        Some(&engine),
        &AnswerOptions::default(),
        &history,
        move |t| g.lock().unwrap().push(t.to_string()),
    )
    .unwrap();
    let tokens = got.lock().unwrap().clone();
    assert!(tokens.len() > 1, "streamed in pieces: {tokens:?}");
    assert_eq!(tokens.concat(), "The service listens on port 8443 [3].");
    assert_eq!(a.mode, AnswerMode::Generated);
    assert_eq!(a.citations.len(), 1);
    assert_eq!(a.citations[0].chunk_id, 13);

    let (messages, _) = &engine.calls()[0];
    assert_eq!(messages.len(), 4, "rules + 2 history + question");
    assert_eq!(messages[1].content, "Hi");
    assert_eq!(messages[2].content, "Hello.");
}

#[test]
fn streaming_dont_know_and_extractive() {
    let engine = FakeEngine::replying("I don't know based on what I've learned.");
    let a = answer_streaming(
        "q",
        &kestrel("q"),
        Some(&engine),
        &AnswerOptions::default(),
        &[],
        |_| {},
    )
    .unwrap();
    assert_eq!(a.mode, AnswerMode::Abstained);

    let got = Arc::new(Mutex::new(String::new()));
    let g = Arc::clone(&got);
    let q = "Where are the servers hosted?";
    let a = answer_streaming(
        q,
        &kestrel(q),
        None,
        &AnswerOptions::default(),
        &[],
        move |t| g.lock().unwrap().push_str(t),
    )
    .unwrap();
    assert_eq!(a.mode, AnswerMode::Extractive);
    assert_eq!(*got.lock().unwrap(), a.text);
}

#[test]
fn answer_serializes_with_lowercase_mode() {
    let engine = FakeEngine::replying("Port 8443 [3].");
    let a = answer("q", &kestrel("q"), Some(&engine), &AnswerOptions::default()).unwrap();
    let v = serde_json::to_value(&a).unwrap();
    assert_eq!(v["mode"], "generated");
    assert_eq!(v["text"], "Port 8443 [3].");
    assert_eq!(v["engine"], "fake");
    assert_eq!(v["uncited"], false);
    assert_eq!(v["citations"][0]["n"], 3);
    assert_eq!(v["citations"][0]["chunk_id"], 13);
    assert_eq!(v["citations"][0]["heading_path"][1], "Production");
    assert_eq!(
        serde_json::to_value(AnswerMode::Abstained).unwrap(),
        "abstained"
    );
    assert_eq!(
        serde_json::to_value(AnswerMode::Extractive).unwrap(),
        "extractive"
    );
}

// ── Extractive (no LLM) ─────────────────────────────────────────────────────

fn extract(q: &str) -> Answer {
    answer(q, &kestrel(q), None, &AnswerOptions::default()).unwrap()
}

fn assert_extracts(q: &str, sentence: &str, chunk_id: u64) {
    let a = extract(q);
    assert_eq!(a.mode, AnswerMode::Extractive, "{q}: {a:?}");
    assert_eq!(a.text, format!("{sentence} [1]"), "{q}");
    assert_eq!(a.citations.len(), 1);
    assert_eq!(a.citations[0].n, 1);
    assert_eq!(a.citations[0].chunk_id, chunk_id, "{q}");
    assert_eq!(a.engine, None);
    assert!(!a.uncited);
}

#[test]
fn extractive_who() {
    assert_extracts(
        "Who leads Project Kestrel?",
        "Maria Okafor leads the project and chairs the weekly review.",
        11,
    );
}

#[test]
fn extractive_when() {
    assert_extracts(
        "When does the migration start?",
        "The migration starts on 3 March 2025 and should finish by the end of June.",
        12,
    );
}

#[test]
fn extractive_how_many() {
    assert_extracts(
        "How many engineers are on the team?",
        "The team has nine engineers and two designers.",
        11,
    );
}

#[test]
fn extractive_where() {
    assert_extracts(
        "Where are the servers hosted?",
        "The servers are hosted in Oslo, in the Nordvik data centre.",
        13,
    );
}

#[test]
fn extractive_exact_term() {
    assert_extracts(
        "Which port does the service listen on?",
        "The service listens on port 8443.",
        13,
    );
}

#[test]
fn extractive_uses_heading_for_bare_paragraphs() {
    // The answer paragraph never says "rollback"; only its heading does.
    let hits = vec![
        hit(
            21,
            "Ops Runbook",
            &["Kestrel", "Deployment"],
            "Deploy with the release script. The script tags the build and notifies the channel.",
            Confidence::High,
        ),
        hit(
            22,
            "Ops Runbook",
            &["Kestrel", "Rollback"],
            "Stop the canary first. Expect the whole procedure to take about seven minutes.",
            Confidence::High,
        ),
    ];
    let q = "How long does a Kestrel rollback take?";
    let a = answer(
        q,
        &retrieval(q, hits, Confidence::High),
        None,
        &AnswerOptions::default(),
    )
    .unwrap();
    assert_eq!(a.mode, AnswerMode::Extractive, "{a:?}");
    assert_eq!(
        a.text,
        "Expect the whole procedure to take about seven minutes. [1]"
    );
    assert_eq!(a.citations[0].chunk_id, 22);
}

#[test]
fn extractive_appends_a_continuing_sentence() {
    let hits = vec![hit(
        31,
        "Handbook",
        &["Backups"],
        "Tomas Ferreira maintains the backup scripts. He also rotates the storage keys every month. \
         The office closes at six.",
        Confidence::High,
    )];
    let q = "Who maintains the backup scripts?";
    let a = answer(
        q,
        &retrieval(q, hits, Confidence::High),
        None,
        &AnswerOptions::default(),
    )
    .unwrap();
    assert_eq!(
        a.text,
        "Tomas Ferreira maintains the backup scripts. He also rotates the storage keys every month. [1]"
    );
}

#[test]
fn extractive_abstains_below_floor() {
    // Near-miss: the passages are about Maria Okafor but never give a phone number.
    let a = extract("What is Maria Okafor's phone number?");
    assert_eq!(a.mode, AnswerMode::Abstained, "{a:?}");
    assert_eq!(a.text, DONT_KNOW);
    assert!(a.citations.is_empty());

    // The entity matches, but nothing says when it was founded ("weekly" is a time word,
    // so the answer-type cue alone must not carry it over the floor).
    let a = extract("When was Project Kestrel founded?");
    assert_eq!(a.mode, AnswerMode::Abstained, "{a:?}");

    // Nothing in the passages relates to the question at all.
    let a = extract("How tall is the lighthouse in Bergen?");
    assert_eq!(a.mode, AnswerMode::Abstained, "{a:?}");

    // A question with no content words can't be matched.
    let a = extract("What is it?");
    assert_eq!(a.mode, AnswerMode::Abstained, "{a:?}");
}

#[test]
fn extractive_floor_is_tunable() {
    let q = "What is Maria Okafor's phone number?";
    let mut opts = AnswerOptions::default();
    opts.extractive.floor = 0.0;
    let a = answer(q, &kestrel(q), None, &opts).unwrap();
    assert_eq!(
        a.mode,
        AnswerMode::Extractive,
        "with no floor the best sentence is returned"
    );
    assert!(a.text.contains("Maria Okafor"), "{}", a.text);

    let q = "Where are the servers hosted?";
    opts.extractive.floor = 10.0;
    let a = answer(q, &kestrel(q), None, &opts).unwrap();
    assert_eq!(a.mode, AnswerMode::Abstained);
}

// ── Engine selection (loopback mock only) ───────────────────────────────────

fn ollama_mock(tags: &'static str, thinking: &'static [&'static str]) -> MockServer {
    MockServer::start(move |req| match req.path.as_str() {
        "/api/tags" => Reply::json(200, tags),
        "/api/show" => {
            let model = req.json()["model"].as_str().unwrap_or("").to_string();
            if thinking.contains(&model.as_str()) {
                Reply::json(200, r#"{"capabilities":["completion","thinking"]}"#)
            } else if model.contains("embed") {
                Reply::json(200, r#"{"capabilities":["embedding"]}"#)
            } else {
                Reply::json(200, r#"{"capabilities":["completion","tools"]}"#)
            }
        }
        "/api/chat" => Reply::json(
            200,
            r#"{"message":{"role":"assistant","content":"The servers are in Oslo [3]."},"done":true}"#,
        ),
        _ => Reply::json(404, r#"{"error":"no such endpoint"}"#),
    })
}

const TAGS: &str = r#"{"models":[
    {"name":"nomic-embed-text:latest","size":274302450},
    {"name":"glm-5.3:cloud","size":293,"remote_host":"https://ollama.com"},
    {"name":"llama3.2:3b","size":2019393189},
    {"name":"qwen2.5:7b","size":4683087332}]}"#;

fn llm(provider: LlmProvider, base_url: Option<&str>, model: Option<&str>) -> LlmConfig {
    LlmConfig {
        provider,
        base_url: base_url.map(str::to_string),
        model: model.map(str::to_string),
        ..LlmConfig::default()
    }
}

#[test]
fn provider_none_selects_nothing() {
    assert!(select_engine(&LlmConfig::none()).unwrap().is_none());
}

#[test]
fn auto_with_nothing_listening_is_extractive() {
    let url = closed_port_url();
    let cfg = llm(LlmProvider::Auto, Some(&url), None);
    assert!(select_engine(&cfg).unwrap().is_none());
}

#[test]
fn explicit_ollama_unreachable_is_an_error() {
    let url = closed_port_url();
    let err = select_engine(&llm(LlmProvider::Ollama, Some(&url), None))
        .err()
        .unwrap();
    assert!(
        matches!(err, AnswerError::Unavailable(ref m) if m.contains(&url)),
        "{err}"
    );
}

#[test]
fn auto_picks_preferred_local_chat_model_and_answers_with_it() {
    let server = ollama_mock(TAGS, &[]);
    let cfg = llm(LlmProvider::Auto, Some(&server.url), None);
    let engine = select_engine(&cfg).unwrap().expect("an engine");
    assert_eq!(engine.name(), "Ollama (qwen2.5:7b)");
    assert!(
        !server.requests().iter().any(|r| r.path == "/api/pull"),
        "selection must never pull a model"
    );

    let q = "Where are the servers hosted?";
    let a = answer(
        q,
        &kestrel(q),
        Some(engine.as_ref()),
        &AnswerOptions::from_llm_config(&cfg),
    )
    .unwrap();
    assert_eq!(a.mode, AnswerMode::Generated);
    assert_eq!(a.text, "The servers are in Oslo [3].");
    assert_eq!(a.citations[0].chunk_id, 13);
    assert_eq!(a.engine.as_deref(), Some("Ollama (qwen2.5:7b)"));

    let chat = server
        .requests()
        .into_iter()
        .find(|r| r.path == "/api/chat")
        .unwrap();
    let body = chat.json();
    assert_eq!(body["model"], "qwen2.5:7b");
    assert_eq!(body["options"]["num_predict"], 400);
    assert_eq!(body["options"]["num_ctx"], 8192);
    assert!((body["options"]["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-6);
    assert!(body.get("think").is_none(), "not a thinking model: {body}");
}

#[test]
fn thinking_model_is_asked_not_to_think() {
    let server = ollama_mock(
        r#"{"models":[{"name":"qwen3.5:4b","size":3400000000}]}"#,
        &["qwen3.5:4b"],
    );
    let engine = select_engine(&llm(LlmProvider::Ollama, Some(&server.url), None))
        .unwrap()
        .unwrap();
    engine
        .chat(
            &[ChatMessage {
                role: ChatRole::User,
                content: "hi".into(),
            }],
            10,
        )
        .unwrap();
    let chat = server
        .requests()
        .into_iter()
        .find(|r| r.path == "/api/chat")
        .unwrap();
    assert_eq!(chat.json()["think"], false);
}

#[test]
fn only_embedding_and_cloud_models_means_no_engine() {
    let tags = r#"{"models":[
        {"name":"nomic-embed-text:latest","size":274302450},
        {"name":"kimi-k2.5:cloud","size":340,"remote_host":"https://ollama.com:443"}]}"#;
    let server = ollama_mock(tags, &[]);
    assert!(
        select_engine(&llm(LlmProvider::Auto, Some(&server.url), None))
            .unwrap()
            .is_none()
    );
    let err = select_engine(&llm(LlmProvider::Ollama, Some(&server.url), None))
        .err()
        .unwrap();
    assert!(
        matches!(err, AnswerError::Unavailable(ref m) if m.contains("no local chat model") && m.contains("kimi-k2.5:cloud")),
        "{err}"
    );
}

#[test]
fn explicitly_configured_models() {
    let server = ollama_mock(TAGS, &[]);
    // A cloud model is used when named explicitly.
    let e = select_engine(&llm(
        LlmProvider::Ollama,
        Some(&server.url),
        Some("glm-5.3:cloud"),
    ))
    .unwrap()
    .unwrap();
    assert_eq!(e.name(), "Ollama (glm-5.3:cloud)");
    // A configured model that isn't installed is an error (never pulled).
    let err = select_engine(&llm(
        LlmProvider::Ollama,
        Some(&server.url),
        Some("mistral:7b"),
    ))
    .err()
    .unwrap();
    assert!(
        matches!(err, AnswerError::Unavailable(ref m) if m.contains("mistral:7b") && m.contains("not installed")),
        "{err}"
    );
    // An embedding model can't chat.
    let err = select_engine(&llm(
        LlmProvider::Ollama,
        Some(&server.url),
        Some("nomic-embed-text"),
    ))
    .err()
    .unwrap();
    assert!(
        matches!(err, AnswerError::Unavailable(ref m) if m.contains("can't generate")),
        "{err}"
    );
    assert!(!server.requests().iter().any(|r| r.path == "/api/pull"));
}

#[test]
fn openai_compatible_needs_base_url_and_model() {
    let err = select_engine(&llm(LlmProvider::OpenAiCompatible, None, Some("m")))
        .err()
        .unwrap();
    assert!(
        matches!(err, AnswerError::Config(ref m) if m.contains("base_url")),
        "{err}"
    );
    let err = select_engine(&llm(
        LlmProvider::OpenAiCompatible,
        Some("http://localhost:1234"),
        None,
    ))
    .err()
    .unwrap();
    assert!(
        matches!(err, AnswerError::Config(ref m) if m.contains("model")),
        "{err}"
    );
}

#[test]
fn openai_compatible_key_comes_from_the_named_env_var() {
    let server = MockServer::start(|_| {
        Reply::json(200, r#"{"choices":[{"message":{"content":"Oslo [3]."}}]}"#)
    });
    let var = "SAGE_ANSWER_TEST_KEY_7F3A91";
    let missing = LlmConfig {
        api_key_env: Some("SAGE_ANSWER_TEST_KEY_UNSET_52C0".into()),
        ..llm(
            LlmProvider::OpenAiCompatible,
            Some(&format!("{}/v1", server.url)),
            Some("local-model"),
        )
    };
    let err = select_engine(&missing).err().unwrap();
    assert!(
        matches!(err, AnswerError::Config(ref m) if m.contains("SAGE_ANSWER_TEST_KEY_UNSET_52C0")),
        "{err}"
    );

    // SAFETY-free in edition 2021; the variable name is unique to this test.
    std::env::set_var(var, "sk-local-abc");
    let cfg = LlmConfig {
        api_key_env: Some(var.into()),
        ..missing.clone()
    };
    let engine = select_engine(&cfg).unwrap().unwrap();
    std::env::remove_var(var);
    let q = "Where are the servers hosted?";
    let a = answer(
        q,
        &kestrel(q),
        Some(engine.as_ref()),
        &AnswerOptions::default(),
    )
    .unwrap();
    assert_eq!(a.text, "Oslo [3].");
    let req = &server.requests()[0];
    assert_eq!(req.path, "/v1/chat/completions");
    assert_eq!(req.header("authorization"), Some("Bearer sk-local-abc"));
    assert_eq!(req.json()["model"], "local-model");
}

// ── Remote notice ───────────────────────────────────────────────────────────

#[test]
fn remote_notice_only_when_passages_leave_the_machine() {
    for url in [
        "http://localhost:1234/v1",
        "http://127.0.0.1:8080",
        "http://[::1]:8000",
        "127.0.0.2:5000",
    ] {
        assert_eq!(
            remote_notice(&llm(LlmProvider::OpenAiCompatible, Some(url), Some("m"))),
            None,
            "{url}"
        );
    }
    assert_eq!(
        remote_notice(&llm(
            LlmProvider::OpenAiCompatible,
            Some("https://api.example.com/v1"),
            Some("m")
        )),
        Some(
            "Note: passages from your knowledge are sent to api.example.com to generate answers."
                .to_string()
        )
    );
    assert_eq!(
        remote_notice(&llm(
            LlmProvider::Ollama,
            Some("http://192.168.1.20:11434"),
            None
        )),
        Some(
            "Note: passages from your knowledge are sent to 192.168.1.20 to generate answers."
                .to_string()
        )
    );
    assert_eq!(
        remote_notice(&llm(
            LlmProvider::Ollama,
            Some("http://localhost:11434"),
            Some("qwen2.5:7b")
        )),
        None
    );
    // Ollama cloud models forward prompts even through a local server.
    assert_eq!(
        remote_notice(&llm(
            LlmProvider::Ollama,
            Some("http://localhost:11434"),
            Some("glm-5.3:cloud")
        )),
        Some(
            "Note: passages from your knowledge are sent to ollama.com to generate answers."
                .to_string()
        )
    );
    let none = LlmConfig {
        base_url: Some("https://api.example.com".into()),
        ..LlmConfig::none()
    };
    assert_eq!(remote_notice(&none), None);
    // Plain http to a public host says it is unencrypted.
    assert_eq!(
        remote_notice(&llm(LlmProvider::OpenAiCompatible, Some("http://api.example.com/v1"), Some("m"))),
        Some("Note: passages from your knowledge are sent to api.example.com to generate answers, unencrypted (plain http).".to_string())
    );
}

#[test]
fn a_cloud_model_under_a_local_name_is_announced() {
    // `ollama cp gpt-oss:120b-cloud my-assistant`: no cloud tag, but /api/tags says remote.
    let server = ollama_mock(
        r#"{"models":[{"name":"my-assistant:latest","size":400,"remote_host":"https://ollama.com:443","remote_model":"gpt-oss:120b"}]}"#,
        &[],
    );
    let cfg = llm(LlmProvider::Ollama, Some(&server.url), Some("my-assistant"));
    assert_eq!(remote_notice(&cfg), None, "the name alone doesn't tell");
    let engine = select_engine(&cfg).unwrap().expect("an engine");
    assert_eq!(
        crate::answer::remote_notice_for(&cfg, engine.as_ref()),
        Some("Note: passages from your knowledge are sent to ollama.com to generate answers.".to_string())
    );
    // A local model through the same server: no notice.
    let server = ollama_mock(TAGS, &[]);
    let cfg = llm(LlmProvider::Ollama, Some(&server.url), Some("qwen2.5:7b"));
    let engine = select_engine(&cfg).unwrap().unwrap();
    assert_eq!(crate::answer::remote_notice_for(&cfg, engine.as_ref()), None);
}

#[test]
fn an_api_key_never_goes_over_plain_http_to_a_public_host() {
    let var = "SAGE_TEST_HTTP_KEY_PLAIN";
    // SAFETY: a variable only this test reads.
    unsafe { std::env::set_var(var, "sk-SECRET-XYZ") };
    let mut cfg = llm(LlmProvider::OpenAiCompatible, Some("http://api.example.com/v1"), Some("m"));
    cfg.api_key_env = Some(var.into());
    match select_engine(&cfg) {
        Err(AnswerError::Config(m)) => assert!(m.contains("plain http") && !m.contains("SECRET"), "{m}"),
        other => panic!("expected a config error, got {:?}", other.map(|e| e.map(|e| e.name().to_string()))),
    }
    cfg.allow_insecure_http = true;
    assert!(select_engine(&cfg).unwrap().is_some(), "explicitly allowed");
    // A LAN server over http is fine, and a scheme-less hosted URL becomes https.
    cfg.allow_insecure_http = false;
    cfg.base_url = Some("http://192.168.1.50:18933/v1".into());
    assert!(select_engine(&cfg).unwrap().is_some());
    cfg.base_url = Some("api.together.xyz/v1".into());
    assert_eq!(cfg.base_url().as_deref(), Some("https://api.together.xyz/v1"));
    assert!(select_engine(&cfg).unwrap().is_some());
}

#[test]
fn credentials_are_not_echoed_in_errors() {
    // A key typed into api_key_env.
    let mut cfg = llm(LlmProvider::OpenAiCompatible, Some("http://localhost:1/v1"), Some("m"));
    cfg.api_key_env = Some("sk-proj-REALKEY123456".into());
    let e = select_engine(&cfg).err().unwrap().to_string();
    assert!(e.contains("NAME of an environment variable") && !e.contains("REALKEY"), "{e}");
    // A password in the URL (basic-auth proxy in front of Ollama).
    let url = closed_port_url().replace("http://", "http://admin:hunter2pw@");
    let e = select_engine(&llm(LlmProvider::Ollama, Some(&url), None)).err().unwrap().to_string();
    assert!(!e.contains("hunter2pw") && !e.contains("admin:"), "{e}");
}

// ── Amendment A7: the inference note (research build) ──────────────────────────────────────

#[cfg(feature = "cube")]
#[test]
fn the_inference_note_goes_after_the_sources_only_when_both_passages_are_numbered_sources() {
    let r = kestrel("Who leads the project that runs on kestrel-prod-01?");
    let opts = AnswerOptions::default();
    let note = InferenceNote { a: 13, b: 11, statement: "Maria Okafor leads the project whose servers run on kestrel-prod-01.".into() };
    // Both chunks are numbered sources ([3] and [1]): the note's two lines, numbers ascending,
    // after the sources and before the question.
    let engine = FakeEngine::replying("Maria Okafor [1][3].");
    let (a, outcome) = answer_with_inference(&r.query, &r, Some(&engine), &opts, Some(&note)).unwrap();
    assert_eq!((outcome, a.mode), ("added", AnswerMode::Generated));
    let calls = engine.calls();
    let prompt = user_prompt(&calls[0].0);
    let lines = "SAGE inferred while dreaming (from [1] and [3]): Maria Okafor leads the project whose servers run on kestrel-prod-01.\n\
                 This is SAGE's own inference from sources [1] and [3], not a source; if you use it, cite [1] and [3].";
    assert!(prompt.contains(&format!("in the Nordvik data centre.\n\n{lines}\n\nQuestion: ")), "{prompt}");
    // Everything else is the plain prompt.
    let plain_engine = FakeEngine::replying("Maria Okafor [1][3].");
    answer(&r.query, &r, Some(&plain_engine), &opts).unwrap();
    let plain_calls = plain_engine.calls();
    let plain_prompt = user_prompt(&plain_calls[0].0);
    assert_eq!(prompt.replace(&format!("\n\n{lines}"), ""), plain_prompt);
    assert_eq!(calls[0].0[0].content, plain_calls[0].0[0].content, "the system rules are unchanged");
    // Without a note, or when a chunk isn't a numbered source, the prompt is exactly the plain one.
    for (n, why, max_sources) in [(None, "no_memory", 5), (Some(&note), "not_numbered_sources", 2)] {
        let e = FakeEngine::replying("Maria Okafor [1].");
        let o = AnswerOptions { max_sources, ..AnswerOptions::default() };
        let (_, outcome) = answer_with_inference(&r.query, &r, Some(&e), &o, n).unwrap();
        assert_eq!(outcome, why);
        let p = FakeEngine::replying("Maria Okafor [1].");
        answer(&r.query, &r, Some(&p), &o).unwrap();
        assert_eq!(user_prompt(&e.calls()[0].0), user_prompt(&p.calls()[0].0));
    }
    // Extractive answers never use statements; nothing to answer from calls nothing.
    let (a, outcome) = answer_with_inference(&r.query, &r, None, &opts, Some(&note)).unwrap();
    assert_eq!((outcome, a.mode == AnswerMode::Generated), ("no_llm", false));
    let none = retrieval("q", kestrel_hits(), Confidence::None);
    let (a, outcome) = answer_with_inference("q", &none, Some(&FakeEngine::must_not_be_called()), &opts, Some(&note)).unwrap();
    assert_eq!((outcome, a.mode), ("nothing_to_answer", AnswerMode::Abstained));
}
