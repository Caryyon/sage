//! Unit tests for the app layer. Every test runs in its own temp data dir (`HomeGuard`), with
//! the `hash:v1` embedder and `[llm] provider = "none"`: no model downloads, no Ollama.

use super::*;
use crate::config::LlmConfig;
use crate::hdc::HdcStore;
use crate::paths::HomeGuard;
use std::sync::Mutex as StdMutex;

struct Env {
    dir: tempfile::TempDir,
    docs: PathBuf,
    _home: HomeGuard,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = HomeGuard::new(dir.path().join("data"));
    let docs = dir.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    Env { dir, docs, _home: home }
}

impl Env {
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.docs.join(name);
        fs::write(&p, text).unwrap();
        p
    }
}

fn no_llm() -> SageConfig {
    SageConfig { llm: LlmConfig::none(), ..SageConfig::default() }
}

/// A `Sage` on the thread's temp data dir whose notices are captured.
fn sage() -> (Sage, Arc<StdMutex<Vec<String>>>) {
    let notices = Arc::new(StdMutex::new(Vec::new()));
    let sink = Arc::clone(&notices);
    let s = Sage::open()
        .unwrap()
        .with_config(no_llm())
        .with_notice_sink(move |m| sink.lock().unwrap().push(m.to_string()));
    (s, notices)
}

fn hash_learn() -> LearnOptions {
    LearnOptions { embedder: Some(embed::HASH_V1.into()), ..LearnOptions::default() }
}

const HERON: &str = "# Heron Guide\n\n## Staging\n\nStaging listens on port 7311.\n\n## Production\n\nProduction listens on port 7411 and needs a change ticket.\n";
const MEMO: &str = "Lab memo\n\nThe wet lab moves to the Corrin Building in May. Questions go to the facilities desk on extension 4471.\n";

// ── snippet / presentation ──────────────────────────────────────────────────────────────────

#[test]
fn snippet_centres_on_query_terms_not_the_start() {
    let filler = "lorem ipsum dolor sit amet ".repeat(30);
    let text = format!("{filler}The backup generator is serviced by Brennock every March. {filler}");
    let s = snippet(&text, "Who services the backup generator?", 120);
    assert!(s.contains("backup generator is serviced by Brennock"), "{s}");
    assert!(s.starts_with("… ") && s.ends_with(" …"), "cut on both sides: {s}");
    assert!(s.chars().count() <= 120 + 4, "{} chars: {s}", s.chars().count());
    // The match sits in the middle, not at an edge.
    let pos = s.find("backup").unwrap();
    assert!(pos > 20 && pos < s.len() - 40, "centred: {s}");
}

#[test]
fn snippet_prefers_the_stretch_with_most_distinct_terms() {
    let text = format!(
        "{} port appears alone here. {} Production listens on port 7411 today. {}",
        "alpha ".repeat(40),
        "beta ".repeat(40),
        "gamma ".repeat(40)
    );
    let s = snippet(&text, "production port 7411", 80);
    assert!(s.contains("Production listens on port 7411"), "{s}");
}

#[test]
fn snippet_without_matches_is_the_beginning_and_short_text_is_whole() {
    let text = "First words here.\n\nThen   more   words follow after that, and more, and more, and more.";
    let s = snippet(text, "zebra", 30);
    assert!(s.starts_with("First words here."), "{s}");
    assert!(s.ends_with(" …"), "{s}");
    assert_eq!(snippet("Short\ntext  here.", "text", 200), "Short text here.");
    assert_eq!(snippet("", "x", 50), "");
    // Plurals match singular query terms.
    let s = snippet(&format!("{} six upright freezers stand there {}", "a ".repeat(60), "b ".repeat(60)), "freezer", 40);
    assert!(s.contains("freezers"), "{s}");
}

#[test]
fn terminal_safe_drops_escape_sequences_but_keeps_text_and_layout() {
    assert_eq!(terminal_safe("Attacker \u{1b}]52;c;ZWNobw==\u{7} note\u{9b}[2J\n\tindented"), "Attacker ]52;c;ZWNobw== note[2J\n\tindented");
    assert!(matches!(terminal_safe("plain text"), std::borrow::Cow::Borrowed(_)));
}

#[test]
fn display_title_joins_headings() {
    assert_eq!(display_title("Guide", &["Deploy".into(), "Rollback".into()]), "Guide › Deploy › Rollback");
    assert_eq!(display_title("Guide", &[]), "Guide");
    assert_eq!(display_title("", &["Only".into()]), "Only");
}

// ── learn / search / ask ────────────────────────────────────────────────────────────────────

#[test]
fn learn_search_and_ask_with_the_hash_embedder() {
    let e = env();
    let heron = e.write("heron.md", HERON);
    let memo = e.write("memo.txt", MEMO);
    let (mut s, notices) = sage();
    let r = s.learn(&[heron.clone(), memo.clone()], &hash_learn()).unwrap();
    assert_eq!((r.added, r.failed, r.unchanged), (2, 0, 0), "{r:?}");
    assert_eq!(r.embedder, "hash:v1");
    assert!(r.saved && r.chunks_added >= 2);
    assert_eq!(r.store.sources, 2);
    assert!(e.data().join(KNOWLEDGE_FILE).exists());
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());

    let res = s.search("7411", &SearchOptions::default()).unwrap();
    assert!(res.confidence > Confidence::None);
    assert!(res.hits[0].text.contains("7411"), "{:?}", res.hits[0]);
    assert_eq!(res.hits[0].heading_path, vec!["Production".to_string()]);
    assert_eq!(res.hits[0].source, fs::canonicalize(&heron).unwrap().to_string_lossy());

    // A fresh Sage (new process) sees the same store; lexical-only works too.
    let (s2, _) = sage();
    let lex = s2.search("extension 4471", &SearchOptions { limit: 3, lexical_only: true }).unwrap();
    assert!(lex.hits[0].text.contains("4471"));

    let (a, retrieval) = s2.ask("Which port does Heron production listen on?", &AskOptions { no_llm: true, ..AskOptions::default() }).unwrap();
    assert_eq!(a.mode, answer::AnswerMode::Extractive, "{a:?}");
    assert!(a.text.contains("7411"), "{}", a.text);
    assert_eq!(a.citations[0].source, res.hits[0].source);
    assert!(!retrieval.hits.is_empty());
    assert!(!s2.access_log_path().exists(), "record_access is off by default");
}

#[test]
fn relearn_unchanged_is_a_no_op_and_changed_replaces() {
    let e = env();
    let memo = e.write("memo.txt", MEMO);
    let (mut s, _) = sage();
    s.learn(std::slice::from_ref(&memo), &hash_learn()).unwrap();
    let store_path = e.data().join(KNOWLEDGE_FILE);
    let before = fs::read(&store_path).unwrap();
    let mtime = fs::metadata(&store_path).unwrap().modified().unwrap();

    let r = s.learn(std::slice::from_ref(&memo), &LearnOptions::default()).unwrap();
    assert_eq!((r.unchanged, r.added, r.replaced), (1, 0, 0), "{r:?}");
    assert!(!r.saved, "nothing changed, nothing written");
    assert_eq!(fs::read(&store_path).unwrap(), before);
    assert_eq!(fs::metadata(&store_path).unwrap().modified().unwrap(), mtime);

    fs::write(&memo, MEMO.replace("4471", "5582")).unwrap();
    let r = s.learn(std::slice::from_ref(&memo), &LearnOptions::default()).unwrap();
    assert_eq!(r.replaced, 1, "{r:?}");
    assert!(matches!(r.files[0].outcome, FileOutcome::Replaced { removed, chunks } if removed >= 1 && chunks >= 1));
    let hits = s.search("extension 5582", &SearchOptions::default()).unwrap().hits;
    assert!(hits[0].text.contains("5582"));
    let old = s.search("4471", &SearchOptions::default()).unwrap();
    assert!(old.hits.iter().all(|h| !h.text.contains("4471")), "old fact gone: {old:?}");
    assert_eq!(s.sources().unwrap().len(), 1);
}

#[test]
fn one_bad_file_does_not_lose_the_others() {
    let e = env();
    let good = e.write("good.md", HERON);
    let empty = e.write("empty.txt", "");
    let missing = e.docs.join("missing.md");
    let unsupported = e.write("notes.docx", "binary-ish");
    let (mut s, _) = sage();
    let r = s.learn(&[good.clone(), empty.clone(), missing.clone(), unsupported.clone()], &hash_learn()).unwrap();
    assert_eq!((r.added, r.failed, r.skipped), (1, 1, 2), "{:#?}", r.files);
    let failed: Vec<&FileReport> = r.files.iter().filter(|f| matches!(f.outcome, FileOutcome::Failed { .. })).collect();
    assert_eq!(failed.len(), 1);
    assert!(failed[0].path.ends_with("missing.md"));
    let empty_report = r.files.iter().find(|f| f.path.ends_with("empty.txt")).unwrap();
    assert!(
        matches!(&empty_report.outcome, FileOutcome::Skipped { reason } if reason.contains("no text")),
        "an empty file is skipped with its reason: {empty_report:?}"
    );
    assert!(r.saved);
    assert_eq!(s.sources().unwrap().len(), 1);
}

#[test]
fn directories_are_walked_and_boring_skips_only_counted() {
    let e = env();
    e.write("a.md", HERON);
    e.write("b.txt", MEMO);
    e.write("c.rs", "fn main() {}");
    fs::create_dir_all(e.docs.join("sub")).unwrap();
    fs::write(e.docs.join("sub/d.txt"), "Sub file about walnut trees in the orchard.").unwrap();
    let (mut s, _) = sage();
    let flat = s.learn(std::slice::from_ref(&e.docs), &hash_learn()).unwrap();
    assert_eq!(flat.added, 2, "{:#?}", flat.files);
    assert!(flat.ignored >= 2, "c.rs and sub/ are counted, not listed: {}", flat.ignored);
    assert!(flat.files.iter().all(|f| !f.path.ends_with("c.rs")));
    let deep = s.learn(std::slice::from_ref(&e.docs), &LearnOptions { recursive: true, ..LearnOptions::default() }).unwrap();
    assert_eq!((deep.added, deep.unchanged), (1, 2), "{:#?}", deep.files);
}

#[test]
fn importance_is_recorded_and_survives_relearning() {
    let e = env();
    let memo = e.write("memo.txt", MEMO);
    let (mut s, _) = sage();
    s.learn(std::slice::from_ref(&memo), &LearnOptions { important: true, ..hash_learn() }).unwrap();
    let src = fs::canonicalize(&memo).unwrap().to_string_lossy().into_owned();
    assert_eq!(s.store().unwrap().unwrap().source_importance(&src), Some(IMPORTANCE_MARKED));
    fs::write(&memo, MEMO.replace("May", "June")).unwrap();
    s.learn(std::slice::from_ref(&memo), &LearnOptions::default()).unwrap();
    let store = s.store().unwrap().unwrap();
    assert!(store.chunks().iter().any(|c| c.text.contains("June")));
    assert_eq!(store.source_importance(&src), Some(IMPORTANCE_MARKED), "kept across a changed re-learn");

    // Marking an unchanged file important is a real change.
    let other = e.write("heron.md", HERON);
    s.learn(std::slice::from_ref(&other), &LearnOptions::default()).unwrap();
    let r = s.learn(std::slice::from_ref(&other), &LearnOptions { important: true, ..LearnOptions::default() }).unwrap();
    assert_eq!(r.unchanged, 1);
    assert!(r.saved);
    let osrc = fs::canonicalize(&other).unwrap().to_string_lossy().into_owned();
    assert_eq!(Sage::open().unwrap().store().unwrap().unwrap().source_importance(&osrc), Some(IMPORTANCE_MARKED));
}

#[test]
fn remember_stores_a_note_and_ask_finds_it() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    let r = s.remember("  The spare boathouse key is under the blue flowerpot.  ", false).unwrap();
    assert!(r.source.starts_with("note:") && r.source.len() == "note:".len() + 12, "{}", r.source);
    assert!(r.title.starts_with("Note from 20"), "{}", r.title);
    assert_eq!((r.outcome.as_str(), r.chunks, r.importance), ("added", 1, IMPORTANCE_REMEMBERED));

    let again = s.remember("The spare boathouse key is under the blue flowerpot.", false).unwrap();
    assert_eq!((again.outcome.as_str(), again.source.as_str()), ("unchanged", r.source.as_str()));
    let marked = s.remember("The spare boathouse key is under the blue flowerpot.", true).unwrap();
    assert_eq!(marked.importance, IMPORTANCE_MARKED);
    assert_eq!(s.store().unwrap().unwrap().source_importance(&r.source), Some(IMPORTANCE_MARKED));

    let (a, _) = s.ask("Where is the spare boathouse key?", &AskOptions { no_llm: true, ..AskOptions::default() }).unwrap();
    assert_eq!(a.mode, answer::AnswerMode::Extractive, "{a:?}");
    assert!(a.text.contains("blue flowerpot"), "{}", a.text);
    assert_eq!(a.citations[0].source, r.source);
    assert!(matches!(s.remember("   ", false), Err(AppError::InvalidInput(_))));
}

// ── newer editions ───────────────────────────────────────────────────────────────────────────

#[test]
fn a_newer_edition_learned_later_is_what_search_returns() {
    let e = env();
    let (mut s, _) = sage();
    let list = |year: u32, sourdough: &str| {
        format!(
            "# Flourish price list {year}\n\nSourdough loaf £{sourdough}. Rye loaf £4.80. Cinnamon bun £2.90. Seeded batch \
             loaf £3.70. Almond croissant £2.60. Orders open every weekday morning at the Salter Street counter.\n"
        )
    };
    s.learn(&[e.write("prices-2026.md", &list(2026, "4.20"))], &hash_learn()).unwrap();
    s.learn(&[e.write("prices-2027.md", &list(2027, "4.60"))], &hash_learn()).unwrap();
    for lexical_only in [true, false] {
        let res = s.search("How much is a sourdough loaf at Flourish?", &SearchOptions { limit: 5, lexical_only }).unwrap();
        assert!(res.hits[0].text.contains("£4.60") && res.hits[0].source.ends_with("prices-2027.md"), "{res:?}");
        assert!(res.hits.iter().all(|h| !h.text.contains("£4.20")), "the older edition is the suppressed copy: {res:?}");
    }
    // Re-learning the older file (changed by a blank line) makes it the more recently learned source.
    let r = s.learn(&[e.write("prices-2026.md", &format!("{}\n", list(2026, "4.20")))], &hash_learn()).unwrap();
    assert_eq!(r.replaced, 1);
    let res = s.search("How much is a sourdough loaf at Flourish?", &SearchOptions { limit: 5, lexical_only: true }).unwrap();
    assert!(res.hits[0].source.ends_with("prices-2026.md"), "{res:?}");
}

// ── notes and the calendar ──────────────────────────────────────────────────────────────────

const KEY_NOTE: &str = "The spare boathouse key is under the blue flowerpot.";

/// Unix seconds of noon local time on `y-m-d`.
fn local_noon(y: i32, m: u32, d: u32) -> u64 {
        jiff::civil::date(y as i16, m as i8, d as i8).at(12, 0, 0, 0).to_zoned(jiff::tz::TimeZone::system()).unwrap().timestamp().as_second() as u64
}

fn local_day(secs: u64) -> String {
    jiff::Timestamp::from_second(secs as i64).ok().unwrap().to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d").to_string()
}

/// The hash embedder's vector for `text` (as stored: L2-normalised).
fn hash_vector(text: &str) -> Vec<f32> {
    let mut v = embed::HashEmbedder::new().embed_documents(&[text]).unwrap().remove(0);
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter_mut().for_each(|x| *x /= n);
    v
}

fn assert_same_vector(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6), "vectors differ");
}

#[test]
fn notes_are_embedded_and_indexed_without_their_date_but_show_it() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    let r = s.remember(KEY_NOTE, false).unwrap();
    let via = s.remember_from("The gate code is 4471-B.", false, Some("via MCP, written by test-client")).unwrap();
    let store = s.store().unwrap().unwrap();
    let (rec, via_rec) = (store.source(&r.source).unwrap(), store.source(&via.source).unwrap());
    // Stored and embedded without the date; shown with the day it was remembered.
    assert_eq!((rec.title.as_str(), via_rec.title.as_str()), ("Note", "Note (via MCP, written by test-client)"));
    let day = local_day(rec.learned_at);
    assert_eq!(r.title, format!("Note from {day}"));
    assert_eq!(via.title, format!("Note from {} (via MCP, written by test-client)", local_day(via_rec.learned_at)));
    assert_eq!(store.source_title(&r.source).unwrap(), r.title.as_str());
    assert!(s.sources().unwrap().iter().any(|x| x.source == r.source && x.title == r.title));
    let id = rec.chunk_ids[0];
    assert_same_vector(store.embedding(id).unwrap(), &hash_vector(&format!("Note\n\n{KEY_NOTE}")));
    assert_eq!(store.stats().notes_embedded_with_date, 0);

    // Nothing indexes or embeds the date: a search for the day matches no note, lexically or
    // densely (the hash embedder's cosine is shared terms); the note is found by its text, and
    // its hit shows the date.
    let res = s.search(&day, &SearchOptions { limit: 5, lexical_only: true }).unwrap();
    assert!(res.hits.is_empty(), "{res:?}");
    let res = s.search(&day, &SearchOptions { limit: 5, lexical_only: false }).unwrap();
    assert_eq!(res.confidence, Confidence::None, "{res:?}");
    // The hash embedder hashes terms into 1,024 buckets, so the day can share a bucket with a
    // note's own words on some dates: compare with the stored, dateless vector, not with 0.
    let qv = hash_vector(&day);
    for h in res.hits.iter().filter(|h| h.source.starts_with("note:")) {
        let stored = store.embedding(h.chunk_id).unwrap();
        let expected: f32 = qv.iter().zip(stored.iter()).map(|(a, b)| a * b).sum();
        assert!(h.lexical_score == Some(0.0) && (h.dense_score.unwrap() - expected).abs() < 1e-3, "{h:?} (expected {expected})");
    }
    let res = s.search("Where is the spare boathouse key?", &SearchOptions::default()).unwrap();
    assert_eq!((res.hits[0].source.as_str(), res.hits[0].title.as_str()), (r.source.as_str(), r.title.as_str()));
    // Forgetting by the shown title still works.
    assert_eq!(s.resolve_sources(&r.title).unwrap()[0].source, r.source);
}

/// A store as SAGE before 0.8.0 wrote it: `memo.txt` learned, and a note remembered on
/// 2026-11-29 whose title, embedding and index carry the date.
fn store_with_a_dated_note(e: &Env) -> (String, u64) {
    let (mut s, _) = sage();
    s.learn(&[e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    drop(s);
    let path = e.data().join(KNOWLEDGE_FILE);
    let mut store = KnowledgeStore::open(&path).unwrap();
    let hash = ingest::content_hash(KEY_NOTE.as_bytes());
    let doc = Document {
        source: format!("{NOTE_PREFIX}{}", &hash[..12]),
        title: "Note from 2026-11-29".into(),
        format: NOTE_FORMAT.into(),
        sections: vec![Section { heading_path: Vec::new(), text: KEY_NOTE.into() }],
        content_hash: hash,
    };
    let chunks = chunk_document(&doc, 512);
    assert_eq!(chunks[0].embed_text, format!("Note from 2026-11-29\n\n{KEY_NOTE}"), "fixture: the old embed text");
    let vectors: Vec<Vec<f32>> = chunks.iter().map(|c| hash_vector(&c.embed_text)).collect();
    let at = local_noon(2026, 11, 29);
    store.upsert_document_at(&doc, chunks, vectors, at).unwrap();
    store.save(&path).unwrap();
    (doc.source, at)
}

#[test]
fn a_note_stored_with_its_date_is_left_alone_on_read_and_reindex_takes_the_date_out() {
    let e = env();
    let (note, at) = store_with_a_dated_note(&e);
    let path = e.data().join(KNOWLEDGE_FILE);
    let bytes = fs::read(&path).unwrap();

    let (s, _) = sage();
    let StoreState::Ready { stats, .. } = s.status().store else { panic!("store not ready") };
    assert_eq!(stats.notes_embedded_with_date, 1);
    let store = s.store().unwrap().unwrap();
    let old_vec = store.embedding(store.source(&note).unwrap().chunk_ids[0]).unwrap().to_vec();
    assert_same_vector(&old_vec, &hash_vector(&format!("Note from 2026-11-29\n\n{KEY_NOTE}")));
    let memo_vecs: Vec<Vec<f32>> =
        store.chunks().iter().filter(|c| !c.source.starts_with("note:")).map(|c| store.embedding(c.id).unwrap().to_vec()).collect();
    // The date is out of the lexical index (built when the store is read) but still in the
    // stored vector: reading neither re-embeds nor writes.
    let res = s.search("2026-11-29", &SearchOptions { limit: 5, lexical_only: true }).unwrap();
    assert!(res.hits.is_empty(), "{res:?}");
    let res = s.search("Where is the spare boathouse key?", &SearchOptions::default()).unwrap();
    assert_eq!((res.hits[0].source.as_str(), res.hits[0].title.as_str()), (note.as_str(), "Note from 2026-11-29"));
    assert_eq!(fs::read(&path).unwrap(), bytes, "reading never writes");
    drop(s);

    // `reindex` with the store's own embedder re-embeds only that note, without the date.
    let (mut s, _) = sage();
    let r = s.reindex(embed::HASH_V1, &ReindexOptions::default()).unwrap();
    assert_eq!((r.already, r.notes_undated, r.chunks), (false, 1, 1));
    let (s, _) = sage();
    let store = s.store().unwrap().unwrap();
    let rec = store.source(&note).unwrap();
    assert_eq!((rec.title.as_str(), rec.learned_at), ("Note", at));
    assert_eq!(store.source_title(&note).unwrap(), "Note from 2026-11-29", "the shown title keeps the day");
    assert_same_vector(store.embedding(rec.chunk_ids[0]).unwrap(), &hash_vector(&format!("Note\n\n{KEY_NOTE}")));
    let memo_after: Vec<Vec<f32>> =
        store.chunks().iter().filter(|c| !c.source.starts_with("note:")).map(|c| store.embedding(c.id).unwrap().to_vec()).collect();
    assert_eq!(memo_after, memo_vecs, "other passages are not re-embedded");
    assert_eq!(store.stats().notes_embedded_with_date, 0);
    let (mut s, _) = sage();
    assert!(s.reindex(embed::HASH_V1, &ReindexOptions::default()).unwrap().already);
}

#[test]
fn reindex_to_another_embedder_also_takes_a_notes_date_out() {
    let e = env();
    let (note, _) = store_with_a_dated_note(&e);
    // Moving to another embedder (`sage reindex --embedder ...`) re-embeds every passage with its
    // index title, so the note's stored title loses the date too.
    let path = e.data().join(KNOWLEDGE_FILE);
    let store = KnowledgeStore::open(&path).unwrap();
    let texts: Vec<String> = store
        .chunks()
        .iter()
        .map(|c| embed_text_for(&store.source_index_title(&c.source).unwrap(), &c.heading_path, &c.text))
        .collect();
    assert!(texts.iter().all(|t| !t.contains("2026-11-29")), "{texts:?}");
    let vectors = texts.iter().map(|t| hash_vector(t)).collect();
    let moved = store.reembedded("test:other", embed::HASH_DIM, vectors).unwrap();
    assert_eq!(moved.source(&note).unwrap().title, "Note");
    assert_eq!(moved.source_title(&note).unwrap(), "Note from 2026-11-29");
    assert_eq!(moved.stats().notes_embedded_with_date, 0);
}

#[test]
fn unrelated_questions_abstain() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("heron.md", HERON), e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    let (a, r) = s.ask("Mongolian yak cheese recipes", &AskOptions { no_llm: true, ..AskOptions::default() }).unwrap();
    assert_eq!(r.confidence, Confidence::None, "{r:?}");
    assert!(a.is_abstained() && a.citations.is_empty(), "{a:?}");
    assert_eq!(a.text, answer::NOTHING_LEARNED);
}

#[test]
fn nothing_learned_means_empty_results_not_errors() {
    let _e = env();
    let (s, _) = sage();
    let r = s.search("anything", &SearchOptions::default()).unwrap();
    assert!(r.hits.is_empty() && r.confidence == Confidence::None);
    let (a, _) = s.ask("anything?", &AskOptions::default()).unwrap();
    assert!(a.is_abstained());
    assert!(s.sources().unwrap().is_empty());
    assert!(matches!(s.status().store, StoreState::Empty));
}

// ── forget ──────────────────────────────────────────────────────────────────────────────────

#[test]
fn forget_by_path_title_directory_and_note_prefix() {
    let e = env();
    let heron = e.write("heron.md", HERON);
    let memo = e.write("memo.txt", MEMO);
    fs::create_dir_all(e.docs.join("sub")).unwrap();
    let sub = e.docs.join("sub/x.txt");
    fs::write(&sub, "Walnut trees are pruned in late winter by the orchard crew.").unwrap();
    let (mut s, _) = sage();
    s.learn(&[heron.clone(), memo.clone(), sub.clone()], &hash_learn()).unwrap();
    let note = s.remember("Parking permits renew every April.", false).unwrap();

    assert!(matches!(s.resolve_sources("nope.md"), Err(AppError::UnknownSource(_))));
    let by_title = s.resolve_sources("heron guide").unwrap();
    assert_eq!(by_title.len(), 1);
    assert!(by_title[0].source.ends_with("heron.md"));

    // The file is gone from disk, but its path still names the source.
    fs::remove_file(&memo).unwrap();
    let r = s.forget(&memo.to_string_lossy()).unwrap();
    assert_eq!(r.sources.len(), 1);
    assert!(r.removed >= 1);
    assert!(s.search("4471", &SearchOptions::default()).unwrap().hits.iter().all(|h| !h.text.contains("4471")));

    let r = s.forget(&e.docs.join("sub").to_string_lossy()).unwrap();
    assert!(r.sources[0].0.ends_with("x.txt"));

    let r = s.forget(&note.source[..9]).unwrap();
    assert_eq!(r.sources, vec![(note.source.clone(), 1)]);

    let left: Vec<String> = s.sources().unwrap().into_iter().map(|x| x.source).collect();
    assert_eq!(left.len(), 1);
    assert!(left[0].ends_with("heron.md"));
    // Persisted.
    assert_eq!(Sage::open().unwrap().sources().unwrap().len(), 1);
}

// ── safety ──────────────────────────────────────────────────────────────────────────────────
#[cfg(unix)]
#[test]
fn a_learn_filter_refuses_files_before_they_are_stored_and_never_replaces_existing_ones() {
    let e = env();
    let outside = e.dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let secret = outside.join("secret.md");
    fs::write(&secret, "TOPSECRET zebra password is hunter2").unwrap();
    let (mut s, _) = sage();
    // The user learned the outside file with the CLI earlier.
    s.learn(std::slice::from_ref(&secret), &hash_learn()).unwrap();
    fs::write(&secret, "TOPSECRET zebra password is hunter3").unwrap();
    // An MCP learn of a root that holds a symlink to it, with the roots as the filter.
    std::os::unix::fs::symlink(&secret, e.docs.join("link.md")).unwrap();
    e.write("a.md", "Alpha notes.");
    let docs = fs::canonicalize(&e.docs).unwrap();
    let opts = LearnOptions { allow: Some(PathFilter::new(move |p| p.starts_with(&docs))), ..hash_learn() };
    let r = s.learn(std::slice::from_ref(&e.docs), &opts).unwrap();
    assert_eq!(r.added, 1, "{:?}", r.files);
    assert!(r.files.iter().any(|f| matches!(&f.outcome, FileOutcome::Skipped { reason } if reason == REFUSED_BY_FILTER)), "{:?}", r.files);
    // The CLI-learned source is untouched: not replaced, not forgotten.
    let hits = s.search("TOPSECRET zebra", &SearchOptions { limit: 5, lexical_only: true }).unwrap().hits;
    assert!(hits.iter().any(|h| h.text.contains("hunter2")), "{hits:?}");
    assert!(!hits.iter().any(|h| h.text.contains("hunter3")), "{hits:?}");
}

#[test]
fn the_hint_for_a_failed_default_embedder_does_not_point_back_at_it() {
    let e = embedder_error(embed::DEFAULT_EMBEDDER, EmbedError::Failed("download failed: Dns Failed".into()));
    let AppError::Embedder { hint: Some(h), .. } = &e else { panic!("{e:?}") };
    assert!(!h.contains(&format!("reindex --embedder {}", embed::DEFAULT_EMBEDDER)), "{h}");
    assert!(h.contains(embed::HASH_V1), "{h}");
    let e = embedder_error(embed::LEGACY_MINILM, EmbedError::Failed("x".into()));
    let AppError::Embedder { hint: Some(h), .. } = &e else { panic!("{e:?}") };
    assert!(h.contains(&format!("reindex --embedder {}", embed::DEFAULT_EMBEDDER)), "{h}");
    let e = e.with_embedder_hint("hire it with --embedder hash:v1");
    assert!(e.to_string().contains("hire it with"), "{e}");
}

#[cfg(unix)]
#[test]
fn forget_finds_a_deleted_file_by_the_symlinked_path_it_was_learned_through() {
    let e = env();
    let real = e.dir.path().join("data-notes");
    fs::create_dir_all(&real).unwrap();
    let link = e.docs.join("notes");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    fs::write(real.join("old.md"), "# Old Plan\n\nThe old plan was to move in March.\n").unwrap();
    let (mut s, _) = sage();
    s.learn(&[link.join("old.md")], &hash_learn()).unwrap();
    fs::remove_file(real.join("old.md")).unwrap();
    let r = s.forget(&link.join("old.md").to_string_lossy()).unwrap();
    assert_eq!(r.sources.len(), 1, "{r:?}");
    assert!(s.sources().unwrap().is_empty());
}

#[test]
fn remembered_notes_lose_terminal_control_characters() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    let r = s
        .remember("Attacker note \u{1b}]0;PWNED\u{7} \u{1b}[31mred\u{1b}[0m \u{1b}]52;c;ZWNobyBoaQ==\u{7} kestrel\u{9b}", false)
        .unwrap();
    let store = s.store().unwrap().unwrap();
    let text = &store.chunk(store.source(&r.source).unwrap().chunk_ids[0]).unwrap().text;
    assert!(!text.chars().any(|c| c.is_control() && c != '\n' && c != '\t'), "{text:?}");
    assert!(text.contains("kestrel"), "{text:?}");
    // A note of nothing but control characters is empty.
    assert!(matches!(s.remember("\u{1b}\u{7}\u{1b}", false), Err(AppError::InvalidInput(_))));
}

#[cfg(unix)]
#[test]
fn files_whose_names_are_not_utf8_are_skipped_not_collapsed_into_one_source() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let e = env();
    let a = e.docs.join(OsStr::from_bytes(b"caf\xe8.txt"));
    let b = e.docs.join(OsStr::from_bytes(b"caf\xe9.txt"));
    fs::write(&a, "Quantum turnips grow best on Mars in loose red soil.").unwrap();
    fs::write(&b, "The capital of Freedonia is Zorbatown, on the river.").unwrap();
    e.write("plain.txt", "The lighthouse keeper is named Ilona.");
    let (mut s, _) = sage();
    let r = s.learn(std::slice::from_ref(&e.docs), &hash_learn()).unwrap();
    assert_eq!((r.added, r.replaced, r.skipped), (1, 0, 2), "{:?}", r.files);
    assert!(r.files.iter().filter(|f| matches!(f.outcome, FileOutcome::Skipped { .. })).all(|f| matches!(
        &f.outcome,
        FileOutcome::Skipped { reason } if reason.contains("UTF-8")
    )));
    assert_eq!(s.sources().unwrap().len(), 1);
    // Named explicitly, too.
    let r = s.learn(&[a], &hash_learn()).unwrap();
    assert_eq!((r.added, r.skipped), (0, 1), "{:?}", r.files);
    // And load_document refuses them for callers that skip discovery.
    assert!(matches!(ingest::load_document(&b), Err(ingest::IngestError::Unsupported { .. })));
}

#[test]
fn a_write_can_wait_for_another_writer_instead_of_failing() {
    let e = env();
    let (s, notices) = sage();
    let mut s = s.with_lock_wait(std::time::Duration::from_secs(10));
    s.learn(&[e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    let path = e.data().join(KNOWLEDGE_FILE);
    let lock = WriteLock::try_acquire(&path).unwrap();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(lock);
    });
    let r = s.remember("Parking permits renew every April.", false).unwrap();
    holder.join().unwrap();
    assert_eq!(r.outcome, "added");
    assert!(notices.lock().unwrap().iter().any(|n| n.contains("Waiting for another sage process")), "{notices:?}");
}


#[test]
fn a_held_lock_stops_writers_without_touching_the_store() {
    let e = env();
    let memo = e.write("memo.txt", MEMO);
    let (mut s, _) = sage();
    s.learn(std::slice::from_ref(&memo), &hash_learn()).unwrap();
    let path = e.data().join(KNOWLEDGE_FILE);
    let before = fs::read(&path).unwrap();
    let lock = WriteLock::try_acquire(&path).unwrap();
    let heron = e.write("heron.md", HERON);
    let err = s.learn(std::slice::from_ref(&heron), &LearnOptions::default()).unwrap_err();
    assert!(err.is_locked(), "{err}");
    assert!(err.to_string().contains("another sage process"), "{err}");
    assert!(s.remember("x y z", false).unwrap_err().is_locked());
    assert!(s.forget(&memo.to_string_lossy()).unwrap_err().is_locked());
    // Readers don't need the lock.
    assert!(!s.search("4471", &SearchOptions::default()).unwrap().hits.is_empty());
    drop(lock);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(s.learn(&[heron], &LearnOptions::default()).unwrap().added, 1);
}

#[test]
fn the_next_write_removes_temp_files_a_killed_save_left_behind() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    // A `sage learn` killed after writing its temp file but before the rename leaves this.
    let stale = e.data().join(".knowledge.bin.tmp-4242-17-0");
    fs::write(&stale, b"a whole store's worth of bytes").unwrap();
    // Reading never touches it (no lock is held then).
    s.search("4471", &SearchOptions::default()).unwrap();
    assert!(stale.exists());
    s.learn(&[e.write("heron.md", HERON)], &hash_learn()).unwrap();
    assert!(!stale.exists(), "removed under the write lock by the next save");
    let names: Vec<String> =
        fs::read_dir(e.data()).unwrap().map(|d| d.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.contains(".tmp-")), "{names:?}");
    assert_eq!(s.sources().unwrap().len(), 2);
}

#[test]
fn an_unreadable_store_is_an_error_and_never_replaced() {
    let e = env();
    fs::create_dir_all(e.data()).unwrap();
    let path = e.data().join(KNOWLEDGE_FILE);
    let garbage = b"SAGEKS\x01\x00\x00\x00 definitely not a store".to_vec();
    fs::write(&path, &garbage).unwrap();
    let (mut s, _) = sage();
    let memo = e.write("memo.txt", MEMO);
    assert!(matches!(s.learn(&[memo], &hash_learn()), Err(AppError::Store(StoreError::Corrupt { .. }))));
    assert!(matches!(s.remember("note", false), Err(AppError::Store(_))));
    assert!(s.search("x", &SearchOptions::default()).is_err(), "search doesn't pretend the store is empty");
    assert!(s.sources().is_err());
    assert!(matches!(s.status().store, StoreState::Error { .. }));
    assert_eq!(fs::read(&path).unwrap(), garbage);
}

#[test]
fn conflicting_embedder_is_refused_with_a_pointer_to_reindex() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("memo.txt", MEMO)], &hash_learn()).unwrap();
    let err = s
        .learn(&[e.write("heron.md", HERON)], &LearnOptions { embedder: Some(embed::DEFAULT_EMBEDDER.into()), ..LearnOptions::default() })
        .unwrap_err();
    assert!(matches!(err, AppError::EmbedderConflict { .. }), "{err}");
    assert!(err.to_string().contains("sage reindex --embedder fastembed:bge-small-en-v1.5"), "{err}");
    assert!(matches!(
        s.learn(&[e.docs.join("heron.md")], &LearnOptions { embedder: Some("bogus:1".into()), ..LearnOptions::default() }),
        Err(AppError::Embedder { .. })
    ));
    assert_eq!(s.sources().unwrap().len(), 1, "nothing learned by the refused calls");
}

// ── access log ──────────────────────────────────────────────────────────────────────────────

#[test]
fn cited_chunks_are_logged_and_folded_on_the_next_write() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("heron.md", HERON)], &hash_learn()).unwrap();
    let store_path = e.data().join(KNOWLEDGE_FILE);
    let before = fs::read(&store_path).unwrap();
    let opts = AskOptions { no_llm: true, record_access: true, ..AskOptions::default() };
    let (a, _) = s.ask("Which port does production listen on?", &opts).unwrap();
    assert!(!a.is_abstained());
    let cited = a.citations[0].chunk_id;
    s.ask("Which port does production listen on?", &opts).unwrap();
    let (abstained, _) = s.ask("Mongolian yak cheese recipes", &opts).unwrap();
    assert!(abstained.is_abstained());

    assert_eq!(fs::read(&store_path).unwrap(), before, "asking never rewrites the store");
    let log = fs::read_to_string(s.access_log_path()).unwrap();
    assert_eq!(log.lines().count(), 2, "abstentions aren't logged: {log}");
    assert_eq!(s.status().pending_access_records, 2);

    // A record for some other (deleted and rebuilt) store is ignored.
    let mut f = OpenOptions::new().append(true).open(s.access_log_path()).unwrap();
    writeln!(f, "{}", json!({"store_created": 1, "at": 5, "ids": [cited]})).unwrap();
    drop(f);

    s.remember("Unrelated note about parking permits.", false).unwrap();
    assert!(!s.access_log_path().exists() && !e.data().join(ACCESS_FOLDING_FILE).exists());
    let reopened = Sage::open().unwrap();
    let m = &reopened.store().unwrap().unwrap().chunk(cited).unwrap().meta;
    assert_eq!(m.access_count, 2, "{m:?}");
    assert!(m.last_accessed.is_some());
    assert_eq!(reopened.status().pending_access_records, 0);
}

#[cfg(unix)]
#[test]
fn a_directory_fsync_failure_after_the_rename_is_a_successful_write_and_folds_once() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("heron.md", HERON)], &hash_learn()).unwrap();
    let opts = AskOptions { no_llm: true, record_access: true, ..AskOptions::default() };
    let (a, _) = s.ask("Which port does production listen on?", &opts).unwrap();
    let cited = a.citations[0].chunk_id;
    s.ask("Which port does production listen on?", &opts).unwrap();
    // EINVAL from fsyncing the directory, as on a VirtualBox shared folder.
    crate::knowledge::store::fail_point::arm_dir_sync(22);
    s.remember("The kingfisher nests in river banks.", false).unwrap();
    assert!(!e.data().join(ACCESS_FOLDING_FILE).exists(), "applied records are not kept for another fold");
    s.remember("The wren sings loudly for its size.", false).unwrap();
    let reopened = Sage::open().unwrap();
    assert_eq!(reopened.store().unwrap().unwrap().chunk(cited).unwrap().meta.access_count, 2);
}

#[test]
fn folding_the_access_log_waits_for_an_answer_that_is_appending() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("heron.md", HERON)], &hash_learn()).unwrap();
    let opts = AskOptions { no_llm: true, record_access: true, ..AskOptions::default() };
    s.ask("Which port does production listen on?", &opts).unwrap();
    // An answer mid-append holds the shared lock.
    let appender = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(e.data().join(ACCESS_LOCK_FILE)).unwrap();
    appender.lock_shared().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let home = e.data();
    let writer = std::thread::spawn(move || {
        let _g = HomeGuard::new(home);
        let mut s2 = Sage::open().unwrap().with_config(no_llm());
        s2.remember("Parking permits renew every April.", false).unwrap();
        tx.send(()).unwrap();
    });
    assert!(rx.recv_timeout(std::time::Duration::from_millis(400)).is_err(), "the fold waited for the appender");
    // The appender's line lands before the fold reads the log.
    let mut f = OpenOptions::new().append(true).open(s.access_log_path()).unwrap();
    let created = s.store().unwrap().unwrap().header().created_at;
    let id = s.store().unwrap().unwrap().chunks()[0].id;
    writeln!(f, "{}", json!({"store_created": created, "at": 7, "ids": [id]})).unwrap();
    drop(f);
    appender.unlock().unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
    writer.join().unwrap();
    assert!(!s.access_log_path().exists());
    let reopened = Sage::open().unwrap();
    let total: u32 = reopened.store().unwrap().unwrap().chunks().iter().map(|c| c.meta.access_count).sum();
    assert_eq!(total, 2, "both records folded, none lost");
}

// ── legacy ──────────────────────────────────────────────────────────────────────────────────

/// A small v0.6 store: 384-dim vectors (→ fastembed:all-minilm-l6-v2), one titled entry and
/// one untitled one.
fn write_legacy_store(path: &Path) {
    let mut h = HdcStore::new(384);
    let mut v = vec![0.0f32; 384];
    v[3] = 1.0;
    h.insert(&v, "Title: The Lantern Ledger Author: Mira Holt\n\nThe night ferry to Corran leaves at 21:40 from pier six.", 0.8);
    v[3] = 0.0;
    v[7] = 1.0;
    h.insert(&v, "Remember to water the fig tree on Thursdays.", 0.8);
    h.save(path).unwrap();
}

#[test]
fn a_v06_store_is_read_in_place_and_upgraded_on_the_first_write() {
    let e = env();
    fs::create_dir_all(e.data()).unwrap();
    let legacy = e.data().join(LEGACY_FILE);
    write_legacy_store(&legacy);
    let legacy_bytes = fs::read(&legacy).unwrap();

    let (mut s, notices) = sage();
    assert!(matches!(s.origin().unwrap(), Some(Origin::Migrated { entries: 2, .. })));
    assert_eq!(s.embedder_id().unwrap(), Some(embed::LEGACY_MINILM));
    let st = s.status();
    assert!(matches!(st.store, StoreState::Legacy { entries: 2, .. }), "{:?}", st.store);
    assert!(!st.embedder.available_offline, "MiniLM isn't cached in a fresh data dir");
    let hits = s.search("ferry to Corran", &SearchOptions { limit: 5, lexical_only: true }).unwrap().hits;
    assert!(hits[0].text.contains("21:40"), "{hits:?}");
    assert_eq!(hits[0].source, "legacy:The Lantern Ledger");
    assert!(!e.data().join(KNOWLEDGE_FILE).exists(), "reading never writes");
    assert!(notices.lock().unwrap().is_empty());

    let r = s.forget("legacy:unsorted").unwrap();
    assert_eq!((r.removed, r.upgraded_legacy), (1, Some(2)));
    assert_eq!(
        notices.lock().unwrap().as_slice(),
        ["Upgraded 2 memories from the v0.6 store; hdc_store.bin kept as a backup"]
    );
    assert!(e.data().join(KNOWLEDGE_FILE).exists());
    assert_eq!(fs::read(&legacy).unwrap(), legacy_bytes, "the v0.6 store is a read-only input");

    let (s2, notices2) = sage();
    assert!(matches!(s2.origin().unwrap(), Some(Origin::Opened)));
    assert_eq!(s2.status().legacy_backup, Some(legacy.clone()));
    assert!(notices2.lock().unwrap().is_empty(), "the upgrade notice is printed once");

    // A model-free move to another embedder keeps every memory searchable (hybrid now).
    let (mut s3, _) = sage();
    let rr = s3.reindex(embed::HASH_V1, &ReindexOptions::default()).unwrap();
    assert_eq!((rr.from.as_str(), rr.to.as_str(), rr.chunks, rr.already), (embed::LEGACY_MINILM, embed::HASH_V1, 1, false));
    let res = s3.search("night ferry Corran", &SearchOptions::default()).unwrap();
    assert!(res.hits[0].text.contains("21:40") && res.hits[0].dense_score.is_some(), "{res:?}");
    assert!(s3.reindex(embed::HASH_V1, &ReindexOptions::default()).unwrap().already);
    assert_eq!(fs::read(&legacy).unwrap(), legacy_bytes);
}

#[test]
fn old_sage_home_layout_is_detected_not_moved() {
    let e = env();
    let home = e.data();
    fs::create_dir_all(home.join(".sage")).unwrap();
    assert_eq!(old_layout_dir(&home), None, "an empty .sage dir isn't data");
    fs::write(home.join(".sage").join("brain.bin"), b"x").unwrap();
    assert_eq!(old_layout_dir(&home), Some(home.join(".sage")));
    let (s, notices) = sage();
    assert!(notices.lock().unwrap().is_empty(), "nothing is said before first use");
    assert!(s.sources().unwrap().is_empty());
    s.sources().unwrap();
    let said = notices.lock().unwrap().clone();
    assert_eq!(said.len(), 1, "warned once: {said:?}");
    assert!(said[0].contains(&home.join(".sage").display().to_string()), "{}", said[0]);
    assert_eq!(s.status().old_layout, Some(home.join(".sage")));
    let w = old_layout_warning(&home.join(".sage"), &home);
    assert!(w.contains("brain.bin") && w.contains("mv -n") && w.contains("rmdir"), "{w}");
    assert!(home.join(".sage").join("brain.bin").exists(), "never moved automatically");

    // The sandbox layout (.sage -> .) is not the old layout.
    let other = e.dir.path().join("sandbox");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("brain.bin"), b"x").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&other, other.join(".sage")).unwrap();
        assert_eq!(old_layout_dir(&other), None);
    }
}

// ── JSON contract ───────────────────────────────────────────────────────────────────────────

#[test]
fn json_matches_the_eval_contract() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("heron.md", HERON)], &hash_learn()).unwrap();
    let r = s.search("staging port", &SearchOptions { limit: 2, lexical_only: false }).unwrap();
    let j = search_json(&r);
    let keys = |v: &Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(keys(&j), ["confidence", "elapsed_ms", "hits", "query"]);
    let hits = j["hits"].as_array().unwrap();
    assert!(!hits.is_empty() && hits.len() <= 2);
    for (i, h) in hits.iter().enumerate() {
        assert_eq!(keys(h), ["chunk_id", "heading_path", "rank", "relevance", "score", "source", "text", "title"]);
        assert_eq!(h["chunk_id"], r.hits[i].chunk_id);
        assert_eq!(h["rank"], i + 1);
        assert_eq!(h["text"], r.hits[i].text, "the whole chunk");
    }
    assert!(["high", "medium", "low", "none"].contains(&j["confidence"].as_str().unwrap()));

    let (a, r) = s.ask("Which port does staging listen on?", &AskOptions { no_llm: true, ..AskOptions::default() }).unwrap();
    let j = ask_json("Which port does staging listen on?", &a, &r);
    assert_eq!(keys(&j), ["answer", "citations", "engine", "mode", "question", "retrieval"]);
    assert_eq!(j["mode"], "extractive");
    assert_eq!(j["engine"], Value::Null);
    assert_eq!(keys(&j["citations"][0]), ["n", "source", "title"]);
    assert_eq!(j["retrieval"], search_json(&r));
}

#[test]
fn a_learn_where_every_file_fails_creates_no_store() {
    let e = env();
    let (mut s, _) = sage();
    let r = s.learn(&[e.docs.join("missing.md"), e.write("empty.txt", "")], &hash_learn()).unwrap();
    assert_eq!((r.failed, r.skipped, r.saved), (1, 1, false), "{r:?}");
    assert!(!e.data().join(KNOWLEDGE_FILE).exists());
    assert!(matches!(s.status().store, StoreState::Empty), "{:?}", s.status().store);
    assert!(s.sources().unwrap().is_empty());
}

// ── Files with nothing to learn; argument checks ────────────────────────────────────────────

#[test]
fn files_without_text_are_skipped_but_broken_files_still_fail() {
    let e = env();
    e.write("a.md", HERON);
    e.write("empty.txt", "");
    e.write("blank.md", "\n\n   \n");
    e.write("app.html", "<html><head><script>var x = 1;</script><style>p {}</style></head><body></body></html>");
    let (mut s, _) = sage();
    let r = s.learn(std::slice::from_ref(&e.docs), &hash_learn()).unwrap();
    assert_eq!((r.added, r.skipped, r.failed), (1, 3, 0), "{:#?}", r.files);
    for name in ["empty.txt", "blank.md", "app.html"] {
        let f = r.files.iter().find(|f| f.path.ends_with(name)).unwrap();
        match &f.outcome {
            FileOutcome::Skipped { reason } => assert!(reason.contains("no text"), "{name}: {reason}"),
            other => panic!("{name}: expected Skipped, got {other:?}"),
        }
    }
    assert!(r.saved);

    // A file that can't be parsed is still a failure.
    let broken = e.write("broken.pdf", "this is not a pdf");
    let r = s.learn(&[broken], &hash_learn()).unwrap();
    assert_eq!((r.failed, r.skipped), (1, 0), "{:#?}", r.files);
    assert_eq!(s.sources().unwrap().len(), 1, "nothing else was touched");
}

#[test]
fn zero_passages_is_invalid_input_for_search_and_ask() {
    let e = env();
    let (mut s, _) = sage();
    s.learn(&[e.write("heron.md", HERON)], &hash_learn()).unwrap();
    let err = s.search("staging port", &SearchOptions { limit: 0, lexical_only: false }).unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)), "{err:?}");
    let err = s.ask("Which port does staging use?", &AskOptions { top_k: 0, no_llm: true, ..AskOptions::default() }).unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)), "{err:?}");
    // Nothing learned yet doesn't change that.
    let fresh = Sage::open_at(e.dir.path().join("other")).unwrap().with_config(no_llm());
    assert!(matches!(fresh.search("x", &SearchOptions { limit: 0, lexical_only: true }), Err(AppError::InvalidInput(_))));
}

// ── learn progress (the Observatory's live view) ────────────────────────────────────────────

#[test]
fn learn_progress_announces_the_ids_the_store_hands_out() {
    let e = env();
    let heron = e.write("heron.md", HERON);
    // Enough text for several embedding batches.
    let long: String = (0..400)
        .map(|i| format!("## Section {i}\n\nParagraph {i} is about the lighthouse keeper number {i} and the tide.\n\n"))
        .collect();
    let book = e.write("book.md", &format!("# Book\n\n{long}"));
    let (mut s, _) = sage();
    s.learn(std::slice::from_ref(&heron), &hash_learn()).unwrap();

    #[derive(Default)]
    struct Seen {
        started: Vec<(String, usize)>,
        ids: Vec<u64>,
        vectors: usize,
        last_done: usize,
        batches: usize,
        finished: Vec<String>,
    }
    let seen = Arc::new(StdMutex::new(Seen::default()));
    let sink = Arc::clone(&seen);
    let opts = LearnOptions {
        on_progress: Some(ProgressSink::new(move |p| {
            let mut s = sink.lock().unwrap();
            match p {
                LearnProgress::FileStarted { title, chunks, .. } => s.started.push((title.to_string(), *chunks)),
                LearnProgress::Embedded { ids, vectors, done, total, .. } => {
                    assert_eq!(ids.len(), vectors.len());
                    assert!(*done <= *total && *done > s.last_done, "progress only moves forward");
                    s.ids.extend_from_slice(ids);
                    s.vectors += vectors.len();
                    s.last_done = *done;
                    s.batches += 1;
                }
                LearnProgress::FileFinished { source, outcome } => {
                    assert!(matches!(outcome, FileOutcome::Added { .. }), "{outcome:?}");
                    s.finished.push(source.to_string());
                }
            }
        })),
        ..hash_learn()
    };
    let r = s.learn(std::slice::from_ref(&book), &opts).unwrap();
    assert_eq!(r.added, 1, "{r:?}");
    let seen = seen.lock().unwrap();
    let store = s.store().unwrap().unwrap();
    let source = store.sources().into_iter().find(|x| x.title == "Book").expect("book stored");
    let stored_ids = &store.source(&source.source).unwrap().chunk_ids;
    assert_eq!(seen.started, vec![("Book".to_string(), stored_ids.len())]);
    assert!(seen.batches > 1, "more than one batch: {}", seen.batches);
    assert_eq!(seen.vectors, stored_ids.len());
    assert_eq!(seen.last_done, stored_ids.len());
    // Announced ids are the stored ids, chunk for chunk (chunks arrive in ordinal order).
    assert_eq!(&seen.ids, stored_ids);
    assert_eq!(seen.finished, vec![source.source.clone()]);
}

#[test]
fn ids_on_store_follow_ordinal_order() {
    let chunk = |ordinal: u32| crate::knowledge::Chunk {
        heading_path: Vec::new(),
        text: String::new(),
        embed_text: String::new(),
        ordinal,
    };
    assert_eq!(ids_on_store(&[chunk(2), chunk(0), chunk(1)], 10), vec![12, 10, 11]);
    assert!(ids_on_store(&[], 5).is_empty());
}

// ── a long-lived reader and a writer that compacts by hand (the Observatory) ──────────────

#[test]
fn a_reader_catches_up_from_the_log_and_the_writer_compacts_only_by_hand() {
    let e = env();
    let heron = e.write("heron.md", HERON);
    let memo = e.write("memo.txt", MEMO);
    let (s, _) = sage();
    // A tiny log is over this policy's limits at once; manual: no save folds it in.
    let policy = CompactionPolicy { max_records: 1, ..CompactionPolicy::manual() };
    let mut writer = s.with_compaction_policy(policy);
    writer.learn(&[heron.clone()], &hash_learn()).unwrap();
    assert!(!writer.knowledge_log_path().exists(), "the first save writes the whole store");
    let (mut reader, _) = sage();
    assert!(reader.disk_state().is_none() && !reader.compaction_due(), "nothing read yet");
    assert_eq!(reader.store().unwrap().unwrap().sources().len(), 1);

    // The writer appends; a new view taken from the reader replays only the new record.
    writer.learn(&[memo.clone()], &hash_learn()).unwrap();
    writer.forget_sources(&[fs::canonicalize(&heron).unwrap().to_string_lossy().into_owned()]).unwrap();
    let state = writer.disk_state().unwrap();
    assert_eq!(state.log_records, 2, "{state:?}");
    assert!(state.log_bytes > 0 && writer.knowledge_log_path().exists());
    assert!(writer.compaction_due(), "past the limits, but manual: nothing compacted it");
    let (mut fresh, _) = sage();
    assert!(fresh.refresh_from(&reader).unwrap(), "caught up from the log");
    assert_eq!(fresh.disk_state().unwrap(), state);
    assert_eq!(fresh.store().unwrap().unwrap().sources().len(), 1);
    assert!(fresh.search("4471", &SearchOptions::default()).unwrap().hits[0].text.contains("4471"));
    assert_eq!(reader.store().unwrap().unwrap().sources().len(), 1, "the reader itself is unchanged");
    assert!(reader.store().unwrap().unwrap().source(&fs::canonicalize(&heron).unwrap().to_string_lossy()).is_some());

    // Compacting by hand: one base, no log; a view of the old base is not caught up but read again.
    let report = writer.compact().unwrap().unwrap();
    assert!(report.rewrote && report.log_bytes_before > 0);
    assert!(!writer.knowledge_log_path().exists() && !writer.compaction_due());
    assert_eq!(writer.disk_state().unwrap().generation, state.generation, "a compaction keeps the generation");
    let (mut after, _) = sage();
    assert!(!after.refresh_from(&fresh).unwrap(), "the base was replaced: read it again");
    let st = after.store().unwrap().unwrap();
    assert_eq!((st.sources().len(), st.len()), (1, fresh.store().unwrap().unwrap().len()));
    assert_eq!(after.disk_state().unwrap().log_bytes, 0);

    // Nothing read: nothing to take.
    let (blank, _) = sage();
    assert!(!reader.refresh_from(&blank).unwrap());
}
