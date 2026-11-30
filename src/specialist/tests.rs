//! Specialist packs: the catalogue, pack contents, and hire / ask / fire through the app layer
//! (hash:v1 embedder, no LLM, a temp data dir).

use std::collections::HashMap;
use std::path::Path;

use super::*;
use crate::answer::AnswerMode;
use crate::app::AskOptions;
use crate::knowledge::Confidence;
use crate::paths::HomeGuard;

const HASH: Option<&str> = Some(crate::embed::HASH_V1);

fn no_llm() -> AskOptions {
    AskOptions { no_llm: true, ..AskOptions::default() }
}

/// Facts per curriculum file, counted straight from the JSON on disk.
fn facts_on_disk(file: &str) -> usize {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("curricula").join(file);
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["topics"].as_array().unwrap().iter().map(|t| t["facts"].as_array().unwrap().len()).sum()
}

#[test]
fn every_curriculum_parses_and_matches_the_file_on_disk() {
    let all = catalog();
    assert_eq!(all.len(), 10);
    assert_eq!(names(), all.iter().map(|s| s.name).collect::<Vec<_>>());
    let files = [
        ("accounting", "accounting.json", 46),
        ("content-writer", "content-writer.json", 60),
        ("customer-support", "customer-support.json", 48),
        ("data-analyst", "data-analyst.json", 50),
        ("devops-engineer", "devops-engineer.json", 80),
        ("high-school-graduate", "high-school-graduate.json", 175),
        ("junior-react-dev", "junior-react-dev.json", 120),
        ("marketing", "marketing-specialist.json", 50),
        ("paralegal", "paralegal.json", 46),
        ("software-engineer", "software-engineer.json", 70),
    ];
    for (name, file, n) in files {
        let s = find(name).unwrap();
        assert_eq!(s.fact_count(), n, "{name}");
        assert_eq!(facts_on_disk(file), n, "{file} on disk (the binary embeds the same file)");
        assert_eq!(s.description(), format!("a knowledge pack of {n} curated facts about {}", s.about));
        assert!(s.topics.iter().all(|t| !t.facts.is_empty() && !t.title.is_empty()));
        assert!(s.topics.iter().flat_map(|t| &t.facts).all(|f| f.ends_with(['.', '!', '?'])), "{name}");
    }
}

#[test]
fn domain_packs_hold_only_their_own_facts() {
    // v0.6 templates mixed the 175 high-school facts into every domain brain. Every fact now
    // belongs to exactly one pack.
    let mut owner: HashMap<String, &str> = HashMap::new();
    for s in catalog() {
        for f in s.topics.iter().flat_map(|t| &t.facts) {
            if let Some(other) = owner.insert(f.to_lowercase(), s.name) {
                panic!("'{f}' is in both {other} and {}", s.name);
            }
        }
    }
    let accounting = find("accounting").unwrap();
    let all: Vec<&String> = accounting.topics.iter().flat_map(|t| &t.facts).collect();
    assert!(all.iter().all(|f| !f.contains("photosynthesis") && !f.contains("Pythagorean")));
    let hs = find("high-school-graduate").unwrap();
    assert!(hs.topics.iter().flat_map(|t| &t.facts).any(|f| f.starts_with("Photosynthesis is the process")));
}

#[test]
fn names_aliases_and_suffixes_resolve() {
    for (q, want) in [
        ("accounting", "accounting"),
        ("accounting-specialist", "accounting"),
        ("  Accounting ", "accounting"),
        ("marketing", "marketing"),
        ("marketing-specialist", "marketing"),
        ("software_engineer", "software-engineer"),
        ("software-engineer-specialist", "software-engineer"),
        ("devops", "devops-engineer"),
        ("react", "junior-react-dev"),
        ("high-school-graduate", "high-school-graduate"),
        ("paralegal-specialist", "paralegal"),
    ] {
        assert_eq!(find(q).map(|s| s.name).ok(), Some(want), "{q}");
    }
    let err = find("astrology").unwrap_err();
    assert!(matches!(&err, SpecialistError::Unknown { name } if name == "astrology"));
    let msg = err.to_string();
    assert!(msg.contains("astrology") && msg.contains("accounting, content-writer"), "{msg}");
    assert!(find("").is_err());
}

#[test]
fn topic_titles_read_as_headings() {
    let titles = |name: &str| -> Vec<String> { find(name).unwrap().topics.into_iter().map(|t| t.title).collect() };
    assert_eq!(titles("accounting")[0], "Bookkeeping fundamentals");
    assert!(titles("data-analyst").contains(&"SQL basics".to_string()));
    assert!(titles("devops-engineer").contains(&"CI/CD".to_string()));
    assert!(titles("junior-react-dev").contains(&"Next.js fundamentals".to_string()));
    assert!(titles("software-engineer").contains(&"Web and API fundamentals".to_string()));
    assert!(titles("high-school-graduate").contains(&"Science: biology".to_string()));
    assert!(titles("high-school-graduate").contains(&"Social studies: US history".to_string()));
}

#[test]
fn a_pack_document_is_one_chunk_per_fact() {
    let s = find("accounting").unwrap();
    let (doc, chunks) = s.document();
    assert_eq!(doc.source, "specialist:accounting");
    assert_eq!(doc.title, "Accounting");
    assert_eq!(doc.format, PACK_FORMAT_NAME);
    assert_eq!(doc.sections.len(), s.topics.len());
    assert_eq!(chunks.len(), 46);
    for (i, c) in chunks.iter().enumerate() {
        assert_eq!(c.ordinal as usize, i);
        assert_eq!(c.heading_path.len(), 1);
        assert!(c.embed_text.starts_with(&format!("Accounting > {}\n\n", c.heading_path[0])), "{}", c.embed_text);
        assert!(c.embed_text.ends_with(&c.text));
    }
    let tb = chunks.iter().find(|c| c.text.starts_with("A trial balance")).unwrap();
    assert_eq!(tb.heading_path, ["Bookkeeping fundamentals"]);
    assert_eq!(
        tb.text,
        "A trial balance lists all accounts and their balances to verify that total debits equal total credits."
    );
    // The hash is stable, and changes with any fact.
    assert_eq!(s.document().0.content_hash, doc.content_hash);
    let mut changed = s.clone();
    changed.topics[0].facts[0].push_str(" (edited)");
    assert_ne!(changed.document().0.content_hash, doc.content_hash);
    assert_ne!(find("paralegal").unwrap().document().0.content_hash, doc.content_hash);
}

#[test]
fn hire_ask_and_fire_through_the_app_layer() {
    let dir = tempfile::tempdir().unwrap();
    let _home = HomeGuard::new(dir.path());
    let s = find("accounting").unwrap();
    assert_eq!(s.state(), PackState::NotHired);
    assert!(matches!(s.ask("What is a trial balance?", &no_llm()), Err(SpecialistError::NotHired { name: "accounting" })));

    let r = s.hire(HASH).unwrap();
    assert_eq!(r.outcome, HireOutcome::Hired);
    assert_eq!((r.facts, r.embedder.as_str()), (46, "hash:v1"));
    assert_eq!(r.path, dir.path().join("specialists/accounting/knowledge.bin"));
    assert!(r.path.is_file());
    assert!(!dir.path().join("knowledge.bin").exists(), "the user's own store is untouched");
    match s.state() {
        PackState::Hired { embedder, facts, outdated, .. } => {
            assert_eq!((embedder.as_str(), facts, outdated), ("hash:v1", 46, false));
        }
        other => panic!("{other:?}"),
    }

    // Idempotent: nothing is rewritten.
    let before = std::fs::read(&r.path).unwrap();
    assert_eq!(s.hire(HASH).unwrap().outcome, HireOutcome::Unchanged);
    assert_eq!(std::fs::read(&r.path).unwrap(), before);

    // The pack's store is the same store `sage ask` reads: one source, one chunk per fact.
    let sage = s.open().unwrap();
    let sources = sage.sources().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!((sources[0].source.as_str(), sources[0].chunks), ("specialist:accounting", 46));

    let (a, retrieval) = s.ask("What is a trial balance?", &no_llm()).unwrap();
    assert_eq!(a.mode, AnswerMode::Extractive, "{a:?}");
    assert!(a.text.contains("A trial balance lists all accounts and their balances"), "{}", a.text);
    assert_eq!(a.citations[0].source, "specialist:accounting");
    assert_eq!(a.citations[0].heading_path, ["Bookkeeping fundamentals"]);
    assert_ne!(retrieval.confidence, Confidence::None);

    // Off-domain: abstains. (hash:v1 counts shared words like "the", so retrieval may rate
    // a fact Low; the extractive answer still finds no sentence that answers.)
    for q in ["Who painted the Mona Lisa?", "What is photosynthesis?"] {
        let (a, _) = s.ask(q, &no_llm()).unwrap();
        assert_eq!(a.mode, AnswerMode::Abstained, "{q}: {a:?}");
        assert!(a.citations.is_empty(), "{q}");
    }
    let (_, retrieval) = s.ask("Mongolian yak cheese recipes", &no_llm()).unwrap();
    assert_eq!(retrieval.confidence, Confidence::None);

    // A v0.6 template is reported and survives fire.
    let legacy = dir.path().join("templates/accounting-specialist.template");
    std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    std::fs::write(&legacy, b"v0.6 brain").unwrap();
    assert_eq!(s.legacy_files(), std::slice::from_ref(&legacy));
    assert_eq!(legacy_files_all(), std::slice::from_ref(&legacy));

    let f = s.fire().unwrap();
    assert_eq!(f.path, dir.path().join("specialists/accounting"));
    assert!(!f.path.exists());
    assert_eq!(f.legacy, std::slice::from_ref(&legacy));
    assert!(legacy.exists());
    assert_eq!(s.state(), PackState::NotHired);
    assert!(matches!(s.fire(), Err(SpecialistError::NotHired { .. })));
}

#[test]
fn a_changed_curriculum_or_embedder_rebuilds_the_pack() {
    let dir = tempfile::tempdir().unwrap();
    let _home = HomeGuard::new(dir.path());
    let s = find("paralegal").unwrap();
    assert_eq!(s.hire(HASH).unwrap().outcome, HireOutcome::Hired);

    // A binary that ships one more fact sees the pack as outdated and rebuilds it.
    let mut newer = s.clone();
    newer.topics[0].facts.push("Venue is the place where a case is heard.".into());
    assert!(matches!(newer.state(), PackState::Hired { outdated: true, .. }));
    let r = newer.hire(HASH).unwrap();
    assert_eq!((r.outcome, r.facts), (HireOutcome::Rebuilt, 47));
    assert!(matches!(newer.state(), PackState::Hired { outdated: false, facts: 47, .. }));
    let (a, _) = newer.ask("What is venue?", &no_llm()).unwrap();
    assert!(a.text.contains("Venue is the place"), "{}", a.text);
    assert_eq!(newer.hire(HASH).unwrap().outcome, HireOutcome::Unchanged);

    // An unknown embedder is refused before anything is written.
    let before = std::fs::read(s.knowledge_path()).unwrap();
    assert!(newer.hire(Some("nope:v0")).is_err());
    assert_eq!(std::fs::read(s.knowledge_path()).unwrap(), before);
}

#[test]
fn a_failed_hire_leaves_no_pack_directory() {
    let dir = tempfile::tempdir().unwrap();
    let _home = HomeGuard::new(dir.path());
    let s = find("marketing").unwrap();
    assert!(s.hire(Some("nope:v0")).is_err());
    assert!(!s.dir().exists());
    assert_eq!(s.state(), PackState::NotHired);
}

#[test]
fn a_hire_that_finds_the_pack_locked_leaves_the_other_hires_lock_alone() {
    let dir = tempfile::tempdir().unwrap();
    let _home = HomeGuard::new(dir.path());
    let s = find("accounting").unwrap();
    // Another hire is building the pack: it holds the lock in a directory it just created.
    let other = crate::knowledge::WriteLock::try_acquire(&s.knowledge_path()).unwrap();
    let e = s.hire(HASH).unwrap_err();
    assert!(e.to_string().contains("another sage process"), "{e}");
    assert!(other.lock_path().exists(), "the loser's cleanup must not delete the winner's lock file");
    // The other hire still holds a real lock: a third hire is refused too.
    assert!(s.hire(HASH).is_err());
    drop(other);
    assert_eq!(s.hire(HASH).unwrap().outcome, HireOutcome::Hired);
    // Fire removes everything, the lock file last.
    s.fire().unwrap();
    assert!(!s.dir().exists());
}

#[test]
fn an_unreadable_pack_is_reported_and_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let _home = HomeGuard::new(dir.path());
    let s = find("data-analyst").unwrap();
    s.hire(HASH).unwrap();
    std::fs::write(s.knowledge_path(), b"not a knowledge store").unwrap();
    assert!(matches!(s.state(), PackState::Unreadable { .. }), "{:?}", s.state());
    assert!(s.info().hired);
    assert!(s.hire(HASH).is_err());
    assert!(s.ask("What does the WHERE clause do?", &no_llm()).is_err());
    assert_eq!(std::fs::read(s.knowledge_path()).unwrap(), b"not a knowledge store");
    // Fire removes it; hiring again builds a fresh pack.
    s.fire().unwrap();
    assert_eq!(s.hire(HASH).unwrap().outcome, HireOutcome::Hired);
    let (a, _) = s.ask("What does the WHERE clause do?", &no_llm()).unwrap();
    assert!(a.text.contains("The WHERE clause filters rows"), "{}", a.text);
}
