//! Detector v3 (CORR6): amendment A6 of the Memory Cube design
//! (`docs/research/memory-cube-design.md` §21; the readings the code needs are §21.13).
//!
//! A record says that a newer chunk C corrects an older chunk O; under v3 it holds **slots**, one
//! per correcting sentence s of C (at most one per older source, (k)), each naming the sentence t
//! of O it updates and the value that changed. The tests run in the order of §21.2:
//!
//! - (a) identifier numbers equal (V2(a)), and identifier numbers keyed by A4.10's words, read with
//!   each chunk's title and heading path, equal for every keyword both sides carry;
//! - (b) the values of each type both sentences fill are aligned (one each, or by their windows);
//!   exactly one aligned pair differs, identifiers of equal shape;
//! - (c) neither value occurs among the other sentence's value tokens (an old value at an
//!   explicit old-value position of s is not a value token: it is evidence);
//! - (d) the two values' windows share a content word;
//! - (e) V2(c)'s shared subject term or concept;
//! - (f) every name of s is in t, or in O's title or heading path;
//! - (g) no contrasting modifiers ("staging API" / "production API");
//! - (h) s speaks of no other days than t;
//! - (i) change evidence (the v3 cue list, or an explicit old value) and no veto;
//! - (j) V2(d)'s sentence cosine ≥ τ = 0.75 (unchanged);
//! - (k) per (s, older source), only the best-aligned pair is kept.
//!
//! "Newer" is a later **write** (§21.3, [`write_keys`]), and the online check's candidates come
//! from the concept route and the stored vectors (§21.4): nothing is embedded as a query.
//! Detector v2 ([`super::correct`]) is unchanged and stays the default (CORR5).
//!
//! **Detector v4** (CORR8, amendment A8, design §22) is this module with two changes, selected by
//! passing [`Detector::V4`]: (d) reads windows W⁺ that only V1 values partition (name values
//! don't, §22.2), and the qualifier test (q) runs after (h) (§22.3). Everything else, (b), (g),
//! the stored windows and the application included, is detector v3's.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::concepts::{ConceptIndex, Kind, HEADER};
use super::correct::{
    self, blank_cues, concept_rows, header_subject, light_stem, month, sentence_values_v2, weekday, CuePos, Detector, Origin, Record,
    Slot, Status, VType, Value, CUES, DREAM_COS, ID_KEYWORDS, SENT_BATCH, SENT_TOKENS, TAU,
};
use super::text::{collapse_ws, contains_word, cut_tokens, sentences_with_offsets, term_set, terms, token_spans};
use crate::embed::{EmbedError, Embedder};
use crate::knowledge::chunk::embed_text_for;
use crate::knowledge::lexical::for_each_term;
use crate::knowledge::vecmath::{dot, l2_normalize};
use crate::knowledge::KnowledgeStore;

// ── Registered parameters (§21.2–§21.5, §21.7) ─────────────────────────────────────────────

/// A value sentence has 1 to 6 value tokens (A5: 1 to 3).
pub const MIN_VALUES: usize = 1;
pub const MAX_VALUES: usize = 6;
/// The window W(v): content words at most 8 word positions from v.
pub const WINDOW: usize = 8;
/// C2: the 10 chunks of earlier writes with the largest stored dot product.
pub const STORED_CANDIDATES: usize = 10;
/// An explicit old-value position: within 2 word tokens of its marker.
pub const EXPLICIT_REACH: usize = 2;
/// The past veto's years.
pub const YEAR_MIN: u32 = 1900;
pub const YEAR_MAX: u32 = 2099;

/// The cues v3 adds to A2's 18 ([`CUES`]); "from" directly followed by a single date value is
/// one more ([`FROM_DATE_CUE`]).
pub const NEW_CUES: [&str; 24] = [
    "instead",
    "moved",
    "gone up",
    "gone down",
    "increased to",
    "reduced to",
    "decreased to",
    "raised to",
    "lowered to",
    "cut to",
    "risen to",
    "rose to",
    "dropped to",
    "fallen to",
    "postponed",
    "brought forward",
    "retired",
    "after all",
    "from today",
    "from now on",
    "as of",
    "with effect from",
    "effective from",
    "onwards",
];
/// How the "from <date>" cue is recorded.
pub const FROM_DATE_CUE: &str = "from <date>";
/// "now" is not a cue inside these.
pub const NOW_IDIOMS: [&str; 8] = ["up to now", "until now", "till now", "by now", "now and then", "now and again", "now that", "just now"];
/// A value within 2 word tokens after one of these is at an explicit old-value position.
pub const EXPLICIT_AFTER: [&str; 10] =
    ["instead of", "rather than", "in place of", "no longer", "not", "previously", "formerly", "replaces", "replacing", "replaced"];
/// A value within 2 word tokens before one of these is at an explicit old-value position.
pub const EXPLICIT_BEFORE: [&str; 6] = ["is retired", "has been retired", "was retired", "retired", "is withdrawn", "no longer applies"];
/// Vetoes: modality or a proposal.
pub const VETO_MODAL: [&str; 29] = [
    "may",
    "might",
    "could",
    "would",
    "if",
    "unless",
    "whether",
    "perhaps",
    "maybe",
    "possibly",
    "propose",
    "proposes",
    "proposed",
    "proposing",
    "proposal",
    "suggest",
    "suggests",
    "suggested",
    "suggestion",
    "considering",
    "plan to",
    "plans to",
    "planning to",
    "hope to",
    "hopes to",
    "hoping to",
    "rejected",
    "voted down",
    "not approved",
];
/// Vetoes: an addition.
pub const VETO_ADDITION: [&str; 5] = ["as well", "too", "in addition", "additionally", "extra"];
/// Vetoes: an exception or a temporary state (besides "this <X> only", [`THIS_ONLY_WORDS`]).
pub const VETO_EXCEPTION: [&str; 12] = [
    "today only",
    "tonight only",
    "for one day",
    "for one week",
    "temporarily",
    "temporary",
    "for now",
    "except",
    "exceptionally",
    "on this occasion",
    "just this",
    "this time",
];
/// "this" followed by one of these (or a weekday or a month name, §21.13) and then "only".
pub const THIS_ONLY_WORDS: [&str; 7] = ["week", "weekend", "month", "morning", "afternoon", "evening", "time"];
/// Vetoes: the past (besides "previously"/"formerly" off an explicit old-value position, and
/// "in"/"during" + an earlier year).
pub const VETO_PAST: [&str; 6] = ["used to", "originally", "back in", "at launch", "in the past", "years ago"];
/// A sentence that says more than one thing (§21.5, single-statement).
pub const SEPARATORS: [&str; 7] = [";", " and ", " but ", " while ", " whereas ", ", which", ", so "];

// ── Detector v4's qualifier classes (§22.3; closed lists, entry → normal form) ─────────────────

/// `env`: deployment environments.
pub const Q_ENV: [(&str, &str); 12] = [
    ("production", "production"),
    ("prod", "production"),
    ("staging", "staging"),
    ("preprod", "preprod"),
    ("pre-production", "preprod"),
    ("development", "dev"),
    ("dev", "dev"),
    ("test", "test"),
    ("testing", "test"),
    ("qa", "qa"),
    ("uat", "uat"),
    ("sandbox", "sandbox"),
];
/// `cond`: conditions.
pub const Q_COND: [(&str, &str); 11] = [
    ("if", "if"),
    ("unless", "unless"),
    ("holiday", "holiday"),
    ("holidays", "holiday"),
    ("term time", "term-time"),
    ("term-time", "term-time"),
    ("half term", "half-term"),
    ("half-term", "half-term"),
    ("off peak", "off-peak"),
    ("off-peak", "off-peak"),
    ("peak", "peak"),
];
/// `edition`: seasonal editions and periods.
pub const Q_EDITION: [(&str, &str); 4] = [("spring", "spring"), ("summer", "summer"), ("autumn", "autumn"), ("winter", "winter")];
/// `audience`: whom a statement is for (besides the tokens `under-N(s)` and `over-N(s)`, read as
/// `under-N` and `over-N`).
pub const Q_AUDIENCE: [(&str, &str); 14] = [
    ("adult", "adult"),
    ("adults", "adult"),
    ("junior", "junior"),
    ("juniors", "junior"),
    ("child", "child"),
    ("children", "child"),
    ("kid", "child"),
    ("kids", "child"),
    ("senior", "senior"),
    ("seniors", "senior"),
    ("student", "student"),
    ("students", "student"),
    ("concession", "concession"),
    ("concessions", "concession"),
];
/// `leg`: journey legs and directions.
pub const Q_LEG: [(&str, &str); 8] = [
    ("outward", "outward"),
    ("return", "return"),
    ("inbound", "inbound"),
    ("outbound", "outbound"),
    ("northbound", "northbound"),
    ("southbound", "southbound"),
    ("eastbound", "eastbound"),
    ("westbound", "westbound"),
];
/// The lexical classes, in the order (q) tests them; then `day` and `names`.
pub const Q_CLASSES: [&str; 5] = ["env", "cond", "edition", "audience", "leg"];

fn q_lists() -> [&'static [(&'static str, &'static str)]; 5] {
    [&Q_ENV, &Q_COND, &Q_EDITION, &Q_AUDIENCE, &Q_LEG]
}

/// `under-N`, `under-Ns`, `over-N`, `over-Ns` (N digits) → `under-N` / `over-N`.
fn under_over(t: &str) -> Option<String> {
    for p in ["under-", "over-"] {
        if let Some(rest) = t.strip_prefix(p) {
            let d = rest.strip_suffix('s').unwrap_or(rest);
            if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) {
                return Some(format!("{p}{d}"));
            }
        }
    }
    None
}

/// Q_k(x) of the lexical classes for a sentence's lower-cased word tokens; tokens for which
/// `skip` holds (V1 values and located names) are not scanned. A two-word entry is tried first at
/// each position and needs both tokens. A token `under-N(s)` / `over-N(s)` is read even though V1
/// reads its N as a value (readings note §22.10, reading 3): otherwise the entry could never match.
fn qualifier_sets(low: &[String], skip: impl Fn(usize) -> bool) -> [BTreeSet<String>; 5] {
    let lists = q_lists();
    let mut out: [BTreeSet<String>; 5] = Default::default();
    let n = low.len();
    let mut i = 0;
    'tok: while i < n {
        if let Some(x) = under_over(&low[i]) {
            out[3].insert(x);
            i += 1;
            continue;
        }
        if skip(i) {
            i += 1;
            continue;
        }
        if i + 1 < n && !skip(i + 1) {
            for (k, list) in lists.iter().enumerate() {
                for (e, norm) in list.iter() {
                    if let Some((a, b)) = e.split_once(' ') {
                        if low[i] == a && low[i + 1] == b {
                            out[k].insert(norm.to_string());
                            i += 2;
                            continue 'tok;
                        }
                    }
                }
            }
        }
        for (k, list) in lists.iter().enumerate() {
            if let Some((_, norm)) = list.iter().find(|(e, _)| !e.contains(' ') && *e == low[i]) {
                out[k].insert(norm.to_string());
            }
        }
        i += 1;
    }
    out
}

/// The head of a name: the light stem of its normalised form's last word.
fn name_head(norm: &str) -> String {
    light_stem(norm.rsplit(' ').next().unwrap_or(norm))
}

/// (q) `names`: two normalised names of one kind (the same head) that are distinct entities
/// (neither contains the other, word-bounded): "willow room" and "cedar room", not
/// "spring regatta" and "wrenfield spring regatta".
pub fn distinct_names(a: &str, b: &str) -> bool {
    name_head(a) == name_head(b) && !contains_word(a, b) && !contains_word(b, a)
}

/// The v3 cue list in its order: A2's 18, then the 24 of [`NEW_CUES`].
pub fn v3_cues() -> impl Iterator<Item = &'static str> {
    CUES.iter().copied().chain(NEW_CUES.iter().copied())
}

// ── Phrase matching ──────────────────────────────────────────────────────────────────────────

/// A list of phrases matched case-insensitively, word-bounded, with any whitespace between a
/// phrase's words (A3 reading 4). Longer phrases are tried first at each position, so a phrase
/// that starts another ("propose" / "proposed") never hides it.
struct Phrases {
    re: Regex,
}

impl Phrases {
    fn new<'a>(list: impl IntoIterator<Item = &'a str>) -> Phrases {
        let mut v: Vec<&str> = list.into_iter().collect();
        v.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
        v.dedup();
        let alts: Vec<String> = v.iter().map(|c| c.split(' ').map(regex::escape).collect::<Vec<_>>().join(r"\s+")).collect();
        Phrases { re: Regex::new(&format!("(?i)(?:{})", alts.join("|"))).expect("phrase regex") }
    }

    /// Byte spans of the word-bounded matches, left to right, not overlapping.
    fn spans(&self, text: &str) -> Vec<(usize, usize)> {
        let mut out = vec![];
        let mut from = 0;
        while from <= text.len() {
            let Some(m) = self.re.find_at(text, from) else { break };
            let before = text[..m.start()].chars().next_back().map(char::is_alphanumeric).unwrap_or(false);
            let after = text[m.end()..].chars().next().map(char::is_alphanumeric).unwrap_or(false);
            if !before && !after {
                out.push((m.start(), m.end()));
                from = m.end();
            } else {
                from = m.start() + text[m.start()..].chars().next().map(char::len_utf8).unwrap_or(1);
            }
        }
        out
    }
}

fn cue_phrases() -> &'static Phrases {
    static P: OnceLock<Phrases> = OnceLock::new();
    P.get_or_init(|| Phrases::new(v3_cues()))
}
fn idiom_phrases() -> &'static Phrases {
    static P: OnceLock<Phrases> = OnceLock::new();
    P.get_or_init(|| Phrases::new(NOW_IDIOMS))
}
fn veto_phrases() -> &'static Phrases {
    static P: OnceLock<Phrases> = OnceLock::new();
    P.get_or_init(|| Phrases::new(VETO_MODAL.iter().chain(&VETO_ADDITION).chain(&VETO_EXCEPTION).chain(&VETO_PAST).copied()))
}

fn norm_phrase(s: &str) -> String {
    collapse_ws(s).to_lowercase()
}

/// Byte spans of every v3 cue in `text` (the "from <date>" cue aside, which needs the values:
/// [`from_date_spans`]), without a bare "now" inside one of [`NOW_IDIOMS`].
pub fn cue_spans_v3(text: &str) -> Vec<(usize, usize)> {
    let idioms = idiom_phrases().spans(text);
    cue_phrases()
        .spans(text)
        .into_iter()
        .filter(|&(a, b)| !(norm_phrase(&text[a..b]) == "now" && idioms.iter().any(|&(x, y)| x <= a && b <= y)))
        .collect()
}

/// Spans of "from" directly followed by a single date value (not a date range), from `text`'s
/// tokens and its detector-v2 values.
fn from_date_spans(text: &str, toks: &[(usize, usize)], values: &[Value]) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for v in values.iter().filter(|v| v.vtype == VType::Date && !is_date_range(&v.norm)) {
        let Some(first) = toks.iter().position(|&(a, b)| a < v.span.1 && v.span.0 < b) else { continue };
        if first == 0 {
            continue;
        }
        let (fa, fb) = toks[first - 1];
        if text[fa..fb].eq_ignore_ascii_case("from") && text[fb..toks[first].0].trim().is_empty() {
            out.push((fa, v.span.1));
        }
    }
    out
}

/// A date value that V1 read as a range ("9-11 february", "28 february-2 march 2027"); ISO dates
/// (`yyyy-mm-dd`) are single dates.
fn is_date_range(norm: &str) -> bool {
    norm.contains('-') && !norm.split('-').next().is_some_and(|p| p.len() == 4 && p.chars().all(|c| c.is_ascii_digit()))
}

/// The first cue of the v3 list (in list order) among `spans` of `text`, or the "from <date>" cue.
fn first_cue(text: &str, spans: &[(usize, usize)], from_dates: &[(usize, usize)]) -> Option<&'static str> {
    let found: HashSet<String> = spans.iter().map(|&(a, b)| norm_phrase(&text[a..b])).collect();
    v3_cues().find(|c| found.contains(*c)).or_else(|| (!from_dates.is_empty()).then_some(FROM_DATE_CUE))
}

/// The first v3 cue in `text` (a title or a heading).
pub fn find_cue_v3(text: &str) -> Option<&'static str> {
    let toks = token_spans(text);
    let (values, _) = sentence_values_v2(text);
    first_cue(text, &cue_spans_v3(text), &from_date_spans(text, &toks, &values))
}

// ── Sentences ────────────────────────────────────────────────────────────────────────────────

/// A V1 value of a sentence, with the word tokens it covers and whether it is at an explicit
/// old-value position.
#[derive(Clone, Debug)]
struct TVal {
    vtype: VType,
    norm: String,
    toks: (usize, usize),
    explicit: bool,
}

/// One sentence of a chunk, with everything the pair tests read of it.
#[derive(Clone, Debug)]
pub struct Sent {
    pub start: usize,
    pub len: usize,
    /// Word tokens (`text::token_spans`, byte spans in the sentence), lower case.
    toks: Vec<(usize, usize)>,
    /// Each token's index terms, light-stemmed, and whether it is a content word.
    stems: Vec<Vec<String>>,
    content: Vec<bool>,
    gaps_ws: Vec<bool>,
    typed: Vec<TVal>,
    id_numbers: BTreeSet<String>,
    keyed: BTreeMap<String, BTreeSet<String>>,
    /// Concepts with any occurrence in the sentence (sorted).
    concepts: Vec<u32>,
    /// Standalone Name / Phrase concepts that are name values (not taken by a V1 value), with the
    /// word-token ranges of their occurrences (empty when the text didn't show where).
    name_vals: Vec<(u32, Vec<(usize, usize)>)>,
    /// Name / Phrase concepts that (f) asks to be anchored.
    anchor_names: Vec<u32>,
    /// V2(c)'s subject terms for a pair that shares no concept (title, headings, the sentence
    /// outside its values and A2's cues, minus every name's terms; light-stemmed).
    subject_unshared: HashSet<String>,
    cue: Option<&'static str>,
    /// D(x) of the sentence (without the heading path): as s (explicit old values left out) and
    /// as t.
    days_new: BTreeSet<String>,
    days_old: BTreeSet<String>,
    veto_fixed: Option<&'static str>,
    past_years: Vec<u32>,
    seps: bool,
    explicit_vals: Vec<(VType, String)>,
    /// Detector v4 (§22.3): Q_k(x) of the lexical classes ([`Q_CLASSES`]), and the Name / Phrase
    /// concepts located in the sentence outside V1 values and cue spans (`names`).
    quals: [BTreeSet<String>; 5],
    qual_names: Vec<u32>,
}

/// What the pair tests read of a chunk.
#[derive(Clone, Debug)]
pub struct ChunkA {
    pub row: usize,
    pub id: u64,
    source: String,
    keyed_header: BTreeMap<String, BTreeSet<String>>,
    header_days: BTreeSet<String>,
    header_cue: Option<(&'static str, CuePos)>,
    header_texts: Vec<String>,
    terms: HashSet<String>,
    pub sents: Vec<Sent>,
}

impl ChunkA {
    /// Concepts of the sentences that can be value sentences of a newer chunk (C1's route).
    fn route_concepts(&self) -> BTreeSet<u32> {
        self.sents.iter().filter(|s| s.is_value_sentence_new()).flat_map(|s| s.concepts.iter().copied()).collect()
    }
}

impl Sent {
    fn is_value_sentence_new(&self) -> bool {
        let n = self.typed.iter().filter(|v| !v.explicit).count();
        n <= MAX_VALUES && n + self.name_vals.len() >= MIN_VALUES
    }
}

fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
    a.0 <= b.1 && b.0 <= a.1
}

fn byte_overlap(a: (usize, usize), b: (usize, usize)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// Token index ranges (inclusive) where `words` occur as consecutive tokens of `low`.
fn find_words(low: &[String], words: &[&str]) -> Vec<(usize, usize)> {
    let k = words.len();
    if k == 0 || low.len() < k {
        return vec![];
    }
    (0..=low.len() - k).filter(|&i| (0..k).all(|j| low[i + j] == words[j])).map(|i| (i, i + k - 1)).collect()
}

fn stems_of(token: &str) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for_each_term(token, |t| {
        let s = light_stem(t);
        if !v.contains(&s) {
            v.push(s);
        }
    });
    v
}

fn is_year(t: &str) -> Option<u32> {
    if t.len() == 4 && t.chars().all(|c| c.is_ascii_digit()) {
        t.parse().ok().filter(|y| (YEAR_MIN..=YEAR_MAX).contains(y))
    } else {
        None
    }
}

/// Identifier numbers keyed by A4.10's words: an all-digit token directly (only whitespace
/// between) after version, batch, step, room, route, chapter, platform or firmware.
fn keyed_numbers(text: &str, out: &mut BTreeMap<String, BTreeSet<String>>) {
    let toks = token_spans(text);
    for i in 1..toks.len() {
        let (a, b) = toks[i];
        let t = &text[a..b];
        let (pa, pb) = toks[i - 1];
        let k = text[pa..pb].to_lowercase();
        if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) && text[pb..a].trim().is_empty() && ID_KEYWORDS.contains(&k.as_str()) {
            out.entry(k).or_default().insert(t.to_string());
        }
    }
}

const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

fn day_range(a: &str, b: &str) -> Vec<String> {
    if a == "monday" && b == "friday" {
        return vec!["weekday".into()];
    }
    let (i, j) = (DAYS.iter().position(|d| *d == a).unwrap_or(0), DAYS.iter().position(|d| *d == b).unwrap_or(0));
    let mut out = vec![];
    let mut k = i;
    loop {
        out.push(DAYS[k].to_string());
        if k == j {
            break;
        }
        k = (k + 1) % 7;
    }
    out
}

/// D(x) of a text (§21.2 (h)): its weekday values, with "weekday(s)" and "Monday to Friday" read
/// as `weekday`, "weekend(s)" as `weekend`, "daily" and "every day" as `daily`, and a range of
/// weekdays expanded to its days. Weekday tokens overlapping `skip` (byte spans) are left out.
fn days_in(text: &str, skip: &[(usize, usize)]) -> BTreeSet<String> {
    let toks = token_spans(text);
    let low: Vec<String> = toks.iter().map(|&(a, b)| text[a..b].to_lowercase()).collect();
    let skipped = |i: usize| skip.iter().any(|&s| byte_overlap(toks[i], s));
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < toks.len() {
        let l = low[i].as_str();
        match l {
            "weekday" | "weekdays" => {
                out.insert("weekday".to_string());
            }
            "weekend" | "weekends" => {
                out.insert("weekend".to_string());
            }
            "daily" => {
                out.insert("daily".to_string());
            }
            "every" if low.get(i + 1).is_some_and(|n| n == "day") => {
                out.insert("daily".to_string());
                i += 2;
                continue;
            }
            _ => {}
        }
        // "Tuesday-Saturday" is one token.
        if let Some((a, b)) = l.split_once('-') {
            if let (Some(x), Some(y)) = (weekday(a), weekday(b)) {
                if !skipped(i) {
                    out.extend(day_range(x, y));
                }
                i += 1;
                continue;
            }
        }
        if let Some(x) = weekday(l) {
            // A range: "X to Y", "X - Y", "X – Y".
            let dash = i + 1 < toks.len() && matches!(text[toks[i].1..toks[i + 1].0].trim(), "-" | "–");
            let to = i + 2 < toks.len() && low[i + 1] == "to";
            let end = if dash { Some(i + 1) } else if to { Some(i + 2) } else { None };
            if let Some(j) = end {
                if let Some(y) = weekday(&low[j]) {
                    if !skipped(i) && !skipped(j) {
                        out.extend(day_range(x, y));
                    }
                    i = j + 1;
                    continue;
                }
            }
            if !skipped(i) {
                out.insert(x.to_string());
            }
        }
        i += 1;
    }
    out
}

/// Analyse sentence `si` (at byte `start` of the chunk text) of chunk `row`.
fn analyse_sentence(idx: &ConceptIndex, row: usize, si: usize, start: usize, s: &str, header_subject: &HashSet<String>) -> Option<Sent> {
    let (values, id_numbers) = sentence_values_v2(s);
    let occ: Vec<_> = idx.occ[row].iter().filter(|o| o.sent == si as u32 && o.sent != HEADER).collect();
    let has_name = occ.iter().any(|o| o.standalone && matches!(o.kind, Kind::Name | Kind::Phrase));
    if values.is_empty() && !has_name {
        return None;
    }
    let toks = token_spans(s);
    let low: Vec<String> = toks.iter().map(|&(a, b)| s[a..b].to_lowercase()).collect();
    let n = toks.len();
    let gaps_ws: Vec<bool> = (0..n).map(|i| i > 0 && s[toks[i - 1].1..toks[i].0].trim().is_empty()).collect();
    let tok_range = |span: (usize, usize)| -> (usize, usize) {
        let first = toks.iter().position(|&t| byte_overlap(t, span)).unwrap_or(0);
        let last = toks.iter().rposition(|&t| byte_overlap(t, span)).unwrap_or(first);
        (first, last)
    };
    let mut cues = cue_spans_v3(s);
    let from_dates = from_date_spans(s, &toks, &values);
    let cue = first_cue(s, &cues, &from_dates);
    cues.extend(from_dates.iter().copied());
    // Explicit old-value positions.
    let after: Vec<(usize, usize)> =
        EXPLICIT_AFTER.iter().flat_map(|m| find_words(&low, &m.split(' ').collect::<Vec<_>>())).collect();
    let before: Vec<(usize, usize)> =
        EXPLICIT_BEFORE.iter().flat_map(|m| find_words(&low, &m.split(' ').collect::<Vec<_>>())).collect();
    let vranges: Vec<(usize, usize)> = values.iter().map(|v| tok_range(v.span)).collect();
    let mut typed: Vec<TVal> = vec![];
    for (k, v) in values.iter().enumerate() {
        let (a, b) = vranges[k];
        let mut explicit = after.iter().any(|&(_, m1)| a > m1 && a - m1 <= EXPLICIT_REACH)
            || before.iter().any(|&(m0, _)| m0 > b && m0 - b <= EXPLICIT_REACH);
        // "from X to Y" after a cue: X is the old value.
        if !explicit && a >= 1 && low[a - 1] == "from" && low.get(b + 1).is_some_and(|t| t == "to") {
            let y_follows = vranges.iter().any(|&(c, _)| c == b + 2);
            let from_at = toks[a - 1].0;
            let cue_before = cues.iter().any(|&(_, e)| e <= from_at);
            explicit = y_follows && cue_before;
        }
        typed.push(TVal { vtype: v.vtype, norm: v.norm.clone(), toks: (a, b), explicit });
    }
    if typed.iter().filter(|v| !v.explicit).count() > MAX_VALUES {
        return None;
    }
    let explicit_vals: Vec<(VType, String)> = typed.iter().filter(|v| v.explicit).map(|v| (v.vtype, v.norm.clone())).collect();
    let in_typed = |r: (usize, usize)| typed.iter().any(|v| overlaps(v.toks, r));
    // Names: where the text shows them; a name taken by a V1 value is that value (V1's order).
    let mut concepts: Vec<u32> = occ.iter().map(|o| o.concept).collect();
    concepts.sort_unstable();
    concepts.dedup();
    let mut name_concepts: Vec<u32> = occ.iter().filter(|o| matches!(o.kind, Kind::Name | Kind::Phrase)).map(|o| o.concept).collect();
    name_concepts.sort_unstable();
    name_concepts.dedup();
    let mut standalone: Vec<u32> =
        occ.iter().filter(|o| o.standalone && matches!(o.kind, Kind::Name | Kind::Phrase)).map(|o| o.concept).collect();
    standalone.sort_unstable();
    standalone.dedup();
    let names_v2 = standalone.clone();
    let mut name_spans_all: Vec<(usize, usize)> = vec![];
    let mut name_vals = vec![];
    let mut anchor_names = vec![];
    let mut qual_names = vec![];
    for &c in &name_concepts {
        let norm = &idx.concept(c).norm;
        let words: Vec<&str> = norm.split(' ').collect();
        let found = find_words(&low, &words);
        name_spans_all.extend(found.iter().copied());
        let outside: Vec<(usize, usize)> = found.iter().copied().filter(|&r| !in_typed(r)).collect();
        if standalone.binary_search(&c).is_ok() && (found.is_empty() || !outside.is_empty()) {
            name_vals.push((c, outside.clone()));
        }
        let in_cue = |r: (usize, usize)| cues.iter().any(|&(a, b)| toks[r.0].0 >= a && toks[r.1].1 <= b);
        if found.is_empty() || outside.iter().any(|&r| !in_cue(r)) {
            anchor_names.push(c);
        }
        if outside.iter().any(|&r| !in_cue(r)) {
            qual_names.push(c);
        }
    }
    if typed.is_empty() && name_vals.is_empty() {
        return None;
    }
    // Content words.
    let mut stems = Vec::with_capacity(n);
    let mut content = Vec::with_capacity(n);
    for i in 0..n {
        let st = stems_of(&s[toks[i].0..toks[i].1]);
        let excluded = typed.iter().any(|v| overlaps(v.toks, (i, i)))
            || name_spans_all.iter().any(|&r| overlaps(r, (i, i)))
            || cues.iter().any(|&c| byte_overlap(toks[i], c));
        content.push(!st.is_empty() && !excluded);
        stems.push(st);
    }
    // V2(c), as v2 computes it: the sentence's index terms outside all its V1 values and A2's cue
    // spans, minus every name's terms, light-stemmed; plus the title and heading path.
    let mut blanked = s.to_string();
    for v in &values {
        blanked.replace_range(v.span.0..v.span.1, &" ".repeat(v.span.1 - v.span.0));
    }
    let sent_terms = term_set(&blank_cues(&blanked));
    let name_terms: HashSet<String> = names_v2.iter().flat_map(|&c| terms(&idx.concept(c).norm)).collect();
    let mut subject_unshared = header_subject.clone();
    subject_unshared.extend(sent_terms.iter().filter(|w| !name_terms.contains(*w)).map(|w| light_stem(w)));
    // Day scope.
    let explicit_spans: Vec<(usize, usize)> =
        typed.iter().filter(|v| v.explicit).map(|v| (toks[v.toks.0].0, toks[v.toks.1].1)).collect();
    let days_new = days_in(s, &explicit_spans);
    let days_old = days_in(s, &[]);
    // Vetoes, outside the value tokens (V1 values and names blanked).
    let mut vb = s.to_string();
    for v in &typed {
        let (a, b) = (toks[v.toks.0].0, toks[v.toks.1].1);
        vb.replace_range(a..b, &" ".repeat(b - a));
    }
    for &(i, j) in &name_spans_all {
        let (a, b) = (toks[i].0, toks[j].1);
        vb.replace_range(a..b, &" ".repeat(b - a));
    }
    let mut veto_fixed: Option<&'static str> = None;
    if let Some(&(a, b)) = veto_phrases().spans(&vb).first() {
        let found = norm_phrase(&vb[a..b]);
        veto_fixed = VETO_MODAL
            .iter()
            .chain(&VETO_ADDITION)
            .chain(&VETO_EXCEPTION)
            .chain(&VETO_PAST)
            .copied()
            .find(|p| *p == found)
            .or(Some("veto"));
    }
    let tok_in_value = |i: usize| typed.iter().any(|v| overlaps(v.toks, (i, i)));
    if veto_fixed.is_none() {
        // "this <weekday | week | weekend | month | month name | morning | afternoon | evening |
        // time> only".
        for i in 0..n.saturating_sub(2) {
            let x = low[i + 1].as_str();
            let x_ok = THIS_ONLY_WORDS.contains(&x) || weekday(x).is_some() || month(x).is_some();
            if low[i] == "this" && x_ok && low[i + 2] == "only" && !tok_in_value(i) && !tok_in_value(i + 2) {
                veto_fixed = Some("this … only");
                break;
            }
        }
    }
    if veto_fixed.is_none() {
        // "previously" / "formerly" not at an explicit old-value position.
        for (i, l) in low.iter().enumerate() {
            if (l == "previously" || l == "formerly") && !typed.iter().any(|v| v.toks.0 > i && v.toks.0 - i <= EXPLICIT_REACH) {
                veto_fixed = Some(if l == "previously" { "previously" } else { "formerly" });
                break;
            }
        }
    }
    let mut past_years = vec![];
    for i in 0..n.saturating_sub(1) {
        if (low[i] == "in" || low[i] == "during") && gaps_ws[i + 1] && !tok_in_value(i) {
            if let Some(y) = is_year(&low[i + 1]) {
                past_years.push(y);
            }
        }
    }
    // Separators outside the value tokens.
    let seps = {
        let t = format!(" {} ", collapse_ws(&vb).to_lowercase());
        SEPARATORS.iter().any(|p| t.contains(p))
    };
    let mut keyed = BTreeMap::new();
    keyed_numbers(s, &mut keyed);
    // Detector v4's qualifier classes: tokens outside V1 values and located names.
    let quals = qualifier_sets(&low, |i| tok_in_value(i) || name_spans_all.iter().any(|&r| overlaps(r, (i, i))));
    Some(Sent {
        start,
        len: s.len(),
        toks,
        stems,
        content,
        gaps_ws,
        typed,
        id_numbers,
        keyed,
        concepts,
        name_vals,
        anchor_names,
        subject_unshared,
        cue,
        days_new,
        days_old,
        veto_fixed,
        past_years,
        seps,
        explicit_vals,
        quals,
        qual_names,
    })
}

/// Analyse chunk `row` for the pair tests.
pub fn analyse_chunk(store: &KnowledgeStore, idx: &ConceptIndex, row: usize) -> ChunkA {
    let c = &store.chunks()[row];
    // The index title: a note's date is never read (keyed numbers, a "from <date>" cue, terms).
    let title = store.source_index_title(&c.source).unwrap_or_default().into_owned();
    let mut keyed_header = BTreeMap::new();
    keyed_numbers(&title, &mut keyed_header);
    let mut header_days = BTreeSet::new();
    for h in &c.heading_path {
        keyed_numbers(h, &mut keyed_header);
        header_days.extend(days_in(h, &[]));
    }
    let header_cue = find_cue_v3(&title)
        .map(|q| (q, CuePos::Title))
        .or_else(|| c.heading_path.iter().find_map(|h| find_cue_v3(h)).map(|q| (q, CuePos::Heading)));
    let mut header_texts = vec![norm_phrase(&title)];
    header_texts.extend(c.heading_path.iter().map(|h| norm_phrase(h)));
    let mut terms_all = HashSet::new();
    for t in std::iter::once(c.text.as_str()).chain(std::iter::once(title.as_str())).chain(c.heading_path.iter().map(String::as_str)) {
        for_each_term(t, |w| {
            terms_all.insert(light_stem(w));
        });
    }
    let hs = header_subject(store, row);
    let sents = sentences_with_offsets(&c.text)
        .into_iter()
        .enumerate()
        .filter_map(|(si, (start, s))| analyse_sentence(idx, row, si, start, s, &hs))
        .collect();
    ChunkA { row, id: c.id, source: c.source.clone(), keyed_header, header_days, header_cue, header_texts, terms: terms_all, sents }
}

// ── The pair tests ───────────────────────────────────────────────────────────────────────────

/// The test a sentence pair failed (`Count`: a side with no or more than 6 value tokens; `Veto`:
/// (i)'s vetoes; `NoEvidence`: (i) without change evidence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    Count,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    /// Detector v4's (q): the class whose qualifiers differ (`env`, `cond`, `edition`,
    /// `audience`, `leg`, `day` or `names`).
    Q(&'static str),
    Veto(&'static str),
}

/// A value token of a sentence in a pair: a V1 value, or a name value.
#[derive(Clone, Debug)]
struct PVal {
    vtype: VType,
    key: String,
    ranges: Vec<(usize, usize)>,
}

/// A sentence pair that passed (a)–(h) and (i)'s vetoes.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    pub vtype: VType,
    pub old_value: String,
    pub new_value: String,
    /// W(v_s) ∩ W(v_t), sorted.
    pub shared: Vec<String>,
    pub old_window: Vec<String>,
    pub rival_windows: Vec<Vec<String>>,
    pub single_statement: bool,
    /// The record's concept: the first shared concept (normalised order).
    pub concept: Option<u32>,
    /// Change evidence: the cue and where it was, and an explicit old value. `None`: no evidence.
    pub evidence: Option<(Option<&'static str>, Option<CuePos>, bool)>,
}

fn pair_values(idx: &ConceptIndex, x: &Sent, shared: &[u32], as_new: bool) -> Vec<PVal> {
    let mut v: Vec<(usize, PVal)> = vec![];
    for t in &x.typed {
        if as_new && t.explicit {
            continue;
        }
        v.push((t.toks.0, PVal { vtype: t.vtype, key: t.norm.clone(), ranges: vec![t.toks] }));
    }
    for (c, r) in &x.name_vals {
        if shared.binary_search(c).is_ok() {
            continue;
        }
        let first = r.first().map(|x| x.0).unwrap_or(usize::MAX);
        v.push((first, PVal { vtype: VType::Name, key: idx.concept(*c).norm.clone(), ranges: r.clone() }));
    }
    v.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.key.cmp(&b.1.key)));
    v.into_iter().map(|(_, p)| p).collect()
}

fn dist(i: usize, ranges: &[(usize, usize)]) -> usize {
    ranges.iter().map(|&(a, b)| if i < a { a - i } else { i.saturating_sub(b) }).min().unwrap_or(usize::MAX)
}

/// W(v) for every value token of `x`.
fn windows(x: &Sent, vals: &[PVal]) -> Vec<BTreeSet<String>> {
    let mut w = vec![BTreeSet::new(); vals.len()];
    for i in 0..x.toks.len() {
        if !x.content[i] {
            continue;
        }
        let d: Vec<usize> = vals.iter().map(|v| dist(i, &v.ranges)).collect();
        let Some(&m) = d.iter().min() else { continue };
        if m > WINDOW {
            continue;
        }
        for (j, &dj) in d.iter().enumerate() {
            if dj == m {
                w[j].extend(x.stems[i].iter().cloned());
            }
        }
    }
    w
}

/// W⁺(v) for every value token of `x` (detector v4, §22.2): as [`windows`], except that only V1
/// values compete for a content word. A V1 value takes the words for which it is the nearest V1
/// value; a name value the words no V1 value is nearer to.
fn windows_plus(x: &Sent, vals: &[PVal]) -> Vec<BTreeSet<String>> {
    let mut w = vec![BTreeSet::new(); vals.len()];
    for i in 0..x.toks.len() {
        if !x.content[i] {
            continue;
        }
        let d: Vec<usize> = vals.iter().map(|v| dist(i, &v.ranges)).collect();
        let m1 = (0..vals.len()).filter(|&j| vals[j].vtype != VType::Name).map(|j| d[j]).min().unwrap_or(usize::MAX);
        for (j, &dj) in d.iter().enumerate() {
            if dj <= WINDOW && dj <= m1 {
                w[j].extend(x.stems[i].iter().cloned());
            }
        }
    }
    w
}

/// An identifier's shape: lower case, every run of digits replaced by `0`.
pub fn id_shape(v: &str) -> String {
    let mut out = String::new();
    let mut in_digits = false;
    for c in v.to_lowercase().chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('0');
            }
            in_digits = true;
        } else {
            out.push(c);
            in_digits = false;
        }
    }
    out
}

/// The content-word token of `x` with stem `h` nearest the value `ranges` (ties: the earlier),
/// and the token directly before it when only whitespace separates them and it is a content word.
fn modifier(x: &Sent, ranges: &[(usize, usize)], h: &str) -> Option<usize> {
    let i = (0..x.toks.len()).filter(|&i| x.content[i] && x.stems[i].iter().any(|s| s == h)).min_by_key(|&i| (dist(i, ranges), i))?;
    (i >= 1 && x.gaps_ws[i] && x.content[i - 1]).then(|| i - 1)
}

/// The tests (a)–(i) for a sentence s of the newer chunk `c` and a sentence t of the older chunk
/// `o` (§21.2). `o_max_year` is the largest year written in O's source (the past veto).
/// `detector`: [`Detector::V3`], or [`Detector::V4`] for (d⁺) and (q) (§22).
pub fn test_pair(
    idx: &ConceptIndex,
    c: &ChunkA,
    s: &Sent,
    o: &ChunkA,
    t: &Sent,
    o_max_year: Option<u32>,
    detector: Detector,
) -> Result<Pass, Fail> {
    let v4 = detector == Detector::V4;
    let shared: Vec<u32> = s.concepts.iter().copied().filter(|x| t.concepts.binary_search(x).is_ok()).collect();
    let vs = pair_values(idx, s, &shared, true);
    let vt = pair_values(idx, t, &shared, false);
    if !(MIN_VALUES..=MAX_VALUES).contains(&vs.len()) || !(MIN_VALUES..=MAX_VALUES).contains(&vt.len()) {
        return Err(Fail::Count);
    }
    // (a) identifier numbers, and keyed identifier numbers with the title and heading path.
    if s.id_numbers != t.id_numbers {
        return Err(Fail::A);
    }
    let merge = |x: &BTreeMap<String, BTreeSet<String>>, h: &BTreeMap<String, BTreeSet<String>>| {
        let mut m = h.clone();
        for (k, v) in x {
            m.entry(k.clone()).or_default().extend(v.iter().cloned());
        }
        m
    };
    let (ks, kt) = (merge(&s.keyed, &c.keyed_header), merge(&t.keyed, &o.keyed_header));
    if ks.iter().any(|(k, a)| kt.get(k).is_some_and(|b| a != b)) {
        return Err(Fail::A);
    }
    // (b) aligned slots; exactly one aligned pair differs.
    let (ws, wt) = (windows(s, &vs), windows(t, &vt));
    let types: BTreeSet<VType> = vs.iter().map(|v| v.vtype).filter(|ty| vt.iter().any(|w| w.vtype == *ty)).collect();
    let mut aligned: Vec<(usize, usize)> = vec![];
    for ty in types {
        let a: Vec<usize> = (0..vs.len()).filter(|&i| vs[i].vtype == ty).collect();
        let b: Vec<usize> = (0..vt.len()).filter(|&j| vt[j].vtype == ty).collect();
        if a.len() == 1 && b.len() == 1 {
            aligned.push((a[0], b[0]));
            continue;
        }
        let m = |i: usize, j: usize| ws[i].intersection(&wt[j]).count();
        for &i in &a {
            let Some(&j) = b.iter().max_by_key(|&&j| (m(i, j), std::cmp::Reverse(j))) else { continue };
            let best = m(i, j);
            let row_unique = b.iter().all(|&j2| j2 == j || m(i, j2) < best);
            let col_unique = a.iter().all(|&i2| i2 == i || m(i2, j) < best);
            if best >= 1 && row_unique && col_unique {
                aligned.push((i, j));
            }
        }
    }
    let differing: Vec<(usize, usize)> = aligned.iter().copied().filter(|&(i, j)| vs[i].key != vt[j].key).collect();
    if differing.len() != 1 {
        return Err(Fail::B);
    }
    let (i, j) = differing[0];
    let ty = vs[i].vtype;
    if ty == VType::Identifier && id_shape(&vs[i].key) != id_shape(&vt[j].key) {
        return Err(Fail::B);
    }
    // (c) exclusivity.
    if vs.iter().any(|v| v.vtype == ty && v.key == vt[j].key) || vt.iter().any(|v| v.vtype == ty && v.key == vs[i].key) {
        return Err(Fail::C);
    }
    // (d) a shared attribute; detector v4 reads W⁺ (§22.2).
    let w_terms: Vec<String> = ws[i].intersection(&wt[j]).cloned().collect();
    let shared_terms: Vec<String> = if v4 {
        let (ps, pt) = (windows_plus(s, &vs), windows_plus(t, &vt));
        ps[i].intersection(&pt[j]).cloned().collect()
    } else {
        w_terms.clone()
    };
    if shared_terms.is_empty() {
        return Err(Fail::D);
    }
    // (e) V2(c): a shared concept, or a shared subject term.
    if shared.is_empty() && s.subject_unshared.is_disjoint(&t.subject_unshared) {
        return Err(Fail::E);
    }
    // (f) name anchoring.
    let own_name = (ty == VType::Name).then(|| vs[i].key.clone());
    for &nc in &s.anchor_names {
        let norm = &idx.concept(nc).norm;
        if own_name.as_deref() == Some(norm.as_str()) || t.concepts.binary_search(&nc).is_ok() {
            continue;
        }
        if o.header_texts.iter().any(|h| contains_word(h, norm)) {
            continue;
        }
        return Err(Fail::F);
    }
    // (g) contrasting modifiers, over W(v_s) ∩ W(v_t) (A6's windows, for v4 too).
    for h in &w_terms {
        if let (Some(ms), Some(mt)) = (modifier(s, &vs[i].ranges, h), modifier(t, &vt[j].ranges, h)) {
            let (a, b) = (&s.stems[ms], &t.stems[mt]);
            let differ = a.iter().all(|x| !b.contains(x));
            if differ && a.iter().all(|x| !o.terms.contains(x)) && b.iter().all(|x| !c.terms.contains(x)) {
                return Err(Fail::G);
            }
        }
    }
    // (h) day scope.
    let mut ds: BTreeSet<String> = s.days_new.union(&c.header_days).cloned().collect();
    let mut dt: BTreeSet<String> = t.days_old.union(&o.header_days).cloned().collect();
    if ty == VType::Weekday {
        for x in [&vs[i].key, &vt[j].key] {
            ds.remove(x);
            dt.remove(x);
        }
    }
    if !ds.is_empty() && ds != dt {
        return Err(Fail::H);
    }
    // (q) qualifiers (detector v4, §22.3): for each class, A = Q(s), B = Q(t); the pair fails
    // when A ⊄ B, or when A = ∅ and B ≠ ∅.
    if v4 {
        let differ = |a: &BTreeSet<String>, b: &BTreeSet<String>| !a.is_subset(b) || (a.is_empty() && !b.is_empty());
        for (k, class) in Q_CLASSES.iter().enumerate() {
            if differ(&s.quals[k], &t.quals[k]) {
                return Err(Fail::Q(class));
            }
        }
        if differ(&ds, &dt) {
            return Err(Fail::Q("day"));
        }
        let own: Vec<&str> = if ty == VType::Name { vec![vs[i].key.as_str(), vt[j].key.as_str()] } else { vec![] };
        let only = |x: &Sent, other: &Sent| -> Vec<String> {
            x.qual_names
                .iter()
                .filter(|c| other.concepts.binary_search(c).is_err())
                .map(|&c| idx.concept(c).norm.clone())
                .filter(|n| !own.contains(&n.as_str()))
                .collect()
        };
        let (ns, nt) = (only(s, t), only(t, s));
        if ns.iter().any(|a| nt.iter().any(|b| distinct_names(a, b))) {
            return Err(Fail::Q("names"));
        }
    }
    // (i) vetoes, then evidence.
    if let Some(v) = s.veto_fixed {
        return Err(Fail::Veto(v));
    }
    if let Some(maxy) = o_max_year {
        if s.past_years.iter().any(|&y| y < maxy) {
            return Err(Fail::Veto("in/during <earlier year>"));
        }
    }
    let explicit = s.explicit_vals.iter().any(|(vt0, n)| *vt0 == ty && *n == vt[j].key);
    let (cue, cue_pos) = match (s.cue, c.header_cue) {
        (Some(q), _) => (Some(q), Some(CuePos::Sentence)),
        (None, Some((q, p))) => (Some(q), Some(p)),
        (None, None) => (None, None),
    };
    let evidence = (cue.is_some() || explicit).then_some((cue, cue_pos, explicit));
    let mut old_window: Vec<String> = wt[j].iter().cloned().collect();
    old_window.sort();
    let rival_windows: Vec<Vec<String>> =
        (0..vt.len()).filter(|&k| k != j && vt[k].vtype == ty).map(|k| wt[k].iter().cloned().collect()).collect();
    Ok(Pass {
        vtype: ty,
        old_value: vt[j].key.clone(),
        new_value: vs[i].key.clone(),
        shared: shared_terms,
        old_window,
        rival_windows,
        single_statement: vt.len() == 1 && !t.seps,
        concept: shared.first().copied(),
        evidence,
    })
}

// ── Order: the write sequence (§21.3) ───────────────────────────────────────────────────────

/// Each row's write: the smallest chunk id of its write. A recorded write (`wseq`, the id ranges
/// `[start, end)` of `WSEQ`) is keyed by its range's start; a chunk in no recorded range belongs
/// to the group of unrecorded chunks whose sources share its `learned_at` second, keyed by the
/// group's smallest live chunk id. C is newer than O if and only if its key is larger.
pub fn write_keys(store: &KnowledgeStore, wseq: &[(u64, u64)]) -> Vec<u64> {
    let mut ranges = wseq.to_vec();
    ranges.sort_unstable();
    let ranged = |id: u64| -> Option<u64> {
        let k = ranges.partition_point(|&(a, _)| a <= id);
        (k > 0 && id < ranges[k - 1].1).then(|| ranges[k - 1].0)
    };
    let learned = |row: usize| {
        let c = &store.chunks()[row];
        store.source(&c.source).map(|s| s.learned_at).unwrap_or(c.meta.learned_at)
    };
    let mut group_min: BTreeMap<u64, u64> = BTreeMap::new();
    for (row, c) in store.chunks().iter().enumerate() {
        if ranged(c.id).is_none() {
            let e = group_min.entry(learned(row)).or_insert(c.id);
            *e = (*e).min(c.id);
        }
    }
    store.chunks().iter().enumerate().map(|(row, c)| ranged(c.id).unwrap_or_else(|| group_min[&learned(row)])).collect()
}

// ── Stored statement vectors (SVEC, §21.5) ──────────────────────────────────────────────────

/// Sentence passage vectors keyed by (chunk id, sentence start, sentence length): for each
/// `Confirmed` record, every sentence of its older chunk and each slot's newer sentence.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SentVecs {
    pub dim: u32,
    /// Sorted.
    pub keys: Vec<(u64, u32, u32)>,
    /// `keys.len() × dim` values, row-major, L2-normalised rows.
    pub data: Vec<f32>,
}

impl SentVecs {
    pub fn from_map(dim: usize, map: &BTreeMap<(u64, u32, u32), Vec<f32>>) -> SentVecs {
        let mut out = SentVecs { dim: dim as u32, keys: Vec::with_capacity(map.len()), data: Vec::with_capacity(map.len() * dim) };
        for (k, v) in map {
            out.keys.push(*k);
            out.data.extend_from_slice(v);
        }
        out
    }

    pub fn get(&self, id: u64, span: (u32, u32)) -> Option<&[f32]> {
        let d = self.dim as usize;
        let i = self.keys.binary_search(&(id, span.0, span.1)).ok()?;
        self.data.get(i * d..(i + 1) * d)
    }

    /// The vector of `(id, span)` in the first of `parts` that holds it (`cube.index.bin`'s, then
    /// `cube.bin`'s).
    pub fn get_in(parts: &[SentVecs], id: u64, span: (u32, u32)) -> Option<&[f32]> {
        parts.iter().find_map(|p| p.get(id, span))
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn insert_into(&self, map: &mut BTreeMap<(u64, u32, u32), Vec<f32>>) {
        let d = self.dim as usize;
        for (i, k) in self.keys.iter().enumerate() {
            if let Some(v) = self.data.get(i * d..(i + 1) * d) {
                map.entry(*k).or_insert_with(|| v.to_vec());
            }
        }
    }
}

/// The sentences of a chunk's text (`split_sentences` spans) as (start, length).
pub fn chunk_sentence_spans(text: &str) -> Vec<(u32, u32)> {
    sentences_with_offsets(text).into_iter().map(|(a, s)| (a as u32, s.len() as u32)).collect()
}

/// The keys SVEC needs for `records`: their live `Confirmed` detector-3 or -4 records' older chunks'
/// sentences and slots' newer sentences.
pub fn svec_keys(store: &KnowledgeStore, records: &[Record]) -> BTreeSet<(u64, u32, u32)> {
    let mut out = BTreeSet::new();
    for r in records.iter().filter(|r| r.status == Status::Confirmed && r.detector >= 3) {
        let (Some(o), Some(_)) = (store.chunk(r.old), store.chunk(r.new)) else { continue };
        for (a, l) in chunk_sentence_spans(&o.text) {
            out.insert((r.old, a, l));
        }
        for sl in &r.slots {
            out.insert((r.new, sl.new_span.0, sl.new_span.1));
        }
    }
    out
}

/// The union of `parts`, restricted to what `records` need ([`svec_keys`]).
pub fn merge_svec(store: &KnowledgeStore, records: &[Record], parts: &[&SentVecs]) -> SentVecs {
    let need = svec_keys(store, records);
    let mut map = BTreeMap::new();
    for p in parts {
        p.insert_into(&mut map);
    }
    map.retain(|k, _| need.contains(k));
    SentVecs::from_map(store.dim(), &map)
}

// ── Embedding sentence passages ─────────────────────────────────────────────────────────────

/// V2(d)'s passage of the sentence at `(start, len)` of chunk `row`, with the source's index
/// title (a note's date is not embedded).
pub fn passage(store: &KnowledgeStore, row: usize, start: usize, len: usize) -> String {
    let c = &store.chunks()[row];
    let sent = c.text.get(start..start + len).unwrap_or("");
    embed_text_for(&store.source_index_title(&c.source).unwrap_or_default(), &c.heading_path, &cut_tokens(sent, SENT_TOKENS))
}

type PKey = (usize, usize, usize);

/// Embed the passages `keys` not in `cache` yet, in first-use order, in batches of 32 (several
/// batches at once: a passage's vector doesn't depend on its batch). Returns how many.
fn embed_passages(store: &KnowledgeStore, keys: &[PKey], embedder: &dyn Embedder, cache: &mut HashMap<PKey, Vec<f32>>) -> Result<usize, EmbedError> {
    let mut need: Vec<PKey> = vec![];
    let mut seen: HashSet<PKey> = HashSet::new();
    for k in keys {
        if !cache.contains_key(k) && seen.insert(*k) {
            need.push(*k);
        }
    }
    let batches: Vec<&[PKey]> = need.chunks(SENT_BATCH).collect();
    let embedded: Vec<Result<Vec<Vec<f32>>, EmbedError>> = correct::embed_pool().install(|| {
        batches
            .par_iter()
            .map(|batch| {
                let texts: Vec<String> = batch.iter().map(|&(r, a, l)| passage(store, r, a, l)).collect();
                let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
                embedder.embed_documents(&refs)
            })
            .collect()
    });
    for (batch, vs) in batches.iter().zip(embedded) {
        let vs = vs?;
        if vs.len() != batch.len() {
            return Err(EmbedError::Failed(format!("{} sentence vectors for {} passages", vs.len(), batch.len())));
        }
        for (&k, mut v) in batch.iter().zip(vs) {
            l2_normalize(&mut v);
            cache.insert(k, v);
        }
    }
    Ok(need.len())
}

// ── The checks ──────────────────────────────────────────────────────────────────────────────

/// What a v3 check found and did.
#[derive(Clone, Debug, Default)]
pub struct CheckOut {
    pub records: Vec<Record>,
    /// Statement vectors for the `Confirmed` records found.
    pub svec: SentVecs,
    /// Chunks whose candidates were looked for (C1 and C2), and sentence passages embedded
    /// ((j) and SVEC).
    pub candidate_routes: usize,
    pub sentences_embedded: usize,
    pub candidates_ms: u64,
    pub embed_ms: u64,
}

/// A sentence pair that passed (a)–(i) (or (a)–(h) without evidence, for D9), waiting for (j):
/// the newer and older rows, the two sentences' (start, length), the pass and its status.
struct Cand {
    n: usize,
    o: usize,
    s_span: (usize, usize),
    t_span: (usize, usize),
    pass: Pass,
    status: Status,
}

/// The largest year (1900–2099) written in a source's index title or text: a 4-digit token, or
/// the year of an ISO or d/m/yyyy date token. A note's date is not read (it is not part of its
/// index title).
fn source_max_year(store: &KnowledgeStore, source: &str) -> Option<u32> {
    let mut best: Option<u32> = None;
    let mut scan = |text: &str| {
        for (a, b) in token_spans(text) {
            let t = &text[a..b];
            let y = is_year(t)
                .or_else(|| t.split('-').next().filter(|_| t.split('-').count() == 3).and_then(is_year))
                .or_else(|| t.split('/').nth(2).filter(|_| t.split('/').count() == 3).and_then(is_year));
            if let Some(y) = y {
                best = Some(best.map_or(y, |m| m.max(y)));
            }
        }
    };
    if let Some(r) = store.source(source) {
        scan(&r.index_title());
        for id in &r.chunk_ids {
            if let Some(c) = store.chunk(*id) {
                scan(&c.text);
            }
        }
    }
    best
}

/// Chunk analyses kept during a check (the older chunks, and in a dream every chunk), and the
/// largest year of each older chunk's source.
struct Analyses<'s> {
    store: &'s KnowledgeStore,
    idx: &'s ConceptIndex,
    chunks: HashMap<usize, ChunkA>,
    years: HashMap<String, Option<u32>>,
}

impl<'s> Analyses<'s> {
    fn new(store: &'s KnowledgeStore, idx: &'s ConceptIndex) -> Self {
        Analyses { store, idx, chunks: HashMap::new(), years: HashMap::new() }
    }

    fn ensure(&mut self, rows: impl IntoIterator<Item = usize>) {
        let mut need: Vec<usize> = rows.into_iter().filter(|r| !self.chunks.contains_key(r)).collect();
        need.sort_unstable();
        need.dedup();
        self.chunks.extend(analyse_rows(self.store, self.idx, &need));
    }

    /// The largest year of each older chunk's source (the past veto), computed once per source.
    fn ensure_years(&mut self, old_rows: impl IntoIterator<Item = usize>) {
        let mut need: Vec<String> = vec![];
        for r in old_rows {
            let src = &self.store.chunks()[r].source;
            if !self.years.contains_key(src) && !need.contains(src) {
                need.push(src.clone());
            }
        }
        let store = self.store;
        let done: Vec<(String, Option<u32>)> = need.into_par_iter().map(|s| (source_max_year(store, &s), s)).map(|(y, s)| (s, y)).collect();
        self.years.extend(done);
    }
}

fn analyse_rows(store: &KnowledgeStore, idx: &ConceptIndex, rows: &[usize]) -> HashMap<usize, ChunkA> {
    rows.par_iter().map(|&r| (r, analyse_chunk(store, idx, r))).collect()
}

/// Test every sentence pair of the chunk pairs `pairs` ((new row, old row, same write)):
/// (a)–(i). Newer chunks are looked up in `news`, older ones in `olds`. `online`: only pairs with
/// change evidence go on (`Confirmed`); otherwise (D9) pairs without evidence, and every pair of
/// one write, go on as `Suspect`.
fn test_pairs(
    idx: &ConceptIndex,
    news: &HashMap<usize, ChunkA>,
    olds: &HashMap<usize, ChunkA>,
    years: &HashMap<String, Option<u32>>,
    pairs: &[(usize, usize, bool)],
    online: bool,
    detector: Detector,
) -> Vec<Cand> {
    let per: Vec<Vec<Cand>> = pairs
        .par_iter()
        .map(|&(n, o, same)| {
            let (c, oa) = (&news[&n], &olds[&o]);
            let y = years[&oa.source];
            let mut out = vec![];
            for s in &c.sents {
                for t in &oa.sents {
                    let Ok(pass) = test_pair(idx, c, s, oa, t, y, detector) else { continue };
                    let status = if same || pass.evidence.is_none() { Status::Suspect } else { Status::Confirmed };
                    if online && status != Status::Confirmed {
                        continue;
                    }
                    out.push(Cand { n, o, s_span: (s.start, s.len), t_span: (t.start, t.len), pass, status });
                }
            }
            out
        })
        .collect();
    per.into_iter().flatten().collect()
}

/// (j), (k) and the records: embed the candidates' passages, keep cos ≥ τ, keep the best-aligned
/// pair per (new sentence, older source, status), and make one record per chunk pair (its
/// `Confirmed` slots, or else its `Suspect` ones), sorted by (new, old). Then the statement vectors
/// of the `Confirmed` records.
#[allow(clippy::too_many_arguments)]
fn finish(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    cands: Vec<Cand>,
    keys: &[u64],
    origin: Origin,
    detector: Detector,
    embedder: &dyn Embedder,
    cache: &mut HashMap<PKey, Vec<f32>>,
) -> Result<(Vec<Record>, SentVecs, usize), EmbedError> {
    let sk = |row: usize, (a, l): (usize, usize)| -> PKey { (row, a, l) };
    let mut order: Vec<PKey> = vec![];
    for c in &cands {
        order.push(sk(c.n, c.s_span));
        order.push(sk(c.o, c.t_span));
    }
    let mut embedded = embed_passages(store, &order, embedder, cache)?;
    // (j)
    let mut kept: Vec<(Cand, f32)> = vec![];
    for c in cands {
        let (a, b) = (&cache[&sk(c.n, c.s_span)], &cache[&sk(c.o, c.t_span)]);
        if a.len() != b.len() {
            return Err(EmbedError::Failed("sentence vectors of different dimensions".into()));
        }
        let cos = dot(a, b);
        if cos >= TAU {
            kept.push((c, cos));
        }
    }
    // (k): per (new row, new sentence, older source, status), the best-aligned pair: the most
    // shared terms in (d), then the higher cosine, then the lower old chunk id, then the earlier t.
    let chunks = store.chunks();
    let better = |x: &(Cand, f32), y: &(Cand, f32)| -> bool {
        x.0.pass
            .shared
            .len()
            .cmp(&y.0.pass.shared.len())
            .then(x.1.total_cmp(&y.1))
            .then(chunks[y.0.o].id.cmp(&chunks[x.0.o].id))
            .then(y.0.t_span.0.cmp(&x.0.t_span.0))
            == std::cmp::Ordering::Greater
    };
    let mut best: BTreeMap<(usize, usize, String, bool), usize> = BTreeMap::new();
    for (k, (c, _)) in kept.iter().enumerate() {
        let key = (c.n, c.s_span.0, chunks[c.o].source.clone(), c.status == Status::Confirmed);
        match best.get(&key) {
            Some(&e) if !better(&kept[k], &kept[e]) => {}
            _ => {
                best.insert(key, k);
            }
        }
    }
    // Records: per chunk pair, its Confirmed slots (or else its Suspect ones), in the order of s.
    let mut by_pair: BTreeMap<(u64, u64), (usize, usize, Vec<usize>)> = BTreeMap::new();
    for &k in best.values() {
        let c = &kept[k].0;
        by_pair.entry((chunks[c.n].id, chunks[c.o].id)).or_insert((c.n, c.o, vec![])).2.push(k);
    }
    let mut records = vec![];
    for ((nid, oid), (n, _, ks)) in by_pair {
        let conf: Vec<usize> = ks.iter().copied().filter(|&k| kept[k].0.status == Status::Confirmed).collect();
        let (status, mut ks) = if conf.is_empty() { (Status::Suspect, ks) } else { (Status::Confirmed, conf) };
        ks.sort_by_key(|&k| (kept[k].0.s_span.0, kept[k].0.t_span.0));
        let slots: Vec<Slot> = ks
            .iter()
            .map(|&k| {
                let (c, cos) = &kept[k];
                let (cue, cue_pos, explicit_old) = c.pass.evidence.unwrap_or((None, None, false));
                Slot {
                    new_span: (c.s_span.0 as u32, c.s_span.1 as u32),
                    old_span: (c.t_span.0 as u32, c.t_span.1 as u32),
                    vtype: c.pass.vtype,
                    old_value: c.pass.old_value.clone(),
                    new_value: c.pass.new_value.clone(),
                    shared: c.pass.shared.clone(),
                    cosine: *cos,
                    cue: cue.map(str::to_string),
                    cue_pos,
                    explicit_old,
                    old_window: c.pass.old_window.clone(),
                    rival_windows: c.pass.rival_windows.clone(),
                    single_statement: c.pass.single_statement,
                }
            })
            .collect();
        let first = &kept[ks[0]].0;
        let sl = &slots[0];
        let new_c = &chunks[n];
        records.push(Record {
            old: oid,
            new: nid,
            concept: first.pass.concept.map(|c| idx.concept(c).norm.clone()),
            old_span: sl.old_span,
            new_span: sl.new_span,
            vtype: sl.vtype,
            cue: sl.cue.clone(),
            status,
            origin,
            new_learned_at: store.source(&new_c.source).map(|r| r.learned_at).unwrap_or(new_c.meta.learned_at),
            detector: detector.version(),
            cosine: Some(sl.cosine),
            cue_pos: sl.cue_pos,
            slots,
            new_write: keys[n],
        });
    }
    // SVEC: every sentence of each Confirmed record's older chunk, and its slots' newer sentences.
    let mut svec_order: Vec<PKey> = vec![];
    for r in records.iter().filter(|r| r.status == Status::Confirmed) {
        let (Some(o), Some(n)) = (store.row_of(r.old), store.row_of(r.new)) else { continue };
        for (a, l) in chunk_sentence_spans(&chunks[o].text) {
            svec_order.push((o, a as usize, l as usize));
        }
        for sl in &r.slots {
            svec_order.push((n, sl.new_span.0 as usize, sl.new_span.1 as usize));
        }
    }
    embedded += embed_passages(store, &svec_order, embedder, cache)?;
    let mut map = BTreeMap::new();
    for &(row, a, l) in &svec_order {
        map.insert((chunks[row].id, a as u32, l as u32), cache[&(row, a, l)].clone());
    }
    Ok((records, SentVecs::from_map(store.dim(), &map), embedded))
}

/// New chunks are analysed this many at a time in the online check (older chunks' analyses are
/// kept for the whole check): a bulk import is not held in memory all at once. The records don't
/// depend on it.
const CHECK_BATCH: usize = 2048;

/// The online check (§21.4) for `rows` (the chunks a write added, and the unchecked backlog):
/// candidates O of earlier writes from the concept route (C1) and the stored vectors (C2); the
/// pair tests (a)–(i), (j) on the pairs with change evidence and no veto, (k); `Confirmed`
/// records only. Embeds only sentence passages (never a query).
pub fn online_check(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    rows: &[usize],
    wseq: &[(u64, u64)],
    detector: Detector,
    embedder: &dyn Embedder,
) -> Result<CheckOut, EmbedError> {
    debug_assert!(detector.is_slotted());
    if rows.is_empty() || store.is_empty() {
        return Ok(CheckOut::default());
    }
    let t0 = Instant::now();
    let keys = write_keys(store, wseq);
    let chunks = store.chunks();
    let mut order: Vec<usize> = rows.to_vec();
    order.sort_by_key(|&r| chunks[r].id);
    order.dedup();
    // All rows by (write, id): the rows of earlier writes than a chunk's are a prefix.
    let mut by_key: Vec<usize> = (0..store.len()).collect();
    by_key.sort_by_key(|&r| (keys[r], chunks[r].id));
    let rows_of = concept_rows(idx);
    let dim = store.dim();
    let mut olds = Analyses::new(store, idx);
    let mut cands: Vec<Cand> = vec![];
    let mut routes = 0;
    let mut test_ms = 0u64;
    for batch in order.chunks(CHECK_BATCH) {
        let news = analyse_rows(store, idx, batch);
        let with_routes: Vec<usize> = batch.iter().copied().filter(|r| news[r].sents.iter().any(Sent::is_value_sentence_new)).collect();
        routes += with_routes.len();
        let cand_lists: Vec<Vec<usize>> = with_routes
            .par_iter()
            .map(|&nr| {
                let k = keys[nr];
                let mut cs: BTreeSet<u64> = BTreeSet::new();
                // C1: the concept route.
                for c in news[&nr].route_concepts() {
                    let con = idx.concept(c);
                    if con.stop || con.hub {
                        continue;
                    }
                    for &r in &rows_of[c as usize] {
                        if keys[r as usize] < k {
                            cs.insert(chunks[r as usize].id);
                        }
                    }
                }
                // C2: the 10 chunks of earlier writes with the largest stored dot product (ties:
                // the lower id).
                let earlier = &by_key[..by_key.partition_point(|&r| keys[r] < k)];
                let me = store.embedding_row(nr);
                let mut scored: Vec<(f32, u64)> = earlier
                    .iter()
                    .map(|&r| {
                        let v = store.embedding_row(r);
                        let d = if v.len() == dim { dot(me, v) } else { f32::NEG_INFINITY };
                        (d, chunks[r].id)
                    })
                    .collect();
                scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
                cs.extend(scored.iter().take(STORED_CANDIDATES).map(|x| x.1));
                cs.into_iter().filter_map(|id| store.row_of(id)).collect()
            })
            .collect();
        let mut pairs: Vec<(usize, usize, bool)> = vec![];
        for (&nr, cs) in with_routes.iter().zip(&cand_lists) {
            for &or in cs {
                pairs.push((nr, or, false));
            }
        }
        olds.ensure(pairs.iter().map(|p| p.1));
        olds.ensure_years(pairs.iter().map(|p| p.1));
        let tt = Instant::now();
        cands.extend(test_pairs(idx, &news, &olds.chunks, &olds.years, &pairs, true, detector));
        test_ms += tt.elapsed().as_millis() as u64;
    }
    let candidates_ms = (t0.elapsed().as_millis() as u64).saturating_sub(test_ms);
    let t1 = Instant::now();
    let mut cache = HashMap::new();
    let (records, svec, embedded) = finish(store, idx, cands, &keys, Origin::Online, detector, embedder, &mut cache)?;
    Ok(CheckOut { records, svec, candidate_routes: routes, sentences_embedded: embedded, candidates_ms, embed_ms: t1.elapsed().as_millis() as u64 })
}

/// D9 with detector v3 (§21.4): chunk pairs of different sources that share a non-HUB concept
/// with stored cosine ≥ 0.75 (unchanged), ordered by the write sequence: the later write's chunk
/// is the newer; two chunks of one write are oriented by id and give `Suspect` at most. Pairs in
/// `known` (an online record) are skipped. Returns the records and their statement vectors.
pub fn dream_pass(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    wseq: &[(u64, u64)],
    known: &HashSet<(u64, u64)>,
    detector: Detector,
    embedder: &dyn Embedder,
) -> Result<CheckOut, EmbedError> {
    debug_assert!(detector.is_slotted());
    let keys = write_keys(store, wseq);
    let rows_of = concept_rows(idx);
    let mut cand: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (c, rows) in rows_of.iter().enumerate() {
        if idx.concepts[c].hub {
            continue;
        }
        for (i, &a) in rows.iter().enumerate() {
            for &b in &rows[i + 1..] {
                cand.insert((a as usize, b as usize));
            }
        }
    }
    let chunks = store.chunks();
    let mut pairs: Vec<(usize, usize, bool)> = vec![];
    for (a, b) in cand {
        if chunks[a].source == chunks[b].source {
            continue;
        }
        if dot(store.embedding_row(a), store.embedding_row(b)) < DREAM_COS {
            continue;
        }
        let (ka, kb) = (keys[a], keys[b]);
        let (new, old) = if ka > kb || (ka == kb && chunks[a].id > chunks[b].id) { (a, b) } else { (b, a) };
        if known.contains(&(chunks[old].id, chunks[new].id)) {
            continue;
        }
        pairs.push((new, old, ka == kb));
    }
    let mut an = Analyses::new(store, idx);
    an.ensure(pairs.iter().flat_map(|p| [p.0, p.1]));
    an.ensure_years(pairs.iter().map(|p| p.1));
    let cands = test_pairs(idx, &an.chunks, &an.chunks, &an.years, &pairs, false, detector);
    drop(an);
    let t1 = Instant::now();
    let mut cache = HashMap::new();
    let (records, svec, embedded) = finish(store, idx, cands, &keys, Origin::Dream, detector, embedder, &mut cache)?;
    Ok(CheckOut { records, svec, candidate_routes: 0, sentences_embedded: embedded, candidates_ms: 0, embed_ms: t1.elapsed().as_millis() as u64 })
}

#[cfg(test)]
pub(crate) mod testing {
    //! Sentence-level access for the hermetic tests.
    use super::*;

    /// The pair test (detector v3) for sentence `si` of `new_row` and `ti` of `old_row`, by their text.
    pub fn pair_by_text(store: &KnowledgeStore, idx: &ConceptIndex, new_row: usize, s: &str, old_row: usize, t: &str) -> Result<Pass, Fail> {
        pair_by_text_with(store, idx, new_row, s, old_row, t, Detector::V3)
    }

    /// The pair test with `detector` (v3 or v4).
    pub fn pair_by_text_with(
        store: &KnowledgeStore,
        idx: &ConceptIndex,
        new_row: usize,
        s: &str,
        old_row: usize,
        t: &str,
        detector: Detector,
    ) -> Result<Pass, Fail> {
        let (c, o) = (analyse_chunk(store, idx, new_row), analyse_chunk(store, idx, old_row));
        let find = |a: &ChunkA, txt: &str| -> usize {
            let text = &store.chunks()[a.row].text;
            a.sents.iter().position(|x| text[x.start..x.start + x.len].contains(txt)).unwrap_or_else(|| panic!("no value sentence with {txt:?}"))
        };
        let (si, ti) = (find(&c, s), find(&o, t));
        let y = source_max_year(store, &o.source);
        test_pair(idx, &c, &c.sents[si], &o, &o.sents[ti], y, detector)
    }

    /// A sentence analysed alone (no concepts, no title or headings).
    fn alone(s: &str) -> Option<Sent> {
        let idx = ConceptIndex { occ: vec![vec![]], ..ConceptIndex::build_from(&[]) };
        analyse_sentence(&idx, 0, 0, 0, s, &HashSet::new())
    }

    /// The values of `s` at explicit old-value positions.
    pub fn explicit_values(s: &str) -> Vec<String> {
        alone(s).map(|x| x.explicit_vals.into_iter().map(|(_, n)| n).collect()).unwrap_or_default()
    }

    /// The first v3 cue of `s` as a sentence.
    pub fn cue(s: &str) -> Option<&'static str> {
        alone(s).and_then(|x| x.cue)
    }

    /// The first veto of `s` (the year veto aside).
    pub fn veto(s: &str) -> Option<&'static str> {
        alone(s).and_then(|x| x.veto_fixed)
    }

    pub fn days(s: &str) -> Vec<String> {
        days_in(s, &[]).into_iter().collect()
    }

    /// Q_k(s) of detector v4's lexical classes, for `s` analysed alone (no names located).
    pub fn qualifiers(s: &str) -> Vec<Vec<String>> {
        alone(s).map(|x| x.quals.iter().map(|q| q.iter().cloned().collect()).collect()).unwrap_or_default()
    }
}
