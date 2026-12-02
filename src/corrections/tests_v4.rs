//! Hermetic tests of detector v4 (CORR8, amendment A8, design §22.9): (d) on windows that name
//! values don't partition, the qualifier test (q) class by class, the files and the pinned
//! `params_hash`, the dream, and the README's ferry. Sentences of their own (and the README's
//! ferry example); bag-of-words or constant embeddings, temp dirs; no models, no network.

use std::path::Path;
use std::time::Instant;

use super::concepts::ConceptIndex;
use super::correct::{CuePos, Detector, Origin, Record, Status, VType};
use super::dream::{self, IndexPhase, CONT};
use super::format::{self, CorrEmbedder, CUBE_FILE, CUBE_MAGIC, INDEX_FILE, INDEX_MAGIC};
use super::index::{self, SVEC, WSEQ};
use super::update::{self, Scope};
use super::v3::{self, testing, Fail};
use crate::embed::{EmbedError, Embedder, HashEmbedder, PermutedHashEmbedder};
use crate::knowledge::chunk::{chunk_document, embed_text_for};
use crate::knowledge::store::NOTE_FORMAT;
use crate::knowledge::testing::{doc, BowEmbedder};
use crate::knowledge::{Document, KnowledgeStore};

// ── Fixtures ────────────────────────────────────────────────────────────────────────────────

fn add_at(store: &mut KnowledgeStore, emb: &dyn Embedder, d: &Document, t: u64) {
    let chunks = chunk_document(d, emb.max_tokens());
    let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
    let embs = emb.embed_documents(&texts).unwrap();
    store.upsert_document_at(d, chunks, embs, t).unwrap();
}

fn store_of(emb: &dyn Embedder, docs: &[(Document, u64)]) -> KnowledgeStore {
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    for (d, t) in docs {
        add_at(&mut store, emb, d, *t);
    }
    store
}

fn row_of(store: &KnowledgeStore, needle: &str) -> usize {
    store.chunks().iter().position(|c| c.text.contains(needle)).unwrap_or_else(|| panic!("no chunk with {needle:?}"))
}

fn id_of(store: &KnowledgeStore, needle: &str) -> u64 {
    store.chunks()[row_of(store, needle)].id
}

/// The pair test with `detector` of the sentence holding `s` against the sentence holding `t`.
fn pair_with(store: &KnowledgeStore, s: &str, t: &str, detector: Detector) -> Result<v3::Pass, Fail> {
    let idx = ConceptIndex::build(store);
    testing::pair_by_text_with(store, &idx, row_of(store, s), s, row_of(store, t), t, detector)
}

fn v3p(store: &KnowledgeStore, s: &str, t: &str) -> Result<v3::Pass, Fail> {
    pair_with(store, s, t, Detector::V3)
}

fn v4p(store: &KnowledgeStore, s: &str, t: &str) -> Result<v3::Pass, Fail> {
    pair_with(store, s, t, Detector::V4)
}

fn read(home: &Path, store: &KnowledgeStore) -> index::IndexFile {
    index::read_index(home, store).unwrap().expect("cube.index.bin")
}

fn confirmed(recs: &[Record]) -> Vec<(u64, u64, VType, String, String)> {
    recs.iter()
        .filter(|r| r.status == Status::Confirmed)
        .flat_map(|r| r.slots.iter().map(move |s| (r.old, r.new, s.vtype, s.old_value.clone(), s.new_value.clone())))
        .collect()
}

/// Every text embeds to the same vector: every cosine is 1, so (j) passes. For tests of the
/// rules before (j).
struct ConstEmbedder;

impl Embedder for ConstEmbedder {
    fn id(&self) -> &str {
        "test:const"
    }
    fn dim(&self) -> usize {
        4
    }
    fn max_tokens(&self) -> usize {
        256
    }
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|_| vec![1.0, 0.0, 0.0, 0.0]).collect())
    }
    fn embed_query(&self, _: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(vec![1.0, 0.0, 0.0, 0.0])
    }
}

/// Two one-sentence documents, the older at 100 and the newer at 200.
fn two(old: (&str, &str, &[&str], &str), new: (&str, &str, &[&str], &str)) -> KnowledgeStore {
    let emb = BowEmbedder::new(256);
    store_of(&emb, &[(doc(old.0, old.1, &[(old.2, old.3)]), 100), (doc(new.0, new.1, &[(new.2, new.3)]), 200)])
}

// ── (d⁺): windows that name values don't partition (§22.2) ──────────────────────────────────

#[test]
fn d_plus_a_subject_name_no_longer_takes_the_attribute() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (
                doc(
                    "/docs/suppliers.md",
                    "Supplier contracts",
                    &[(&["Harrow Mills"][..], "Our supplier Harrow Mills ships copper wire from Leeds. Standard delivery time: 6 weeks.")],
                ),
                100,
            ),
            (doc("note:hm", "Note", &[(&[][..], "Harrow Mills' delivery time on copper wire is now 9 weeks.")]), 200),
        ],
    );
    // Detector v3: "delivery" and "time" are nearer to the name value than to "9 weeks".
    assert_eq!(v3p(&store, "9 weeks", "6 weeks"), Err(Fail::D));
    // Detector v4: only V1 values partition W⁺, so the two durations share {delivery, time}.
    let p = v4p(&store, "9 weeks", "6 weeks").unwrap();
    assert_eq!((p.vtype, p.old_value.as_str(), p.new_value.as_str()), (VType::Duration, "6 week", "9 week"));
    assert!(p.shared.contains(&"time".to_string()) && p.shared.contains(&"delivery".to_string()), "{:?}", p.shared);
    // The stored windows stay A6's.
    assert!(!p.old_window.is_empty());
}

#[test]
fn d_plus_keeps_the_partition_between_v1_values() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/fees.md", "Club fees", &[(&[][..], "Adult membership costs £240 a year and junior membership costs £90 a year.")]), 100),
            (doc("note:fees", "Club fees", &[(&[][..], "Junior membership is now £105 a year.")]), 200),
        ],
    );
    let p = v4p(&store, "£105", "£240").unwrap();
    assert_eq!((p.old_value.as_str(), p.new_value.as_str()), ("£90", "£105"), "aligned with the junior fee");
    assert!(p.shared.contains(&"junior".to_string()) && !p.shared.contains(&"adult".to_string()), "{:?}", p.shared);
    // Every pair v3's (d) accepts, v4's accepts: the README's booking rule still fails (d).
    let ferry = ferry_store(&emb);
    assert_eq!(v4p(&ferry, "48 hours", "The crossing takes 40 minutes"), Err(Fail::D));
}

// ── (q): qualifiers, class by class (§22.3) ─────────────────────────────────────────────────

#[test]
fn q_env_staging_is_not_production_anywhere_in_the_sentence() {
    // (g) sees no contrasting modifier: the environment is at the end of the sentence.
    let store = two(
        ("/docs/api.md", "Gateway API", &[], "The API listens on port 7000 in production."),
        ("/docs/api2.md", "Gateway API", &[], "The API now listens on port 7001 in staging."),
    );
    assert!(v3p(&store, "port 7001", "port 7000").is_ok(), "detector v3 records it");
    assert_eq!(v4p(&store, "port 7001", "port 7000"), Err(Fail::Q("env")));
    // An unqualified statement doesn't update a staging one, nor a test one a plain one.
    let store = two(
        ("/docs/api.md", "Gateway API", &[], "The API listens on port 7000 in staging."),
        ("/docs/api2.md", "Gateway API", &[], "The API now listens on port 7001."),
    );
    assert_eq!(v4p(&store, "port 7001", "port 7000"), Err(Fail::Q("env")));
    let store = two(
        ("/docs/api.md", "Gateway API", &[], "The API listens on port 7000 behind the proxy."),
        ("/docs/api2.md", "Gateway API", &[], "The test API now listens on port 7001 behind the proxy."),
    );
    assert_eq!(v4p(&store, "port 7001", "port 7000"), Err(Fail::Q("env")));
    // The same environment, or one of a list, passes.
    let store = two(
        ("/docs/api.md", "Gateway API", &[], "The staging API listens on port 9443, and the production API listens on port 8443."),
        ("/docs/api2.md", "Gateway API", &[], "The staging API now listens on port 9444."),
    );
    let p = v4p(&store, "port 9444", "port 8443").unwrap();
    assert_eq!((p.old_value.as_str(), p.new_value.as_str()), ("9443", "9444"));
    let store = two(
        ("/docs/api.md", "Gateway API", &[], "The API listens on port 7000 in staging."),
        ("/docs/api2.md", "Gateway API", &[], "The API now listens on port 7001 in staging."),
    );
    assert!(v4p(&store, "port 7001", "port 7000").is_ok());
}

#[test]
fn q_day_a_restricted_statement_is_not_updated_by_an_unrestricted_one() {
    let store = two(
        ("/docs/bus.md", "Shuttle bus", &[], "The shuttle bus leaves the station at 08:10 on Sundays."),
        ("/docs/bus2.md", "Shuttle bus", &[], "The shuttle bus now leaves the station at 08:25."),
    );
    assert!(v3p(&store, "08:25", "08:10").is_ok(), "(h): an empty D(s) passes");
    assert_eq!(v4p(&store, "08:25", "08:10"), Err(Fail::Q("day")));
    let store = two(
        ("/docs/bus.md", "Shuttle bus", &[], "The shuttle bus leaves the station at 08:10 on Sundays."),
        ("/docs/bus2.md", "Shuttle bus", &[], "The shuttle bus now leaves the station at 08:25 on Sundays."),
    );
    assert!(v4p(&store, "08:25", "08:10").is_ok());
}

#[test]
fn q_cond_edition_audience_and_leg() {
    // cond: a conditional statement.
    let store = two(
        ("/docs/park.md", "Park gates", &[], "If it rains, the park gate closes at 17:00."),
        ("/docs/park2.md", "Park gates", &[], "The park gate now closes at 18:30."),
    );
    assert!(v3p(&store, "18:30", "17:00").is_ok());
    assert_eq!(v4p(&store, "18:30", "17:00"), Err(Fail::Q("cond")));
    // edition: a winter statement against one with no season.
    let store = two(
        ("/docs/market.md", "Market", &[], "The market opens at 09:00 by the quay."),
        ("/docs/market2.md", "Market", &[], "The winter market now opens at 10:00 by the quay."),
    );
    assert!(v3p(&store, "10:00", "09:00").is_ok());
    assert_eq!(v4p(&store, "10:00", "09:00"), Err(Fail::Q("edition")));
    // audience: adults against juniors, away from the shared window term.
    let store = two(
        ("/docs/fees.md", "Club fees", &[], "Membership for juniors costs £90 a year."),
        ("/docs/fees2.md", "Club fees", &[], "Membership for adults is now £95 a year."),
    );
    assert!(v3p(&store, "£95", "£90").is_ok());
    assert_eq!(v4p(&store, "£95", "£90"), Err(Fail::Q("audience")));
    // leg: the return coach against the coach.
    let store = two(
        ("/docs/coach.md", "Coach trip", &[], "The coach leaves the square at 16:50."),
        ("/docs/coach2.md", "Coach trip", &[], "The return coach now leaves the square at 17:40."),
    );
    assert!(v3p(&store, "17:40", "16:50").is_ok());
    assert_eq!(v4p(&store, "17:40", "16:50"), Err(Fail::Q("leg")));
    // The lexical classes, read alone: entries, normal forms, two-word entries first.
    let q = testing::qualifiers("Off-peak and term time tickets for under-16s on the outbound prod line cost £3.");
    assert_eq!(q[0], vec!["production"]);
    assert_eq!(q[1], vec!["off-peak", "term-time"]);
    assert_eq!(q[3], vec!["under-16"]);
    assert_eq!(q[4], vec!["outbound"]);
    let q = testing::qualifiers("Off peak tickets cost £3.");
    assert_eq!(q[1], vec!["off-peak"], "the two-word entry, not \"peak\"");
}

#[test]
fn q_names_two_distinct_names_of_one_kind() {
    // "Willow Room" is anchored through the older title, so (f) passes; t is about another room.
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/rooms.md", "Riverside Hall: the Willow Room and the Cedar Room", &[(&[][..], "The Cedar Room seats 24 people.")]), 100),
            (doc("note:rooms", "Note", &[(&[][..], "Riverside Hall: the Willow Room now seats 30 people.")]), 200),
        ],
    );
    assert!(v3p(&store, "30 people", "24 people").is_ok(), "detector v3 records it");
    assert_eq!(v4p(&store, "30 people", "24 people"), Err(Fail::Q("names")));
    // The same room passes.
    let store = store_of(
        &emb,
        &[
            (doc("/docs/rooms.md", "Riverside Hall: the Willow Room and the Cedar Room", &[(&[][..], "The Cedar Room seats 24 people.")]), 100),
            (doc("note:rooms", "Note", &[(&[][..], "Riverside Hall: the Cedar Room now seats 30 people.")]), 200),
        ],
    );
    assert!(v4p(&store, "30 people", "24 people").is_ok());
    // Names: one kind (the same head), neither containing the other.
    assert!(v3::distinct_names("willow room", "cedar room"));
    assert!(!v3::distinct_names("kestrel bay harbour regatta", "harbour regatta"), "one entity");
    assert!(!v3::distinct_names("juno", "wagtail close"), "other kinds");
    // §22.3's own examples.
    assert!(v3::distinct_names("quiet room", "estuary room"));
    assert!(v3::distinct_names("ambleford regatta", "wrenfield spring regatta"));
    assert!(!v3::distinct_names("wrenfield spring regatta", "spring regatta"), "one entity");
}

#[test]
fn q_skips_a_qualifier_word_inside_a_located_name() {
    // "Spring" in the located name "Wrenfield Spring Regatta" is the name's, not an edition: t's
    // Q(edition) is empty, so an s with no season passes.
    let store = two(
        ("/docs/regatta.md", "Harbour events", &[], "The Wrenfield Spring Regatta starts at 10:00 by the harbour wall."),
        ("/docs/regatta2.md", "Harbour events", &[], "The regatta now starts at 10:30 by the harbour wall."),
    );
    assert!(v4p(&store, "10:30", "10:00").is_ok());
    // The same word outside a name is a qualifier: "the spring regatta" against "the regatta".
    let store = two(
        ("/docs/regatta.md", "Harbour events", &[], "The spring regatta starts at 10:00 by the harbour wall."),
        ("/docs/regatta2.md", "Harbour events", &[], "The regatta now starts at 10:30 by the harbour wall."),
    );
    assert!(v3p(&store, "10:30", "10:00").is_ok());
    assert_eq!(v4p(&store, "10:30", "10:00"), Err(Fail::Q("edition")));
}

// ── Files, hash, dream, ferry ───────────────────────────────────────────────────────────────

const TIMETABLE: &str = "The Skerra Island ferry leaves Harbourline quay at 07:45 on weekdays. The crossing takes 40 minutes in calm weather, and the return sailing leaves the island at 17:10.";
const TICKETS: &str = "A return ticket costs £14 for adults and £7 for children under 12. Tickets are sold on board.";
const VEHICLES: &str = "Vehicle bookings must be made at least 24 hours in advance by phone.";

/// The README's ferry (as in `tests_v3`).
fn ferry_store(emb: &dyn Embedder) -> KnowledgeStore {
    let guide = doc(
        "/docs/skerra-ferry.md",
        "Skerra Island ferry: operations guide",
        &[(&["Timetable"][..], TIMETABLE), (&["Tickets"][..], TICKETS), (&["Vehicles"][..], VEHICLES)],
    );
    let lighthouse = doc(
        "/docs/skerra-lighthouse.md",
        "Skerra lighthouse",
        &[(&["Tours"][..], "Guided tours of the lighthouse run on Saturdays from April to October.")],
    );
    let fare = doc(
        "/later/fare-revision.md",
        "Skerra Island ferry: fare revision",
        &[(&["Tickets"][..], "A return ticket now costs £16 for adults and £7 for children under 12.")],
    );
    let booking = doc(
        "/later/vehicle-booking-change.md",
        "Skerra Island ferry: operations guide",
        &[(&["Vehicles"][..], "Vehicle bookings must now be made at least 48 hours in advance by phone.")],
    );
    let departure = doc(
        "/later/timetable-change.md",
        "Skerra Island ferry: operations guide",
        &[(&["Timetable"][..], "Because of the new tide tables, the Skerra Island ferry now leaves Harbourline quay at 08:15 on weekdays.")],
    );
    let tours = doc("/later/tours.md", "Skerra lighthouse", &[(&["Tours"][..], "Guided tours of the lighthouse now run on Sundays instead of Saturdays.")]);
    store_of(emb, &[(guide, 100), (lighthouse, 100), (fare, 200), (booking, 200), (departure, 200), (tours, 200)])
}

#[test]
fn the_readme_ferry_gets_its_four_true_records_with_v4() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    let dir = tempfile::tempdir().unwrap();
    let r = update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V4).unwrap();
    assert_eq!(r.detector, 4);
    let f = read(dir.path(), &store);
    assert_eq!(f.detector, Detector::V4);
    let c = confirmed(&f.supp);
    let (crossing, booking) = (id_of(&store, "07:45"), id_of(&store, "48 hours"));
    assert!(c.iter().all(|x| !(x.0 == crossing && x.1 == booking)), "{c:?}");
    let types: Vec<VType> = c.iter().map(|x| x.2).collect();
    for t in [VType::Time, VType::Money, VType::Duration, VType::Weekday] {
        assert!(types.contains(&t), "{t:?} in {c:?}");
    }
    assert!(f.supp.iter().all(|r| r.detector == 4 && r.origin == Origin::Online));
}

#[test]
fn v4_files_record_detector_4_and_start_over_on_a_v3_index() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    assert_eq!(read(dir.path(), &store).detector, Detector::V3);
    // A v3 index is another detector's: v4 starts over (every chunk unchecked, v3's records dropped).
    let idx = ConceptIndex::build(&store);
    let prev = index::read_index(dir.path(), &store).unwrap();
    assert_eq!(dream::index_needs_update_for(prev.as_ref(), &store, &idx, Detector::V4).0, Some("another detector"));
    let r = update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V4).unwrap();
    assert_eq!((r.detector, r.checked), (4, store.len()));
    let raw = format::read_file::<index::IndexHeader>(&dir.path().join(INDEX_FILE), INDEX_MAGIC).unwrap().unwrap();
    assert_eq!(raw.version, 4);
    assert!(raw.section(&WSEQ).is_some() && raw.section(&SVEC).is_some());
    assert_eq!(raw.header.params_hash, super::params::detector_params_hash(Detector::V4));
    let f = read(dir.path(), &store);
    assert!(!f.supp.is_empty() && f.supp.iter().all(|r| r.detector == 4), "{:?}", f.supp);
    let bytes = super::correct::encode_records(&f.supp, 3);
    assert_eq!(super::correct::decode_records(Path::new("x"), "SUPP", &bytes, 3).unwrap(), f.supp);
}

#[test]
fn the_v4_params_hash_is_pinned_and_names_every_a8_parameter() {
    use super::params::{detector_params_hash, product_params_hash};
    assert_eq!(format!("{:016x}", product_params_hash()), "f19d411e95325ef6", "CORR5's frozen hash is unchanged");
    assert_eq!(format!("{:016x}", detector_params_hash(Detector::V3)), "087aed84bd9cfaed", "A6's hash is unchanged");
    assert_eq!(format!("{:016x}", detector_params_hash(Detector::V4)), V4_HASH, "A8's hash (readings note §22.10)");
    let s = super::params::v4_string_for_registered();
    assert_eq!(format!("{:016x}", super::text::fnv64(s.as_bytes())), V4_HASH);
    for part in [
        ";detector=4;",
        ";a6;values=1..6;window=8;",
        ";a8;attribute=shared_window_plus_term;window_plus=v1_values_partition,names_do_not;",
        "g_windows=a6;q=after_h;",
        "q_differ=not_subset|empty_vs_nonempty;",
        "q_env=production|prod>production|staging|",
        "q_cond=if|unless|holiday|holidays>holiday|term time>term-time|",
        "q_edition=spring|summer|autumn|winter;",
        "|concessions>concession|under-N|over-N;q_under_over=read_over_v1_values;",
        "q_leg=outward|return|inbound|outbound|northbound|southbound|eastbound|westbound;",
        "q_day=h_sets;",
        "suspect=a-h,q,j",
    ] {
        assert!(s.contains(part), "{part} in {s}");
    }
}

/// The v4 `params_hash` (design §22.10).
const V4_HASH: &str = "c66b924fc88f790d";

fn section(home: &Path, tag: &[u8; 4]) -> Vec<u8> {
    let f: format::CubeFile<dream::CubeHeader> = format::read_file(&home.join(CUBE_FILE), CUBE_MAGIC).unwrap().unwrap();
    f.section(tag).unwrap().to_vec()
}

#[test]
fn the_v4_dream_is_deterministic_and_idempotent() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    let run = |home: &Path| {
        let idx = ConceptIndex::build(&store);
        dream::dream_with(home, &store, &idx, &[], &emb, &IndexPhase::default(), Instant::now(), dream::Applies::Yes, Detector::V4, &[])
            .unwrap()
    };
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let d1 = run(a.path());
    run(b.path());
    assert_eq!(d1["corrections"]["detector"], 4);
    assert_eq!(d1["params_hash"], V4_HASH);
    assert_eq!((section(a.path(), &CONT), section(a.path(), &SVEC)), (section(b.path(), &CONT), section(b.path(), &SVEC)), "deterministic");
    let cont = section(a.path(), &CONT);
    let d2 = run(a.path());
    assert_eq!(section(a.path(), &CONT), cont, "idempotent");
    assert_eq!(d2["corrections"]["new_since_last"], 0);
    let recs = d1["corrections"]["records"].as_array().unwrap();
    assert!(recs.iter().any(|r| r["status"] == "confirmed"), "{d1:#}");
    assert!(recs.iter().all(|r| r["detector"] == 4 && r["origin"] == "dream"), "{d1:#}");
    let f = dream::read_dream_file(a.path(), &store).unwrap().unwrap();
    assert_eq!((f.version, f.detector), (4, Detector::V4));
}

#[test]
fn q_runs_before_the_cosine_so_a_qualified_pair_costs_no_embedding() {
    // With a constant embedder every cosine passes (j): what the online check records is decided
    // by (a)–(i) and (q). The staging note is no record under v4 and one under v3.
    let emb = ConstEmbedder;
    let store = store_of(
        &emb,
        &[
            (doc("/docs/api.md", "Gateway API", &[(&[][..], "The API listens on port 7000 in production.")]), 100),
            (doc("/docs/api2.md", "Gateway API", &[(&[][..], "The API now listens on port 7001 in staging.")]), 200),
        ],
    );
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let r3 = update::update_index_v3(a.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    let r4 = update::update_index_v3(b.path(), &store, Some(&emb), Scope::All, Detector::V4).unwrap();
    assert_eq!((r3.new_confirmed, r4.new_confirmed), (1, 0));
    assert_eq!(r4.sentences_embedded, 0, "no pair reached (j)");
}

// ── Notes' dates (SAGE 0.8's note fix) ──────────────────────────────────────────────────────

/// A note: `title` is its stored title ("Note", or as SAGE stored it before 0.8, "Note from
/// 2026-11-29").
fn note(source: &str, title: &str, text: &str) -> Document {
    Document { format: NOTE_FORMAT.into(), ..doc(source, title, &[(&[][..], text)]) }
}

#[test]
fn a_notes_date_is_no_from_date_cue_no_past_year_and_not_in_its_passages() {
    // Before SAGE 0.8 a note's stored title held the day it was remembered, and "Note from
    // 2026-11-29" matched v3's "from <date>" cue: every note had change evidence in its title.
    // The detector reads the index title, which never holds a note's date, so a note dated in an
    // old store reads as a note remembered today does.
    let emb = ConstEmbedder;
    let club = doc("/docs/quiz.md", "Quiz night", &[(&[][..], "The quiz night entry fee is £5 per team.")]);
    let text = "The quiz night entry fee is £6 per team.";
    for title in ["Note from 2026-11-29", "Note"] {
        let store = store_of(&emb, &[(club.clone(), 100), (note("note:quiz", title, text), 200)]);
        let p = v4p(&store, "£6", "£5").unwrap();
        assert_eq!((p.old_value.as_str(), p.new_value.as_str(), p.evidence), ("£5", "£6", None), "{title}: no cue");
        let row = row_of(&store, "£6");
        let len = store.chunks()[row].text.len();
        assert_eq!(v3::passage(&store, row, 0, len), embed_text_for("Note", &[], text), "{title}: the passage has no date");
    }
    // A file's title is not a note's: "from <date>" there is still a cue (a newer price list).
    let store = store_of(
        &emb,
        &[(club.clone(), 100), (doc("/docs/quiz-2027.md", "Quiz night prices from 1 April 2027", &[(&[][..], text)]), 200)],
    );
    let p = v4p(&store, "£6", "£5").unwrap();
    assert_eq!(p.evidence, Some((Some(v3::FROM_DATE_CUE), Some(CuePos::Title), false)));
    // The past veto reads the years of the older source's index title and text: an old note's
    // date is not one of them, so "in 2025" is not "an earlier year" than a note's day.
    let past = "In 2025 the quiz night entry fee is £4 per team.";
    for (title, veto) in [("Note from 2026-11-29", false), ("Quiz night 2026", true)] {
        let old = if veto { doc("/docs/quiz-2026.md", title, &[(&[][..], text)]) } else { note("note:quiz", title, text) };
        let store = store_of(&emb, &[(old, 100), (doc("/docs/history.md", "Club history", &[(&[][..], past)]), 200)]);
        let r = v4p(&store, "£4", "£6");
        assert_eq!(r == Err(Fail::Veto("in/during <earlier year>")), veto, "{title}: {r:?}");
    }
}

// ── The embedder of the records (format 4, `CEMB`) ─────────────────────────────────────────

/// `store` moved to `emb` as `sage reindex` moves it: every chunk re-embedded (index title and
/// headings in front), ids, text and metadata kept.
fn moved_to(store: &KnowledgeStore, emb: &dyn Embedder) -> KnowledgeStore {
    let texts: Vec<String> = store
        .chunks()
        .iter()
        .map(|c| embed_text_for(&store.source_index_title(&c.source).unwrap_or_default(), &c.heading_path, &c.text))
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    store.reembedded(emb.id(), emb.dim(), emb.embed_documents(&refs).unwrap()).unwrap()
}

/// Every statement vector in `svec` is `emb`'s vector of its sentence passage in `store`.
fn assert_svec_of(store: &KnowledgeStore, svec: &v3::SentVecs, emb: &dyn Embedder) {
    assert!(!svec.is_empty());
    assert_eq!(svec.dim as usize, emb.dim());
    for &(id, a, l) in &svec.keys {
        let row = store.row_of(id).unwrap();
        let mut want = emb.embed_documents(&[&v3::passage(store, row, a as usize, l as usize)]).unwrap().remove(0);
        crate::knowledge::vecmath::l2_normalize(&mut want);
        let got = svec.get(id, (a, l)).unwrap();
        assert!(got.iter().zip(&want).all(|(x, y)| (x - y).abs() < 1e-6), "the statement vector of ({id}, {a}, {l}) is not {}'s", emb.id());
    }
}

/// A record as (older id, newer id, status, slots as (type, old value, new value)).
type RecordPair = (u64, u64, Status, Vec<(VType, String, String)>);

/// The records as pairs with their statuses and slots (not their cosines, which two embedders
/// may round differently).
fn record_pairs(recs: &[Record]) -> Vec<RecordPair> {
    recs.iter()
        .map(|r| (r.old, r.new, r.status, r.slots.iter().map(|s| (s.vtype, s.old_value.clone(), s.new_value.clone())).collect()))
        .collect()
}

/// `cube.index.bin` as SAGE wrote it before it recorded the embedder: format 3, no `CEMB`.
fn as_format_3(path: &Path) {
    let f = format::read_file::<index::IndexHeader>(path, INDEX_MAGIC).unwrap().unwrap();
    assert_eq!(f.version, format::FORMAT_VERSION);
    let sections: Vec<(format::Tag, Vec<u8>)> =
        f.sections.iter().filter(|(t, _)| **t != format::CEMB).map(|(t, b)| (*t, b.clone())).collect();
    std::fs::write(path, format::encode_file(INDEX_MAGIC, format::FORMAT_V3, &f.header, &sections)).unwrap();
}

fn embedder(id: &str) -> Option<CorrEmbedder> {
    Some(CorrEmbedder { id: id.to_string(), dim: crate::embed::HASH_DIM as u32 })
}

#[test]
fn records_of_another_embedder_of_the_same_dimension_are_out_of_date_and_checked_again() {
    let (a, b) = (HashEmbedder::new(), PermutedHashEmbedder);
    let store = ferry_store(&a);
    let new_from = id_of(&store, "now costs £16");
    let learned = Scope::Learned { new_from, backlog_limit: update::LEARN_BACKLOG_LIMIT };
    let dir = tempfile::tempdir().unwrap();
    let r = update::update_index_v3(dir.path(), &store, Some(&a), learned, Detector::V4).unwrap();
    assert!(r.out_of_date.is_none());
    let fa = read(dir.path(), &store);
    assert_eq!(fa.embedder, embedder("hash:v1"));
    assert!(fa.embedder_current(&store) && fa.out_of_date(&store).is_none());
    let before = record_pairs(&fa.supp);
    assert!(before.iter().filter(|p| p.2 == Status::Confirmed).count() >= 2, "{before:?}");
    assert_svec_of(&store, &fa.svec, &a);

    // The store moves to an embedder of the same dimension, and the index stays as it was (as an
    // earlier SAGE's `sage reindex` left it).
    let moved = moved_to(&store, &b);
    let stale = read(dir.path(), &moved);
    let why = stale.out_of_date(&moved).expect("out of date");
    assert_eq!(why, "records found with hash:v1; the store now uses test:hash-permuted");
    assert!(!stale.embedder_current(&moved));
    let idx = ConceptIndex::build(&moved);
    assert_eq!(dream::index_needs_update_for(Some(&stale), &moved, &idx, Detector::V4).0, Some("another embedder"));
    // The two embedders' vectors of one statement have nothing to do with each other.
    let (k, (sa, sl)) = (stale.svec.keys[0].0, (stale.svec.keys[0].1, stale.svec.keys[0].2));
    let qb = b.embed_query(&v3::passage(&moved, moved.row_of(k).unwrap(), sa as usize, sl as usize)).unwrap();
    assert!(crate::knowledge::vecmath::dot(&qb, stale.svec.get(k, (sa, sl)).unwrap()) < 0.5);

    // An update runs with the store's embedder only.
    let e = update::update_index_v3(dir.path(), &moved, Some(&a), Scope::All, Detector::V4).unwrap_err();
    assert!(e.to_string().contains("store's embedder test:hash-permuted"), "{e}");
    assert!(update::update_index(dir.path(), &moved, Some(&a), Scope::All).is_err());
    assert_eq!(read(dir.path(), &moved).embedder, embedder("hash:v1"), "nothing written");

    // The next update checks every chunk again with it. Only the write sequence is kept.
    let r = update::update_index_v3(dir.path(), &moved, Some(&b), Scope::All, Detector::V4).unwrap();
    assert_eq!((r.checked, r.unchecked, r.out_of_date.as_deref()), (moved.len(), 0, Some(why.as_str())));
    let fb = read(dir.path(), &moved);
    assert_eq!(fb.embedder, embedder("test:hash-permuted"));
    assert!(fb.embedder_current(&moved) && !fb.embedder_current(&store));
    assert_eq!(fb.wseq, fa.wseq, "the write sequence doesn't depend on the embedder");
    assert_eq!(record_pairs(&fb.supp), before, "the same records: the two embedders' cosines are equal");
    assert_svec_of(&moved, &fb.svec, &b);
    // The same file as a store learned with that embedder from the start.
    let fresh = tempfile::tempdir().unwrap();
    update::update_index_v3(fresh.path(), &moved, Some(&b), learned, Detector::V4).unwrap();
    let ff = read(fresh.path(), &moved);
    assert_eq!((&ff.supp, &ff.svec, &ff.wseq, &ff.covered), (&fb.supp, &fb.svec, &fb.wseq, &fb.covered));
    // Current now: an update has nothing left to check.
    let r = update::update_index_v3(dir.path(), &moved, Some(&b), Scope::All, Detector::V4).unwrap();
    assert_eq!((r.checked, r.out_of_date), (0, None));

    // A forget (no embedder) on an out-of-date index keeps none of its records: every chunk is
    // left unchecked, for the next learn or dream.
    let other = tempfile::tempdir().unwrap();
    update::update_index_v3(other.path(), &store, Some(&a), learned, Detector::V4).unwrap();
    let r = update::update_index_v3(other.path(), &moved, None, Scope::Forgot, Detector::V4).unwrap();
    assert_eq!((r.records, r.unchecked, r.out_of_date.is_some()), (0, moved.len(), true));
    let f = read(other.path(), &moved);
    assert!(f.embedder_current(&moved) && f.supp.is_empty() && f.svec.is_empty() && f.wseq == fa.wseq);
    assert_eq!(f.lag_rows(&moved).len(), moved.len());
}

#[test]
fn the_dream_file_records_its_embedder_and_the_dream_runs_with_the_stores() {
    let (a, b) = (HashEmbedder::new(), PermutedHashEmbedder);
    let store = ferry_store(&a);
    let moved = moved_to(&store, &b);
    let dir = tempfile::tempdir().unwrap();
    let dream = |store: &KnowledgeStore, emb: &dyn Embedder| {
        let idx = ConceptIndex::build(store);
        dream::dream_with(dir.path(), store, &idx, &[], emb, &IndexPhase::default(), Instant::now(), dream::Applies::Yes, Detector::V4, &[])
    };
    let d = dream(&store, &a).unwrap();
    let f = dream::read_dream_file(dir.path(), &store).unwrap().unwrap();
    assert_eq!((f.version, f.embedder.clone()), (4, embedder("hash:v1")));
    assert!(f.embedder_current(&store) && !f.cont.is_empty(), "{d:#}");
    assert_svec_of(&store, &f.svec, &a);
    let stale = dream::read_dream_file(dir.path(), &moved).unwrap().unwrap();
    assert_eq!(stale.out_of_date(&moved).as_deref(), Some("records found with hash:v1; the store now uses test:hash-permuted"));
    let e = dream(&moved, &a).unwrap_err();
    assert!(e.to_string().contains("store's embedder test:hash-permuted"), "{e}");
    dream(&moved, &b).unwrap();
    let f2 = dream::read_dream_file(dir.path(), &moved).unwrap().unwrap();
    assert_eq!((f2.embedder.clone(), f2.header.dreams), (embedder("test:hash-permuted"), 2));
    assert_eq!(record_pairs(&f2.cont), record_pairs(&f.cont));
    assert_svec_of(&moved, &f2.svec, &b);
}

#[test]
fn an_index_of_format_3_names_no_embedder_and_is_checked_again() {
    let emb = HashEmbedder::new();
    let store = ferry_store(&emb);
    let learned = Scope::Learned { new_from: id_of(&store, "now costs £16"), backlog_limit: update::LEARN_BACKLOG_LIMIT };
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), learned, Detector::V4).unwrap();
    let current = read(dir.path(), &store);
    as_format_3(&dir.path().join(INDEX_FILE));
    let old = read(dir.path(), &store);
    assert_eq!(old.embedder, None, "format 3 doesn't say which embedder found its records");
    assert_eq!((&old.supp, &old.svec, &old.wseq), (&current.supp, &current.svec, &current.wseq));
    let why = old.out_of_date(&store).expect("out of date");
    assert_eq!(why, "written before SAGE recorded which embedder found its records; the store uses hash:v1");
    let idx = ConceptIndex::build(&store);
    assert_eq!(dream::index_needs_update_for(Some(&old), &store, &idx, Detector::V4).0, Some("embedder not recorded"));
    let r = update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V4).unwrap();
    assert_eq!((r.checked, r.out_of_date.as_deref()), (store.len(), Some(why.as_str())));
    let f = read(dir.path(), &store);
    assert_eq!(f.embedder, embedder("hash:v1"));
    assert_eq!((&f.supp, &f.svec, &f.wseq, &f.covered), (&current.supp, &current.svec, &current.wseq, &current.covered), "rebuilt as it was");
    let raw = format::read_file::<index::IndexHeader>(&dir.path().join(INDEX_FILE), INDEX_MAGIC).unwrap().unwrap();
    assert_eq!(raw.version, 4);
    assert!(raw.section(&format::CEMB).is_some());

    // Formats 1 and 2 (detectors v1 and v2: no statement vectors, applied statically) name the
    // store's embedder in their binding; detector v2 drops the records of another embedder too.
    let d2 = tempfile::tempdir().unwrap();
    update::update_index(d2.path(), &store, Some(&emb), Scope::All).unwrap();
    let raw = format::read_file::<index::IndexHeader>(&d2.path().join(INDEX_FILE), INDEX_MAGIC).unwrap().unwrap();
    assert_eq!((raw.version, raw.section(&format::CEMB).is_none()), (2, true), "v0.8's format, unchanged");
    let v2 = read(d2.path(), &store);
    assert_eq!(v2.embedder, embedder("hash:v1"));
    let moved = moved_to(&store, &PermutedHashEmbedder);
    assert!(read(d2.path(), &moved).out_of_date(&moved).is_some());
    let r = update::update_index(d2.path(), &moved, Some(&PermutedHashEmbedder), Scope::All).unwrap();
    assert_eq!((r.checked, r.out_of_date.is_some()), (moved.len(), true));
    let v2b = read(d2.path(), &moved);
    assert_eq!((v2b.embedder, record_pairs(&v2b.supp)), (embedder("test:hash-permuted"), record_pairs(&v2.supp)));
}
