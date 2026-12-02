//! Hermetic tests of detector v3 and its query-aware application (CORR6, design §21.12): every
//! test (a)–(k) on sentences of their own (and the README's ferry example), the write sequence,
//! the candidates, the application (Q1–Q3, I3, I4), the files, the pinned `params_hash` and the
//! dream. Bag-of-words or constant embeddings, temp dirs; no models, no network.

use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use super::concepts::ConceptIndex;
use super::correct::{Detector, Origin, Record, Status, VType};
use super::dream::{self, IndexPhase, CONT};
use super::format::{self, CUBE_FILE, CUBE_MAGIC, INDEX_FILE, INDEX_MAGIC};
use super::index::{self, SVEC, WSEQ};
use super::target::{answer_types, apply_records_v3, slot_targeted, Application, Miss, Query};
use super::update::{self, Scope, LEARN_BACKLOG_LIMIT};
use super::v3::{self, testing, Fail};
use crate::embed::{EmbedError, Embedder};
use crate::knowledge::chunk::chunk_document;
use crate::knowledge::testing::{doc, BowEmbedder};
use crate::knowledge::{Confidence, Document, Hit, KnowledgeStore, RetrievalResult};

// ── Fixtures ────────────────────────────────────────────────────────────────────────────────

fn add_at(store: &mut KnowledgeStore, emb: &dyn Embedder, d: &Document, t: u64) {
    let chunks = chunk_document(d, emb.max_tokens());
    let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
    let embs = emb.embed_documents(&texts).unwrap();
    store.upsert_document_at(d, chunks, embs, t).unwrap();
}

/// Learn `d` at `t` as one write with corrections on (detector v3): the store, then the index.
fn learn_v3(home: &Path, store: &mut KnowledgeStore, emb: &dyn Embedder, docs: &[(&Document, u64)]) -> update::CorrectionsReport {
    let new_from = store.header().next_id;
    for (d, t) in docs {
        add_at(store, emb, d, *t);
    }
    update::update_index_v3(home, store, Some(emb), Scope::Learned { new_from, backlog_limit: LEARN_BACKLOG_LIMIT }, Detector::V3).unwrap()
}

fn read(home: &Path, store: &KnowledgeStore) -> index::IndexFile {
    index::read_index(home, store).unwrap().expect("cube.index.bin")
}

fn row_of(store: &KnowledgeStore, needle: &str) -> usize {
    store.chunks().iter().position(|c| c.text.contains(needle)).unwrap_or_else(|| panic!("no chunk with {needle:?}"))
}

fn id_of(store: &KnowledgeStore, needle: &str) -> u64 {
    store.chunks()[row_of(store, needle)].id
}

/// The pair test of the sentence holding `s` (in the chunk holding it) against the sentence
/// holding `t`.
fn pair(store: &KnowledgeStore, s: &str, t: &str) -> Result<v3::Pass, Fail> {
    let idx = ConceptIndex::build(store);
    testing::pair_by_text(store, &idx, row_of(store, s), s, row_of(store, t), t)
}

fn store_of(emb: &dyn Embedder, docs: &[(Document, u64)]) -> KnowledgeStore {
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    for (d, t) in docs {
        add_at(&mut store, emb, d, *t);
    }
    store
}

/// Every text embeds to the same vector: every cosine is 1, so (j) passes and C2's candidates are
/// the lowest ids. For tests of the rules before (j).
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

/// Bag-of-words documents; asking it for a query embedding is an error.
struct NoQueryEmbedder(BowEmbedder);

impl Embedder for NoQueryEmbedder {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn dim(&self) -> usize {
        self.0.dim()
    }
    fn max_tokens(&self) -> usize {
        self.0.max_tokens()
    }
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.0.embed_documents(texts)
    }
    fn embed_query(&self, _: &str) -> Result<Vec<f32>, EmbedError> {
        Err(EmbedError::Failed("a corrections check must not embed a query".into()))
    }
}

const TIMETABLE: &str = "The Skerra Island ferry leaves Harbourline quay at 07:45 on weekdays. The crossing takes 40 minutes in calm weather, and the return sailing leaves the island at 17:10.";
const TICKETS: &str = "A return ticket costs £14 for adults and £7 for children under 12. Tickets are sold on board.";
const VEHICLES: &str = "Vehicle bookings must be made at least 24 hours in advance by phone.";

/// The README's ferry: an operations guide, a lighthouse page, and three later notices.
fn ferry_guide() -> Document {
    doc(
        "/docs/skerra-ferry.md",
        "Skerra Island ferry: operations guide",
        &[(&["Timetable"][..], TIMETABLE), (&["Tickets"][..], TICKETS), (&["Vehicles"][..], VEHICLES)],
    )
}

fn lighthouse() -> Document {
    doc(
        "/docs/skerra-lighthouse.md",
        "Skerra lighthouse",
        &[(&["Tours"][..], "Guided tours of the lighthouse run on Saturdays from April to October.")],
    )
}

fn fare_revision() -> Document {
    doc(
        "/later/fare-revision.md",
        "Skerra Island ferry: fare revision",
        &[(&["Tickets"][..], "A return ticket now costs £16 for adults and £7 for children under 12.")],
    )
}

fn booking_change() -> Document {
    doc(
        "/later/vehicle-booking-change.md",
        "Skerra Island ferry: operations guide",
        &[(&["Vehicles"][..], "Vehicle bookings must now be made at least 48 hours in advance by phone.")],
    )
}

/// The README's departure notice, as a later page of the guide (here and in the booking change,
/// bag-of-words embeddings need the shared title to reach τ; the real embedder's cosines are the
/// evaluation's business).
fn departure_notice() -> Document {
    doc(
        "/later/timetable-change.md",
        "Skerra Island ferry: operations guide",
        &[(&["Timetable"][..], "Because of the new tide tables, the Skerra Island ferry now leaves Harbourline quay at 08:15 on weekdays.")],
    )
}

fn tours_change() -> Document {
    doc(
        "/later/tours.md",
        "Skerra lighthouse",
        &[(&["Tours"][..], "Guided tours of the lighthouse now run on Sundays instead of Saturdays.")],
    )
}

fn ferry_store(emb: &dyn Embedder) -> KnowledgeStore {
    store_of(
        emb,
        &[
            (ferry_guide(), 100),
            (lighthouse(), 100),
            (fare_revision(), 200),
            (booking_change(), 200),
            (departure_notice(), 200),
            (tours_change(), 200),
        ],
    )
}

fn confirmed(recs: &[Record]) -> Vec<(u64, u64, VType, String, String)> {
    recs.iter()
        .filter(|r| r.status == Status::Confirmed)
        .flat_map(|r| r.slots.iter().map(move |s| (r.old, r.new, s.vtype, s.old_value.clone(), s.new_value.clone())))
        .collect()
}

// ── (a)–(k) ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn d_the_booking_rule_is_no_update_of_the_crossing_time() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    // The README's false record: two durations, no common content word within 8 tokens.
    assert_eq!(pair(&store, "48 hours", "The crossing takes 40 minutes"), Err(Fail::D));
    // The true one: the same attribute, "now".
    let p = pair(&store, "48 hours", "24 hours").unwrap();
    assert_eq!((p.vtype, p.old_value.as_str(), p.new_value.as_str()), (VType::Duration, "24 hour", "48 hour"));
    assert!(p.shared.contains(&"booking".to_string()) && p.shared.contains(&"advance".to_string()), "{:?}", p.shared);
    assert_eq!(p.evidence.map(|e| e.0), Some(Some("now")));
}

#[test]
fn b_identifiers_of_another_shape_are_not_the_same_slot() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/release.md", "Gateway release notes", &[(&[][..], "Release 4.x covers the certificate renewal rewrite.")]), 100),
            (doc("/docs/cn.md", "Gateway change", &[(&[][..], "Change notice CN-41 now covers the certificate renewal rewrite.")]), 200),
            (doc("/docs/t1.md", "Gateway tickets", &[(&[][..], "Ticket KST-409 covers the certificate renewal rewrite.")]), 100),
            (doc("/docs/t2.md", "Gateway tickets", &[(&[][..], "Ticket KST-512 now covers the certificate renewal rewrite.")]), 200),
        ],
    );
    assert_eq!(v3::id_shape("4.x"), "0.x");
    assert_eq!(v3::id_shape("CN-41"), "cn-0");
    assert_eq!(v3::id_shape("KST-409"), "kst-0");
    assert_eq!(pair(&store, "CN-41", "4.x"), Err(Fail::B));
    // The same shape is the same slot.
    let p = pair(&store, "KST-512", "KST-409").unwrap();
    assert_eq!((p.vtype, p.old_value.as_str(), p.new_value.as_str()), (VType::Identifier, "kst-409", "kst-512"));
}

#[test]
fn b_two_differing_aligned_pairs_are_two_statements() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/v1.md", "Releases", &[(&[][..], "Version 2.2 was released on 17 June.")]), 100),
            (doc("/docs/v2.md", "Releases", &[(&[][..], "Version 2.3 is now released on 22 September.")]), 200),
        ],
    );
    assert_eq!(pair(&store, "22 September", "17 June"), Err(Fail::B));
}

#[test]
fn g_staging_is_not_production() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/api.md", "Lanternbook API", &[(&[][..], "The production API listens on port 8443.")]), 100),
            (doc("/docs/staging.md", "Lanternbook API", &[(&[][..], "The staging API now listens on port 9443.")]), 200),
            (doc("/docs/prod.md", "Lanternbook API", &[(&[][..], "The production API now listens on port 9553.")]), 200),
        ],
    );
    assert_eq!(pair(&store, "port 9443", "port 8443"), Err(Fail::G));
    assert!(pair(&store, "port 9553", "port 8443").is_ok());
}

#[test]
fn the_ferry_fare_with_a_shared_child_fare_is_recorded() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    // Windows align £16 with £14 ({return, ticket, cost, adult}) and £7 with £7.
    let p = pair(&store, "£16", "£14").unwrap();
    assert_eq!((p.vtype, p.old_value.as_str(), p.new_value.as_str()), (VType::Money, "£14", "£16"));
    for w in ["return", "ticket", "cost", "adult"] {
        assert!(p.shared.contains(&w.to_string()), "{w}: {:?}", p.shared);
    }
    // And the online check records it, through (j) with real (bag-of-words) cosines.
    let dir = tempfile::tempdir().unwrap();
    let r = update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    assert_eq!(r.detector, 3);
    let f = read(dir.path(), &store);
    let c = confirmed(&f.supp);
    let (old, new) = (id_of(&store, "£14"), id_of(&store, "£16"));
    assert!(c.contains(&(old, new, VType::Money, "£14".into(), "£16".into())), "{c:?}");
    // Detector v2 misses it: both sentences name £7.
    let idx = ConceptIndex::build(&store);
    let v2 = update::online_check(&store, &idx, &(0..store.len()).collect::<Vec<_>>(), &emb).unwrap();
    assert!(!v2.iter().any(|r| r.status == Status::Confirmed && r.old == old && r.new == new), "{v2:?}");
}

#[test]
fn sundays_instead_of_saturdays_is_recorded() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    assert_eq!(testing::explicit_values("Guided tours now run on Sundays instead of Saturdays."), vec!["saturday".to_string()]);
    let p = pair(&store, "Sundays instead", "on Saturdays from").unwrap();
    assert_eq!((p.vtype, p.old_value.as_str(), p.new_value.as_str()), (VType::Weekday, "saturday", "sunday"));
    let (cue, _, explicit) = p.evidence.unwrap();
    assert!(explicit, "Saturdays is at an explicit old-value position");
    assert_eq!(cue, Some("now"));
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    let c = confirmed(&read(dir.path(), &store).supp);
    let (old, new) = (id_of(&store, "on Saturdays from"), id_of(&store, "Sundays instead"));
    assert!(c.contains(&(old, new, VType::Weekday, "saturday".into(), "sunday".into())), "{c:?}");
}

#[test]
fn a_retired_port_is_recorded() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/dash.md", "Admin dashboard", &[(&[][..], "The admin dashboard is served on port 9090.")]), 100),
            (
                doc(
                    "/docs/dash-change.md",
                    "Admin dashboard",
                    &[(&[][..], "The admin dashboard port 9090 is retired from today; it is served on port 9191.")],
                ),
                200,
            ),
        ],
    );
    assert_eq!(testing::explicit_values("The admin dashboard port 9090 is retired from today; it is served on port 9191."), vec!["9090".to_string()]);
    let p = pair(&store, "port 9191", "port 9090.").unwrap();
    assert_eq!((p.vtype, p.old_value.as_str(), p.new_value.as_str()), (VType::Port, "9090", "9191"));
    assert!(p.evidence.unwrap().2, "an explicit old value");
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    assert_eq!(confirmed(&read(dir.path(), &store).supp).len(), 1);
}

#[test]
fn f_another_events_tickets_are_not_anchored() {
    let emb = BowEmbedder::new(256);
    let gala = doc("note:gala", "Note", &[(&[][..], "Tickets for the Harbour Gala now cost £12 at the gate.")]);
    let parade = doc("/docs/parade.md", "Lantern Parade", &[(&[][..], "Tickets cost £10 at the gate.")]);
    let store = store_of(&emb, &[(parade, 100), (gala.clone(), 200)]);
    assert_eq!(pair(&store, "£12", "£10"), Err(Fail::F));
    // The same sentence about the gala's own tickets: "Harbour Gala" is the older title.
    let own = doc("/docs/gala.md", "Harbour Gala", &[(&[][..], "Tickets cost £10 at the gate.")]);
    let store = store_of(&emb, &[(own, 100), (gala, 200)]);
    assert!(pair(&store, "£12", "£10").is_ok());
}

#[test]
fn h_other_days_are_another_statement() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/bus.md", "Shuttle bus", &[(&[][..], "The shuttle bus leaves the station at 08:10 on weekdays.")]), 100),
            (doc("/docs/bus2.md", "Shuttle bus", &[(&[][..], "The shuttle bus now leaves the station at 09:30 on Sundays.")]), 200),
            (doc("/docs/bus3.md", "Shuttle bus", &[(&[][..], "The shuttle bus now leaves the station at 08:25 on weekdays.")]), 200),
        ],
    );
    assert_eq!(testing::days("Trains run Tuesdays to Saturdays, and daily in August."), vec!["daily", "friday", "saturday", "thursday", "tuesday", "wednesday"]);
    assert_eq!(testing::days("Open Monday to Friday and at weekends."), vec!["weekday", "weekend"]);
    assert_eq!(pair(&store, "09:30", "08:10"), Err(Fail::H));
    assert!(pair(&store, "08:25", "08:10").is_ok());
}

#[test]
fn a_keyed_identifiers_in_the_title_name_the_subject() {
    let emb = BowEmbedder::new(256);
    let store = store_of(
        &emb,
        &[
            (doc("/docs/r7.md", "Route 7: timetable", &[(&[][..], "The first bus leaves the depot at 06:40.")]), 100),
            (doc("/docs/r9.md", "New route 9: timetable", &[(&[][..], "The first bus now leaves the depot at 06:55.")]), 200),
            (doc("/docs/r7b.md", "Route 7: timetable change", &[(&[][..], "The first bus now leaves the depot at 06:50.")]), 200),
        ],
    );
    assert_eq!(pair(&store, "06:55", "06:40"), Err(Fail::A));
    assert!(pair(&store, "06:50", "06:40").is_ok());
}

#[test]
fn i_vetoes_and_cues() {
    // Vetoes: an addition, an exception, modality, a proposal, the past.
    assert_eq!(testing::veto("The ferry now also leaves at 10:30 as well."), Some("as well"));
    assert_eq!(testing::veto("This Saturday only the ferry now leaves at 09:00."), Some("this … only"));
    assert_eq!(testing::veto("The ferry may now leave at 08:15."), Some("may"));
    assert_eq!(testing::veto("A fare of £16 is now proposed."), Some("proposed"));
    assert_eq!(testing::veto("Bookings used to close at 17:00."), Some("used to"));
    assert_eq!(testing::veto("Previously the ferry left at 07:30."), Some("previously"));
    assert_eq!(testing::veto("The fare was previously £14 and is now £16."), None, "previously at an explicit old-value position");
    assert_eq!(testing::veto("Doors now open on 3 May at 18:00."), None, "May inside a date value is no veto");
    assert_eq!(testing::veto("The ferry now leaves at 08:15."), None);
    // Cues: "Up to now" is none; v3 adds "gone up", "moved", "from <date>", ….
    assert_eq!(testing::cue("Up to now the shop opens at 09:00."), None);
    assert_eq!(testing::cue("I never quite knew until now that the shop opens at 09:00."), None);
    assert_eq!(testing::cue("The shop now opens at 09:30."), Some("now"));
    assert_eq!(testing::cue("The garden waste permit has gone up from £45 to £52."), Some("gone up"));
    assert_eq!(testing::explicit_values("The garden waste permit has gone up from £45 to £52."), vec!["£45".to_string()]);
    assert_eq!(testing::cue("Lessons have moved to Thursdays."), Some("moved to"));
    assert_eq!(testing::cue("Juno's lessons moved on Thursdays."), Some("moved"));
    assert_eq!(testing::cue("Opening hours apply from 1 March 2027."), Some(v3::FROM_DATE_CUE));
    assert_eq!(testing::cue("The fair runs from 9 to 11 February."), None, "a date range after from is no cue");
}

#[test]
fn i_the_vetoes_stop_a_pair_and_the_past_needs_a_later_year_in_the_older_source() {
    let emb = BowEmbedder::new(256);
    let old = doc("/docs/fees.md", "Rowing club fees 2027", &[(&["Membership"][..], "Adult membership costs £120 a year.")]);
    let past = doc("note:past", "Rowing club fees", &[(&["Membership"][..], "In 2019 adult membership now cost £99 a year.")]);
    let store = store_of(&emb, &[(old, 100), (past.clone(), 200)]);
    assert_eq!(pair(&store, "£99", "£120"), Err(Fail::Veto("in/during <earlier year>")));
    // Without a year in the older source, a year in s is no veto.
    let undated = doc("/docs/fees.md", "Rowing club fees", &[(&["Membership"][..], "Adult membership costs £120 a year.")]);
    let store = store_of(&emb, &[(undated, 100), (past, 200)]);
    assert!(pair(&store, "£99", "£120").is_ok());
    // "as well", "this Saturday only", "may", "proposed" stop an otherwise valid pair (the older
    // sentence speaks of Saturdays, so (h) passes and (i) decides).
    for (s, veto) in [
        ("On Saturdays the admin dashboard is now served on port 9191 as well.", "as well"),
        ("The admin dashboard is now served on port 9191 this Saturday only.", "this … only"),
        ("On Saturdays the admin dashboard may now be served on port 9191.", "may"),
        ("On Saturdays the admin dashboard is now proposed to be served on port 9191.", "proposed"),
    ] {
        let store = store_of(
            &emb,
            &[
                (doc("/docs/dash.md", "Admin dashboard", &[(&[][..], "On Saturdays the admin dashboard is served on port 9090.")]), 100),
                (doc("/docs/dash-change.md", "Admin dashboard", &[(&[][..], s)]), 200),
            ],
        );
        assert_eq!(pair(&store, "9191", "9090"), Err(Fail::Veto(veto)), "{s}");
    }
    // Without the veto the pair passes.
    let store = store_of(
        &emb,
        &[
            (doc("/docs/dash.md", "Admin dashboard", &[(&[][..], "On Saturdays the admin dashboard is served on port 9090.")]), 100),
            (doc("/docs/dash-change.md", "Admin dashboard", &[(&[][..], "On Saturdays the admin dashboard is now served on port 9191.")]), 200),
        ],
    );
    assert!(pair(&store, "9191", "9090").is_ok());
}

#[test]
fn up_to_now_is_no_evidence() {
    let emb = ConstEmbedder;
    let store = store_of(
        &emb,
        &[
            (doc("/docs/shop.md", "Village shop", &[(&[][..], "The village shop opens at 08:00.")]), 100),
            (doc("/docs/shop2.md", "Village shop", &[(&[][..], "Up to now the village shop opens at 09:00.")]), 200),
        ],
    );
    let p = pair(&store, "09:00", "08:00").unwrap();
    assert_eq!(p.evidence, None, "no cue, no explicit old value");
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    assert!(read(dir.path(), &store).supp.is_empty(), "the online check records Confirmed slots only");
}

#[test]
fn k_a_correcting_sentence_supersedes_one_statement_per_older_source() {
    let emb = ConstEmbedder;
    let museum = doc(
        "/docs/museum.md",
        "Harbour museum",
        &[
            (&["Cafe"][..], "Visitors can buy tea in the harbour museum cafe from 09:00 every morning."),
            (&["Garden"][..], "Visitors can buy tea in the harbour museum garden from 09:00 every morning."),
        ],
    );
    let note = doc("note:cafe", "Harbour museum", &[(&[][..], "Visitors can now buy tea in the harbour museum cafe from 08:30 every morning.")]);
    let store = store_of(&emb, &[(museum, 100), (note, 200)]);
    let (cafe, garden) = (pair(&store, "08:30", "museum cafe from 09:00").unwrap(), pair(&store, "08:30", "museum garden").unwrap());
    assert!(cafe.shared.len() > garden.shared.len(), "{:?} / {:?}", cafe.shared, garden.shared);
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    let f = read(dir.path(), &store);
    let c = confirmed(&f.supp);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].0, id_of(&store, "museum cafe from 09:00"), "the best-aligned older chunk");
}

// ── The write sequence (§21.3) ──────────────────────────────────────────────────────────────

fn dash_old() -> Document {
    doc("/docs/dash.md", "Admin dashboard", &[(&[][..], "The admin dashboard is served on port 9090.")])
}

fn dash_new() -> Document {
    doc("note:dash", "Admin dashboard", &[(&[][..], "The admin dashboard is now served on port 9191.")])
}

#[test]
fn two_writes_in_the_same_second_are_ordered_and_one_write_has_no_order() {
    let emb = BowEmbedder::new(256);
    // Two remembers in the same second: two writes, the second newer.
    let dir = tempfile::tempdir().unwrap();
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    learn_v3(dir.path(), &mut store, &emb, &[(&dash_old(), 100)]);
    let r = learn_v3(dir.path(), &mut store, &emb, &[(&dash_new(), 100)]);
    assert_eq!(r.new_confirmed, 1, "{r:?}");
    let f = read(dir.path(), &store);
    assert_eq!(f.wseq.len(), 2);
    let rec = &f.supp[0];
    assert_eq!((rec.old, rec.new), (id_of(&store, "9090"), id_of(&store, "9191")));
    assert_eq!(rec.new_write, f.wseq[1].0);
    // Detector v2 orders by the second, so it never compares them.
    let d2 = tempfile::tempdir().unwrap();
    update::update_index(d2.path(), &store, Some(&emb), Scope::All).unwrap();
    assert!(read(d2.path(), &store).supp.iter().all(|r| r.status != Status::Confirmed));

    // One learn of both documents, even across seconds: neither is compared with the other.
    let dir = tempfile::tempdir().unwrap();
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    let r = learn_v3(dir.path(), &mut store, &emb, &[(&dash_old(), 100), (&dash_new(), 101)]);
    assert_eq!(r.new_records, 0, "{r:?}");
    assert_eq!(read(dir.path(), &store).wseq, vec![(0, store.header().next_id)]);
    let keys = v3::write_keys(&store, &read(dir.path(), &store).wseq);
    assert!(keys.iter().all(|&k| k == keys[0]));
    // The dream may report the pair, as Suspect only.
    let idx = ConceptIndex::build(&store);
    let d = v3::dream_pass(&store, &idx, &read(dir.path(), &store).wseq, &HashSet::new(), Detector::V3, &emb).unwrap();
    assert!(d.records.iter().all(|r| r.status == Status::Suspect), "{:?}", d.records);
}

#[test]
fn a_store_learned_with_corrections_off_falls_back_to_second_groups() {
    let emb = BowEmbedder::new(256);
    let filler = doc("/docs/garden.md", "Garden diary", &[(&[][..], "Tomatoes and compost need water before the frost.")]);
    // Learned at 100 and 200 without an index; then a learn with corrections on.
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_of(&emb, &[(dash_old(), 100), (dash_new(), 200)]);
    assert_eq!(v3::write_keys(&store, &[]), vec![0, 1], "one group per second, keyed by its smallest id");
    let r = learn_v3(dir.path(), &mut store, &emb, &[(&filler, 300)]);
    assert_eq!((r.checked, r.new_confirmed), (store.len(), 1), "the backlog is checked with the learn: {r:?}");
    let f = read(dir.path(), &store);
    assert_eq!(f.wseq, vec![(2, 3)], "only the write made with corrections on is recorded");
    // In one second, the two are one group: not ordered, not compared.
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_of(&emb, &[(dash_old(), 100), (dash_new(), 100)]);
    let r = learn_v3(dir.path(), &mut store, &emb, &[(&filler, 300)]);
    assert_eq!(r.new_confirmed, 0, "{r:?}");
    // A detector-v2 index is checked again from the start.
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_of(&emb, &[(dash_old(), 100), (dash_new(), 200)]);
    update::update_index(dir.path(), &store, Some(&emb), Scope::All).unwrap();
    assert_eq!(read(dir.path(), &store).detector, Detector::V2);
    let r = learn_v3(dir.path(), &mut store, &emb, &[(&filler, 300)]);
    assert_eq!((r.checked, r.new_confirmed), (store.len(), 1), "{r:?}");
    let f = read(dir.path(), &store);
    assert_eq!((f.detector, f.supp.iter().all(|r| r.detector == 3)), (Detector::V3, true));
}

// ── Candidates (§21.4) ──────────────────────────────────────────────────────────────────────

#[test]
fn the_check_never_embeds_a_query() {
    let emb = NoQueryEmbedder(BowEmbedder::new(256));
    let dir = tempfile::tempdir().unwrap();
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    learn_v3(dir.path(), &mut store, &emb, &[(&ferry_guide(), 100), (&lighthouse(), 100)]);
    let r = learn_v3(dir.path(), &mut store, &emb, &[(&fare_revision(), 200), (&tours_change(), 200)]);
    assert_eq!(r.plain_routes, 0);
    assert!(r.stored_routes.unwrap() >= 2 && r.new_confirmed >= 2, "{r:?}");
    // Detector v2's plain route does embed queries.
    let d2 = tempfile::tempdir().unwrap();
    assert!(update::update_index(d2.path(), &store, Some(&emb), Scope::All).is_err());
}

#[test]
fn stored_vector_candidates_find_a_correction_that_shares_no_concept() {
    let emb = BowEmbedder::new(256);
    // No name, identifier or number concept in common: only C2 (stored cosine) brings O.
    let old = doc("/docs/bins.md", "Household notes", &[(&[][..], "Our bin collection is on Tuesday mornings.")]);
    let new = doc("note:bins", "Household notes", &[(&[][..], "Our bin collection has changed to Thursday mornings.")]);
    let dir = tempfile::tempdir().unwrap();
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    learn_v3(dir.path(), &mut store, &emb, &[(&old, 100)]);
    let r = learn_v3(dir.path(), &mut store, &emb, &[(&new, 200)]);
    assert_eq!(r.new_confirmed, 1, "{r:?}");
}

// ── The application (§21.5) ─────────────────────────────────────────────────────────────────

fn hit(store: &KnowledgeStore, id: u64) -> Hit {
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
        relevance: Confidence::Medium,
        superseded_by: None,
    }
}

fn result(store: &KnowledgeStore, query: &str, ids: &[u64]) -> RetrievalResult {
    RetrievalResult { query: query.into(), hits: ids.iter().map(|&i| hit(store, i)).collect(), confidence: Confidence::Medium, elapsed_ms: 1 }
}

struct Applied3 {
    order: Vec<u64>,
    marked: Vec<u64>,
}

fn apply(store: &KnowledgeStore, f: &index::IndexFile, emb: &BowEmbedder, query: &str, ids: &[u64], lexical: bool, app: Application) -> Applied3 {
    let mut r = result(store, query, ids);
    let qv = emb.embed_query(query).unwrap();
    apply_records_v3(store, &f.supp, std::slice::from_ref(&f.svec), &mut r, (!lexical).then_some(qv.as_slice()), app);
    Applied3 {
        order: r.hits.iter().map(|h| h.chunk_id).collect(),
        marked: r.hits.iter().filter(|h| h.superseded_by.is_some()).map(|h| h.chunk_id).collect(),
    }
}

#[test]
fn the_application_acts_only_on_queries_that_ask_about_the_corrected_statement() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    let f = read(dir.path(), &store);
    let (tt, dep) = (id_of(&store, "07:45"), id_of(&store, "08:15"));
    let rec = f.supp.iter().find(|r| r.old == tt && r.new == dep).expect("the departure-time record");
    assert_eq!(rec.slots[0].vtype, VType::Time);
    let other = id_of(&store, "48 hours");
    let qa = Application::QueryAware;

    // Q1: "how long" asks for a duration, not a time: plain order, no mark.
    let a = apply(&store, &f, &emb, "How long does the crossing take?", &[tt, other, dep], false, qa);
    assert_eq!((a.order.clone(), a.marked.clone()), (vec![tt, other, dep], vec![]));
    // Targeted: a time, closest to the departure sentence.
    let a = apply(&store, &f, &emb, "What time does the Skerra Island ferry leave Harbourline quay?", &[tt, other, dep], false, qa);
    assert_eq!((a.order.clone(), a.marked.clone()), (vec![dep, tt, other], vec![tt]));
    // Q2: a time, but closer to another sentence of the passage (the return sailing).
    let q = "What time does the return sailing leave the island in calm weather?";
    let a = apply(&store, &f, &emb, q, &[tt, other, dep], false, qa);
    assert_eq!((a.order.clone(), a.marked.clone()), (vec![tt, other, dep], vec![]));
    assert_eq!(slot_targeted(&store, rec, &rec.slots[0], std::slice::from_ref(&f.svec), &Query::new(q, Some(&emb.embed_query(q).unwrap()))), Err(Miss::Q2));
    // A lexical-only search counts terms: the same two outcomes.
    let a = apply(&store, &f, &emb, "What time does the Skerra Island ferry leave Harbourline quay?", &[tt, other, dep], true, qa);
    assert_eq!(a.marked, vec![tt]);
    let a = apply(&store, &f, &emb, q, &[tt, other, dep], true, qa);
    assert_eq!(a.marked, Vec::<u64>::new());
    // CORR6s: the static application acts on every query.
    let a = apply(&store, &f, &emb, "How long does the crossing take?", &[tt, other, dep], false, Application::Static);
    assert_eq!((a.order, a.marked), (vec![dep, tt, other], vec![tt]));

    // I3 and I4: the set and the confidence are the plain ones; an abstaining search is left alone.
    let mut r = result(&store, "What time does the Skerra Island ferry leave Harbourline quay?", &[tt, other, dep]);
    let plain = r.clone();
    let qv = emb.embed_query(&r.query).unwrap();
    apply_records_v3(&store, &f.supp, std::slice::from_ref(&f.svec), &mut r, Some(&qv), qa);
    let mut a: Vec<u64> = r.hits.iter().map(|h| h.chunk_id).collect();
    let mut b: Vec<u64> = plain.hits.iter().map(|h| h.chunk_id).collect();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!((a, r.confidence), (b, plain.confidence));
    let sb = r.hits[1].superseded_by.as_ref().unwrap();
    assert!(sb.statement.contains("now leaves Harbourline quay at 08:15") && sb.updates.contains("at 07:45"), "{sb:?}");
    let mut none = RetrievalResult { confidence: Confidence::None, ..plain.clone() };
    let out = apply_records_v3(&store, &f.supp, std::slice::from_ref(&f.svec), &mut none, Some(&qv), qa);
    assert!(out.moved.is_empty() && none.hits.iter().all(|h| h.superseded_by.is_none()));
    assert_eq!(none.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>(), plain.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>());
}

#[test]
fn q3_adult_against_junior_and_an_undefined_answer_type_against_two_statements() {
    let emb = BowEmbedder::new(256);
    let fees = doc(
        "/docs/fees.md",
        "Rowing club fees",
        &[(&["Membership"][..], "Adult membership costs £240 a year and junior membership costs £90 a year.")],
    );
    let junior = doc("note:junior", "Rowing club fees", &[(&["Membership"][..], "Junior membership now costs £105 a year.")]);
    let store = store_of(&emb, &[(fees, 100), (junior, 200)]);
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    let f = read(dir.path(), &store);
    let (old, new) = (id_of(&store, "£240"), id_of(&store, "£105"));
    let rec = f.supp.iter().find(|r| r.old == old && r.new == new).expect("the junior fee record");
    let sl = &rec.slots[0];
    assert_eq!((sl.old_value.as_str(), sl.new_value.as_str()), ("£90", "£105"), "aligned by the windows");
    assert_eq!(sl.rival_windows.len(), 1);
    assert!(!sl.single_statement);
    let q = |text: &str| Query::new(text, Some(&emb.embed_query(text).unwrap()));
    assert_eq!(slot_targeted(&store, rec, sl, std::slice::from_ref(&f.svec), &q("How much does adult membership cost?")), Err(Miss::Q3));
    assert_eq!(slot_targeted(&store, rec, sl, std::slice::from_ref(&f.svec), &q("How much does junior membership cost?")), Ok(()));
    // No answer type: the sentence says two things, so the record doesn't act.
    assert_eq!(answer_types("Tell me about junior membership"), None);
    assert_eq!(slot_targeted(&store, rec, sl, std::slice::from_ref(&f.svec), &q("Tell me about junior membership")), Err(Miss::Q1));
    let a = apply(&store, &f, &emb, "How much does adult membership cost?", &[old, new], false, Application::QueryAware);
    assert_eq!((a.order, a.marked), (vec![old, new], vec![]), "an untargeted record leaves no superseded_by");
    let a = apply(&store, &f, &emb, "How much does junior membership cost?", &[old, new], false, Application::QueryAware);
    assert_eq!((a.order, a.marked), (vec![new, old], vec![old]));
}

// ── Files, hash, dream ──────────────────────────────────────────────────────────────────────

#[test]
fn v3_files_hold_slots_the_write_sequence_and_statement_vectors() {
    let emb = BowEmbedder::new(256);
    let dir = tempfile::tempdir().unwrap();
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    learn_v3(dir.path(), &mut store, &emb, &[(&ferry_guide(), 100), (&lighthouse(), 100)]);
    learn_v3(dir.path(), &mut store, &emb, &[(&departure_notice(), 100)]);
    let raw = format::read_file::<index::IndexHeader>(&dir.path().join(INDEX_FILE), INDEX_MAGIC).unwrap().unwrap();
    assert_eq!(raw.version, 4);
    assert!(raw.section(&WSEQ).is_some() && raw.section(&SVEC).is_some());
    assert_eq!(raw.header.params_hash, super::params::detector_params_hash(Detector::V3));
    let f = read(dir.path(), &store);
    assert_eq!(f.detector, Detector::V3);
    let r = f.supp.iter().find(|r| r.status == Status::Confirmed).expect("the departure record");
    assert_eq!((r.detector, r.origin, r.slots.len()), (3, Origin::Online, 1));
    // SVEC: every sentence of the older chunk, and the slot's newer sentence.
    let o = store.chunk(r.old).unwrap();
    for (a, l) in v3::chunk_sentence_spans(&o.text) {
        assert!(f.svec.get(r.old, (a, l)).is_some());
    }
    assert!(f.svec.get(r.new, r.slots[0].new_span).is_some());
    // Records round-trip through the format-3 layout.
    let bytes = super::correct::encode_records(&f.supp, 3);
    assert_eq!(super::correct::decode_records(Path::new("x"), "SUPP", &bytes, 3).unwrap(), f.supp);
    // Forgetting the correction drops its record and its vectors.
    store.remove_source("/later/timetable-change.md");
    update::update_index_v3(dir.path(), &store, None, Scope::Forgot, Detector::V3).unwrap();
    let f = read(dir.path(), &store);
    assert!(f.supp.is_empty() && f.svec.is_empty());
    assert_eq!(f.wseq.len(), 2, "the write sequence is kept");
}

#[test]
fn the_params_hashes_are_pinned() {
    use super::params::{detector_params_hash, product_params_hash};
    assert_eq!(format!("{:016x}", product_params_hash()), "f19d411e95325ef6", "CORR5's frozen hash is unchanged");
    assert_eq!(format!("{:016x}", detector_params_hash(Detector::V2)), "f19d411e95325ef6");
    assert_eq!(format!("{:016x}", detector_params_hash(Detector::V3)), V3_HASH, "A6's hash (readings note §21.13)");
}

#[test]
fn the_v3_params_string_names_every_a6_parameter() {
    let s = super::params::v3_string_for_registered();
    assert_eq!(format!("{:016x}", super::text::fnv64(s.as_bytes())), V3_HASH);
    for part in [
        ";detector=3;",
        ";a6;values=1..6;window=8;",
        "from now on|as of|with effect from|effective from|onwards;from_date=1;",
        "explicit_reach=2;",
        "year_range=1900..2099;",
        "tau=0.75;select=shared,cos,old_id,t;",
        "candidates=concept+stored_top10;",
        "type_noun_window=4;",
    ] {
        assert!(s.contains(part), "{part} in {s}");
    }
}

/// The v3 `params_hash` (design §21.13).
const V3_HASH: &str = "087aed84bd9cfaed";

fn section(home: &Path, tag: &[u8; 4]) -> Vec<u8> {
    let f: format::CubeFile<dream::CubeHeader> = format::read_file(&home.join(CUBE_FILE), CUBE_MAGIC).unwrap().unwrap();
    f.section(tag).unwrap().to_vec()
}

#[test]
fn the_v3_dream_is_deterministic_idempotent_and_never_touches_the_store() {
    let emb = BowEmbedder::new(256);
    // Learned without the online check, in two second groups: the dream has pairs of its own.
    let store = ferry_store(&emb);
    let chunks_before: Vec<(u64, String)> = store.chunks().iter().map(|c| (c.id, c.text.clone())).collect();
    let run = |home: &Path| {
        let idx = ConceptIndex::build(&store);
        dream::dream_with(home, &store, &idx, &[], &emb, &IndexPhase::default(), Instant::now(), dream::Applies::Yes, Detector::V3, &[])
            .unwrap()
    };
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let d1 = run(a.path());
    let db = run(b.path());
    assert_eq!(d1["corrections"]["detector"], 3);
    assert_eq!(d1["params_hash"], V3_HASH);
    assert_eq!((section(a.path(), &CONT), section(a.path(), &SVEC)), (section(b.path(), &CONT), section(b.path(), &SVEC)), "deterministic");
    let (cont, svec) = (section(a.path(), &CONT), section(a.path(), &SVEC));
    let d2 = run(a.path());
    assert_eq!((section(a.path(), &CONT), section(a.path(), &SVEC)), (cont, svec), "idempotent");
    assert_eq!(d2["corrections"]["new_since_last"], 0);
    assert_eq!(d1["corrections"]["records"], db["corrections"]["records"]);
    let recs = d1["corrections"]["records"].as_array().unwrap();
    assert!(recs.iter().any(|r| r["status"] == "confirmed"), "{d1:#}");
    assert!(recs.iter().all(|r| r["detector"] == 3 && r["origin"] == "dream" && r["slots"].as_array().is_some_and(|s| !s.is_empty())), "{d1:#}");
    let f = dream::read_dream_file(a.path(), &store).unwrap().unwrap();
    assert_eq!((f.version, f.detector), (4, Detector::V3));
    assert!(!f.svec.is_empty());
    assert!(!a.path().join(INDEX_FILE).exists(), "the dream module writes cube.bin only");
    assert_eq!(store.chunks().iter().map(|c| (c.id, c.text.clone())).collect::<Vec<_>>(), chunks_before);
}

#[test]
fn the_readme_ferry_gets_its_true_records_and_not_the_false_one() {
    let emb = BowEmbedder::new(256);
    let store = ferry_store(&emb);
    let dir = tempfile::tempdir().unwrap();
    update::update_index_v3(dir.path(), &store, Some(&emb), Scope::All, Detector::V3).unwrap();
    let c = confirmed(&read(dir.path(), &store).supp);
    let crossing = id_of(&store, "07:45");
    let booking = id_of(&store, "48 hours");
    assert!(c.iter().all(|x| !(x.0 == crossing && x.1 == booking)), "the booking change doesn't update the timetable: {c:?}");
    let types: Vec<VType> = c.iter().map(|x| x.2).collect();
    for t in [VType::Time, VType::Money, VType::Duration, VType::Weekday] {
        assert!(types.contains(&t), "{t:?} in {c:?}");
    }
}
