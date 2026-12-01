//! Hermetic tests of corrections in the product (bag-of-words embeddings, a scrambling
//! reranker, temp dirs; no models, no network). The research build's own invariant tests (A3–A5)
//! stay in `crate::cube::tests`; these pin what the product relies on:
//!
//! - what a record does to a result (reorder inside the returned hits, annotate, never insert,
//!   delete or change the confidence; nothing when the result abstains);
//! - the frozen behaviour: the product's online check (plain route without the reranker, skipped
//!   when no older source exists) finds exactly the records of CORR5's check with the reranker,
//!   and a pinned fixture of records;
//! - `cube.index.bin` updates: incremental learns, forgetting, a backlog left to the dream, and
//!   that checking a backlog in two steps equals checking everything at once;
//! - the dream: deterministic, idempotent, never touches `knowledge.bin`, never deletes.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::time::Instant;

use super::apply::{apply_records, confirmed_live, newer_rank};
use super::concepts::ConceptIndex;
use super::correct::{self, Check, Origin, Record, Status, VType};
use super::dream::{self, IndexPhase, CONT};
use super::format::{self, CUBE_FILE, CUBE_MAGIC, INDEX_FILE};
use super::index;
use super::update::{self, Scope};
use crate::embed::{EmbedError, Embedder, Reranker};
use crate::knowledge::chunk::chunk_document;
use crate::knowledge::testing::{doc, BowEmbedder};
use crate::knowledge::{Confidence, Document, Hit, KnowledgeStore, RetrievalResult, RetrieveOptions, Retriever};

// ── Fixtures ────────────────────────────────────────────────────────────────────────────────

fn add_at(store: &mut KnowledgeStore, emb: &dyn Embedder, d: &Document, t: u64) {
    let chunks = chunk_document(d, emb.max_tokens());
    let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
    let embs = emb.embed_documents(&texts).unwrap();
    store.upsert_document_at(d, chunks, embs, t).unwrap();
}

fn store_at(emb: &dyn Embedder, docs: &[(Document, u64)]) -> KnowledgeStore {
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    for (d, t) in docs {
        add_at(&mut store, emb, d, *t);
    }
    store
}

fn note(source: &str, text: &str) -> Document {
    doc(source, "Note", &[(&[][..], text)])
}

/// Older documents (learned at 100), fillers, then corrections and look-alikes learned later.
/// Pinned below: which records the product finds here.
fn corpus() -> Vec<(Document, u64)> {
    let mut v = vec![
        (
            doc(
                "/docs/kestrel.md",
                "Kestrel gateway",
                &[(&["Access"][..], "The Kestrel gateway listens on port 8443 behind the north proxy for the admin console. The Kestrel team meets on Tuesday in room four.")],
            ),
            100,
        ),
        (
            doc(
                "/docs/garnet.md",
                "Garnet pilot",
                &[(&["Plan"][..], "The Garnet pilot starts on 3 March 2027 at the Hallgarth farm. Thirty soil probes go in with the first wave.")],
            ),
            100,
        ),
        (
            doc("/docs/feldspar.md", "Feldspar radar", &[(&["Price"][..], "The Feldspar radar list price is £1,450 per unit, including the mounting bracket.")]),
            100,
        ),
    ];
    for i in 0..12 {
        v.push((
            doc(
                &format!("/docs/garden-{i:02}.md"),
                &format!("Garden diary {i}"),
                &[(&[][..], &format!("Tomatoes and compost in bed {i} need water before the frost arrives this season."))],
            ),
            100,
        ));
    }
    v.push((
        doc(
            "/docs/kestrel-update.md",
            "Kestrel gateway",
            &[(&["Access"][..], "The Kestrel gateway now listens on port 9443 behind the north proxy for the admin console.")],
        ),
        200,
    ));
    v.push((
        doc("/docs/garnet-update.md", "Garnet pilot", &[(&["Plan"][..], "The Garnet pilot now starts on 14 April 2027 at the Hallgarth farm.")]),
        300,
    ));
    v.push((
        doc("/docs/feldspar-revision.md", "Feldspar radar", &[(&["Price"][..], "The Feldspar radar list price is revised to £1,320 per unit, including the mounting bracket.")]),
        400,
    ));
    // Two true values, no cue: never a supersession.
    v.push((note("note:wifi-a", "The workshop wifi password for the Kestrel team is Kelp-4471."), 500));
    v.push((note("note:wifi-b", "The guest wifi password for the Kestrel team is Moss-2290."), 600));
    v
}

fn id_of(store: &KnowledgeStore, needle: &str) -> u64 {
    store.chunks().iter().find(|c| c.text.contains(needle)).unwrap_or_else(|| panic!("no chunk with {needle:?}")).id
}

/// Scores a passage by a hash of its text: an order that has nothing to do with the fused one,
/// so a reranked head is visibly reordered.
struct ScramblingRr;

impl Reranker for ScramblingRr {
    fn id(&self) -> &str {
        "test:scramble"
    }
    fn score(&self, _q: &str, ps: &[&str]) -> Result<Vec<f32>, EmbedError> {
        Ok(ps.iter().map(|p| (crate::corrections::text::fnv64(p.as_bytes()) % 1000) as f32 / 100.0 - 5.0).collect())
    }
}

/// CORR5's online check as the research build ran it: the plain route is
/// `Retriever::retrieve(<chunk text>, top_k = 10)` with the reranker, for every new chunk.
fn research_online_check(store: &KnowledgeStore, idx: &ConceptIndex, rows: &[usize], emb: &dyn Embedder) -> Vec<Record> {
    let rr = ScramblingRr;
    let retriever = Retriever::new(store, Some(emb)).unwrap().with_reranker(&rr);
    let ro = RetrieveOptions { top_k: correct::PLAIN_CANDIDATES, ..RetrieveOptions::default() };
    let mut plain = |row: usize| retriever.retrieve(&store.chunks()[row].text, &ro).unwrap().hits.iter().map(|h| h.chunk_id).collect();
    correct::online_check(store, idx, rows, &mut plain, Check::V2(emb)).unwrap()
}

fn key(r: &Record) -> (u64, u64, Status, VType, Option<String>, Option<u32>) {
    (r.old, r.new, r.status, r.vtype, r.cue.clone(), r.cosine.map(f32::to_bits))
}

// ── What a record does to a result ──────────────────────────────────────────────────────────

fn hit(store: &KnowledgeStore, id: u64, rel: Confidence) -> Hit {
    let c = store.chunk(id).unwrap();
    Hit {
        chunk_id: id,
        source: c.source.clone(),
        title: store.source_title(&c.source).unwrap_or_default().to_string(),
        heading_path: c.heading_path.clone(),
        text: c.text.clone(),
        context: None,
        dense_score: Some(0.5),
        lexical_score: Some(1.0),
        rerank_score: None,
        score: 0.5,
        relevance: rel,
        superseded_by: None,
    }
}

fn record(store: &KnowledgeStore, old: u64, new: u64, status: Status) -> Record {
    let t = store.chunk(new).and_then(|c| store.source(&c.source)).map(|s| s.learned_at).unwrap_or(0);
    Record {
        old,
        new,
        concept: None,
        old_span: (0, 10),
        new_span: (0, 10),
        vtype: VType::Port,
        cue: Some("now".into()),
        status,
        origin: Origin::Online,
        new_learned_at: t,
        detector: 2,
        cosine: Some(0.9),
        cue_pos: Some(correct::CuePos::Sentence),
        slots: vec![],
        new_write: 0,
    }
}

#[test]
fn a_record_reorders_inside_the_returned_hits_and_marks_the_older_one() {
    let emb = BowEmbedder::new(256);
    let store = store_at(&emb, &corpus());
    let old = id_of(&store, "8443");
    let new = id_of(&store, "9443");
    let f1 = id_of(&store, "bed 1 ");
    let f2 = id_of(&store, "bed 2 ");
    let plain = RetrievalResult {
        query: "q".into(),
        hits: vec![hit(&store, old, Confidence::High), hit(&store, f1, Confidence::Low), hit(&store, new, Confidence::Medium), hit(&store, f2, Confidence::Low)],
        confidence: Confidence::High,
        elapsed_ms: 1,
    };
    let recs = vec![record(&store, old, new, Status::Confirmed), record(&store, f2, f1, Status::Suspect)];
    let mut r = plain.clone();
    let a = apply_records(&store, &recs, &mut r);
    let ids: Vec<u64> = r.hits.iter().map(|h| h.chunk_id).collect();
    assert_eq!(ids, vec![new, old, f1, f2], "the newer one moves to directly above the older one; the hits between move down");
    assert_eq!(a.moved, vec![(old, new, 3, 1)]);
    assert_eq!(a.superseded, vec![(old, new)]);
    assert_eq!(r.confidence, plain.confidence, "I3");
    let s = r.hits[1].superseded_by.as_ref().expect("the older hit is marked");
    assert_eq!((s.chunk_id, s.source.as_str(), s.title.as_str(), s.learned_at), (new, "/docs/kestrel-update.md", "Kestrel gateway", 200));
    assert_eq!(newer_rank(&r, 1), Some(1));
    // Every other field of every hit is the plain one: nothing inserted, deleted or rescored.
    let mut sorted: Vec<(u64, u32, Confidence)> = r.hits.iter().map(|h| (h.chunk_id, h.score.to_bits(), h.relevance)).collect();
    let mut before: Vec<(u64, u32, Confidence)> = plain.hits.iter().map(|h| (h.chunk_id, h.score.to_bits(), h.relevance)).collect();
    sorted.sort_by_key(|x| x.0);
    before.sort_by_key(|x| x.0);
    assert_eq!(sorted, before);
    assert!(r.hits.iter().filter(|h| h.chunk_id != old).all(|h| h.superseded_by.is_none()), "Suspect records never act");

    // Already in order: annotated, not moved. The newer one absent: annotated, nothing inserted.
    let mut r2 = RetrievalResult { hits: vec![hit(&store, new, Confidence::High), hit(&store, old, Confidence::Low)], ..plain.clone() };
    let a2 = apply_records(&store, &recs, &mut r2);
    assert!(a2.moved.is_empty() && r2.hits[1].superseded_by.is_some());
    let mut r3 = RetrievalResult { hits: vec![hit(&store, old, Confidence::High), hit(&store, f1, Confidence::Low)], ..plain.clone() };
    apply_records(&store, &recs, &mut r3);
    assert_eq!(r3.hits.len(), 2);
    assert_eq!(r3.hits[0].superseded_by.as_ref().map(|s| s.chunk_id), Some(new));
    assert_eq!(newer_rank(&r3, 0), None);

    // I4: an abstaining result is left exactly as it was.
    let mut r4 = RetrievalResult { confidence: Confidence::None, ..plain.clone() };
    let a4 = apply_records(&store, &recs, &mut r4);
    assert_eq!(r4.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>(), plain.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>());
    assert!(r4.hits.iter().all(|h| h.superseded_by.is_none()) && a4.moved.is_empty());

    // A record whose chunk is no longer live does nothing.
    let mut dead = record(&store, old, new, Status::Confirmed);
    dead.new = 9_999;
    assert!(confirmed_live(&store, &[dead.clone()]).is_empty());
    let mut r5 = plain.clone();
    apply_records(&store, &[dead], &mut r5);
    assert!(r5.hits.iter().all(|h| h.superseded_by.is_none()));
}

// ── Frozen behaviour ────────────────────────────────────────────────────────────────────────

#[test]
fn the_online_check_finds_corr5s_records_with_and_without_the_reranker() {
    let emb = BowEmbedder::new(256);
    let store = store_at(&emb, &corpus());
    let idx = ConceptIndex::build(&store);
    let rows: Vec<usize> = (0..store.len()).collect();
    // The claim the product relies on: with top_k = 10 = the reranker's candidates, the plain
    // route's set of hits is the same with and without the reranker, for every chunk's text.
    let rr = ScramblingRr;
    let with = Retriever::new(&store, Some(&emb)).unwrap().with_reranker(&rr);
    let without = Retriever::new(&store, Some(&emb)).unwrap();
    let ro = RetrieveOptions { top_k: correct::PLAIN_CANDIDATES, ..RetrieveOptions::default() };
    let mut reordered = 0;
    for c in store.chunks() {
        let a: Vec<u64> = with.retrieve(&c.text, &ro).unwrap().hits.iter().map(|h| h.chunk_id).collect();
        let b: Vec<u64> = without.retrieve(&c.text, &ro).unwrap().hits.iter().map(|h| h.chunk_id).collect();
        reordered += usize::from(a != b);
        assert_eq!(a.iter().collect::<BTreeSet<_>>(), b.iter().collect::<BTreeSet<_>>(), "same set for {:?}", c.text);
    }
    assert!(reordered > 0, "the scrambling reranker does reorder, so the sets are compared on real reorders");
    let research = research_online_check(&store, &idx, &rows, &emb);
    let product = update::online_check(&store, &idx, &rows, &emb).unwrap();
    assert_eq!(product, research, "every field of every record");
    assert!(!product.is_empty());
}

#[test]
fn the_records_of_the_fixture_are_pinned() {
    let emb = BowEmbedder::new(256);
    let store = store_at(&emb, &corpus());
    let idx = ConceptIndex::build(&store);
    let rows: Vec<usize> = (0..store.len()).collect();
    let recs = update::online_check(&store, &idx, &rows, &emb).unwrap();
    let confirmed: Vec<(u64, u64, VType, Option<String>)> = recs
        .iter()
        .filter(|r| r.status == Status::Confirmed)
        .map(|r| (r.old, r.new, r.vtype, r.cue.clone()))
        .collect();
    let (k_old, k_new) = (id_of(&store, "8443"), id_of(&store, "9443"));
    let (g_old, g_new) = (id_of(&store, "3 March"), id_of(&store, "14 April"));
    let (f_old, f_new) = (id_of(&store, "£1,450"), id_of(&store, "£1,320"));
    assert_eq!(
        confirmed,
        vec![
            (k_old, k_new, VType::Port, Some("now".into())),
            (g_old, g_new, VType::Date, Some("now".into())),
            (f_old, f_new, VType::Money, Some("revised".into())),
        ],
        "{recs:#?}"
    );
    // The wifi notes: two values, no cue, so at most a Suspect record.
    let (w_a, w_b) = (id_of(&store, "Kelp-4471"), id_of(&store, "Moss-2290"));
    assert!(recs.iter().filter(|r| r.old == w_a && r.new == w_b).all(|r| r.status == Status::Suspect), "{recs:#?}");
    for r in &recs {
        assert_eq!(r.detector, 2);
        assert!(r.cosine.unwrap() >= correct::TAU);
    }
    assert_eq!(format!("{:016x}", super::product_params_hash()), "f19d411e95325ef6");
}

#[test]
fn the_precomputed_pair_check_equals_detector_v2s_for_every_sentence_pair() {
    let emb = BowEmbedder::new(256);
    let mut docs = corpus();
    // Pairs that share no concept, that share several, names on one side only, two differing
    // slots, identifier numbers, value counts outside 1–3.
    docs.push((note("note:x1", "Platform 4 trains leave at 08:15 and 09:15 from the east side of Corrour."), 700));
    docs.push((note("note:x2", "Platform 5 trains now leave at 08:40 from the east side of Corrour."), 800));
    docs.push((note("note:x3", "Version 2.2 was released on 17 June with Heron metrics."), 900));
    docs.push((note("note:x4", "Version 2.3 was released on 22 September, now with Heron metrics."), 1000));
    docs.push((note("note:x5", "Bettina Lund and Hugo Brannigan meet the Feldspar team on Thursday."), 1100));
    docs.push((note("note:x6", "Ines Carvalho now meets the Feldspar team on Friday."), 1200));
    let store = store_at(&emb, &docs);
    let idx = ConceptIndex::build(&store);
    let rows: Vec<(usize, Vec<correct::SentInfo>, HashSet<String>)> = (0..store.len())
        .map(|r| (r, correct::chunk_sentences_for(&store, &idx, r, correct::Detector::V2), correct::header_subject(&store, r)))
        .collect();
    let (mut pairs, mut some) = (0, 0);
    for (_, sa, ha) in &rows {
        let pa: Vec<correct::PairPre> = sa.iter().map(|x| correct::PairPre::of(&idx, x, ha)).collect();
        for (_, sb, hb) in &rows {
            let pb: Vec<correct::PairPre> = sb.iter().map(|x| correct::PairPre::of(&idx, x, hb)).collect();
            for (i, s) in sa.iter().enumerate() {
                for (j, t) in sb.iter().enumerate() {
                    let want = correct::pair_conflict_v2(&idx, s, t, ha, hb);
                    assert_eq!(correct::pair_conflict_v2_pre(&idx, s, t, &pa[i], &pb[j]), want);
                    pairs += 1;
                    some += usize::from(want.is_some());
                }
            }
        }
    }
    assert!(pairs > 500 && some > 20, "{pairs} pairs, {some} conflicts: the corpus exercises both outcomes");
}

#[test]
fn the_plain_route_is_skipped_only_when_no_older_source_exists() {
    let emb = BowEmbedder::new(256);
    // Everything learned in the same second: no candidate can be strictly older.
    let same: Vec<(Document, u64)> = corpus().into_iter().map(|(d, _)| (d, 100)).collect();
    let store = store_at(&emb, &same);
    let idx = ConceptIndex::build(&store);
    let rows: Vec<usize> = (0..store.len()).collect();
    assert!(update::online_check(&store, &idx, &rows, &emb).unwrap().is_empty());
    assert!(research_online_check(&store, &idx, &rows, &emb).is_empty());
}

// ── cube.index.bin updates ──────────────────────────────────────────────────────────────────

fn read(home: &Path, store: &KnowledgeStore) -> index::IndexFile {
    index::read_index(home, store).unwrap().expect("cube.index.bin")
}

#[test]
fn learning_step_by_step_equals_checking_everything_at_once() {
    let emb = BowEmbedder::new(256);
    let docs = corpus();
    // One store, learned in steps, the index updated after each (as `learn` does).
    let a = tempfile::tempdir().unwrap();
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    for (d, t) in &docs {
        let new_from = store.header().next_id;
        add_at(&mut store, &emb, d, *t);
        let r = update::update_index(a.path(), &store, Some(&emb), Scope::Learned { new_from, backlog_limit: update::LEARN_BACKLOG_LIMIT }).unwrap();
        assert_eq!(r.unchecked, 0);
        assert_eq!(r.chunks, store.len());
    }
    let stepwise = read(a.path(), &store);
    // The same store checked in one go (`sage dream` on a store without an index).
    let b = tempfile::tempdir().unwrap();
    let r = update::update_index(b.path(), &store, Some(&emb), Scope::All).unwrap();
    assert_eq!((r.checked, r.unchecked), (store.len(), 0));
    let once = read(b.path(), &store);
    assert_eq!(stepwise.supp.iter().map(key).collect::<Vec<_>>(), once.supp.iter().map(key).collect::<Vec<_>>());
    assert_eq!(stepwise.covered, once.covered);
    assert_eq!(stepwise.index(&store).unwrap().unwrap(), ConceptIndex::build(&store), "I11: the persisted index is a rebuild");
    assert_eq!(stepwise.header.params_hash, super::product_params_hash());
    assert_eq!(stepwise.detector, correct::Detector::V2);
}

#[test]
fn a_large_backlog_is_left_to_the_dream_and_checking_it_later_gives_the_same_records() {
    let emb = BowEmbedder::new(256);
    let docs = corpus();
    let (old, last) = docs.split_at(docs.len() - 4);
    // A store learned without an index ("before v0.8"), then one more learn.
    let mut store = store_at(&emb, old);
    let new_from = store.header().next_id;
    for (d, t) in last {
        add_at(&mut store, &emb, d, *t);
    }
    let dir = tempfile::tempdir().unwrap();
    let backlog = new_from as usize;
    let r = update::update_index(dir.path(), &store, Some(&emb), Scope::Learned { new_from, backlog_limit: backlog - 1 }).unwrap();
    assert_eq!(r.checked, store.len() - backlog, "only this learn's chunks");
    assert_eq!(r.unchecked, backlog);
    assert_eq!(read(dir.path(), &store).lag_rows(&store).len(), backlog);
    // At the limit, the backlog is checked with the learn.
    let d2 = tempfile::tempdir().unwrap();
    let r2 = update::update_index(d2.path(), &store, Some(&emb), Scope::Learned { new_from, backlog_limit: backlog }).unwrap();
    assert_eq!((r2.checked, r2.unchecked), (store.len(), 0));
    // The dream checks the rest; the records equal a check of everything at once.
    let r3 = update::update_index(dir.path(), &store, Some(&emb), Scope::All).unwrap();
    assert_eq!((r3.checked, r3.unchecked), (backlog, 0));
    let full = tempfile::tempdir().unwrap();
    update::update_index(full.path(), &store, Some(&emb), Scope::All).unwrap();
    assert_eq!(
        read(dir.path(), &store).supp.iter().map(key).collect::<Vec<_>>(),
        read(full.path(), &store).supp.iter().map(key).collect::<Vec<_>>()
    );
}

#[test]
fn forgetting_drops_the_records_of_forgotten_passages_and_checks_nothing() {
    let emb = BowEmbedder::new(256);
    let mut store = store_at(&emb, &corpus());
    let dir = tempfile::tempdir().unwrap();
    update::update_index(dir.path(), &store, Some(&emb), Scope::All).unwrap();
    let before = read(dir.path(), &store).supp.len();
    store.remove_source("/docs/kestrel-update.md");
    let r = update::update_index(dir.path(), &store, None, Scope::Forgot).unwrap();
    assert_eq!(r.checked, 0, "forget checks nothing (and needs no embedder)");
    let after = read(dir.path(), &store);
    assert!(after.supp.len() < before);
    assert!(after.supp.iter().all(|r| store.row_of(r.old).is_some() && store.row_of(r.new).is_some()));
    assert_eq!(after.index(&store).unwrap().unwrap(), ConceptIndex::build(&store));
}

#[test]
fn a_damaged_or_foreign_index_is_rebuilt_and_a_newer_one_is_left_alone() {
    let emb = BowEmbedder::new(256);
    let store = store_at(&emb, &corpus());
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(INDEX_FILE), b"not a cube file at all").unwrap();
    let r = update::update_index(dir.path(), &store, Some(&emb), Scope::All).unwrap();
    assert_eq!(r.checked, store.len());
    // A newer format is an error and the file is kept.
    let mut bytes = std::fs::read(dir.path().join(INDEX_FILE)).unwrap();
    bytes[6..10].copy_from_slice(&9u32.to_le_bytes());
    std::fs::write(dir.path().join(INDEX_FILE), &bytes).unwrap();
    let e = update::update_index(dir.path(), &store, Some(&emb), Scope::All).unwrap_err();
    assert!(e.to_string().contains("upgrade SAGE"), "{e}");
    assert_eq!(std::fs::read(dir.path().join(INDEX_FILE)).unwrap(), bytes);
}

// ── The dream ───────────────────────────────────────────────────────────────────────────────

fn cont_bytes(home: &Path) -> Vec<u8> {
    let f: format::CubeFile<dream::CubeHeader> = format::read_file(&home.join(CUBE_FILE), CUBE_MAGIC).unwrap().unwrap();
    f.section(&CONT).unwrap().to_vec()
}

#[test]
fn the_dream_is_deterministic_idempotent_and_never_deletes() {
    let emb = BowEmbedder::new(256);
    // Learned without the online check, so the dream's pass has pairs of its own to find.
    let store = store_at(&emb, &corpus());
    let chunks_before: Vec<(u64, String)> = store.chunks().iter().map(|c| (c.id, c.text.clone())).collect();
    let run = |home: &Path| {
        let idx = ConceptIndex::build(&store);
        dream::dream(home, &store, &idx, &[], &emb, &IndexPhase::default(), Instant::now(), dream::Applies::Yes).unwrap()
    };
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let d1 = run(a.path());
    let d2 = run(a.path());
    let db = run(b.path());
    assert_eq!(d1["dream"], 1);
    assert_eq!(d2["dream"], 2);
    assert_eq!(d1["offline"], true);
    assert_eq!(d1["params_hash"], "f19d411e95325ef6");
    assert_eq!(cont_bytes(a.path()), cont_bytes(b.path()), "deterministic: two stores, the same records byte for byte");
    let after_two = cont_bytes(a.path());
    run(a.path());
    assert_eq!(cont_bytes(a.path()), after_two, "idempotent");
    assert_eq!(d2["corrections"]["new_since_last"], 0);
    assert_eq!(d2["store"]["new_since_last"], 0);
    assert_eq!(d1["corrections"]["found_by_dream"], db["corrections"]["found_by_dream"]);
    let found = d1["corrections"]["found_by_dream"].as_u64().unwrap();
    assert!(found >= 1, "{d1:#}");
    let recs = d1["corrections"]["records"].as_array().unwrap();
    assert!(recs.iter().all(|r| r["origin"] == "dream" && r["detector"] == 2), "{d1:#}");
    assert!(!a.path().join(INDEX_FILE).exists(), "the dream module itself writes only cube.bin");
    // Nothing is deleted or rewritten: the store is untouched, and the log has one line per dream.
    assert_eq!(store.chunks().iter().map(|c| (c.id, c.text.clone())).collect::<Vec<_>>(), chunks_before);
    let log = std::fs::read_to_string(a.path().join(format::DREAMS_LOG)).unwrap();
    assert_eq!(log.lines().count(), 3);
    assert!(!log.contains("\"records\""), "the log keeps the digest, not the record list");

    // With corrections off the dream does the same work and writes the same records; only its
    // report differs: candidates, and where to turn corrections on.
    let c = tempfile::tempdir().unwrap();
    let config = c.path().join("config.toml");
    let idx = ConceptIndex::build(&store);
    let off = dream::dream(c.path(), &store, &idx, &[], &emb, &IndexPhase::default(), Instant::now(), dream::Applies::No { config: &config })
        .unwrap();
    assert_eq!(cont_bytes(c.path()), cont_bytes(b.path()), "the same records, byte for byte");
    assert_eq!(off["corrections"]["records"], db["corrections"]["records"]);
    assert_eq!((off["corrections"]["enabled"].as_bool(), db["corrections"]["enabled"].as_bool()), (Some(false), Some(true)));
    let lines = |d: &serde_json::Value| -> Vec<String> {
        d["digest"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect()
    };
    let (on_lines, off_lines) = (lines(&db), lines(&off));
    let confirmed = db["corrections"]["confirmed"].as_u64().unwrap();
    assert!(confirmed >= 1, "{db:#}");
    let noticed = format!("SAGE noticed {confirmed} place{} where newer information may update older information", if confirmed == 1 { "" } else { "s" });
    assert!(off_lines[2].starts_with(&noticed), "{off_lines:#?}");
    assert!(on_lines[2].starts_with("Corrections: "), "{on_lines:#?}");
    assert!(off_lines.iter().any(|l| l.starts_with("  - ") && l.contains(") may update ") && l.contains("(earlier: “")), "{off_lines:#?}");
    assert!(!off_lines.iter().any(|l| l.contains("search ranks")), "candidates don't affect search: {off_lines:#?}");
    let last = off_lines.last().unwrap();
    assert!(
        last.starts_with("Corrections are off (experimental): ")
            && last.contains("don't affect search until you set [memory] corrections = true in ")
            && last.ends_with(&format!("{}.", config.display())),
        "{last}"
    );
    assert_eq!(on_lines.len() + 1, off_lines.len(), "the same lines, plus where to turn corrections on");
}
