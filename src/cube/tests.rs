//! Hermetic tests of the cube's invariants (A3, §18.11; A5, §20.8): bag-of-words embeddings, scripted
//! rerankers, temp dirs. No models, no network.

use std::collections::HashMap;

use serde_json::Value;

use super::bridges::{key_lexicon, key_text, BridgeMemory, GroupRec, Key, SentPtr};
use super::concepts::{ConceptIndex, Kind};
use super::correct::{self, Origin, Record, Status, VType};
use super::dream::{self, DreamOptions, BGRP, BKEM, BKLX, BRDG, CONT};
use super::format::{self, CUBE_FILE, CUBE_MAGIC};
use super::index;
use super::recall::{self, Arm, CubeOptions, Gate, Inputs, LazyIndex};
use crate::embed::{EmbedError, Embedder, Reranker};
use crate::knowledge::chunk::chunk_document;
use crate::knowledge::lexical::LexicalIndex;
use crate::knowledge::testing::{doc, BowEmbedder};
use crate::knowledge::vecmath::l2_normalize;
use crate::knowledge::{Confidence, Document, Hit, KnowledgeStore, RetrievalResult};

/// Upsert `docs` with explicit `learned_at` times.
fn store_at(emb: &dyn Embedder, docs: &[(Document, u64)]) -> KnowledgeStore {
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    for (d, t) in docs {
        let chunks = chunk_document(d, emb.max_tokens());
        let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
        let embs = emb.embed_documents(&texts).unwrap();
        store.upsert_document_at(d, chunks, embs, *t).unwrap();
    }
    store
}

fn note(source: &str, text: &str) -> Document {
    doc(source, "Note", &[(&[][..], text)])
}

fn fillers(n: usize) -> Vec<Document> {
    (0..n)
        .map(|i| {
            doc(
                &format!("/notes/filler-{i}.md"),
                &format!("Garden diary {i}"),
                &[(&[][..], &format!("Tomatoes and compost in bed {i} need water before the frost arrives this season."))],
            )
        })
        .collect()
}

fn row_of_text(store: &KnowledgeStore, needle: &str) -> usize {
    store.chunks().iter().position(|c| c.text.contains(needle)).unwrap_or_else(|| panic!("no chunk with {needle:?}"))
}

fn id_of_text(store: &KnowledgeStore, needle: &str) -> u64 {
    store.chunks()[row_of_text(store, needle)].id
}

// ── corrections ─────────────────────────────────────────────────────────────────────────────

fn online(store: &KnowledgeStore, new_source: &str) -> Vec<Record> {
    let idx = ConceptIndex::build(store);
    let rows: Vec<usize> = store.chunks().iter().enumerate().filter(|(_, c)| c.source == new_source).map(|(r, _)| r).collect();
    correct::online_check(store, &idx, &rows, &mut |_| vec![], correct::Check::V1).unwrap()
}

#[test]
fn i13_a_cued_port_change_is_a_confirmed_supersession() {
    let emb = BowEmbedder::new(256);
    let store = store_at(
        &emb,
        &[
            (doc("/docs/kestrel.txt", "Kestrel ops", &[(&[][..], "The Kestrel gateway listens on port 8443.")]), 100),
            (note("note:a", "The Kestrel gateway now listens on port 9443."), 200),
        ],
    );
    let recs = online(&store, "note:a");
    assert_eq!(recs.len(), 1, "{recs:?}");
    let r = &recs[0];
    assert_eq!((r.status, r.vtype, r.origin), (Status::Confirmed, VType::Port, Origin::Online));
    assert_eq!(r.old, id_of_text(&store, "8443"));
    assert_eq!(r.new, id_of_text(&store, "9443"));
    assert_eq!(r.cue.as_deref(), Some("now"));
    // Without a cue: Suspect. Not newer: no record at all.
    let store = store_at(
        &emb,
        &[
            (doc("/docs/kestrel.txt", "Kestrel ops", &[(&[][..], "The Kestrel gateway listens on port 8443.")]), 100),
            (note("note:b", "The Kestrel gateway listens on port 9443."), 200),
        ],
    );
    assert_eq!(online(&store, "note:b")[0].status, Status::Suspect);
    let store = store_at(
        &emb,
        &[
            (note("note:a", "The Kestrel gateway now listens on port 9443."), 100),
            (doc("/docs/kestrel.txt", "Kestrel ops", &[(&[][..], "The Kestrel gateway listens on port 8443.")]), 200),
        ],
    );
    assert!(online(&store, "note:a").is_empty(), "candidates come from strictly older sources only");
}

#[test]
fn i13_salience_pairs_staging_production_and_version_lines_are_not_supersessions() {
    let emb = BowEmbedder::new(256);
    let store = store_at(
        &emb,
        &[
            (
                doc(
                    "/docs/heron.md",
                    "Heron Deploy Guide",
                    &[
                        (&["Heron Deploy Guide", "Staging"][..], "Staging listens on port 7311 behind the Heron proxy."),
                        (&["Heron Deploy Guide", "Releases"][..], "Version 2.2 was released on 17 June."),
                    ],
                ),
                100,
            ),
            (note("note:prod", "Production now listens on port 7443 behind the proxy."), 200),
            (note("note:ver", "Version 2.3 was released on 22 September, now with Heron metrics."), 300),
            (note("note:wifi1", "The workshop wifi password is now Kelp-4471."), 400),
            (note("note:wifi2", "The guest wifi password is now Moss-2290."), 500),
        ],
    );
    for src in ["note:prod", "note:ver", "note:wifi2"] {
        let recs: Vec<Record> = online(&store, src).into_iter().filter(|r| r.status == Status::Confirmed).collect();
        assert!(recs.is_empty(), "{src}: {recs:?}");
    }
}

fn hit(store: &KnowledgeStore, needle: &str, logit: f32, rel: Confidence) -> Hit {
    let c = &store.chunks()[row_of_text(store, needle)];
    Hit {
        chunk_id: c.id,
        source: c.source.clone(),
        title: store.source_title(&c.source).unwrap_or_default().to_string(),
        heading_path: c.heading_path.clone(),
        text: c.text.clone(),
        context: None,
        dense_score: Some(0.5),
        lexical_score: Some(1.0),
        rerank_score: Some(logit),
        score: 1.0 / (1.0 + (-logit).exp()),
        relevance: rel,
        superseded_by: None,
    }
}

fn result(hits: Vec<Hit>) -> RetrievalResult {
    let confidence = hits.iter().map(|h| h.relevance).max().unwrap_or(Confidence::None);
    RetrievalResult { query: "q".into(), hits, confidence, elapsed_ms: 0 }
}

fn record(old: u64, new: u64, t: u64) -> Record {
    Record {
        old,
        new,
        concept: None,
        old_span: (0, 1),
        new_span: (0, 1),
        vtype: VType::Port,
        cue: Some("now".into()),
        status: Status::Confirmed,
        origin: Origin::Online,
        new_learned_at: t,
        detector: 1,
        cosine: None,
        cue_pos: None,
    }
}

#[test]
fn corrections_reorder_within_top_k_and_never_delete_or_insert() {
    let emb = BowEmbedder::new(256);
    let store = store_at(
        &emb,
        &[
            (note("note:1", "Old fact alpha port 8443."), 100),
            (note("note:2", "Unrelated beta passage."), 110),
            (note("note:3", "New fact gamma port 9443."), 200),
            (note("note:4", "Another delta passage."), 120),
        ],
    );
    let lex = LexicalIndex::build(&store);
    let idx = LazyIndex::ready(ConceptIndex::build(&store));
    let (old, new) = (id_of_text(&store, "alpha"), id_of_text(&store, "gamma"));
    let absent = id_of_text(&store, "delta");
    let records = vec![record(old, new, 200), record(id_of_text(&store, "beta"), absent, 300)];
    let plain = result(vec![
        hit(&store, "alpha", 1.0, Confidence::Medium),
        hit(&store, "beta", 0.5, Confidence::Medium),
        hit(&store, "gamma", 0.2, Confidence::Medium),
    ]);
    let inp = Inputs { store: &store, lexical: &lex, reranker: None, query: "q", qn: None, k: 3, records: &records, bridges: None, index: &idx };
    let opts = CubeOptions { arm: Arm::Corr, gate: Gate::Registered, trace: false };
    let out = recall::recall(&inp, plain.clone(), &opts);
    let ids: Vec<u64> = out.result.hits.iter().map(|h| h.chunk_id).collect();
    assert_eq!(ids, vec![new, old, id_of_text(&store, "beta")], "new moves directly above old");
    assert_eq!(out.hit_info[1].superseded_by, Some(new));
    assert_eq!(out.hit_info[2].superseded_by, Some(absent), "annotated even when the new chunk isn't returned");
    let mut a: Vec<u64> = ids.clone();
    let mut b: Vec<u64> = plain.hits.iter().map(|h| h.chunk_id).collect();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b, "the returned set is the plain set");
    assert_eq!(out.result.confidence, plain.confidence);
    // I4: confidence `none` changes nothing.
    let mut none = plain.clone();
    for h in &mut none.hits {
        h.relevance = Confidence::None;
    }
    none.confidence = Confidence::None;
    let out = recall::recall(&inp, none.clone(), &opts);
    assert_eq!(out.result.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>(), none.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>());
    assert!(out.hit_info.iter().all(|c| c.superseded_by.is_none()));
    // The bridge arm ignores supersession records.
    let out = recall::recall(&inp, plain.clone(), &CubeOptions { arm: Arm::Bridge, ..opts });
    assert_eq!(out.result.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>(), plain.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>());
}

// ── bridges: recall ─────────────────────────────────────────────────────────────────────────

/// Scores a passage by the first marker it contains.
struct ScriptedRr(Vec<(&'static str, f32)>);

impl Reranker for ScriptedRr {
    fn id(&self) -> &str {
        crate::embed::DEFAULT_RERANKER
    }
    fn score(&self, _q: &str, ps: &[&str]) -> Result<Vec<f32>, EmbedError> {
        Ok(ps.iter().map(|p| self.0.iter().find(|(m, _)| p.contains(m)).map(|(_, s)| *s).unwrap_or(-4.0)).collect())
    }
}

/// Store: source A (three chunks), B, C, D (one each); a bridge memory with keys chosen by the
/// test, each embedded as the query itself so GB3 passes.
fn bridge_fixture() -> (KnowledgeStore, BowEmbedder) {
    let emb = BowEmbedder::new(512);
    let store = store_at(
        &emb,
        &[
            (doc("/a.md", "A", &[(&["one"][..], "Alpha one budget words here."), (&["two"][..], "Alpha two staffing words here."), (&["three"][..], "Alpha three travel words here.")]), 1),
            (doc("/b.md", "B", &[(&[][..], "Bravo marathon target sentence here.")]), 2),
            (doc("/c.md", "C", &[(&[][..], "Charlie unique source passage here.")]), 3),
            (doc("/d.md", "D", &[(&[][..], "Delta second target sentence here.")]), 4),
        ],
    );
    (store, emb)
}

fn memory(store: &KnowledgeStore, pairs: &[(&str, &str)], qn: &[f32]) -> BridgeMemory {
    let ptr = |needle: &str| {
        let c = &store.chunks()[row_of_text(store, needle)];
        SentPtr { chunk_id: c.id, start: 0, len: c.text.len() as u32 }
    };
    let keys: Vec<Key> = pairs
        .iter()
        .enumerate()
        .map(|(i, (a, b))| {
            let (pa, pb) = (ptr(a), ptr(b));
            let (a, b) = if pa <= pb { (pa, pb) } else { (pb, pa) };
            Key { key_id: i as u32, group: 0, a, b, score: 1.0 }
        })
        .collect();
    let texts: Vec<String> = keys.iter().map(|k| key_text(store, k).unwrap()).collect();
    let mut emb = vec![];
    for _ in &keys {
        emb.extend_from_slice(qn);
    }
    BridgeMemory {
        groups: vec![GroupRec { norm: "x".into(), display: "Xavier".into(), kind: Kind::Name, df: 2, sdf: 2, idf: 3.0 }],
        lex: key_lexicon(&texts),
        keys,
        emb,
        dim: qn.len(),
    }
}

fn qvec(emb: &BowEmbedder, q: &str) -> Vec<f32> {
    let mut v = emb.embed_query(q).unwrap();
    l2_normalize(&mut v);
    if v.iter().all(|&x| x == 0.0) {
        v[0] = 1.0;
    }
    v
}

fn run_bridge(store: &KnowledgeStore, mem: &BridgeMemory, rr: &ScriptedRr, qn: &[f32], plain: RetrievalResult, k: usize) -> recall::Recalled {
    let lex = LexicalIndex::build(store);
    let idx = LazyIndex::ready(ConceptIndex::build(store));
    let inp = Inputs { store, lexical: &lex, reranker: Some(rr), query: "Which race words", qn: Some(qn), k, records: &[], bridges: Some(mem), index: &idx };
    recall::recall(&inp, plain, &CubeOptions { arm: Arm::Bridge, gate: Gate::Registered, trace: true })
}

#[test]
fn a_bridge_takes_the_lowest_unprotected_redundant_slot_and_appends_its_chunk() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Alpha one", "Bravo"), ("Charlie", "Delta")], &qn);
    let rr = ScriptedRr(vec![("Bravo", 3.0), ("Charlie", -3.0)]);
    let plain = result(vec![
        hit(&store, "Alpha one", 0.5, Confidence::Medium),
        hit(&store, "Alpha two", -0.5, Confidence::Low),
        hit(&store, "Charlie", -0.8, Confidence::Low),
        hit(&store, "Alpha three", -1.0, Confidence::Low),
    ]);
    let out = run_bridge(&store, &mem, &rr, &qn, plain.clone(), 4);
    let ids: Vec<u64> = out.result.hits.iter().map(|h| h.chunk_id).collect();
    let id = |n: &str| id_of_text(&store, n);
    assert_eq!(ids, vec![id("Alpha one"), id("Alpha two"), id("Charlie"), id("Bravo")], "{}", out.info);
    assert_eq!(out.info["bridge"]["decision"], "inserted");
    assert_eq!(out.info["bridge"]["removed"][0]["chunk_id"], id("Alpha three"));
    assert_eq!(out.result.hits[0].chunk_id, plain.hits[0].chunk_id, "rank 1 never changes");
    assert_eq!(out.result.confidence, plain.confidence, "I3");
    let vias: Vec<&Value> = out.hit_info.iter().filter_map(|c| c.via.as_ref()).collect();
    assert_eq!(vias.len(), 1, "at most one bridge per query");
    assert_eq!(vias[0]["kind"], "bridge");
    assert_eq!(vias[0]["partner"], id("Alpha one"));
    let ins = &out.result.hits[3];
    assert!(ins.rerank_score.is_none() && ins.score <= out.result.hits[2].score && ins.relevance <= plain.confidence);
}

#[test]
fn protected_hits_are_never_displaced() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Charlie", "Bravo")], &qn);
    let rr = ScriptedRr(vec![("Bravo", 3.0)]);
    let id = |n: &str| id_of_text(&store, n);
    // Redundant hits at `medium` are protected; so is the bridge's own returned chunk ("Charlie"
    // here is unique-source anyway). No unprotected slot → nothing is inserted.
    let plain = result(vec![
        hit(&store, "Alpha one", 0.9, Confidence::Medium),
        hit(&store, "Alpha two", 0.5, Confidence::Medium),
        hit(&store, "Charlie", -0.8, Confidence::Low),
        hit(&store, "Alpha three", 0.1, Confidence::Medium),
    ]);
    let out = run_bridge(&store, &mem, &rr, &qn, plain.clone(), 4);
    assert_eq!(out.info["bridge"]["decision"], "no_slot", "{}", out.info);
    assert_eq!(out.result.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>(), plain.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>());
    assert_eq!(out.info["associations"][0]["key"], 0);
    // A free place is used before any slot.
    let short = result(plain.hits[..3].to_vec());
    let out = run_bridge(&store, &mem, &rr, &qn, short, 4);
    assert_eq!(out.info["bridge"]["decision"], "inserted");
    assert_eq!(out.result.hits.last().unwrap().chunk_id, id("Bravo"));
    assert!(out.info["bridge"]["removed"].as_array().unwrap().is_empty());
}

#[test]
fn two_missing_chunks_take_two_slots_or_nothing() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Bravo", "Delta")], &qn);
    let rr = ScriptedRr(vec![("Bravo", 3.0)]);
    let id = |n: &str| id_of_text(&store, n);
    let plain = result(vec![
        hit(&store, "Alpha one", 0.5, Confidence::Medium),
        hit(&store, "Alpha two", -0.5, Confidence::Low),
        hit(&store, "Charlie", -0.8, Confidence::Low),
        hit(&store, "Alpha three", -1.0, Confidence::Low),
    ]);
    let out = run_bridge(&store, &mem, &rr, &qn, plain.clone(), 4);
    let ids: Vec<u64> = out.result.hits.iter().map(|h| h.chunk_id).collect();
    assert_eq!(ids, vec![id("Alpha one"), id("Charlie"), id("Bravo"), id("Delta")], "{}", out.info);
    assert_eq!(out.info["bridge"]["two_slots"], true);
    // With only one unprotected slot, nothing is inserted.
    let mut one = plain.clone();
    one.hits[1].relevance = Confidence::Medium;
    let out = run_bridge(&store, &mem, &rr, &qn, one.clone(), 4);
    assert_eq!(out.info["bridge"]["decision"], "no_slot");
    assert_eq!(out.result.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>(), one.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>());
}

#[test]
fn the_gate_floor_margin_and_preconditions() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Alpha one", "Bravo")], &qn);
    let plain = result(vec![
        hit(&store, "Alpha one", 0.5, Confidence::Medium),
        hit(&store, "Alpha two", -0.5, Confidence::Low),
        hit(&store, "Alpha three", -1.0, Confidence::Low),
    ]);
    // r* = 0.8 < ℓ_max + 0.5 = 1.0: below the margin.
    let out = run_bridge(&store, &mem, &ScriptedRr(vec![("Bravo", 0.8)]), &qn, plain.clone(), 3);
    assert_eq!(out.info["bridge"]["decision"], "below_margin");
    // r* below −1.6: below the floor.
    let low = result(vec![hit(&store, "Alpha one", -1.9, Confidence::Low), hit(&store, "Alpha two", -2.0, Confidence::Low)]);
    let out = run_bridge(&store, &mem, &ScriptedRr(vec![("Bravo", -1.7)]), &qn, low, 3);
    assert_eq!(out.info["bridge"]["decision"], "below_floor");
    // The tight gate needs r* ≥ ℓ_max + 1.5.
    let lex = LexicalIndex::build(&store);
    let idx = LazyIndex::ready(ConceptIndex::build(&store));
    let rr = ScriptedRr(vec![("Bravo", 1.8)]);
    let inp = Inputs { store: &store, lexical: &lex, reranker: Some(&rr), query: "Which race words", qn: Some(&qn), k: 3, records: &[], bridges: Some(&mem), index: &idx };
    let o = |g| CubeOptions { arm: Arm::Bridge, gate: g, trace: false };
    assert_eq!(recall::recall(&inp, plain.clone(), &o(Gate::Registered)).info["bridge"]["decision"], "inserted");
    assert_eq!(recall::recall(&inp, plain.clone(), &o(Gate::Tight)).info["bridge"]["decision"], "below_margin");
    // GB0 (confidence none), GB1 (topic intent), no reranker: nothing happens.
    let mut none = plain.clone();
    none.confidence = Confidence::None;
    let out = run_bridge(&store, &mem, &rr, &qn, none, 3);
    assert_eq!(out.info["bridge"]["decision"], "gated");
    let topic = Inputs { query: "What do you know about Bravo?", ..inp };
    assert_eq!(recall::recall(&topic, plain.clone(), &o(Gate::Registered)).info["bridge"]["decision"], "gated");
    let norr = Inputs { reranker: None, ..inp };
    let out = recall::recall(&norr, plain.clone(), &o(Gate::Registered));
    assert_eq!(out.info["judge"], "none");
    assert_eq!(out.result.hits.len(), plain.hits.len());
    // GB2: both chunks returned → nothing eligible.
    let both = result(vec![hit(&store, "Alpha one", 0.5, Confidence::Medium), hit(&store, "Bravo", -0.5, Confidence::Low)]);
    let out = run_bridge(&store, &mem, &rr, &qn, both, 3);
    assert_eq!(out.info["bridge"]["decision"], "none_eligible");
}

// ── the dream ───────────────────────────────────────────────────────────────────────────────

fn dream_corpus() -> Vec<(Document, u64)> {
    let mut v: Vec<(Document, u64)> = fillers(30).into_iter().map(|d| (d, 10)).collect();
    v.push((
        doc(
            "/docs/board.md",
            "Board minutes",
            &[(&["Board minutes", "Budget"][..], "Hugo Brannigan, the finance director of Larkspur, signed the annual budget on Tuesday.")],
        ),
        20,
    ));
    v.push((doc("/docs/news.txt", "Newsletter", &[(&[][..], "Hugo is training hard for the Kestrel marathon this October with the running club.")]), 30));
    v.push((
        doc("/docs/ops.txt", "Gateway", &[(&[][..], "The Kestrel gateway for the running club listens on port 8443 behind the north firewall proxy.")]),
        40,
    ));
    v.push((note("note:fix", "The Kestrel gateway for the running club now listens on port 9443 behind the north firewall proxy."), 50));
    v
}

fn sections(home: &std::path::Path) -> HashMap<[u8; 4], Vec<u8>> {
    let f = format::read_file::<dream::CubeHeader>(&home.join(CUBE_FILE), CUBE_MAGIC).unwrap().unwrap();
    f.sections.into_iter().filter(|(t, _)| [BRDG, BKEM, BKLX, BGRP, CONT].contains(t)).collect()
}

#[test]
fn the_dream_is_deterministic_idempotent_and_pointer_only() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &dream_corpus());
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let opts = DreamOptions::default();
    let d1 = dream::dream(a.path(), &store, &emb, None, &opts).unwrap();
    let d2 = dream::dream(b.path(), &store, &emb, None, &opts).unwrap();
    assert!(d1["bridges"]["made"].as_u64().unwrap() >= 1, "{d1}");
    assert_eq!(sections(a.path()), sections(b.path()), "two dreams from one state write identical sections");
    assert_eq!(d1["bridges"]["set_hash"], d2["bridges"]["set_hash"]);
    // Idempotent: a second dream changes nothing.
    let before = sections(a.path());
    let d3 = dream::dream(a.path(), &store, &emb, None, &opts).unwrap();
    assert_eq!(d3["dream"], 2);
    assert_eq!((d3["bridges"]["new"].as_u64(), d3["bridges"]["removed"].as_u64()), (Some(0), Some(0)));
    assert_eq!(d3["bridges"]["set_hash"], d1["bridges"]["set_hash"]);
    assert_eq!(d3["store"]["new_since_last"], 0);
    assert_eq!(sections(a.path()), before);
    // Pointer-only: no sentence text in cube.bin.
    let bytes = std::fs::read(a.path().join(CUBE_FILE)).unwrap();
    for needle in ["finance director", "Kestrel marathon", "signed the annual budget", "training hard"] {
        assert!(!bytes.windows(needle.len()).any(|w| w == needle.as_bytes()), "{needle} stored in cube.bin");
    }
    // The bridge joins the two "Hugo" sources, keyed by the group's display form.
    let cube = dream::load_cube(a.path(), &store).unwrap().unwrap();
    let k = cube.bridges.keys.iter().find(|k| cube.bridges.groups[k.group as usize].norm == "hugo brannigan").expect("a Hugo key");
    let text = key_text(&store, k).unwrap();
    assert!(text.contains("finance director") && text.contains("marathon"), "{text}");
    // D9 finds the cued correction; the digest has the registered fields.
    assert_eq!(d1["corrections"]["found_by_dream"], 1, "{d1}");
    assert_eq!(d1["corrections"]["confirmed"], 1);
    for f in ["dream", "seconds", "load_avg", "offline", "seed", "timings_ms", "store", "extractor", "bridges", "corrections", "budget", "cube_bytes", "params_hash", "digest"] {
        assert!(d1.get(f).is_some(), "digest lacks {f}");
    }
    for f in ["load", "index", "groups", "select", "embed", "lexical", "corrections", "save", "total"] {
        assert!(d1["timings_ms"].get(f).is_some(), "timings lack {f}");
    }
    assert_eq!(d1["extractor"]["version"], 2);
    assert_eq!(d1["extractor"]["index_check"]["equal"], Value::Null, "no cube.index.bin yet");
    assert_eq!(d1["offline"], true);
    assert!(d1["bridges"]["llm"].is_null());
    assert_eq!(d1["budget"]["max_bridges"], 20000);
}

#[test]
fn no_bridges_and_the_eligibility_rules() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &dream_corpus());
    let dir = tempfile::tempdir().unwrap();
    let d = dream::dream(dir.path(), &store, &emb, None, &DreamOptions { bridges: false, ..DreamOptions::default() }).unwrap();
    assert_eq!(d["bridges"]["enabled"], false);
    assert_eq!(d["bridges"]["made"], 0);
    let cube = dream::load_cube(dir.path(), &store).unwrap().unwrap();
    assert!(cube.bridges.keys.is_empty());
    // "Kestrel" is in 3 sources of 34 chunks: idf = ln(1 + 31.5/3.5) ≈ 2.30 ≥ ln 10? No: < → excluded by IDF.
    let idx = ConceptIndex::build(&store);
    let lex = LexicalIndex::build(&store);
    let built = super::bridges::build(&store, &idx, &lex, None);
    assert!(built.groups.iter().all(|g| g.idf >= super::bridges::GROUP_IDF_MIN && g.sdf >= 2 && g.df <= 64));
    assert!(built.keys.len() <= super::bridges::MAX_KEYS);
}

#[test]
fn the_index_file_roundtrips_and_equals_a_rebuild() {
    let emb = BowEmbedder::new(256);
    let store = store_at(&emb, &dream_corpus());
    let dir = tempfile::tempdir().unwrap();
    let idx = ConceptIndex::build(&store);
    index::write_index(dir.path(), &store, &idx, &[record(u64::MAX - 1, u64::MAX - 2, 3)], correct::Detector::V1).unwrap();
    let f = index::read_index(dir.path(), &store).unwrap().unwrap();
    assert_eq!(f.index(&store).unwrap().unwrap(), ConceptIndex::build(&store), "I11");
    assert_eq!(f.supp.len(), 1);
    assert!(f.lag_rows(&store).is_empty());
    // The dream's I11 check.
    let d = dream::dream(dir.path(), &store, &emb, None, &DreamOptions::default()).unwrap();
    assert_eq!(d["extractor"]["index_check"]["equal"], true);
    assert_eq!(d["corrections"]["online"], 0, "the fixture record points at no live chunk");
    // A file bound to another store is an error with a hint (I9).
    let path = dir.path().join(super::format::INDEX_FILE);
    let mut file = format::read_file::<index::IndexHeader>(&path, super::format::INDEX_MAGIC).unwrap().unwrap();
    file.header.binding.store_created_at += 1;
    let secs: Vec<([u8; 4], Vec<u8>)> = file.sections.into_iter().collect();
    std::fs::write(&path, format::encode_file(super::format::INDEX_MAGIC, file.version, &file.header, &secs)).unwrap();
    let e = index::read_index(dir.path(), &store).err().expect("foreign");
    assert!(e.to_string().contains("another knowledge store"), "{e}");
    let e = dream::dream(dir.path(), &store, &emb, None, &DreamOptions::default()).expect_err("foreign");
    assert!(e.to_string().contains("another knowledge store"), "{e}");
}

// ── A5: corrections detector v2 (§20.3) ─────────────────────────────────────────────────────

/// Sentence passages for V2(d): the first marker a passage contains picks its vector. The
/// vectors are exact dyadic unit vectors, so the cosines below are exact.
struct MarkerEmb(Vec<(&'static str, [f32; 8])>);

impl Embedder for MarkerEmb {
    fn id(&self) -> &str {
        "test:marker"
    }
    fn dim(&self) -> usize {
        8
    }
    fn max_tokens(&self) -> usize {
        256
    }
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|t| self.0.iter().find(|(m, _)| t.contains(m)).map(|(_, v)| v.to_vec()).unwrap_or_else(|| E7.to_vec())).collect())
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(self.embed_documents(&[text])?.remove(0))
    }
}

const E0: [f32; 8] = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
const E7: [f32; 8] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
/// cos(E0, ·) = 0.75 exactly: (3, 1, 1, 1, 2)/4.
const AT_TAU: [f32; 8] = [0.75, 0.25, 0.25, 0.25, 0.5, 0.0, 0.0, 0.0];
/// cos(E0, ·) = 191/256 ≈ 0.746: (191, 170, 12, 3, 1, 1)/256.
const BELOW_TAU: [f32; 8] = [191.0 / 256.0, 170.0 / 256.0, 12.0 / 256.0, 3.0 / 256.0, 1.0 / 256.0, 1.0 / 256.0, 0.0, 0.0];

/// Detector v2's online check for the chunks of `new_source`; every chunk is a plain-hit
/// candidate, so the concept route doesn't decide what is checked.
fn online_v2(store: &KnowledgeStore, new_source: &str, emb: &dyn Embedder) -> Vec<Record> {
    let idx = ConceptIndex::build(store);
    let rows: Vec<usize> = store.chunks().iter().enumerate().filter(|(_, c)| c.source == new_source).map(|(r, _)| r).collect();
    let all: Vec<u64> = store.chunks().iter().map(|c| c.id).collect();
    correct::online_check(store, &idx, &rows, &mut |_| all.clone(), correct::Check::V2(emb)).unwrap()
}

fn one_record(recs: &[Record], old: u64) -> Option<&Record> {
    let v: Vec<&Record> = recs.iter().filter(|r| r.old == old).collect();
    assert!(v.len() <= 1, "one record per (new, old) pair: {v:?}");
    v.first().copied()
}

#[test]
fn v2_a_cued_correction_with_one_sided_detail_and_a_thousands_price_is_confirmed() {
    let emb = BowEmbedder::new(256);
    let store = store_at(
        &emb,
        &[
            (doc("/docs/catalogue.md", "Catalogue", &[(&[][..], "The Ostrander kettle costs £2,150 per crate.")]), 100),
            (note("note:k", "The Ostrander kettle from the Hallam works now costs £2,480 per crate."), 200),
        ],
    );
    let old = id_of_text(&store, "£2,150");
    let recs = online_v2(&store, "note:k", &MarkerEmb(vec![("Ostrander", E0)]));
    let r = one_record(&recs, old).expect("a record");
    assert_eq!((r.status, r.vtype, r.detector), (Status::Confirmed, VType::Money, 2), "{r:?}");
    assert_eq!((r.cue.as_deref(), r.cue_pos), (Some("now"), Some(correct::CuePos::Sentence)));
    assert_eq!(r.cosine, Some(1.0));
    assert_eq!(r.new, id_of_text(&store, "£2,480"));
    assert_eq!(r.concept.as_deref(), Some("ostrander"));
    // "Hallam" (a name on one side only) counts as no second conflict under v2; A3's detector
    // makes no record here (one-sided name, and "£2,150" split at the comma).
    assert!(online(&store, "note:k").iter().all(|r| r.status != Status::Confirmed));
}

#[test]
fn v2_rejects_two_differing_filled_slots_and_unequal_identifier_numbers() {
    let emb = BowEmbedder::new(256);
    // §5.3's example: version and date both differ: two different statements.
    let store = store_at(
        &emb,
        &[
            (doc("/docs/heron.md", "Heron Deploy Guide", &[(&["Heron Deploy Guide", "Releases"][..], "Version 2.2 was released on 17 June.")]), 100),
            (note("note:ver", "Version 2.3 was released on 22 September, now with Heron metrics."), 200),
        ],
    );
    let recs = online_v2(&store, "note:ver", &MarkerEmb(vec![("released", E0)]));
    assert!(one_record(&recs, id_of_text(&store, "2.2")).is_none(), "{recs:?}");
    // Identifier numbers name the subject: platform 4 is not platform 6.
    let store = store_at(
        &emb,
        &[
            (doc("/docs/station.md", "Station", &[(&[][..], "Platform 4 trains leave at 08:15.")]), 100),
            (note("note:p6", "Platform 6 trains now leave at 08:40."), 200),
            (note("note:p4", "Platform 4 trains now leave at 08:40."), 300),
        ],
    );
    let old = id_of_text(&store, "08:15");
    let m = MarkerEmb(vec![("trains", E0)]);
    assert!(one_record(&online_v2(&store, "note:p6", &m), old).is_none());
    let r = online_v2(&store, "note:p4", &m);
    let r = one_record(&r, old).expect("platform 4 against platform 4");
    assert_eq!((r.status, r.vtype), (Status::Confirmed, VType::Time));
}

#[test]
fn v2_weekdays_and_bare_numbers_are_values() {
    let emb = BowEmbedder::new(256);
    let store = store_at(
        &emb,
        &[
            (doc("/docs/choir.md", "Choir", &[(&[][..], "The Brackley choir rehearses every Tuesday in the vestry.")]), 100),
            (doc("/docs/lockers.md", "Lockers", &[(&[][..], "The Quillon locker code is 4417.")]), 110),
            (note("note:choir", "The Brackley choir now rehearses every Wednesday in the vestry."), 200),
            (note("note:code", "The Quillon locker code is now 9052."), 210),
        ],
    );
    let m = MarkerEmb(vec![("choir", E0), ("locker", E0)]);
    let r = online_v2(&store, "note:choir", &m);
    let r = one_record(&r, id_of_text(&store, "Tuesday")).expect("weekday");
    assert_eq!((r.status, r.vtype), (Status::Confirmed, VType::Weekday));
    let r = online_v2(&store, "note:code", &m);
    let r = one_record(&r, id_of_text(&store, "4417")).expect("number");
    assert_eq!((r.status, r.vtype), (Status::Confirmed, VType::Number));
    // A3's detector reads neither as a value.
    assert!(online(&store, "note:choir").is_empty() && online(&store, "note:code").is_empty());
}

#[test]
fn v2_needs_a_shared_subject_term() {
    let emb = BowEmbedder::new(256);
    let m = MarkerEmb(vec![("trays", E0), ("fares", E0)]);
    let store = store_at(
        &emb,
        &[
            (doc("/docs/garden.md", "Garden", &[(&[][..], "Seed trays are £12.")]), 100),
            (note("note:bus", "Bus fares now total £15."), 200),
            (note("note:trays", "Seed trays now cost £15."), 300),
        ],
    );
    let old = id_of_text(&store, "£12");
    assert!(one_record(&online_v2(&store, "note:bus", &m), old).is_none(), "money differs, but no subject term is shared");
    let r = online_v2(&store, "note:trays", &m);
    let r = one_record(&r, old).expect("seed trays");
    assert_eq!((r.status, r.vtype), (Status::Confirmed, VType::Money));
}

#[test]
fn v2_the_cue_must_be_in_the_sentence_the_title_or_the_heading_path() {
    let emb = BowEmbedder::new(256);
    let old_doc = || (doc("/docs/rota.md", "Rota", &[(&[][..], "The Lattimer rota starts at 06:45.")]), 100);
    let m = MarkerEmb(vec![("Lattimer", E0)]);
    let cases: Vec<(Document, Status, Option<correct::CuePos>)> = vec![
        (note("note:s", "The Lattimer rota now starts at 07:30."), Status::Confirmed, Some(correct::CuePos::Sentence)),
        (doc("/docs/fix.md", "Rota correction", &[(&[][..], "The Lattimer rota starts at 07:30.")]), Status::Confirmed, Some(correct::CuePos::Title)),
        (doc("/docs/times.md", "Rota", &[(&["Rota", "Revised times"][..], "The Lattimer rota starts at 07:30.")]), Status::Confirmed, Some(correct::CuePos::Heading)),
        (note("note:c", "The Lattimer rota starts at 07:30. The canteen is now open late."), Status::Suspect, Some(correct::CuePos::Chunk)),
        (note("note:n", "The Lattimer rota starts at 07:30."), Status::Suspect, None),
    ];
    for (d, status, pos) in cases {
        let src = d.source.clone();
        let store = store_at(&emb, &[old_doc(), (d, 200)]);
        let recs = online_v2(&store, &src, &m);
        let r = one_record(&recs, id_of_text(&store, "06:45")).unwrap_or_else(|| panic!("{src}: no record"));
        assert_eq!((r.status, r.cue_pos, r.vtype), (status, pos, VType::Time), "{src}: {r:?}");
        if src == "note:c" {
            // A3's detector accepted a cue anywhere in the newer chunk.
            assert_eq!(online(&store, &src).first().map(|r| r.status), Some(Status::Confirmed));
        }
    }
}

#[test]
fn v2_tau_is_inclusive_at_0_75() {
    let emb = BowEmbedder::new(256);
    let m = MarkerEmb(vec![("09:10", E0), ("09:25", AT_TAU), ("09:40", BELOW_TAU)]);
    let old = || (doc("/docs/ferry.md", "Ferry", &[(&[][..], "The Tamsin ferry leaves the north quay at 09:10.")]), 100);
    let store = store_at(&emb, &[old(), (note("note:a", "The Tamsin ferry now leaves the north quay at 09:25."), 200)]);
    let recs = online_v2(&store, "note:a", &m);
    let r = one_record(&recs, id_of_text(&store, "09:10")).expect("cos = τ passes");
    assert_eq!((r.status, r.cosine), (Status::Confirmed, Some(0.75)));
    let store = store_at(&emb, &[old(), (note("note:b", "The Tamsin ferry now leaves the north quay at 09:40."), 200)]);
    assert!(one_record(&online_v2(&store, "note:b", &m), id_of_text(&store, "09:10")).is_none(), "cos = 191/256 < τ");
}

#[test]
fn v2_salience_like_pairs_without_a_cue_are_never_confirmed() {
    let emb = BowEmbedder::new(256);
    let store = store_at(
        &emb,
        &[
            (note("note:home", "My home insurance with Corvane renews on 3 March."), 100),
            (note("note:car", "My car insurance with Corvane renews on 19 August."), 200),
        ],
    );
    let recs = online_v2(&store, "note:car", &MarkerEmb(vec![("insurance", E0)]));
    assert!(recs.iter().all(|r| r.status == Status::Suspect), "{recs:?}");
}

#[test]
fn record_layouts_a3s_bytes_for_v1_and_format_2_for_v2() {
    // A detector-1 record encodes exactly as A3's build wrote it (bincode varints).
    let r1 = record(5, 7, 200);
    let one = std::slice::from_ref(&r1);
    assert_eq!(correct::encode_records(one, 1), vec![1, 5, 7, 0, 0, 1, 0, 1, 0, 1, 3, b'n', b'o', b'w', 0, 0, 200]);
    let p = std::path::Path::new("x");
    assert_eq!(correct::decode_records(p, "SUPP", &correct::encode_records(one, 1), 1).unwrap(), one.to_vec());
    let r2 = Record { detector: 2, cosine: Some(0.8125), cue_pos: Some(correct::CuePos::Title), vtype: VType::Weekday, ..r1.clone() };
    assert_eq!(correct::decode_records(p, "SUPP", &correct::encode_records(&[r1.clone(), r2.clone()], 2), 2).unwrap(), vec![r1.clone(), r2.clone()]);
    use correct::{records_file_version as v, Detector as D};
    assert_eq!((v(D::V1, one), v(D::V1, &[]), v(D::V2, &[]), v(D::V1, std::slice::from_ref(&r2))), (1, 1, 2, 2));
    // cube.index.bin: a v1 writer writes format 1 without CDET; a v2 writer format 2 with it.
    let emb = BowEmbedder::new(256);
    let store = store_at(&emb, &dream_corpus());
    let idx = ConceptIndex::build(&store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format::INDEX_FILE);
    index::write_index(dir.path(), &store, &idx, one, D::V1).unwrap();
    let raw = format::read_file::<index::IndexHeader>(&path, format::INDEX_MAGIC).unwrap().unwrap();
    assert_eq!(raw.version, 1);
    assert!(raw.section(&format::CDET).is_none());
    assert_eq!(raw.header.params_hash, super::params_hash(Gate::Registered, D::V1));
    let f = index::read_index(dir.path(), &store).unwrap().unwrap();
    assert_eq!((f.detector, f.supp.clone()), (D::V1, vec![r1.clone()]));
    index::write_index(dir.path(), &store, &idx, &[r1.clone(), r2.clone()], D::V2).unwrap();
    let raw = format::read_file::<index::IndexHeader>(&path, format::INDEX_MAGIC).unwrap().unwrap();
    assert_eq!(raw.version, 2);
    let f = index::read_index(dir.path(), &store).unwrap().unwrap();
    assert_eq!((f.detector, f.supp.clone()), (D::V2, vec![r1, r2]));
    assert_eq!(f.index(&store).unwrap().unwrap(), idx, "CIDX is unchanged by the record layout");
}

#[test]
fn params_hash_is_a3s_for_a3_flags_and_covers_the_a5_parameters() {
    use super::correct::Detector as D;
    // R3's dreams reported params_hash 2899586ac98f19ad (eval/research/results/cube-R3.md).
    assert_eq!(format!("{:016x}", super::params_hash(Gate::Registered, D::V1)), "2899586ac98f19ad");
    let all = [
        super::params_hash(Gate::Registered, D::V1),
        super::params_hash(Gate::Tight, D::V1),
        super::params_hash(Gate::A5, D::V1),
        super::params_hash(Gate::A5Tight, D::V1),
        super::params_hash(Gate::Registered, D::V2),
        super::params_hash(Gate::A5, D::V2),
        super::params_hash(Gate::A5Tight, D::V2),
    ];
    let distinct: std::collections::HashSet<u64> = all.iter().copied().collect();
    assert_eq!(distinct.len(), all.len());
}

#[test]
fn the_v2_dream_keeps_a3s_bridge_sections_and_is_deterministic_and_idempotent() {
    let emb = BowEmbedder::new(512);
    let store = store_at(&emb, &dream_corpus());
    let (v1, a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let o1 = DreamOptions::default();
    let o2 = DreamOptions { detector: correct::Detector::V2, ..DreamOptions::default() };
    let d1 = dream::dream(v1.path(), &store, &emb, None, &o1).unwrap();
    let da = dream::dream(a.path(), &store, &emb, None, &o2).unwrap();
    let db = dream::dream(b.path(), &store, &emb, None, &o2).unwrap();
    let bridge = |m: &HashMap<[u8; 4], Vec<u8>>| [BRDG, BKEM, BKLX, BGRP].map(|t| m.get(&t).cloned());
    let (s1, sa, sb) = (sections(v1.path()), sections(a.path()), sections(b.path()));
    assert_eq!(bridge(&s1), bridge(&sa), "detector v2 leaves bridge construction alone (K14 b)");
    assert_eq!(da["bridges"]["set_hash"], d1["bridges"]["set_hash"]);
    assert_eq!(db["corrections"], da["corrections"]);
    assert_eq!(sa, sb, "two v2 dreams from one state write identical sections, CONT included (K14 d)");
    assert_eq!((da["corrections"]["detector"].as_u64(), d1["corrections"]["detector"].as_u64()), (Some(2), Some(1)));
    assert!(da["corrections"]["sentences_embedded"].as_u64().unwrap() >= 2, "{da}");
    assert_ne!(da["params_hash"], d1["params_hash"]);
    // The cued port change is found by D9 under v2 too, with its cosine and cue position.
    let cube = dream::load_cube(a.path(), &store).unwrap().unwrap();
    assert_eq!((cube.version, cube.detector), (2, correct::Detector::V2));
    let r = cube.cont.iter().find(|r| r.old == id_of_text(&store, "8443")).expect("the port change");
    assert_eq!((r.status, r.vtype, r.detector, r.cue_pos), (Status::Confirmed, VType::Port, 2, Some(correct::CuePos::Sentence)));
    assert!(r.cosine.unwrap() >= correct::TAU);
    assert_eq!(dream::load_cube(v1.path(), &store).unwrap().unwrap().version, 1, "A3's flags write A3's format");
    // Idempotent: a second v2 dream changes no section.
    let da2 = dream::dream(a.path(), &store, &emb, None, &o2).unwrap();
    assert_eq!(sections(a.path()), sa);
    assert_eq!(da2["corrections"]["new_since_last"], 0);
}

// ── A5: the bridge gate GB5′ (§20.2) ────────────────────────────────────────────────────────

fn run_gate(store: &KnowledgeStore, mem: &BridgeMemory, rr: &ScriptedRr, qn: &[f32], plain: RetrievalResult, k: usize, gate: Gate) -> recall::Recalled {
    let lex = LexicalIndex::build(store);
    let idx = LazyIndex::ready(ConceptIndex::build(store));
    let inp = Inputs { store, lexical: &lex, reranker: Some(rr), query: "Which race words", qn: Some(qn), k, records: &[], bridges: Some(mem), index: &idx };
    recall::recall(&inp, plain, &CubeOptions { arm: Arm::Bridge, gate, trace: false })
}

fn chunk_ids(r: &RetrievalResult) -> Vec<u64> {
    r.hits.iter().map(|h| h.chunk_id).collect()
}

/// I5′(b′) for one output: rank 1 unchanged, at most one bridge, at most two hits removed, every
/// removed hit an unprotected redundant-source hit below `medium`, the rest in plain order, the
/// inserted chunks at the end, confidence copied.
fn assert_i5_prime(plain: &RetrievalResult, out: &recall::Recalled) {
    let got = chunk_ids(&out.result);
    let vias: Vec<usize> = out.hit_info.iter().enumerate().filter(|(_, c)| c.via.is_some()).map(|(i, _)| i).collect();
    assert!(vias.len() <= 2, "{}", out.info);
    let keys: std::collections::HashSet<u64> = vias.iter().map(|&i| out.hit_info[i].via.as_ref().unwrap()["key"].as_u64().unwrap()).collect();
    assert!(keys.len() <= 1, "at most one bridge per query");
    let kept: Vec<u64> = got.iter().enumerate().filter(|(i, _)| !vias.contains(i)).map(|(_, id)| *id).collect();
    assert!(vias.iter().all(|&i| i >= kept.len()), "inserted chunks are appended at the end");
    let removed: Vec<&Hit> = plain.hits.iter().filter(|h| !kept.contains(&h.chunk_id)).collect();
    assert!(removed.len() <= 2);
    let plain_kept: Vec<u64> = plain.hits.iter().map(|h| h.chunk_id).filter(|id| kept.contains(id)).collect();
    assert_eq!(kept, plain_kept, "the rest keep plain order");
    assert_eq!(got.first(), plain.hits.first().map(|h| h.chunk_id).as_ref(), "rank 1 never changes");
    for h in removed {
        let pos = plain.hits.iter().position(|x| x.chunk_id == h.chunk_id).unwrap();
        assert!(pos > 0 && h.relevance < Confidence::Medium, "{h:?}");
        assert!(plain.hits[..pos].iter().any(|x| x.source == h.source), "only a redundant-source hit is removed");
    }
    assert_eq!(out.result.confidence, plain.confidence, "I3");
    assert!(out.result.hits.len() <= plain.hits.len().max(4));
}

fn four_hits(store: &KnowledgeStore) -> RetrievalResult {
    result(vec![
        hit(store, "Alpha one", 0.5, Confidence::Medium),
        hit(store, "Alpha two", -0.5, Confidence::Low),
        hit(store, "Charlie", -0.8, Confidence::Low),
        hit(store, "Alpha three", -1.0, Confidence::Low),
    ])
}

#[test]
fn gb5_prime_a_key_that_beats_its_displaced_hit_but_not_l_max_is_inserted() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Alpha one", "Bravo")], &qn);
    let rr = ScriptedRr(vec![("Bravo", 0.0)]);
    let plain = four_hits(&store);
    let id = |n: &str| id_of_text(&store, n);
    // A3: 0.0 < ℓ_max + 0.5 = 1.0.
    assert_eq!(run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::Registered).info["bridge"]["decision"], "below_margin");
    // A5: the insertion removes "Alpha three" (−1.0): 0.0 ≥ −1.0 + 0.5.
    let out = run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::A5);
    let b = &out.info["bridge"];
    assert_eq!(b["decision"], "inserted", "{}", out.info);
    assert_eq!(chunk_ids(&out.result), vec![id("Alpha one"), id("Alpha two"), id("Charlie"), id("Bravo")]);
    assert_eq!((b["key_rank"].as_u64(), b["l_ref"].as_f64(), b["inserted_key"].as_u64()), (Some(1), Some(-1.0), Some(0)));
    assert_eq!(b["tried"][0]["reason"], "inserted");
    assert_eq!(b["tried"][0]["removed"][0]["chunk_id"], id("Alpha three"));
    assert_eq!((b["r_star"].as_f64(), b["l_max"].as_f64()), (Some(0.0), Some(0.5)), "r_star and l_max kept for R3");
    assert_i5_prime(&plain, &out);
    // a5-tight: floor 0.0 passes, but 0.0 < −1.0 + 1.5.
    let t = run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::A5Tight);
    assert_eq!(t.info["bridge"]["decision"], "below_margin");
    assert_eq!(chunk_ids(&t.result), chunk_ids(&plain));
}

#[test]
fn gb5_prime_a_key_without_a_slot_falls_through_to_the_next_judged_key() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    // Key 0 (r 3.0, b*): its returned chunk "Alpha two" is protected and "Charlie" is unique-source,
    // so it has no slot. Key 1 (r 1.0): "Alpha two" is removable for it.
    let mem = memory(&store, &[("Alpha two", "Bravo"), ("Charlie", "Delta")], &qn);
    let rr = ScriptedRr(vec![("Bravo", 3.0), ("Delta", 1.0)]);
    let plain = result(vec![
        hit(&store, "Alpha one", 0.9, Confidence::Medium),
        hit(&store, "Alpha two", -0.5, Confidence::Low),
        hit(&store, "Charlie", -0.8, Confidence::Low),
    ]);
    let id = |n: &str| id_of_text(&store, n);
    let a3 = run_gate(&store, &mem, &rr, &qn, plain.clone(), 3, Gate::Registered);
    assert_eq!(a3.info["bridge"]["decision"], "no_slot", "A3 tries b* only: {}", a3.info);
    let out = run_gate(&store, &mem, &rr, &qn, plain.clone(), 3, Gate::A5);
    let b = &out.info["bridge"];
    assert_eq!(b["decision"], "inserted", "{}", out.info);
    assert_eq!((b["key_rank"].as_u64(), b["inserted_key"].as_u64(), b["key"].as_u64()), (Some(2), Some(1), Some(0)));
    assert_eq!((b["tried"][0]["reason"].as_str(), b["tried"][1]["reason"].as_str()), (Some("no_slot"), Some("inserted")));
    assert_eq!(chunk_ids(&out.result), vec![id("Alpha one"), id("Charlie"), id("Delta")]);
    assert_eq!(out.hit_info.iter().filter(|c| c.via.is_some()).count(), 1, "one bridge");
    assert_i5_prime(&plain, &out);
    // With every key slotless, the decision is no_slot and they are listed as associations.
    let mut all_med = plain.clone();
    all_med.hits[1].relevance = Confidence::Medium;
    let out = run_gate(&store, &mem, &rr, &qn, all_med.clone(), 3, Gate::A5);
    assert_eq!(out.info["bridge"]["decision"], "no_slot");
    assert_eq!(out.info["associations"].as_array().unwrap().len(), 2);
    assert_eq!(chunk_ids(&out.result), chunk_ids(&all_med));
}

#[test]
fn gb5_prime_a_free_place_needs_only_the_floor() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Alpha one", "Bravo")], &qn);
    let plain = result(vec![
        hit(&store, "Alpha one", 0.5, Confidence::Medium),
        hit(&store, "Alpha two", -0.5, Confidence::Low),
        hit(&store, "Alpha three", -1.0, Confidence::Low),
    ]);
    let rr = ScriptedRr(vec![("Bravo", -1.5)]);
    assert_eq!(run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::Registered).info["bridge"]["decision"], "below_margin");
    let out = run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::A5);
    assert_eq!(out.info["bridge"]["decision"], "inserted", "{}", out.info);
    assert_eq!(out.info["bridge"]["l_ref"], "-inf");
    assert_eq!(out.result.hits.len(), 4);
    assert_eq!(out.result.hits[3].chunk_id, id_of_text(&store, "Bravo"));
    assert_i5_prime(&plain, &out);
    // Below the floor nothing is tried further.
    let low = run_gate(&store, &mem, &ScriptedRr(vec![("Bravo", -1.7)]), &qn, plain.clone(), 4, Gate::A5);
    assert_eq!(low.info["bridge"]["decision"], "below_floor");
    assert_eq!(low.info["bridge"]["tried"][0]["reason"], "below_floor");
    // a5-tight: the floor is 0.0; a free place still needs nothing more.
    assert_eq!(run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::A5Tight).info["bridge"]["decision"], "below_floor");
    let ok = run_gate(&store, &mem, &ScriptedRr(vec![("Bravo", 0.1)]), &qn, plain.clone(), 4, Gate::A5Tight);
    assert_eq!(ok.info["bridge"]["decision"], "inserted");
}

#[test]
fn gb5_prime_takes_the_highest_removed_logit_and_a_missing_logit_is_plus_infinity() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    // Both chunks missing: two slots, ℓ_ref = max(−1.0, −0.5) = −0.5.
    let mem = memory(&store, &[("Bravo", "Delta")], &qn);
    let plain = four_hits(&store);
    let out = run_gate(&store, &mem, &ScriptedRr(vec![("Bravo", 0.0)]), &qn, plain.clone(), 4, Gate::A5);
    assert_eq!(out.info["bridge"]["decision"], "inserted", "{}", out.info);
    assert_eq!((out.info["bridge"]["l_ref"].as_f64(), out.info["bridge"]["two_slots"].as_bool()), (Some(-0.5), Some(true)));
    assert_i5_prime(&plain, &out);
    let out = run_gate(&store, &mem, &ScriptedRr(vec![("Bravo", -0.1)]), &qn, plain.clone(), 4, Gate::A5);
    assert_eq!(out.info["bridge"]["decision"], "below_margin");
    assert_eq!(chunk_ids(&out.result), chunk_ids(&plain));
    // A removable hit without a logit counts as +∞: no margin can beat it.
    let mem = memory(&store, &[("Alpha one", "Bravo")], &qn);
    let mut nolog = four_hits(&store);
    nolog.hits[3].rerank_score = None;
    let out = run_gate(&store, &mem, &ScriptedRr(vec![("Bravo", 9.0)]), &qn, nolog.clone(), 4, Gate::A5);
    assert_eq!(out.info["bridge"]["decision"], "below_margin", "{}", out.info);
    assert_eq!(out.info["bridge"]["tried"][0]["l_ref"], "+inf");
    assert_eq!(chunk_ids(&out.result), chunk_ids(&nolog));
}

#[test]
fn gb5_prime_judges_the_same_keys_as_a3_and_keeps_the_preconditions() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Alpha one", "Bravo"), ("Charlie", "Delta"), ("Alpha two", "Delta")], &qn);
    let rr = ScriptedRr(vec![("Bravo", -0.2), ("Delta", 0.4)]);
    let plain = four_hits(&store);
    let a3 = run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::Registered);
    let a5 = run_gate(&store, &mem, &rr, &qn, plain.clone(), 4, Gate::A5);
    for f in ["judged", "key", "r_star", "l_max", "skipped"] {
        assert_eq!(a3.info["bridge"][f], a5.info["bridge"][f], "K14(c): {f}");
    }
    assert_i5_prime(&plain, &a5);
    // GB0 (confidence none), GB1 (topic intent), no reranker: the A5 gate does nothing either.
    let mut none = plain.clone();
    none.confidence = Confidence::None;
    assert_eq!(run_gate(&store, &mem, &rr, &qn, none, 4, Gate::A5).info["bridge"]["decision"], "gated");
    let lex = LexicalIndex::build(&store);
    let idx = LazyIndex::ready(ConceptIndex::build(&store));
    let inp = Inputs { store: &store, lexical: &lex, reranker: Some(&rr), query: "What do you know about Bravo?", qn: Some(&qn), k: 4, records: &[], bridges: Some(&mem), index: &idx };
    let o = CubeOptions { arm: Arm::Bridge, gate: Gate::A5, trace: false };
    assert_eq!(recall::recall(&inp, plain.clone(), &o).info["bridge"]["decision"], "gated");
    let norr = Inputs { reranker: None, query: "Which race words", ..inp };
    assert_eq!(chunk_ids(&recall::recall(&norr, plain.clone(), &o).result), chunk_ids(&plain));
}

#[test]
fn gb5_prime_in_bridge_corr_runs_on_the_reordered_list() {
    let (store, emb) = bridge_fixture();
    let qn = qvec(&emb, "Which race words");
    let mem = memory(&store, &[("Alpha one", "Bravo")], &qn);
    let (two, three) = (id_of_text(&store, "Alpha two"), id_of_text(&store, "Alpha three"));
    // "Alpha three" supersedes "Alpha two": it moves above it, and both stay returned.
    let records = vec![record(two, three, 50)];
    let lex = LexicalIndex::build(&store);
    let idx = LazyIndex::ready(ConceptIndex::build(&store));
    let rr = ScriptedRr(vec![("Bravo", 0.0)]);
    let plain = four_hits(&store);
    let inp = Inputs { store: &store, lexical: &lex, reranker: Some(&rr), query: "Which race words", qn: Some(&qn), k: 4, records: &records, bridges: Some(&mem), index: &idx };
    let out = recall::recall(&inp, plain.clone(), &CubeOptions { arm: Arm::BridgeCorr, gate: Gate::A5, trace: false });
    let ids = chunk_ids(&out.result);
    assert_eq!(out.info["corrections"]["applied"].as_array().unwrap().len(), 1, "{}", out.info);
    assert_eq!(out.info["bridge"]["decision"], "inserted", "{}", out.info);
    // After the reorder the list is one, three, two, Charlie; slot() removes the lowest
    // redundant-source hit, "Alpha two" (−0.5): 0.0 ≥ 0.0.
    assert_eq!(ids, vec![id_of_text(&store, "Alpha one"), three, id_of_text(&store, "Charlie"), id_of_text(&store, "Bravo")]);
    assert_eq!(out.result.confidence, plain.confidence);
}

// Amendment A7 (src/cube/tests/a7.rs).
mod a7;
