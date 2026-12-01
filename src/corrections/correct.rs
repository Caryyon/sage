//! Corrections win (CORR): the online supersession check of §5.3 with A3's frozen parameters and
//! readings (§18.3, detector v1), and the dream's store-wide pass through its concept route (D9,
//! §7.7); amendment A5's detector v2 (CORR5, §20.3) behind `--cube-corr a5`.
//!
//! A record says that a newer chunk conflicts with an older one in exactly one value slot.
//! `Confirmed` (the newer chunk carries a correction cue) reorders hits in the arms with
//! corrections on; `Suspect` is reported and never ranks.
//!
//! Detector v1 is A3's, unchanged: [`sentence_values`] (also bridges' sentence score, §18.5),
//! the frame rule and "exactly one differing slot". Detector v2 adds weekday and number values,
//! thousands separators and date ranges (V1), compares only the slots both sentences fill, asks
//! for a shared subject term and a sentence cosine ≥ τ (V2), and needs the cue in the conflicting
//! sentence, the title or the heading path (V3).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::concepts::{ConceptIndex, Kind, HEADER};
use super::format::{self, CubeFileError};
use super::text::{classify, collapse_ws, contains_word, cut_tokens, sentences_with_offsets, term_set, terms, token_spans, Tc};
use crate::embed::{EmbedError, Embedder};
use crate::knowledge::chunk::embed_text_for;
use crate::knowledge::lexical::{for_each_term, is_stopword};
use crate::knowledge::vecmath::{dot, l2_normalize};
use crate::knowledge::KnowledgeStore;

/// A value sentence has 1 to 3 value tokens.
pub const MIN_VALUES: usize = 1;
pub const MAX_VALUES: usize = 3;
/// Candidates from plain retrieval: the new chunk's top 10 hits for its own text.
pub const PLAIN_CANDIDATES: usize = 10;
/// Frame overlap: J(F_s, F_t) ≥ 0.6 and |F_s ∩ F_t| ≥ 3.
pub const FRAME_JACCARD: f32 = 0.6;
pub const FRAME_SHARED: usize = 3;
/// At most 20 new chunks are checked in one reconciliation.
pub const RECONCILE_LIMIT: usize = 20;
/// D9's concept route: pairs sharing a non-HUB concept with stored cosine ≥ 0.75.
pub const DREAM_COS: f32 = 0.75;
/// Keyword window for ports and versions (A4): the first number within this many tokens after
/// "port(s)" / "version", "v", "release", "firmware".
pub const KEYWORD_WINDOW: usize = 3;

/// The correction cues (A2, unchanged since §5.3; 18 of them).
pub const CUES: [&str; 18] = [
    "changed to",
    "has changed",
    "is now",
    "are now",
    "now",
    "no longer",
    "moved to",
    "is moving to",
    "will now",
    "instead of",
    "updated to",
    "revised",
    "rescheduled",
    "corrected",
    "correction",
    "change notice",
    "replaces",
    "supersedes",
];

/// The thread pool the corrections check embeds with: several embedding runs at once
/// ([`crate::embed::run_pool`]; runs at once give bit-identical vectors).
pub fn embed_pool() -> rayon::ThreadPool {
    crate::embed::run_pool()
}

/// Detector v2 (§20.3, V2(d)): two sentences state the same thing when their passages' cosine is
/// at least τ (the cosine §7.7 and D9 registered).
pub const TAU: f32 = 0.75;
/// V2(d): each sentence is cut at a word end to at most 48 tokens (A1.14's estimate).
pub const SENT_TOKENS: usize = 48;
/// V2(d): sentence passages are embedded in batches of 32, in a fixed order.
pub const SENT_BATCH: usize = 32;
/// V2(c): the split validator's light stemmer: strip the first of these suffixes that ends the
/// term and leaves at least 3 characters.
pub const STEM_SUFFIXES: [&str; 4] = ["ing", "ed", "es", "s"];
pub const STEM_MIN_CHARS: usize = 3;

/// Which corrections detector runs: v1 is A3's (§18.3, A4), v2 is A5's (§20.3, `--cube-corr a5`;
/// v0.8's CORR5), v3 is A6's (§21, CORR6: [`super::v3`], selected in the product by
/// `[memory] corrections_detector = "v3"`), v4 is A8's (§22, CORR8: detector v3 with (d) on
/// windows that names don't partition and the qualifier test (q); `corrections_detector = "v4"`).
/// The research build never runs v3 or v4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Detector {
    #[default]
    V1,
    V2,
    V3,
    V4,
}

impl Detector {
    /// The version a record and a cube file carry (1, 2, 3 or 4).
    pub fn version(self) -> u32 {
        match self {
            Detector::V1 => 1,
            Detector::V2 => 2,
            Detector::V3 => 3,
            Detector::V4 => 4,
        }
    }
    pub fn from_version(v: u32) -> Option<Detector> {
        match v {
            1 => Some(Detector::V1),
            2 => Some(Detector::V2),
            3 => Some(Detector::V3),
            4 => Some(Detector::V4),
            _ => None,
        }
    }
    /// The `--cube-corr` value: `a3` (v1) or `a5` (v2); `a6` names detector v3, `a8` detector v4.
    pub fn as_str(self) -> &'static str {
        match self {
            Detector::V1 => "a3",
            Detector::V2 => "a5",
            Detector::V3 => "a6",
            Detector::V4 => "a8",
        }
    }
    /// Detectors v3 and v4: records with slots, the write sequence, `SVEC` and format 3
    /// ([`super::v3`]).
    pub fn is_slotted(self) -> bool {
        matches!(self, Detector::V3 | Detector::V4)
    }
}

/// What a check runs: detector v1, or detector v2 with the store's embedder for V2(d).
#[derive(Clone, Copy)]
pub enum Check<'a> {
    V1,
    V2(&'a dyn Embedder),
}

impl Check<'_> {
    pub fn detector(&self) -> Detector {
        match self {
            Check::V1 => Detector::V1,
            Check::V2(_) => Detector::V2,
        }
    }
}

/// Where V3 found the cue of a detector-v2 record. `Chunk` (a cue elsewhere in the newer chunk
/// only) is reported for diagnosis and gives `Suspect`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CuePos {
    Sentence,
    Title,
    Heading,
    Chunk,
}

impl CuePos {
    pub fn as_str(self) -> &'static str {
        match self {
            CuePos::Sentence => "sentence",
            CuePos::Title => "title",
            CuePos::Heading => "heading",
            CuePos::Chunk => "chunk",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VType {
    Port,
    Version,
    Date,
    Time,
    Money,
    Duration,
    NumberWithUnit,
    NumberWord,
    Identifier,
    Name,
    /// Detector v2 only. Appended after A3's types, so A3's records encode as before.
    Weekday,
    /// Detector v2 only.
    Number,
}

impl VType {
    pub fn as_str(self) -> &'static str {
        match self {
            VType::Port => "port",
            VType::Version => "version",
            VType::Date => "date",
            VType::Time => "time",
            VType::Money => "money",
            VType::Duration => "duration",
            VType::NumberWithUnit => "number_with_unit",
            VType::NumberWord => "number_word",
            VType::Identifier => "identifier",
            VType::Name => "name",
            VType::Weekday => "weekday",
            VType::Number => "number",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Confirmed,
    Suspect,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// `learn/remember --cube` or reconciliation (`SUPP`).
    Online,
    /// The dream's store-wide pass (`CONT`).
    Dream,
}

/// One supersession record (`SUPP` / `CONT`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub old: u64,
    pub new: u64,
    /// The first shared concept of the conflicting sentence pair (normalised), if any.
    pub concept: Option<String>,
    /// Byte ranges of the conflicting sentences in their chunks' text.
    pub old_span: (u32, u32),
    pub new_span: (u32, u32),
    pub vtype: VType,
    /// The cue found in the newer chunk.
    pub cue: Option<String>,
    pub status: Status,
    pub origin: Origin,
    /// `learned_at` of the newer chunk's source (records apply in this order, then by `new`).
    pub new_learned_at: u64,
    /// The detector that made the record: 1 (A3) or 2 (A5's detector v2).
    pub detector: u32,
    /// V2(d)'s sentence cosine (detector 2 only).
    pub cosine: Option<f32>,
    /// Where V3 found the cue (detector 2 only).
    pub cue_pos: Option<CuePos>,
    /// Detector v3 (§21.2): the record's slots, in the order of their newer sentence. The fields
    /// above repeat the first slot's (spans, type, cue, cosine), so code that reads one statement
    /// per record reads the first slot. Empty for detectors 1 and 2.
    pub slots: Vec<Slot>,
    /// Detector v3 (§21.3): the write of the newer chunk (the smallest chunk id of that write);
    /// records apply in the order (`new_write`, `new`, `old`). 0 for detectors 1 and 2.
    pub new_write: u64,
}

/// One slot of a detector-v3 record (§21.2, §21.5): a sentence s of the newer chunk, a sentence t
/// of the older one, the value that changed, and what the query-aware application needs to decide
/// whether a query asks about it (without the concept index).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    /// Byte ranges of s (in the newer chunk) and t (in the older chunk).
    pub new_span: (u32, u32),
    pub old_span: (u32, u32),
    /// The differing pair's type and values (normalised as V1 normalises them; a name value is
    /// its concept's normalised form).
    pub vtype: VType,
    pub old_value: String,
    pub new_value: String,
    /// W(v_s) ∩ W(v_t), light-stemmed and sorted ((d), (k)).
    pub shared: Vec<String>,
    /// cos(E(s), E(t)) ((j)).
    pub cosine: f32,
    /// The change evidence ((i)): the first cue of the v3 list and where it was, and whether s
    /// holds v_t at an explicit old-value position. A `Suspect` slot has neither.
    pub cue: Option<String>,
    pub cue_pos: Option<CuePos>,
    pub explicit_old: bool,
    /// W(v_t), light-stemmed and sorted (Q3).
    pub old_window: Vec<String>,
    /// The windows of t's other value tokens of `vtype`, in sentence order (Q3).
    pub rival_windows: Vec<Vec<String>>,
    /// t holds exactly one value token and none of the separators of §21.5 (Q1).
    pub single_statement: bool,
}

/// v0.8's on-disk record (cube files of format version 2): [`Record`] without the detector-v3
/// fields. Version-2 files are written byte for byte as v0.8 wrote them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RecordV2 {
    old: u64,
    new: u64,
    concept: Option<String>,
    old_span: (u32, u32),
    new_span: (u32, u32),
    vtype: VType,
    cue: Option<String>,
    status: Status,
    origin: Origin,
    new_learned_at: u64,
    detector: u32,
    cosine: Option<f32>,
    cue_pos: Option<CuePos>,
}

/// A3's on-disk record (cube files of format version 1): [`Record`] without the detector-v2
/// fields. Version-1 files are written byte for byte as the A3 build wrote them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RecordV1 {
    old: u64,
    new: u64,
    concept: Option<String>,
    old_span: (u32, u32),
    new_span: (u32, u32),
    vtype: VType,
    cue: Option<String>,
    status: Status,
    origin: Origin,
    new_learned_at: u64,
}

/// The cube-file format version that holds `records` written by `writer`: 1 (A3's layout) when
/// the writer is detector v1 and every record is a detector-1 record; 3 (A6's) when the writer is
/// detector v3 or v4, or a record is a detector-3 or detector-4 record; else 2 (v0.8's).
pub fn records_file_version(writer: Detector, records: &[Record]) -> u32 {
    if writer.is_slotted() || records.iter().any(|r| r.detector >= 3) {
        format::FORMAT_VERSION
    } else if writer == Detector::V1 && records.iter().all(|r| r.detector == 1) {
        format::FORMAT_V1
    } else {
        format::FORMAT_V2
    }
}

/// Encode a `SUPP` / `CONT` section for a file of format `version`.
pub fn encode_records(records: &[Record], version: u32) -> Vec<u8> {
    if version == format::FORMAT_V1 {
        let v1: Vec<RecordV1> = records
            .iter()
            .map(|r| {
                debug_assert_eq!(r.detector, 1, "a format-1 file holds detector-1 records only");
                RecordV1 {
                    old: r.old,
                    new: r.new,
                    concept: r.concept.clone(),
                    old_span: r.old_span,
                    new_span: r.new_span,
                    vtype: r.vtype,
                    cue: r.cue.clone(),
                    status: r.status,
                    origin: r.origin,
                    new_learned_at: r.new_learned_at,
                }
            })
            .collect();
        format::enc(&v1)
    } else if version == format::FORMAT_V2 {
        let v2: Vec<RecordV2> = records
            .iter()
            .map(|r| {
                debug_assert!(r.detector <= 2 && r.slots.is_empty(), "a format-2 file holds detector-1 and -2 records only");
                RecordV2 {
                    old: r.old,
                    new: r.new,
                    concept: r.concept.clone(),
                    old_span: r.old_span,
                    new_span: r.new_span,
                    vtype: r.vtype,
                    cue: r.cue.clone(),
                    status: r.status,
                    origin: r.origin,
                    new_learned_at: r.new_learned_at,
                    detector: r.detector,
                    cosine: r.cosine,
                    cue_pos: r.cue_pos,
                }
            })
            .collect();
        format::enc(&v2)
    } else {
        format::enc(&records.to_vec())
    }
}

/// Decode a `SUPP` / `CONT` section of a file of format `version`.
pub fn decode_records(path: &Path, what: &str, bytes: &[u8], version: u32) -> Result<Vec<Record>, CubeFileError> {
    if version == format::FORMAT_V1 {
        let v1: Vec<RecordV1> = format::dec(path, what, bytes)?;
        Ok(v1
            .into_iter()
            .map(|r| Record {
                old: r.old,
                new: r.new,
                concept: r.concept,
                old_span: r.old_span,
                new_span: r.new_span,
                vtype: r.vtype,
                cue: r.cue,
                status: r.status,
                origin: r.origin,
                new_learned_at: r.new_learned_at,
                detector: 1,
                cosine: None,
                cue_pos: None,
                slots: vec![],
                new_write: 0,
            })
            .collect())
    } else if version == format::FORMAT_V2 {
        let v2: Vec<RecordV2> = format::dec(path, what, bytes)?;
        Ok(v2
            .into_iter()
            .map(|r| Record {
                old: r.old,
                new: r.new,
                concept: r.concept,
                old_span: r.old_span,
                new_span: r.new_span,
                vtype: r.vtype,
                cue: r.cue,
                status: r.status,
                origin: r.origin,
                new_learned_at: r.new_learned_at,
                detector: r.detector,
                cosine: r.cosine,
                cue_pos: r.cue_pos,
                slots: vec![],
                new_write: 0,
            })
            .collect())
    } else {
        format::dec(path, what, bytes)
    }
}

/// A value token of a sentence (not a name).
#[derive(Clone, Debug, PartialEq)]
pub struct Value {
    pub vtype: VType,
    pub norm: String,
    /// Byte range in the sentence.
    pub span: (usize, usize),
}

const MONTHS: [(&str, &str); 23] = [
    ("january", "january"),
    ("february", "february"),
    ("march", "march"),
    ("april", "april"),
    ("may", "may"),
    ("june", "june"),
    ("july", "july"),
    ("august", "august"),
    ("september", "september"),
    ("october", "october"),
    ("november", "november"),
    ("december", "december"),
    ("jan", "january"),
    ("feb", "february"),
    ("mar", "march"),
    ("apr", "april"),
    ("jun", "june"),
    ("jul", "july"),
    ("aug", "august"),
    ("sep", "september"),
    ("sept", "september"),
    ("oct", "october"),
    ("nov", "november"),
];

pub(crate) fn month(t: &str) -> Option<&'static str> {
    let l = t.to_lowercase();
    if l == "dec" {
        return Some("december");
    }
    MONTHS.iter().find(|(k, _)| *k == l).map(|(_, v)| *v)
}

const NUMBER_WORDS: [(&str, u32); 31] = [
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("thirteen", 13),
    ("fourteen", 14),
    ("fifteen", 15),
    ("sixteen", 16),
    ("seventeen", 17),
    ("eighteen", 18),
    ("nineteen", 19),
    ("twenty", 20),
    ("thirty", 30),
    ("forty", 40),
    ("fifty", 50),
    ("sixty", 60),
    ("seventy", 70),
    ("eighty", 80),
    ("ninety", 90),
    ("hundred", 100),
    ("thousand", 1000),
    ("dozen", 12),
    ("zero", 0),
];

fn number_word(t: &str) -> Option<u32> {
    let l = t.to_lowercase();
    // "zero" is not in A3's list.
    NUMBER_WORDS.iter().take(30).find(|(k, _)| *k == l).map(|(_, v)| *v)
}

fn is_digits(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

/// Digits with at least one dot ("2.3", "10.0.1").
fn is_dotted(t: &str) -> bool {
    t.contains('.') && t.split('.').all(is_digits)
}

fn is_number(t: &str) -> bool {
    is_digits(t) || is_dotted(t)
}

fn duration_unit(t: &str) -> Option<&'static str> {
    match t.to_lowercase().as_str() {
        "minute" | "minutes" => Some("minute"),
        "hour" | "hours" => Some("hour"),
        "day" | "days" => Some("day"),
        "week" | "weeks" => Some("week"),
        "month" | "months" => Some("month"),
        "year" | "years" => Some("year"),
        _ => None,
    }
}

fn money_word(t: &str) -> Option<&'static str> {
    match t.to_lowercase().as_str() {
        "pound" | "pounds" => Some("pounds"),
        "dollar" | "dollars" => Some("dollars"),
        "euro" | "euros" => Some("euros"),
        "pence" => Some("pence"),
        "cent" | "cents" => Some("cents"),
        _ => None,
    }
}

fn currency_code(t: &str) -> bool {
    matches!(t, "GBP" | "USD" | "EUR" | "CHF" | "JPY" | "SEK" | "NOK" | "DKK" | "CAD" | "AUD" | "NZD")
}

/// The value tokens of a sentence under detector v1, in order (§18.3, reading 1, with A4's
/// readings), and its identifier numbers (reading 2). Names are added per sentence pair. Bridge
/// construction (§18.5's sentence score) always uses this one.
pub fn sentence_values(s: &str) -> (Vec<Value>, BTreeSet<String>) {
    values_with(s, Detector::V1)
}

/// Detector v2's value tokens (§20.3, V1): v1's types plus weekday and number, with thousands
/// separators and date ranges.
pub fn sentence_values_v2(s: &str) -> (Vec<Value>, BTreeSet<String>) {
    values_with(s, Detector::V2)
}

/// The value tokens of a sentence under `det`.
pub fn sentence_values_for(s: &str, det: Detector) -> (Vec<Value>, BTreeSet<String>) {
    values_with(s, det)
}

fn is_digits_str(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

/// V1 (§20.3), thousands separators: digit groups joined by commas, the first of 1 to 3 digits
/// and each later one of exactly 3, are one token ("1,320", "17,455"). The last group may carry a
/// decimal part ("1,320.50").
fn merge_thousands(s: &str, spans: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let group3 = |t: &str| t.len() == 3 && is_digits_str(t);
    let last3 = |t: &str| match t.split_once('.') {
        Some((a, b)) => group3(a) && is_digits_str(b),
        None => false,
    };
    let mut out = Vec::with_capacity(spans.len());
    let mut i = 0;
    while i < spans.len() {
        let (a, mut b) = spans[i];
        let first = &s[a..b];
        let mut j = i;
        if (1..=3).contains(&first.len()) && is_digits_str(first) {
            while j + 1 < spans.len() && &s[spans[j].1..spans[j + 1].0] == "," {
                let next = &s[spans[j + 1].0..spans[j + 1].1];
                if group3(next) {
                    b = spans[j + 1].1;
                    j += 1;
                    continue;
                }
                if last3(next) {
                    b = spans[j + 1].1;
                    j += 1;
                }
                break;
            }
        }
        out.push((a, b));
        i = j + 1;
    }
    out
}

/// V1 (§20.3), weekday: Monday to Sunday and their plurals, normalised to the singular.
pub(crate) fn weekday(l: &str) -> Option<&'static str> {
    const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let base = if DAYS.contains(&l) { l } else { l.strip_suffix('s').unwrap_or("") };
    DAYS.iter().copied().find(|d| *d == base)
}

/// V1 (§20.3), number: digits with an optional decimal part (separators already removed).
fn is_plain_number(t: &str) -> bool {
    match t.split_once('.') {
        Some((a, b)) => is_digits_str(a) && is_digits_str(b),
        None => is_digits_str(t),
    }
}

pub(crate) const ID_KEYWORDS: [&str; 8] = ["version", "batch", "step", "room", "route", "chapter", "platform", "firmware"];

/// The value tokens of a sentence, in order, and its identifier numbers, for detector `det`.
/// With `Detector::V1` this is A3's scanner exactly.
fn values_with(s: &str, det: Detector) -> (Vec<Value>, BTreeSet<String>) {
    let v2 = det == Detector::V2;
    let raw_spans = token_spans(s);
    let spans: Vec<(usize, usize)> = if v2 { merge_thousands(s, &raw_spans) } else { raw_spans };
    let raw: Vec<&str> = spans.iter().map(|&(a, b)| &s[a..b]).collect();
    // A token as the types read it: a thousands-separated number without its commas (v2).
    let toks: Vec<String> = raw.iter().map(|t| if v2 && t.contains(',') { t.replace(',', "") } else { t.to_string() }).collect();
    let low: Vec<String> = toks.iter().map(|t| t.to_lowercase()).collect();
    let n = toks.len();
    let gap = |i: usize| -> &str { if i == 0 { "" } else { &s[spans[i - 1].1..spans[i].0] } };
    let ws_gap = |i: usize| gap(i).trim().is_empty();
    let char_before = |i: usize| s[..spans[i].0].chars().next_back();
    let char_after = |i: usize| s[spans[i].1..].chars().next();
    let first_letter = toks.iter().position(|t| t.chars().any(|c| c.is_alphabetic()));
    // Identifier-number positions (A4.10): an all-digit token directly after a keyword, or after a
    // capitalised word that isn't the sentence's first word.
    let id_pos: Vec<bool> = (0..n)
        .map(|i| {
            i >= 1
                && is_digits(&toks[i])
                && ws_gap(i)
                && (ID_KEYWORDS.contains(&low[i - 1].as_str()) || (classify(raw[i - 1]) == Tc::Cap && Some(i - 1) != first_letter))
        })
        .collect();
    let mut used = vec![false; n];
    let mut out: Vec<Value> = vec![];
    let push = |out: &mut Vec<Value>, used: &mut Vec<bool>, vtype: VType, norm: String, from: usize, to: usize| {
        for u in used.iter_mut().take(to + 1).skip(from) {
            *u = true;
        }
        out.push(Value { vtype, norm, span: (spans[from].0, spans[to].1) });
    };
    // The first number within KEYWORD_WINDOW tokens after a keyword.
    let after_keyword = |i: usize, keys: &[&str], numeric: &dyn Fn(&str) -> bool| -> bool {
        for back in 1..=KEYWORD_WINDOW + 1 {
            if back > i {
                return false;
            }
            let j = i - back;
            if keys.contains(&low[j].as_str()) {
                return true;
            }
            if numeric(&toks[j]) {
                return false;
            }
        }
        false
    };
    let day = |x: &str| -> Option<u32> {
        let d = x.trim_end_matches(|c: char| c.is_alphabetic());
        let suf = &x[d.len()..].to_lowercase();
        if (1..=2).contains(&d.len()) && is_digits(d) && (suf.is_empty() || ["st", "nd", "rd", "th"].contains(&suf.as_str())) {
            d.parse().ok().filter(|v| (1..=31).contains(v))
        } else {
            None
        }
    };
    let date_gap = |j: usize| matches!(gap(j).trim(), "" | ",");
    let year = |j: usize| j < n && toks[j].len() == 4 && is_digits(&toks[j]) && date_gap(j);
    // V2 date ranges: the token index of the second day after a range separator at `p` ("–" or
    // "-" between the two days, or the word "to").
    let range_day = |p: usize| -> Option<usize> {
        if p >= n {
            return None;
        }
        if matches!(gap(p).trim(), "-" | "–") && day(&toks[p]).is_some() {
            return Some(p);
        }
        if low[p] == "to" && ws_gap(p) && p + 1 < n && ws_gap(p + 1) && day(&toks[p + 1]).is_some() {
            return Some(p + 1);
        }
        None
    };
    let mut i = 0;
    while i < n {
        if used[i] {
            i += 1;
            continue;
        }
        let t = toks[i].as_str();
        let l = &low[i];
        // port
        if let Some(p) = l.strip_suffix("/tcp").or_else(|| l.strip_suffix("/udp")) {
            if is_digits(p) {
                push(&mut out, &mut used, VType::Port, p.to_string(), i, i);
                i += 1;
                continue;
            }
        }
        if is_digits(t) && after_keyword(i, &["port", "ports"], &|x: &str| is_number(x)) {
            push(&mut out, &mut used, VType::Port, t.to_string(), i, i);
            i += 1;
            continue;
        }
        // version
        if (l.starts_with('v') && l.len() > 1 && is_dotted(&l[1..]))
            || (is_dotted(t) && t.matches('.').count() >= 2)
            || (is_dotted(t) && after_keyword(i, &["version", "v", "release", "firmware"], &|x: &str| is_number(x)))
        {
            let norm = l.trim_start_matches('v').to_string();
            push(&mut out, &mut used, VType::Version, norm, i, i);
            i += 1;
            continue;
        }
        // date: ISO, d/m/yyyy, (v2) ranges, day month [year], month day [year]
        let is_iso = t.len() == 10 && t.split('-').map(str::len).collect::<Vec<_>>() == [4, 2, 2] && t.split('-').all(is_digits);
        let is_dmy = {
            let p: Vec<&str> = t.split('/').collect();
            p.len() == 3 && p.iter().all(|x| is_digits(x)) && p[0].len() <= 2 && p[1].len() <= 2 && p[2].len() == 4
        };
        if is_iso || is_dmy {
            push(&mut out, &mut used, VType::Date, l.clone(), i, i);
            i += 1;
            continue;
        }
        if v2 {
            // "16 February to 18 March [2027]" → "16 february-18 march [2027]".
            if let Some(d1) = day(t) {
                if i + 1 < n && date_gap(i + 1) {
                    if let Some(m1) = month(&toks[i + 1]) {
                        if let Some(j) = range_day(i + 2) {
                            if j + 1 < n && date_gap(j + 1) {
                                if let (Some(d2), Some(m2)) = (day(&toks[j]), month(&toks[j + 1])) {
                                    let (end, y) = if year(j + 2) { (j + 2, format!(" {}", toks[j + 2])) } else { (j + 1, String::new()) };
                                    push(&mut out, &mut used, VType::Date, format!("{d1} {m1}-{d2} {m2}{y}"), i, end);
                                    i = end + 1;
                                    continue;
                                }
                            }
                        }
                    }
                }
                // "9 to 11 February", "16 – 18 February 2027" → "9-11 february", "16-18 february 2027".
                if let Some(j) = range_day(i + 1) {
                    if j + 1 < n && date_gap(j + 1) {
                        if let (Some(d2), Some(m)) = (day(&toks[j]), month(&toks[j + 1])) {
                            let (end, y) = if year(j + 2) { (j + 2, format!(" {}", toks[j + 2])) } else { (j + 1, String::new()) };
                            push(&mut out, &mut used, VType::Date, format!("{d1}-{d2} {m}{y}"), i, end);
                            i = end + 1;
                            continue;
                        }
                    }
                }
            }
            // "16-18 February" (one token: the tokenizer joins digits across a hyphen).
            if let Some((a, b)) = t.split_once('-') {
                if let (Some(d1), Some(d2)) = (day(a), day(b)) {
                    if i + 1 < n && date_gap(i + 1) {
                        if let Some(m) = month(&toks[i + 1]) {
                            let (end, y) = if year(i + 2) { (i + 2, format!(" {}", toks[i + 2])) } else { (i + 1, String::new()) };
                            push(&mut out, &mut used, VType::Date, format!("{d1}-{d2} {m}{y}"), i, end);
                            i = end + 1;
                            continue;
                        }
                    }
                }
            }
        }
        if let Some(d) = day(t) {
            if i + 1 < n && date_gap(i + 1) {
                if let Some(m) = month(&toks[i + 1]) {
                    let (end, y) = if year(i + 2) { (i + 2, format!(" {}", toks[i + 2])) } else { (i + 1, String::new()) };
                    push(&mut out, &mut used, VType::Date, format!("{d} {m}{y}"), i, end);
                    i = end + 1;
                    continue;
                }
            }
        }
        if let Some(m) = month(t) {
            if i + 1 < n && date_gap(i + 1) {
                if let Some(d) = day(&toks[i + 1]) {
                    let (end, y) = if year(i + 2) { (i + 2, format!(" {}", toks[i + 2])) } else { (i + 1, String::new()) };
                    push(&mut out, &mut used, VType::Date, format!("{d} {m}{y}"), i, end);
                    i = end + 1;
                    continue;
                }
            }
        }
        // time
        let hm = {
            let p: Vec<&str> = t.split(':').collect();
            p.len() == 2 && is_digits(p[0]) && p[0].len() <= 2 && is_digits(p[1]) && p[1].len() == 2
        };
        if hm {
            push(&mut out, &mut used, VType::Time, l.clone(), i, i);
            i += 1;
            continue;
        }
        if l == "noon" || l == "midnight" {
            push(&mut out, &mut used, VType::Time, l.clone(), i, i);
            i += 1;
            continue;
        }
        let ampm = |x: &str| matches!(x, "am" | "pm" | "a.m" | "p.m");
        if let Some(h) = l.strip_suffix("am").or_else(|| l.strip_suffix("pm")) {
            if is_digits(h) && h.len() <= 2 {
                push(&mut out, &mut used, VType::Time, l.clone(), i, i);
                i += 1;
                continue;
            }
        }
        if is_digits(t) && t.len() <= 2 && i + 1 < n && ws_gap(i + 1) && ampm(&low[i + 1]) {
            push(&mut out, &mut used, VType::Time, format!("{} {}", t, low[i + 1].replace('.', "")), i, i + 1);
            i += 2;
            continue;
        }
        // money
        if is_number(t) {
            if let Some(c) = char_before(i).filter(|c| matches!(c, '£' | '$' | '€' | '¥')) {
                push(&mut out, &mut used, VType::Money, format!("{c}{t}"), i, i);
                i += 1;
                continue;
            }
            if i > 0 && !used[i - 1] && currency_code(&toks[i - 1]) && ws_gap(i) {
                push(&mut out, &mut used, VType::Money, format!("{} {t}", low[i - 1]), i - 1, i);
                i += 1;
                continue;
            }
            if i + 1 < n && ws_gap(i + 1) && (currency_code(&toks[i + 1]) || money_word(&toks[i + 1]).is_some()) {
                let unit = money_word(&toks[i + 1]).map(str::to_string).unwrap_or_else(|| low[i + 1].clone());
                push(&mut out, &mut used, VType::Money, format!("{t} {unit}"), i, i + 1);
                i += 2;
                continue;
            }
        }
        // duration
        let num_val = if is_number(t) { Some(t.to_string()) } else { number_word(t).map(|v| v.to_string()) };
        if let Some(v) = &num_val {
            if i + 1 < n && ws_gap(i + 1) {
                if let Some(u) = duration_unit(&toks[i + 1]) {
                    push(&mut out, &mut used, VType::Duration, format!("{v} {u}"), i, i + 1);
                    i += 2;
                    continue;
                }
            }
        }
        // number with unit
        if is_number(t) {
            if let Some(c) = char_after(i).filter(|c| *c == '%' || *c == '°') {
                let mut norm = format!("{t}{c}");
                let mut end = i;
                if c == '°' && i + 1 < n && s[spans[i].1..spans[i + 1].0].trim() == "°" && toks[i + 1].len() <= 2 {
                    norm.push_str(&low[i + 1]);
                    end = i + 1;
                }
                push(&mut out, &mut used, VType::NumberWithUnit, norm, i, end);
                i = end + 1;
                continue;
            }
            if i + 1 < n && ws_gap(i + 1) {
                let u = toks[i + 1].as_str();
                let len = u.chars().count();
                if (1..=3).contains(&len) && u.chars().all(|c| c.is_alphabetic()) && !is_stopword(&low[i + 1]) {
                    push(&mut out, &mut used, VType::NumberWithUnit, format!("{t} {}", low[i + 1]), i, i + 1);
                    i += 2;
                    continue;
                }
            }
        }
        // number word
        if let Some(v) = number_word(t) {
            push(&mut out, &mut used, VType::NumberWord, v.to_string(), i, i);
            i += 1;
            continue;
        }
        // weekday (v2)
        if v2 {
            if let Some(w) = weekday(l) {
                push(&mut out, &mut used, VType::Weekday, w.to_string(), i, i);
                i += 1;
                continue;
            }
        }
        // identifier
        if classify(raw[i]) == Tc::Identifier {
            push(&mut out, &mut used, VType::Identifier, l.clone(), i, i);
            i += 1;
            continue;
        }
        // number (v2): any number not taken above, except in an identifier-number position.
        if v2 && is_plain_number(t) && !id_pos[i] {
            push(&mut out, &mut used, VType::Number, t.to_string(), i, i);
            i += 1;
            continue;
        }
        i += 1;
    }
    // Identifier numbers: an all-digit token that is no value, directly after version, batch,
    // step, room, route, chapter, platform or firmware, or after a non-initial capitalised word.
    let mut ids = BTreeSet::new();
    for i in 1..n {
        if !used[i] && id_pos[i] {
            ids.insert(toks[i].clone());
        }
    }
    out.sort_by_key(|v| v.span.0);
    (out, ids)
}

/// A sentence of a chunk with everything the pair check needs.
#[derive(Clone, Debug)]
pub struct SentInfo {
    pub start: usize,
    pub len: usize,
    pub values: Vec<Value>,
    pub id_numbers: BTreeSet<String>,
    /// Concepts with an occurrence in the sentence.
    pub concepts: Vec<u32>,
    /// Name / Phrase concepts with a standalone occurrence in the sentence.
    pub names: Vec<u32>,
    /// Frame terms before the pair's shared concepts and name values are applied: index terms
    /// outside the (non-name) value tokens, plus the chunk's heading-path terms.
    pub base_frame: HashSet<String>,
    /// Detector v2 (V2(c)): the sentence's index terms outside its (non-name) value tokens and
    /// outside any cue span, not yet stemmed (the pair's name values are removed per pair).
    /// Empty under detector v1.
    pub sent_terms: HashSet<String>,
}

/// The sentences of `row` that could be value sentences (at least one value or name), with
/// detector v1's values.
pub fn chunk_sentences(store: &KnowledgeStore, idx: &ConceptIndex, row: usize) -> Vec<SentInfo> {
    chunk_sentences_for(store, idx, row, Detector::V1)
}

/// The sentences of `row` that could be value sentences under `det`.
pub fn chunk_sentences_for(store: &KnowledgeStore, idx: &ConceptIndex, row: usize, det: Detector) -> Vec<SentInfo> {
    let c = &store.chunks()[row];
    let mut heading_terms = HashSet::new();
    for h in &c.heading_path {
        heading_terms.extend(term_set(h));
    }
    let mut out = vec![];
    for (si, (start, s)) in sentences_with_offsets(&c.text).into_iter().enumerate() {
        let (values, id_numbers) = values_with(s, det);
        let occ: Vec<_> = idx.occ[row].iter().filter(|o| o.sent == si as u32 && o.sent != HEADER).collect();
        let mut concepts: Vec<u32> = occ.iter().map(|o| o.concept).collect();
        concepts.sort_unstable();
        concepts.dedup();
        let mut names: Vec<u32> = occ
            .iter()
            .filter(|o| o.standalone && matches!(o.kind, Kind::Name | Kind::Phrase))
            .map(|o| o.concept)
            .collect();
        names.sort_unstable();
        names.dedup();
        if values.is_empty() && names.is_empty() {
            continue;
        }
        if values.len() > MAX_VALUES {
            continue;
        }
        let mut blanked = s.to_string();
        for v in &values {
            // Same byte length, so later spans stay valid.
            blanked.replace_range(v.span.0..v.span.1, &" ".repeat(v.span.1 - v.span.0));
        }
        let sent_terms = if det == Detector::V2 { term_set(&blank_cues(&blanked)) } else { HashSet::new() };
        let mut base_frame = term_set(&blanked);
        base_frame.extend(heading_terms.iter().cloned());
        out.push(SentInfo { start, len: s.len(), values, id_numbers, concepts, names, base_frame, sent_terms });
    }
    out
}

fn cue_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let alts: Vec<String> = CUES.iter().map(|c| c.split(' ').map(regex::escape).collect::<Vec<_>>().join(r"\s+")).collect();
        Regex::new(&format!("(?i)(?:{})", alts.join("|"))).expect("cue regex")
    })
}

/// Byte spans of every cue occurrence in `text` (A3 reading 4: case-insensitive, word-bounded,
/// any whitespace between a cue's words).
pub fn cue_spans(text: &str) -> Vec<(usize, usize)> {
    let re = cue_regex();
    let mut out = vec![];
    let mut from = 0;
    while from <= text.len() {
        let Some(m) = re.find_at(text, from) else { break };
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

/// `text` with every cue span replaced by spaces (same byte length).
pub fn blank_cues(text: &str) -> String {
    let mut out = text.to_string();
    for (a, b) in cue_spans(text) {
        out.replace_range(a..b, &" ".repeat(b - a));
    }
    out
}

/// V2(c)'s light stemmer (the split validator's `stem`): strip the first of "ing", "ed", "es",
/// "s" that ends the term and leaves at least 3 characters.
pub fn light_stem(t: &str) -> String {
    for suf in STEM_SUFFIXES {
        if t.ends_with(suf) && t.chars().count() - suf.chars().count() >= STEM_MIN_CHARS {
            return t[..t.len() - suf.len()].to_string();
        }
    }
    t.to_string()
}

/// V2(c): the subject terms a chunk's title and heading path give each of its sentences
/// (index terms outside cue spans, light-stemmed).
pub fn header_subject(store: &KnowledgeStore, row: usize) -> HashSet<String> {
    let c = &store.chunks()[row];
    let mut out = HashSet::new();
    let mut add = |text: &str| for_each_term(&blank_cues(text), |t| {
        out.insert(light_stem(t));
    });
    add(&store.source_index_title(&c.source).unwrap_or_default());
    for h in &c.heading_path {
        add(h);
    }
    out
}

/// V2(d)'s passage of a sentence: `embed_text_for(title, heading path, sentence cut to 48
/// tokens)`, as chunks and bridge keys are formatted.
pub fn sentence_passage(store: &KnowledgeStore, row: usize, s: &SentInfo) -> String {
    let c = &store.chunks()[row];
    let sent = c.text.get(s.start..s.start + s.len).unwrap_or("");
    embed_text_for(&store.source_index_title(&c.source).unwrap_or_default(), &c.heading_path, &cut_tokens(sent, SENT_TOKENS))
}

/// The conflicting value type of a sentence pair (new `s`, old `t`), if they conflict in
/// exactly one value slot (§5.3, item 3; A3 readings 1–2; A4).
pub fn pair_conflict(idx: &ConceptIndex, s: &SentInfo, t: &SentInfo) -> Option<(VType, Option<String>)> {
    let shared: Vec<u32> = s.concepts.iter().copied().filter(|c| t.concepts.binary_search(c).is_ok()).collect();
    let names = |x: &SentInfo| -> Vec<u32> { x.names.iter().copied().filter(|c| !shared.contains(c)).collect() };
    let (ns, nt) = (names(s), names(t));
    let count = |x: &SentInfo, n: &Vec<u32>| x.values.len() + n.len();
    let (cs, ct) = (count(s, &ns), count(t, &nt));
    if !(MIN_VALUES..=MAX_VALUES).contains(&cs) || !(MIN_VALUES..=MAX_VALUES).contains(&ct) {
        return None;
    }
    let frame = |x: &SentInfo, n: &Vec<u32>| -> HashSet<String> {
        let mut f = x.base_frame.clone();
        for &c in n {
            for w in terms(&idx.concept(c).norm) {
                f.remove(&w);
            }
        }
        for &c in &shared {
            f.insert(idx.concept(c).norm.clone());
        }
        f
    };
    let (fs, ft) = (frame(s, &ns), frame(t, &nt));
    let inter = fs.intersection(&ft).count();
    let union = fs.len() + ft.len() - inter;
    if union == 0 || inter < FRAME_SHARED || (inter as f32 / union as f32) < FRAME_JACCARD {
        return None;
    }
    if s.id_numbers != t.id_numbers {
        return None;
    }
    let by_type = |x: &SentInfo, n: &Vec<u32>| -> BTreeMap<VType, BTreeSet<String>> {
        let mut m: BTreeMap<VType, BTreeSet<String>> = BTreeMap::new();
        for v in &x.values {
            m.entry(v.vtype).or_default().insert(v.norm.clone());
        }
        for &c in n {
            m.entry(VType::Name).or_default().insert(idx.concept(c).norm.clone());
        }
        m
    };
    let (ms, mt) = (by_type(s, &ns), by_type(t, &nt));
    let types: BTreeSet<VType> = ms.keys().chain(mt.keys()).copied().collect();
    let differing: Vec<VType> = types.into_iter().filter(|ty| ms.get(ty) != mt.get(ty)).collect();
    if differing.len() != 1 {
        return None;
    }
    let ty = differing[0];
    let (a, b) = (ms.get(&ty)?, mt.get(&ty)?);
    if a.is_disjoint(b) {
        Some((ty, shared.first().map(|&c| idx.concept(c).norm.clone())))
    } else {
        None
    }
}

/// Detector v2's conflict test (§20.3, V2(a)–(c); (d), the cosine, runs in batches after it):
/// identifier numbers equal; among the value types both sentences fill (the pair's name values
/// included, A4.11), exactly one differs and its two sets are disjoint; and the two sentences
/// share a subject term (or a concept). `hs` and `ht` are the chunks' [`header_subject`] sets.
/// Returns the differing type and the record's concept.
pub fn pair_conflict_v2(
    idx: &ConceptIndex,
    s: &SentInfo,
    t: &SentInfo,
    hs: &HashSet<String>,
    ht: &HashSet<String>,
) -> Option<(VType, Option<String>)> {
    let shared: Vec<u32> = s.concepts.iter().copied().filter(|c| t.concepts.binary_search(c).is_ok()).collect();
    let names = |x: &SentInfo| -> Vec<u32> { x.names.iter().copied().filter(|c| !shared.contains(c)).collect() };
    let (ns, nt) = (names(s), names(t));
    let count = |x: &SentInfo, n: &Vec<u32>| x.values.len() + n.len();
    let (cs, ct) = (count(s, &ns), count(t, &nt));
    if !(MIN_VALUES..=MAX_VALUES).contains(&cs) || !(MIN_VALUES..=MAX_VALUES).contains(&ct) {
        return None;
    }
    // (a) identifier numbers name the subject: equal on both sides.
    if s.id_numbers != t.id_numbers {
        return None;
    }
    // (b) one filled slot differs: types only one sentence fills are ignored.
    let by_type = |x: &SentInfo, n: &Vec<u32>| -> BTreeMap<VType, BTreeSet<String>> {
        let mut m: BTreeMap<VType, BTreeSet<String>> = BTreeMap::new();
        for v in &x.values {
            m.entry(v.vtype).or_default().insert(v.norm.clone());
        }
        for &c in n {
            m.entry(VType::Name).or_default().insert(idx.concept(c).norm.clone());
        }
        m
    };
    let (ms, mt) = (by_type(s, &ns), by_type(t, &nt));
    let differing: Vec<VType> = ms.iter().filter(|(ty, a)| mt.get(*ty).is_some_and(|b| b != *a)).map(|(ty, _)| *ty).collect();
    if differing.len() != 1 {
        return None;
    }
    let ty = differing[0];
    if !ms[&ty].is_disjoint(&mt[&ty]) {
        return None;
    }
    // (c) a shared subject term: title, heading path and sentence terms outside values (name
    // values included) and cues, light-stemmed, plus the pair's shared concepts.
    if shared.is_empty() {
        let subject = |x: &SentInfo, n: &Vec<u32>, h: &HashSet<String>| -> HashSet<String> {
            let name_terms: HashSet<String> = n.iter().flat_map(|&c| terms(&idx.concept(c).norm)).collect();
            let mut out = h.clone();
            out.extend(x.sent_terms.iter().filter(|w| !name_terms.contains(*w)).map(|w| light_stem(w)));
            out
        };
        if subject(s, &ns, hs).is_disjoint(&subject(t, &nt, ht)) {
            return None;
        }
    }
    Some((ty, shared.first().map(|&c| idx.concept(c).norm.clone())))
}

/// What [`pair_conflict_v2`] reads of one sentence, computed once per sentence instead of once
/// per sentence pair: its (non-name) values by type, and its subject terms for a pair that shares
/// no concept (then every name of the sentence is a name value, so they depend on the sentence
/// alone).
pub struct PairPre {
    vals: BTreeMap<VType, BTreeSet<String>>,
    subject_unshared: HashSet<String>,
}

impl PairPre {
    pub fn of(idx: &ConceptIndex, x: &SentInfo, header: &HashSet<String>) -> PairPre {
        let mut vals: BTreeMap<VType, BTreeSet<String>> = BTreeMap::new();
        for v in &x.values {
            vals.entry(v.vtype).or_default().insert(v.norm.clone());
        }
        let name_terms: HashSet<String> = x.names.iter().flat_map(|&c| terms(&idx.concept(c).norm)).collect();
        let mut subject_unshared = header.clone();
        subject_unshared.extend(x.sent_terms.iter().filter(|w| !name_terms.contains(*w)).map(|w| light_stem(w)));
        PairPre { vals, subject_unshared }
    }
}

/// [`pair_conflict_v2`] with each sentence's [`PairPre`]: the same result for every pair (the
/// tests check it pair by pair), without rebuilding the per-sentence sets for every pair.
pub fn pair_conflict_v2_pre(
    idx: &ConceptIndex,
    s: &SentInfo,
    t: &SentInfo,
    ps: &PairPre,
    pt: &PairPre,
) -> Option<(VType, Option<String>)> {
    // (a) first: the conditions are a conjunction, so their order doesn't change the result.
    if s.id_numbers != t.id_numbers {
        return None;
    }
    let shared: Vec<u32> = s.concepts.iter().copied().filter(|c| t.concepts.binary_search(c).is_ok()).collect();
    let ns: Vec<u32> = s.names.iter().copied().filter(|c| !shared.contains(c)).collect();
    let nt: Vec<u32> = t.names.iter().copied().filter(|c| !shared.contains(c)).collect();
    let (cs, ct) = (s.values.len() + ns.len(), t.values.len() + nt.len());
    if !(MIN_VALUES..=MAX_VALUES).contains(&cs) || !(MIN_VALUES..=MAX_VALUES).contains(&ct) {
        return None;
    }
    // (b) exactly one of the types both fill differs, and its two sets are disjoint. Values
    // never have type Name; names are the pair's name values (concepts are unique by norm, so
    // comparing concept ids compares their norms).
    let mut differing: Option<VType> = None;
    let mut n_diff = 0;
    for (ty, a) in &ps.vals {
        if let Some(b) = pt.vals.get(ty) {
            if a != b {
                n_diff += 1;
                differing = Some(*ty);
            }
        }
    }
    if !ns.is_empty() && !nt.is_empty() && ns != nt {
        n_diff += 1;
        differing = Some(VType::Name);
    }
    if n_diff != 1 {
        return None;
    }
    let ty = differing?;
    let disjoint = if ty == VType::Name { ns.iter().all(|c| !nt.contains(c)) } else { ps.vals[&ty].is_disjoint(&pt.vals[&ty]) };
    if !disjoint {
        return None;
    }
    // (c) a shared subject term, or a shared concept.
    if shared.is_empty() && ps.subject_unshared.is_disjoint(&pt.subject_unshared) {
        return None;
    }
    Some((ty, shared.first().map(|&c| idx.concept(c).norm.clone())))
}

/// The first correction cue in `text` (case-insensitive, word-bounded, whitespace collapsed).
pub fn find_cue(text: &str) -> Option<&'static str> {
    let hay = collapse_ws(text).to_lowercase();
    CUES.iter().copied().find(|c| contains_word(&hay, c))
}

/// Check `new_row` against `old_row` (A3 reading 3: every value sentence of the new chunk
/// against every value sentence of the old one; the first conflicting pair in sentence order).
pub fn check_pair(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    sents: &mut HashMap<usize, Vec<SentInfo>>,
    new_row: usize,
    old_row: usize,
    equal_time: bool,
    origin: Origin,
) -> Option<Record> {
    let sn = sents.entry(new_row).or_insert_with(|| chunk_sentences(store, idx, new_row)).clone();
    let so = sents.entry(old_row).or_insert_with(|| chunk_sentences(store, idx, old_row)).clone();
    for s in &sn {
        for t in &so {
            if let Some((vtype, concept)) = pair_conflict(idx, s, t) {
                let chunks = store.chunks();
                let new_c = &chunks[new_row];
                let cue = find_cue(&new_c.text);
                let status = if cue.is_some() && !equal_time { Status::Confirmed } else { Status::Suspect };
                let learned = store.source(&new_c.source).map(|r| r.learned_at).unwrap_or(new_c.meta.learned_at);
                return Some(Record {
                    old: chunks[old_row].id,
                    new: new_c.id,
                    concept,
                    old_span: (t.start as u32, t.len as u32),
                    new_span: (s.start as u32, s.len as u32),
                    vtype,
                    cue: cue.map(str::to_string),
                    status,
                    origin,
                    new_learned_at: learned,
                    detector: 1,
                    cosine: None,
                    cue_pos: None,
                    slots: vec![],
                    new_write: 0,
                });
            }
        }
    }
    None
}

fn source_learned_at(store: &KnowledgeStore, row: usize) -> u64 {
    let c = &store.chunks()[row];
    store.source(&c.source).map(|r| r.learned_at).unwrap_or(c.meta.learned_at)
}

/// Rows with any occurrence of each concept (for the candidate routes).
pub fn concept_rows(idx: &ConceptIndex) -> Vec<Vec<u32>> {
    let mut v: Vec<Vec<u32>> = vec![vec![]; idx.concepts.len()];
    for (row, occ) in idx.occ.iter().enumerate() {
        for o in occ {
            let l = &mut v[o.concept as usize];
            if l.last() != Some(&(row as u32)) {
                l.push(row as u32);
            }
        }
    }
    v
}

/// The online check (§5.3, §18.3) for `new_rows`: candidates are chunks of strictly older
/// sources that share a non-STOP, non-HUB concept with one of the new chunk's value sentences,
/// or are among `plain_hits(row)` (its top 10 plain hits for its own text). One record per
/// (new, old) pair, ordered by (new id, old id). `check` picks the detector; its value sentences
/// also feed the concept route.
pub fn online_check(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    new_rows: &[usize],
    plain_hits: &mut dyn FnMut(usize) -> Vec<u64>,
    check: Check,
) -> Result<Vec<Record>, EmbedError> {
    let det = check.detector();
    let rows_of = concept_rows(idx);
    let mut sents: HashMap<usize, Vec<SentInfo>> = HashMap::new();
    let mut pairs: Vec<(usize, usize, bool)> = vec![];
    let mut order: Vec<usize> = new_rows.to_vec();
    order.sort_by_key(|&r| store.chunks()[r].id);
    for &nr in &order {
        let mine = sents.entry(nr).or_insert_with(|| chunk_sentences_for(store, idx, nr, det)).clone();
        if mine.is_empty() {
            continue;
        }
        let t_new = source_learned_at(store, nr);
        let mut cands: BTreeSet<u64> = BTreeSet::new();
        for s in &mine {
            for &c in &s.concepts {
                let k = idx.concept(c);
                if k.stop || k.hub {
                    continue;
                }
                for &r in &rows_of[c as usize] {
                    cands.insert(store.chunks()[r as usize].id);
                }
            }
        }
        cands.extend(plain_hits(nr));
        for id in cands {
            let Some(or) = store.row_of(id) else { continue };
            if store.chunks()[or].source == store.chunks()[nr].source || source_learned_at(store, or) >= t_new {
                continue;
            }
            pairs.push((nr, or, false));
        }
    }
    check_pairs(store, idx, &mut sents, &pairs, Origin::Online, check).map(|(r, _)| r)
}

/// D9 through the concept route (§18.4, §7.7): chunk pairs of different sources that share a
/// non-HUB concept with stored cosine ≥ 0.75. The newer source's chunk is `new`; equal
/// `learned_at` gives `Suspect` (oriented by chunk id). Pairs already in `known` are skipped.
/// Returns the records and the number of sentence passages embedded (detector v2).
pub fn dream_pass(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    known: &HashSet<(u64, u64)>,
    check: Check,
) -> Result<(Vec<Record>, usize), EmbedError> {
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
        let cos = dot(store.embedding_row(a), store.embedding_row(b));
        if cos < DREAM_COS {
            continue;
        }
        let (ta, tb) = (source_learned_at(store, a), source_learned_at(store, b));
        let (new, old) = if ta > tb || (ta == tb && chunks[a].id > chunks[b].id) { (a, b) } else { (b, a) };
        if known.contains(&(chunks[old].id, chunks[new].id)) {
            continue;
        }
        pairs.push((new, old, ta == tb));
    }
    let mut sents: HashMap<usize, Vec<SentInfo>> = HashMap::new();
    let (mut out, embedded) = check_pairs(store, idx, &mut sents, &pairs, Origin::Dream, check)?;
    out.sort_by_key(|r| (r.new, r.old));
    Ok((out, embedded))
}

/// Check `(new row, old row, equal learned_at)` pairs in order; at most one record per pair.
/// Returns the records (in pair order) and the number of sentence passages embedded.
fn check_pairs(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    sents: &mut HashMap<usize, Vec<SentInfo>>,
    pairs: &[(usize, usize, bool)],
    origin: Origin,
    check: Check,
) -> Result<(Vec<Record>, usize), EmbedError> {
    match check {
        Check::V1 => Ok((pairs.iter().filter_map(|&(n, o, eq)| check_pair(store, idx, sents, n, o, eq, origin)).collect(), 0)),
        Check::V2(embedder) => check_pairs_v2(store, idx, sents, pairs, origin, embedder),
    }
}

/// Detector v2 over `pairs`: (a)–(c) for every sentence pair, then the cosines (d) of the
/// sentence passages those pairs need, embedded once each, in first-use order, in batches of 32;
/// a chunk pair's record comes from its first sentence pair (in sentence order) with cos ≥ τ.
fn check_pairs_v2(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    sents: &mut HashMap<usize, Vec<SentInfo>>,
    pairs: &[(usize, usize, bool)],
    origin: Origin,
    embedder: &dyn Embedder,
) -> Result<(Vec<Record>, usize), EmbedError> {
    struct Cand {
        si: usize,
        ti: usize,
        vtype: VType,
        concept: Option<String>,
    }
    // Per row, the sentences and what V2(a)–(c) read of each (computed once per row).
    let mut pre: HashMap<usize, Vec<PairPre>> = HashMap::new();
    let mut per_pair: Vec<Vec<Cand>> = Vec::with_capacity(pairs.len());
    for &(n, o, _) in pairs {
        for r in [n, o] {
            if let std::collections::hash_map::Entry::Vacant(slot) = pre.entry(r) {
                let ss = sents.entry(r).or_insert_with(|| chunk_sentences_for(store, idx, r, Detector::V2));
                let h = header_subject(store, r);
                slot.insert(ss.iter().map(|x| PairPre::of(idx, x, &h)).collect());
            }
        }
        let (sn, so) = (&sents[&n], &sents[&o]);
        let (pn, po) = (&pre[&n], &pre[&o]);
        let mut cands = vec![];
        for (si, s) in sn.iter().enumerate() {
            for (ti, t) in so.iter().enumerate() {
                if let Some((vtype, concept)) = pair_conflict_v2_pre(idx, s, t, &pn[si], &po[ti]) {
                    cands.push(Cand { si, ti, vtype, concept });
                }
            }
        }
        per_pair.push(cands);
    }
    // (d): the passages the candidates need, each embedded once.
    let mut need: Vec<(usize, usize)> = vec![];
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for (&(n, o, _), cands) in pairs.iter().zip(&per_pair) {
        for c in cands {
            for key in [(n, c.si), (o, c.ti)] {
                if seen.insert(key) {
                    need.push(key);
                }
            }
        }
    }
    // The batches are the registered ones (first-use order, 32 at a time); several run at once.
    // A passage's vector doesn't depend on its batch or on what else runs (bit for bit), so the
    // cosines are the same as one batch after another.
    let mut vecs: HashMap<(usize, usize), Vec<f32>> = HashMap::with_capacity(need.len());
    let sents_ref: &HashMap<usize, Vec<SentInfo>> = sents;
    let batches: Vec<&[(usize, usize)]> = need.chunks(SENT_BATCH).collect();
    let embedded: Vec<Result<Vec<Vec<f32>>, EmbedError>> = embed_pool().install(|| {
        use rayon::prelude::*;
        batches
            .par_iter()
            .map(|batch| {
                let texts: Vec<String> = batch.iter().map(|&(r, i)| sentence_passage(store, r, &sents_ref[&r][i])).collect();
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
        for (&key, mut v) in batch.iter().zip(vs) {
            l2_normalize(&mut v);
            vecs.insert(key, v);
        }
    }
    let chunks = store.chunks();
    let mut out = vec![];
    for (&(n, o, equal_time), cands) in pairs.iter().zip(&per_pair) {
        for c in cands {
            let (a, b) = (&vecs[&(n, c.si)], &vecs[&(o, c.ti)]);
            if a.len() != b.len() {
                return Err(EmbedError::Failed("sentence vectors of different dimensions".into()));
            }
            let cos = dot(a, b);
            if cos < TAU {
                continue;
            }
            let (s, t) = (&sents[&n][c.si], &sents[&o][c.ti]);
            let new_c = &chunks[n];
            // V3: a cue in the conflicting sentence, the title or the heading path.
            let s_text = new_c.text.get(s.start..s.start + s.len).unwrap_or("");
            let title = store.source_index_title(&new_c.source).unwrap_or_default();
            let (cue, cue_pos) = if let Some(q) = find_cue(s_text) {
                (Some(q), Some(CuePos::Sentence))
            } else if let Some(q) = find_cue(&title) {
                (Some(q), Some(CuePos::Title))
            } else if let Some(q) = new_c.heading_path.iter().find_map(|h| find_cue(h)) {
                (Some(q), Some(CuePos::Heading))
            } else if let Some(q) = find_cue(&new_c.text) {
                (Some(q), Some(CuePos::Chunk))
            } else {
                (None, None)
            };
            let local = matches!(cue_pos, Some(CuePos::Sentence | CuePos::Title | CuePos::Heading));
            let status = if local && !equal_time { Status::Confirmed } else { Status::Suspect };
            out.push(Record {
                old: chunks[o].id,
                new: new_c.id,
                concept: c.concept.clone(),
                old_span: (t.start as u32, t.len as u32),
                new_span: (s.start as u32, s.len as u32),
                vtype: c.vtype,
                cue: cue.map(str::to_string),
                status,
                origin,
                new_learned_at: source_learned_at(store, n),
                detector: 2,
                cosine: Some(cos),
                cue_pos,
                slots: vec![],
                new_write: 0,
            });
            break;
        }
    }
    Ok((out, need.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(s: &str) -> Vec<(VType, String)> {
        sentence_values(s).0.into_iter().map(|v| (v.vtype, v.norm)).collect()
    }

    #[test]
    fn value_types_in_order() {
        assert_eq!(vals("The gateway listens on port 8443."), vec![(VType::Port, "8443".into())]);
        assert_eq!(vals("The gateway port changed to 9443."), vec![(VType::Port, "9443".into())]);
        assert_eq!(vals("It serves 8443/tcp."), vec![(VType::Port, "8443".into())]);
        assert_eq!(
            vals("Version 2.2 was released on 17 June."),
            vec![(VType::Version, "2.2".into()), (VType::Date, "17 june".into())]
        );
        assert_eq!(vals("We ship v2.3 on June 22, 2026."), vec![(VType::Version, "2.3".into()), (VType::Date, "22 june 2026".into())]);
        assert_eq!(vals("Doors open at 16:00 or 9 am."), vec![(VType::Time, "16:00".into()), (VType::Time, "9 am".into())]);
        assert_eq!(vals("The fee is £40 or 300 EUR."), vec![(VType::Money, "£40".into()), (VType::Money, "300 eur".into())]);
        assert_eq!(vals("Lead time is eight weeks."), vec![(VType::Duration, "8 week".into())]);
        assert_eq!(vals("The pack holds 12 kg at 40% charge."), vec![(VType::NumberWithUnit, "12 kg".into()), (VType::NumberWithUnit, "40%".into())]);
        assert_eq!(vals("We need twelve chairs."), vec![(VType::NumberWord, "12".into())]);
        assert_eq!(vals("Ticket KST-409 is open."), vec![(VType::Identifier, "kst-409".into())]);
        let (_, ids) = sentence_values("Platform 4 is closed and Gate 12 is open.");
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), vec!["12".to_string(), "4".to_string()]);
    }

    #[test]
    fn cues() {
        assert_eq!(find_cue("The admin console is now on 7643."), Some("is now"));
        assert_eq!(find_cue("CHANGE\nNOTICE: the console moved."), Some("change notice"));
        assert_eq!(find_cue("Nowhere to be found."), None);
    }

    fn vals2(s: &str) -> Vec<(VType, String)> {
        sentence_values_v2(s).0.into_iter().map(|v| (v.vtype, v.norm)).collect()
    }

    #[test]
    fn v2_adds_weekdays_and_bare_numbers_and_v1_does_not() {
        assert_eq!(vals2("The choir now rehearses on Thursday."), vec![(VType::Weekday, "thursday".into())]);
        assert_eq!(vals2("Bins go out on Mondays and FRIDAYS."), vec![(VType::Weekday, "monday".into()), (VType::Weekday, "friday".into())]);
        assert_eq!(vals2("The locker code is now 9052."), vec![(VType::Number, "9052".into())]);
        assert_eq!(vals2("The survey ran in 2027 with 3.5 staff."), vec![(VType::Number, "2027".into()), (VType::Number, "3.5".into())]);
        // A3's scanner is unchanged: neither is a value there.
        assert!(sentence_values("The choir now rehearses on Thursday.").0.is_empty());
        assert!(sentence_values("The locker code is now 9052.").0.is_empty());
        // Earlier types still win, in V1's order.
        assert_eq!(vals2("Doors open at 16:00 on Friday 3 May."), vec![(VType::Time, "16:00".into()), (VType::Weekday, "friday".into()), (VType::Date, "3 may".into())]);
        assert_eq!(vals2("The gateway listens on port 8443."), vec![(VType::Port, "8443".into())]);
        assert_eq!(vals2("Lead time is eight weeks."), vec![(VType::Duration, "8 week".into())]);
        assert_eq!(vals2("Ticket KST-409 is open."), vec![(VType::Identifier, "kst-409".into())]);
    }

    #[test]
    fn v2_identifier_number_positions_stay_identifier_numbers() {
        let (v, ids) = sentence_values_v2("Platform 4 departures leave at 08:15.");
        assert_eq!(v.iter().map(|x| (x.vtype, x.norm.clone())).collect::<Vec<_>>(), vec![(VType::Time, "08:15".into())]);
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), vec!["4".to_string()]);
        let (v, ids) = sentence_values_v2("The meeting moved to Room 12 and seats 40.");
        assert_eq!(v.iter().map(|x| (x.vtype, x.norm.clone())).collect::<Vec<_>>(), vec![(VType::Number, "40".into())]);
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), vec!["12".to_string()]);
        // The sentence's first word is not a capitalised word before an identifier number.
        assert_eq!(vals2("Seven 12 apples."), vec![(VType::NumberWord, "7".into()), (VType::Number, "12".into())]);
    }

    #[test]
    fn v2_thousands_separators_are_one_number() {
        assert_eq!(vals2("The list price is £2,480 per crate."), vec![(VType::Money, "£2480".into())]);
        assert_eq!(vals2("A crate now costs £1,320.50 delivered."), vec![(VType::Money, "£1320.50".into())]);
        assert_eq!(vals2("The archive holds 17,455 letters."), vec![(VType::Number, "17455".into())]);
        assert_eq!(vals2("It weighs 1,500 kg and lasts 1,000,000 hours."), vec![(VType::NumberWithUnit, "1500 kg".into()), (VType::Duration, "1000000 hour".into())]);
        // Not thousands groups: a 2-digit later group, a 4-digit first group, a space after the comma.
        assert_eq!(vals2("Pick 1,22 or 1234,567 or 7, 300."), vec![
            (VType::Number, "1".into()), (VType::Number, "22".into()), (VType::Number, "1234".into()), (VType::Number, "567".into()),
            (VType::Number, "7".into()), (VType::Number, "300".into()),
        ]);
        // A3's scanner still splits at the comma (R3's reading).
        assert_eq!(sentence_values("The list price is £2,480 per crate.").0[0].norm, "£2");
    }

    #[test]
    fn v2_date_ranges_are_one_date() {
        assert_eq!(vals2("The offsite runs 9 to 11 February."), vec![(VType::Date, "9-11 february".into())]);
        assert_eq!(vals2("The offsite runs 16\u{2013}18 February 2027."), vec![(VType::Date, "16-18 february 2027".into())]);
        assert_eq!(vals2("The offsite runs 16-18 February."), vec![(VType::Date, "16-18 february".into())]);
        assert_eq!(vals2("The offsite runs 16 - 18 Feb 2027."), vec![(VType::Date, "16-18 february 2027".into())]);
        assert_eq!(vals2("The fair runs 28 February to 2 March 2027."), vec![(VType::Date, "28 february-2 march 2027".into())]);
        // A single date, and a "to" between numbers that isn't a date range.
        assert_eq!(vals2("The fair opens on 28 February."), vec![(VType::Date, "28 february".into())]);
        assert_eq!(vals2("Teams grew from 9 to 11 people by 3 March."), vec![(VType::Number, "9".into()), (VType::Number, "11".into()), (VType::Date, "3 march".into())]);
        // A3's scanner reads only the last day of a range.
        assert_eq!(sentence_values("The offsite runs 9 to 11 February.").0.iter().map(|v| v.norm.clone()).collect::<Vec<_>>(), vec!["11 february".to_string()]);
    }

    #[test]
    fn cue_spans_are_word_bounded_and_cover_every_cue() {
        let t = "The console is now on 7643; it no longer clashes, nowhere else.";
        let spans: Vec<&str> = cue_spans(t).into_iter().map(|(a, b)| &t[a..b]).collect();
        assert_eq!(spans, vec!["is now", "no longer"]);
        let t = "CHANGE\n  NOTICE: Rescheduled to Friday";
        let spans: Vec<&str> = cue_spans(t).into_iter().map(|(a, b)| &t[a..b]).collect();
        assert_eq!(spans, vec!["CHANGE\n  NOTICE", "Rescheduled"]);
        let b = blank_cues("Prices are now revised upwards.");
        assert_eq!(b.len(), "Prices are now revised upwards.".len());
        assert_eq!(term_set(&b), term_set("Prices upwards"));
    }

    #[test]
    fn the_light_stemmer_is_the_split_validators() {
        for (w, s) in [("listens", "listen"), ("running", "runn"), ("refreshed", "refresh"), ("boxes", "box"), ("uses", "use"), ("bus", "bus"), ("ring", "ring"), ("costs", "cost"), ("fares", "far")] {
            assert_eq!(light_stem(w), s, "{w}");
        }
    }
}
