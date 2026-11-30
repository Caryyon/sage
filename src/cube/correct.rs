//! Corrections win (CORR): the online supersession check of §5.3 with A3's frozen parameters and
//! readings (§18.3), and the dream's store-wide pass through its concept route (D9, §7.7).
//!
//! A record says that a newer chunk conflicts with an older one in exactly one value slot.
//! `Confirmed` (the newer chunk carries a correction cue) reorders hits in the arms with
//! corrections on; `Suspect` is reported and never ranks.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::concepts::{ConceptIndex, Kind, HEADER};
use super::text::{classify, collapse_ws, contains_word, sentences_with_offsets, term_set, terms, token_spans, Tc};
use crate::knowledge::lexical::is_stopword;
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

fn month(t: &str) -> Option<&'static str> {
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

/// The value tokens of a sentence, in order (§18.3, reading 1, with A4's readings), and its
/// identifier numbers (reading 2). Names are added per sentence pair.
pub fn sentence_values(s: &str) -> (Vec<Value>, BTreeSet<String>) {
    let spans = token_spans(s);
    let toks: Vec<&str> = spans.iter().map(|&(a, b)| &s[a..b]).collect();
    let low: Vec<String> = toks.iter().map(|t| t.to_lowercase()).collect();
    let n = toks.len();
    let gap = |i: usize| -> &str { if i == 0 { "" } else { &s[spans[i - 1].1..spans[i].0] } };
    let ws_gap = |i: usize| gap(i).trim().is_empty();
    let char_before = |i: usize| s[..spans[i].0].chars().next_back();
    let char_after = |i: usize| s[spans[i].1..].chars().next();
    let first_letter = toks.iter().position(|t| t.chars().any(|c| c.is_alphabetic()));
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
            if numeric(toks[j]) {
                return false;
            }
        }
        false
    };
    let mut i = 0;
    while i < n {
        if used[i] {
            i += 1;
            continue;
        }
        let t = toks[i];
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
        // date: ISO, d/m/yyyy, day month [year], month day [year]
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
        let year = |j: usize| j < n && toks[j].len() == 4 && is_digits(toks[j]) && date_gap(j);
        if let Some(d) = day(t) {
            if i + 1 < n && date_gap(i + 1) {
                if let Some(m) = month(toks[i + 1]) {
                    let (end, y) = if year(i + 2) { (i + 2, format!(" {}", toks[i + 2])) } else { (i + 1, String::new()) };
                    push(&mut out, &mut used, VType::Date, format!("{d} {m}{y}"), i, end);
                    i = end + 1;
                    continue;
                }
            }
        }
        if let Some(m) = month(t) {
            if i + 1 < n && date_gap(i + 1) {
                if let Some(d) = day(toks[i + 1]) {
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
            if i > 0 && !used[i - 1] && currency_code(toks[i - 1]) && ws_gap(i) {
                push(&mut out, &mut used, VType::Money, format!("{} {t}", low[i - 1]), i - 1, i);
                i += 1;
                continue;
            }
            if i + 1 < n && ws_gap(i + 1) && (currency_code(toks[i + 1]) || money_word(toks[i + 1]).is_some()) {
                let unit = money_word(toks[i + 1]).map(str::to_string).unwrap_or_else(|| low[i + 1].clone());
                push(&mut out, &mut used, VType::Money, format!("{t} {unit}"), i, i + 1);
                i += 2;
                continue;
            }
        }
        // duration
        let num_val = if is_number(t) { Some(t.to_string()) } else { number_word(t).map(|v| v.to_string()) };
        if let Some(v) = &num_val {
            if i + 1 < n && ws_gap(i + 1) {
                if let Some(u) = duration_unit(toks[i + 1]) {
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
                let u = toks[i + 1];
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
        // identifier
        if classify(t) == Tc::Identifier {
            push(&mut out, &mut used, VType::Identifier, l.clone(), i, i);
            i += 1;
            continue;
        }
        i += 1;
    }
    // Identifier numbers: an all-digit token that is no value, directly after version, batch,
    // step, room, route, chapter, platform or firmware, or after a non-initial capitalised word.
    let mut ids = BTreeSet::new();
    for i in 1..n {
        if used[i] || !is_digits(toks[i]) || !ws_gap(i) {
            continue;
        }
        let prev = &low[i - 1];
        let keyword = ["version", "batch", "step", "room", "route", "chapter", "platform", "firmware"].contains(&prev.as_str());
        let cap = classify(toks[i - 1]) == Tc::Cap && Some(i - 1) != first_letter;
        if keyword || cap {
            ids.insert(toks[i].to_string());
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
}

/// The sentences of `row` that could be value sentences (at least one value or name).
pub fn chunk_sentences(store: &KnowledgeStore, idx: &ConceptIndex, row: usize) -> Vec<SentInfo> {
    let c = &store.chunks()[row];
    let mut heading_terms = HashSet::new();
    for h in &c.heading_path {
        heading_terms.extend(term_set(h));
    }
    let mut out = vec![];
    for (si, (start, s)) in sentences_with_offsets(&c.text).into_iter().enumerate() {
        let (values, id_numbers) = sentence_values(s);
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
        let mut base_frame = term_set(&blanked);
        base_frame.extend(heading_terms.iter().cloned());
        out.push(SentInfo { start, len: s.len(), values, id_numbers, concepts, names, base_frame });
    }
    out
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
/// (new, old) pair, ordered by (new id, old id).
pub fn online_check(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    new_rows: &[usize],
    plain_hits: &mut dyn FnMut(usize) -> Vec<u64>,
) -> Vec<Record> {
    let rows_of = concept_rows(idx);
    let mut sents: HashMap<usize, Vec<SentInfo>> = HashMap::new();
    let mut out = vec![];
    let mut order: Vec<usize> = new_rows.to_vec();
    order.sort_by_key(|&r| store.chunks()[r].id);
    for &nr in &order {
        let mine = sents.entry(nr).or_insert_with(|| chunk_sentences(store, idx, nr)).clone();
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
            if let Some(r) = check_pair(store, idx, &mut sents, nr, or, false, Origin::Online) {
                out.push(r);
            }
        }
    }
    out
}

/// D9 through the concept route (§18.4, §7.7): chunk pairs of different sources that share a
/// non-HUB concept with stored cosine ≥ 0.75. The newer source's chunk is `new`; equal
/// `learned_at` gives `Suspect` (oriented by chunk id). Pairs already in `known` are skipped.
pub fn dream_pass(store: &KnowledgeStore, idx: &ConceptIndex, known: &HashSet<(u64, u64)>) -> Vec<Record> {
    let rows_of = concept_rows(idx);
    let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (c, rows) in rows_of.iter().enumerate() {
        if idx.concepts[c].hub {
            continue;
        }
        for (i, &a) in rows.iter().enumerate() {
            for &b in &rows[i + 1..] {
                pairs.insert((a as usize, b as usize));
            }
        }
    }
    let chunks = store.chunks();
    let mut sents: HashMap<usize, Vec<SentInfo>> = HashMap::new();
    let mut out = vec![];
    for (a, b) in pairs {
        if chunks[a].source == chunks[b].source {
            continue;
        }
        let cos = crate::knowledge::vecmath::dot(store.embedding_row(a), store.embedding_row(b));
        if cos < DREAM_COS {
            continue;
        }
        let (ta, tb) = (source_learned_at(store, a), source_learned_at(store, b));
        let (new, old) = if ta > tb || (ta == tb && chunks[a].id > chunks[b].id) { (a, b) } else { (b, a) };
        if known.contains(&(chunks[old].id, chunks[new].id)) {
            continue;
        }
        if let Some(r) = check_pair(store, idx, &mut sents, new, old, ta == tb, Origin::Dream) {
            out.push(r);
        }
    }
    out.sort_by_key(|r| (r.new, r.old));
    out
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
}
