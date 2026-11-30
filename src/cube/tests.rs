//! Hermetic tests of the cube's invariants (A3, §18.11): bag-of-words embeddings, scripted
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
    correct::online_check(store, &idx, &rows, &mut |_| vec![])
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
    index::write_index(dir.path(), &store, &idx, &[record(u64::MAX - 1, u64::MAX - 2, 3)]).unwrap();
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
    std::fs::write(&path, format::encode_file(super::format::INDEX_MAGIC, &file.header, &secs)).unwrap();
    let e = index::read_index(dir.path(), &store).err().expect("foreign");
    assert!(e.to_string().contains("another knowledge store"), "{e}");
    let e = dream::dream(dir.path(), &store, &emb, None, &DreamOptions::default()).expect_err("foreign");
    assert!(e.to_string().contains("another knowledge store"), "{e}");
}
