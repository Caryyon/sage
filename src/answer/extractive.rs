//! Extractive answers: no LLM, just the sentence from the retrieved passages that best
//! answers the question, cited.
//!
//! Each sentence of each hit is scored by
//! `coverage × attribute × answer_type × length × rank × relevance`:
//! - **coverage**: weighted share of the question's content terms (stopwords removed,
//!   light stemming) found in the sentence; a term found only in the hit's title or
//!   heading path earns `heading_credit`. Specific terms (with digits, or capitalised in
//!   the question) weigh more, terms that occur in fewer candidate sentences weigh a
//!   little more, and terms that occur nowhere in the passages (not even in a heading) weigh
//!   `absent_term_weight` times more: when the thing asked about ("phone number") isn't in
//!   the passages at all, every sentence's coverage drops and SAGE abstains. The noun that
//!   names a time or quantity answer right after the wh-word ("What *time* ...", "Which
//!   *port* ...") counts as covered by a sentence that has such an answer, since answers
//!   rarely repeat it ("It starts at 02:15"). On the dev split this raised extractive answer
//!   accuracy from 0.581 to 0.629 with near-miss abstention unchanged (0.7); a grid over the
//!   numeric parameters below found nothing that held up under 5-fold CV, so they keep their
//!   defaults (eval/results/tuning-v0.7.md).
//! - **attribute**: a sentence that matches none of the question's ordinary terms (only
//!   names/numbers) mentions the right entity but not what was asked about it
//!   ("When was Kestrel founded?" vs "Maria leads Kestrel."): `× no_attribute_factor`.
//! - **answer type**: "who" wants a capitalised name, "when" a date/year/time, "how
//!   many/much/long" a number, "where" a capitalised place or a location phrase. A
//!   sentence that has one is boosted, one that lacks it is marked down.
//! - **length**: very long sentences are marked down (they cover terms by sheer size).
//! - **rank / relevance**: the retriever's order and per-hit relevance.
//!
//! The best sentence (plus the next one if it plainly continues it) is the answer. Below
//! [`ExtractiveParams::floor`] SAGE abstains instead.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::knowledge::{Confidence, Hit};

/// Scoring constants for extractive answers. Exposed so integration can tune them on the
/// **dev** eval split (never the sealed test split).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtractiveParams {
    /// Abstain when the best sentence scores below this.
    pub floor: f32,
    /// Credit (0–1) for a query term found in the hit's title/heading path but not in the
    /// sentence itself.
    pub heading_credit: f32,
    /// Score multiplier `1 + answer_type_bonus` for a sentence with the kind of answer the
    /// question asks for.
    pub answer_type_bonus: f32,
    /// Score multiplier `1 - answer_type_penalty` for a sentence without it.
    pub answer_type_penalty: f32,
    /// Weight of a specific query term (contains a digit, or capitalised mid-question)
    /// relative to an ordinary one (1.0).
    pub specific_term_weight: f32,
    /// Extra weight multiplier for a query term that appears in none of the candidate
    /// sentences, titles or headings.
    pub absent_term_weight: f32,
    /// Score multiplier for a sentence that matches none of the question's ordinary terms
    /// (in the sentence or its headings) when the question has any. 1.0 disables it.
    pub no_attribute_factor: f32,
    /// Hit `k` (0-based, best first) is weighted `rank_decay^k`.
    pub rank_decay: f32,
    /// Weight by hit relevance: `[None, Low, Medium, High]`.
    pub relevance_weights: [f32; 4],
    /// Sentences longer than this many words are scored `× sqrt(long_sentence_words / words)`.
    pub long_sentence_words: usize,
    /// The next sentence is appended only if the answer stays within this many words.
    pub max_answer_words: usize,
}

impl Default for ExtractiveParams {
    fn default() -> Self {
        Self {
            floor: 0.4,
            heading_credit: 0.5,
            answer_type_bonus: 0.3,
            answer_type_penalty: 0.3,
            specific_term_weight: 1.5,
            absent_term_weight: 2.0,
            no_attribute_factor: 0.5,
            rank_decay: 0.9,
            relevance_weights: [0.7, 0.85, 0.95, 1.0],
            long_sentence_words: 40,
            max_answer_words: 80,
        }
    }
}

impl ExtractiveParams {
    fn relevance_weight(&self, c: Confidence) -> f32 {
        match c {
            Confidence::None => self.relevance_weights[0],
            Confidence::Low => self.relevance_weights[1],
            Confidence::Medium => self.relevance_weights[2],
            Confidence::High => self.relevance_weights[3],
        }
    }
}

/// The chosen answer text and the hit (index into the slice given) it came from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub text: String,
    pub hit_index: usize,
    pub score: f32,
}

// ── Words ───────────────────────────────────────────────────────────────────

const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "above",
    "after",
    "again",
    "against",
    "all",
    "also",
    "am",
    "an",
    "and",
    "any",
    "are",
    "aren",
    "as",
    "at",
    "be",
    "because",
    "been",
    "before",
    "being",
    "below",
    "between",
    "both",
    "but",
    "by",
    "can",
    "could",
    "couldn",
    "did",
    "didn",
    "do",
    "does",
    "doesn",
    "doing",
    "don",
    "down",
    "during",
    "each",
    "either",
    "else",
    "ever",
    "every",
    "few",
    "for",
    "from",
    "further",
    "get",
    "gets",
    "got",
    "had",
    "hadn",
    "has",
    "hasn",
    "have",
    "haven",
    "having",
    "he",
    "her",
    "here",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "isn",
    "it",
    "its",
    "itself",
    "just",
    "know",
    "let",
    "ll",
    "me",
    "might",
    "more",
    "most",
    "much",
    "must",
    "my",
    "myself",
    "many",
    "no",
    "nor",
    "not",
    "now",
    "of",
    "off",
    "on",
    "once",
    "one",
    "only",
    "or",
    "other",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "please",
    "re",
    "s",
    "same",
    "shall",
    "she",
    "should",
    "shouldn",
    "so",
    "some",
    "such",
    "t",
    "tell",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "through",
    "to",
    "too",
    "under",
    "until",
    "up",
    "us",
    "ve",
    "very",
    "was",
    "wasn",
    "we",
    "were",
    "weren",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "whom",
    "whose",
    "why",
    "will",
    "with",
    "won",
    "would",
    "wouldn",
    "you",
    "your",
    "yours",
    "yourself",
    "d",
    "m",
];

fn is_stopword(w: &str) -> bool {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| STOPWORDS.iter().copied().collect())
        .contains(w)
}

/// After "how", these words name the kind of answer, not its subject.
const HOW_QUANTITY: &[&str] = &[
    "many",
    "much",
    "long",
    "old",
    "far",
    "big",
    "large",
    "often",
    "tall",
    "heavy",
    "fast",
    "high",
    "deep",
    "wide",
    "late",
    "early",
    "small",
    "short",
    "frequently",
];

/// Words of `text` with their byte offsets: maximal runs of alphanumeric characters.
fn words_with_pos(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            out.push((s, &text[s..i]));
        }
    }
    if let Some(s) = start {
        out.push((s, &text[s..]));
    }
    out
}

fn has_digit(w: &str) -> bool {
    w.chars().any(|c| c.is_ascii_digit())
}

/// Light suffix stripping so "approved", "approves" and "approve" meet.
pub(crate) fn stem(word: &str) -> String {
    let mut s = word.to_lowercase();
    if has_digit(&s) || s.chars().count() <= 3 || !s.is_ascii() {
        return s;
    }
    if s.ends_with("ies") && s.len() > 4 {
        s.truncate(s.len() - 3);
        s.push('y');
    } else if s.ends_with("sses") {
        s.truncate(s.len() - 2);
    } else if s.ends_with('s') && !s.ends_with("ss") && !s.ends_with("us") && !s.ends_with("is") {
        s.pop();
    }
    let undouble = |s: &mut String| {
        let b = s.as_bytes();
        let n = b.len();
        if n > 3
            && b[n - 1] == b[n - 2]
            && !matches!(b[n - 1], b'l' | b's' | b'z')
            && !b"aeiou".contains(&b[n - 1])
        {
            s.pop();
        }
    };
    if s.ends_with("ing") && s.len() > 5 {
        s.truncate(s.len() - 3);
        undouble(&mut s);
    } else if s.ends_with("ed") && s.len() > 4 {
        s.truncate(s.len() - 2);
        undouble(&mut s);
    } else if s.ends_with("ment") && s.len() > 7 {
        s.truncate(s.len() - 4);
    }
    if s.ends_with('e') && s.len() > 3 {
        s.pop();
    }
    s
}

fn stems_of(text: &str) -> HashSet<String> {
    words_with_pos(text)
        .into_iter()
        .map(|(_, w)| w.to_lowercase())
        .filter(|w| !is_stopword(w))
        .map(|w| stem(&w))
        .collect()
}

// ── The question ────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnswerType {
    Person,
    Time,
    Quantity,
    Place,
}

const TIME_NOUNS: &[&str] = &[
    "time", "date", "year", "day", "month", "hour", "season", "weekday", "deadline", "night",
    "morning", "evening", "week",
];
const QUANTITY_NOUNS: &[&str] = &[
    "port",
    "number",
    "version",
    "percentage",
    "percent",
    "size",
    "amount",
    "cost",
    "price",
    "fee",
    "temperature",
    "count",
    "total",
    "capacity",
    "limit",
    "rate",
    "speed",
    "weight",
    "length",
    "height",
    "distance",
    "duration",
    "budget",
    "salary",
    "score",
    "ratio",
    "quantity",
    "voltage",
    "wattage",
    "dose",
    "dosage",
];
const PLACE_NOUNS: &[&str] = &[
    "city", "country", "town", "room", "location", "place", "address", "building", "floor",
    "venue", "site", "region", "street", "village", "island", "harbour", "harbor",
];
const PERSON_NOUNS: &[&str] = &[
    "person",
    "member",
    "author",
    "manager",
    "owner",
    "chair",
    "lead",
    "leader",
    "engineer",
    "contact",
    "volunteer",
    "employee",
    "colleague",
    "coordinator",
    "captain",
    "president",
];

/// The kind of answer a question asks for, from its first wh-word.
#[cfg(test)]
pub(crate) fn answer_type(question: &str) -> Option<AnswerType> {
    answer_type_and_noun(question).map(|(t, _)| t)
}

/// The kind of answer a question asks for (from its first wh-word), plus the noun right after
/// the wh-word that named the type, if one did ("time" in "What time does it start?", "port"
/// in "Which port does staging use?"). That noun says what kind of answer is wanted, not what
/// it is about: an answer sentence ("It starts at 02:15") usually doesn't repeat it.
pub(crate) fn answer_type_and_noun(question: &str) -> Option<(AnswerType, Option<String>)> {
    let toks: Vec<String> = words_with_pos(question)
        .into_iter()
        .map(|(_, w)| w.to_lowercase())
        .collect();
    let i = toks.iter().position(|t| {
        matches!(
            t.as_str(),
            "who" | "whom" | "whose" | "when" | "where" | "how" | "what" | "which"
        )
    })?;
    match toks[i].as_str() {
        "who" | "whom" | "whose" => Some((AnswerType::Person, None)),
        "when" => Some((AnswerType::Time, None)),
        "where" => Some((AnswerType::Place, None)),
        "how" => match toks.get(i + 1).map(String::as_str) {
            Some("soon") => Some((AnswerType::Time, None)),
            Some(w) if HOW_QUANTITY.contains(&w) => Some((AnswerType::Quantity, None)),
            _ => None,
        },
        _ => {
            let after: Vec<&str> = toks[i + 1..].iter().map(String::as_str).collect();
            // "What does the fee cover?" asks about an action, not the noun's value.
            let first = after.iter().find(|w| !matches!(**w, "the" | "a" | "an"));
            if matches!(first, Some(&("does" | "did" | "do"))) {
                return match after.last() {
                    Some(&("cost" | "weigh" | "measure" | "pay" | "charge" | "earn")) => {
                        Some((AnswerType::Quantity, None))
                    }
                    _ => None,
                };
            }
            // "what year ...", "which port ...", "what is the fee ...": the noun right after.
            let next: Vec<&str> = toks[i + 1..]
                .iter()
                .map(String::as_str)
                .filter(|w| {
                    !matches!(
                        *w,
                        "is" | "was" | "are" | "were" | "the" | "a" | "an" | "s" | "of"
                    )
                })
                .take(2)
                .collect();
            let base = |w: &str| stem(w);
            let find_in = |list: &[&str]| {
                next.iter()
                    .find(|w| list.iter().any(|l| base(l) == base(w)))
                    .map(|w| w.to_string())
            };
            for (list, t) in [
                (TIME_NOUNS, AnswerType::Time),
                (QUANTITY_NOUNS, AnswerType::Quantity),
                (PLACE_NOUNS, AnswerType::Place),
                (PERSON_NOUNS, AnswerType::Person),
            ] {
                if let Some(noun) = find_in(list) {
                    return Some((t, Some(noun)));
                }
            }
            // "What is Maria's phone number?", "What is the deployment port for staging?":
            // a time/quantity noun later on, at the end or before a preposition.
            let rest = &toks[i + 1..];
            rest.iter().enumerate().find_map(|(j, w)| {
                let head = rest.get(j + 1).is_none_or(|n| {
                    matches!(
                        n.as_str(),
                        "of" | "for" | "in" | "at" | "on" | "to" | "from"
                    )
                });
                if !head {
                    return None;
                }
                // No noun returned: one found this late is usually the head of a compound
                // that is itself the attribute asked about ("phone number").
                let is = |list: &[&str]| list.iter().any(|l| base(l) == base(w));
                if is(TIME_NOUNS) {
                    Some((AnswerType::Time, None))
                } else if is(QUANTITY_NOUNS) {
                    Some((AnswerType::Quantity, None))
                } else {
                    None
                }
            })
        }
    }
}

#[derive(Clone, Debug)]
struct QueryTerm {
    stem: String,
    base_weight: f32,
    /// Contains a digit or is capitalised mid-question (a name, code or number).
    specific: bool,
}

/// Predicate verbs of "How does X work?", "How are X done?", "What happens to X?": they say
/// nothing about X, and answers rarely repeat them ("Rollbacks use the blue-green switch."),
/// so as content terms they only cost coverage (and, absent from every passage, weighed
/// double). Dropped after a wh-word question opening.
const GENERIC_VERBS: &[&str] = &[
    "work", "works", "worked", "working", "done", "happen", "happens", "happened", "happening",
    "handle", "handles", "handled", "handling", "function", "functions", "operate", "operates",
    "go", "goes",
];

/// The question's content terms, de-duplicated by stem.
fn query_terms(question: &str, params: &ExtractiveParams) -> Vec<QueryTerm> {
    let words = words_with_pos(question);
    let wh_question = words.first().is_some_and(|(_, w)| {
        matches!(w.to_lowercase().as_str(), "how" | "what" | "when" | "where" | "why" | "who" | "which")
    });
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (k, (_, w)) in words.iter().enumerate() {
        let lower = w.to_lowercase();
        if is_stopword(&lower) || (lower.chars().count() < 2 && !has_digit(&lower)) {
            continue;
        }
        if wh_question && GENERIC_VERBS.contains(&lower.as_str()) {
            continue;
        }
        if k > 0
            && words[k - 1].1.eq_ignore_ascii_case("how")
            && HOW_QUANTITY.contains(&lower.as_str())
        {
            continue;
        }
        let capitalised = k > 0 && w.chars().next().is_some_and(char::is_uppercase);
        let specific = has_digit(w) || capitalised;
        let s = stem(&lower);
        if seen.insert(s.clone()) {
            out.push(QueryTerm {
                stem: s,
                base_weight: if specific {
                    params.specific_term_weight
                } else {
                    1.0
                },
                specific,
            });
        }
    }
    out
}

// ── Sentences ───────────────────────────────────────────────────────────────

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "st", "sr", "jr", "vs", "etc", "eg", "ie", "no", "fig",
    "approx", "inc", "ltd", "co", "dept", "est", "jan", "feb", "mar", "apr", "jun", "jul", "aug",
    "sep", "sept", "oct", "nov", "dec", "mon", "tue", "wed", "thu", "fri", "sat", "sun", "mt",
    "ft", "lb", "oz", "min", "max", "ca", "cf", "al", "ave", "rd", "vol", "ch", "p", "pp",
];

/// Strip a leading list marker ("- ", "* ", "• ", "1. ", "2) ") or markdown heading hashes.
fn strip_marker(line: &str) -> &str {
    let t = line.trim_start();
    for m in ["- ", "* ", "• ", "+ ", "> "] {
        if let Some(rest) = t.strip_prefix(m) {
            return rest.trim_start();
        }
    }
    let hashes = t.trim_start_matches('#');
    if hashes.len() < t.len() && hashes.starts_with(' ') {
        return hashes.trim_start();
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return r.trim_start();
        }
    }
    t
}

fn starts_new_unit(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('|') || is_table_row(t) || is_key_value(t) || strip_marker(t).len() < t.len()
}

/// A table row as the ingest emits it ("cell | cell | cell").
fn is_table_row(line: &str) -> bool {
    line.contains(" | ") || line.trim().starts_with('|')
}

/// A `Key: value` line ("Admin: Priya Nair", "Backup window: 02:00-03:00"): a key of one to
/// four words, a colon, then a value. Such lines stand alone instead of being joined into one
/// run-on "sentence".
fn is_key_value(line: &str) -> bool {
    let Some((key, value)) = line.trim().split_once(": ") else { return false };
    let words = key.split_whitespace().count();
    // Capitalised: a wrapped prose line ("the following items: apples, …") is not a key.
    (1..=4).contains(&words)
        && key.chars().next().is_some_and(char::is_uppercase)
        && key.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '/' | '.' | '(' | ')'))
        && !value.trim().is_empty()
}

/// What a sentence unit is, beyond its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UnitKind {
    /// From a list item ("- ", "1. ").
    pub list_item: bool,
    /// From a table row; `table_header` is the index of the table's first row.
    pub table_header: Option<usize>,
    /// A paragraph that is one short line without terminal punctuation, followed by another
    /// paragraph: a heading in plain text ("Backup retention policy").
    pub local_heading: bool,
    /// A `Key: value` line; `para` tells which lines describe the same thing.
    pub key_value: bool,
    /// Index of the paragraph (blank-line separated) the unit is in.
    pub para: usize,
}

/// Split passage text into sentences. Paragraphs are separated by blank lines; within a
/// paragraph, wrapped lines are joined, but list items, table rows, `Key: value` lines and
/// headings stand alone. Sentences end at `.`, `!` or `?` before whitespace and a capital,
/// digit or quote, except after common abbreviations and initials.
#[cfg(test)]
pub(crate) fn split_sentences(text: &str) -> Vec<String> {
    split_units(text).into_iter().map(|(s, _)| s).collect()
}

/// [`split_sentences`] with each sentence's [`UnitKind`].
pub(crate) fn split_units(text: &str) -> Vec<(String, UnitKind)> {
    // Line-level units: (text, kind, paragraph index, lines in that paragraph).
    let mut units: Vec<(String, UnitKind, usize)> = Vec::new();
    let mut current = String::new();
    let mut kind = UnitKind::default();
    let mut para = 0usize;
    let mut para_lines: Vec<usize> = vec![0];
    let mut table_start: Option<usize> = None;
    let flush = |current: &mut String, kind: UnitKind, para: usize, units: &mut Vec<(String, UnitKind, usize)>| {
        let t = current.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            units.push((t, kind, para));
        }
        current.clear();
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            flush(&mut current, kind, para, &mut units);
            kind = UnitKind::default();
            table_start = None;
            if para_lines[para] > 0 {
                para += 1;
                para_lines.push(0);
            }
            continue;
        }
        para_lines[para] += 1;
        if starts_new_unit(line) {
            flush(&mut current, kind, para, &mut units);
            let t = line.trim_start();
            kind = UnitKind {
                list_item: !is_table_row(t) && strip_marker(t).len() < t.len(),
                key_value: is_key_value(strip_marker(t)),
                para,
                ..UnitKind::default()
            };
            if is_table_row(t) {
                let start = *table_start.get_or_insert(units.len());
                kind.table_header = Some(start);
            } else {
                table_start = None;
            }
            current.push_str(strip_marker(line));
            current.push(' ');
            continue;
        }
        if current.is_empty() {
            kind = UnitKind { para, ..UnitKind::default() };
            table_start = None;
        }
        current.push_str(line.trim());
        current.push(' ');
    }
    flush(&mut current, kind, para, &mut units);
    // A one-line paragraph that reads like a label, with a paragraph after it, is a heading.
    let last_para = units.last().map_or(0, |u| u.2);
    for u in &mut units {
        let short = u.0.split_whitespace().count() <= 8;
        let unterminated = !u.0.ends_with(['.', '!', '?', ':', ';', ',', '"']);
        let label = !u.1.list_item && u.1.table_header.is_none() && !is_key_value(&u.0);
        if para_lines[u.2] == 1 && short && unterminated && label && u.2 < last_para {
            u.1.local_heading = true;
        }
    }
    // Table header indices refer to line units; map them to sentence indices below.
    let mut first_sentence: Vec<usize> = Vec::with_capacity(units.len());

    let mut out: Vec<(String, UnitKind)> = Vec::new();
    for (unit, kind, _) in units {
        first_sentence.push(out.len());
        let kind = UnitKind { table_header: kind.table_header.map(|h| first_sentence[h]), ..kind };
        let unit = unit.trim_matches('|').trim();
        let chars: Vec<(usize, char)> = unit.char_indices().collect();
        let mut start = 0usize;
        for (k, &(i, c)) in chars.iter().enumerate() {
            if !matches!(c, '.' | '!' | '?') {
                continue;
            }
            // Skip closing quotes/brackets after the terminator.
            let mut j = k + 1;
            while j < chars.len()
                && matches!(chars[j].1, '"' | '\'' | ')' | ']' | '\u{201D}' | '\u{2019}')
            {
                j += 1;
            }
            if j >= chars.len() || !chars[j].1.is_whitespace() {
                continue;
            }
            let mut n = j;
            while n < chars.len() && chars[n].1.is_whitespace() {
                n += 1;
            }
            let Some(&(_, next)) = chars.get(n) else {
                continue;
            };
            if !(next.is_uppercase()
                || next.is_ascii_digit()
                || matches!(next, '"' | '\'' | '(' | '\u{201C}' | '['))
            {
                continue;
            }
            if c == '.' {
                let before = &unit[start..i];
                let last_word = before
                    .rsplit(|ch: char| !ch.is_alphanumeric())
                    .next()
                    .unwrap_or("");
                let lw = last_word.to_lowercase();
                let initial =
                    last_word.chars().count() == 1 && last_word.chars().all(char::is_uppercase);
                if initial || ABBREVIATIONS.contains(&lw.as_str()) {
                    continue;
                }
            }
            let end = chars.get(j).map_or(unit.len(), |&(b, _)| b);
            let s = unit[start..end].trim();
            if !s.is_empty() {
                out.push((s.to_string(), kind));
            }
            start = chars[n].0;
        }
        let s = unit[start..].trim();
        if !s.is_empty() {
            out.push((s.to_string(), kind));
        }
    }
    out
}

// ── Answer-type cues ────────────────────────────────────────────────────────

const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
const WEEKDAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "million",
    "billion",
    "dozen",
    "half",
    "twice",
    "once",
    "single",
    "double",
    "triple",
    "quarter",
    "none",
];
const TIME_WORDS: &[&str] = &[
    "noon",
    "midnight",
    "morning",
    "afternoon",
    "evening",
    "night",
    "tonight",
    "today",
    "tomorrow",
    "yesterday",
    "daily",
    "weekly",
    "monthly",
    "annually",
    "yearly",
    "fortnightly",
    "spring",
    "summer",
    "autumn",
    "winter",
    "weekend",
    "weekends",
    "dawn",
    "dusk",
    "sunrise",
    "sunset",
];
const LOCATIVES: &[&str] = &[
    "in", "at", "from", "to", "near", "inside", "outside", "on", "behind", "beside", "under",
    "above", "below", "into", "opposite", "within",
];

fn time_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?ix)
            \b(1[5-9]\d\d|20\d\d)s?\b                   # years
            | \b\d{1,2}:\d{2}\b                         # 14:30
            | \b\d{1,2}\s?(am|pm|a\.m\.|p\.m\.)        # 9am
            | \b\d{4}-\d{2}-\d{2}\b                     # ISO date
            | \b\d{1,2}/\d{1,2}(/\d{2,4})?\b            # 3/14
            | \bq[1-4]\b                                # quarter
            | \b\d+(st|nd|rd|th)\b                      # 3rd
            ",
        )
        .unwrap()
    })
}

fn locative_phrase_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(in|at|on|under|behind|inside|beside|near|above|below|outside|next to)\s+(the|a|an|our|their|his|her|its)\s+\w+").unwrap()
    })
}

/// Title-case word ("Maria", "Oslo"). All-caps acronyms and codes ("KES", "API") are not
/// names.
fn is_name_like(w: &str) -> bool {
    let mut cs = w.chars();
    let Some(first) = cs.next() else { return false };
    first.is_uppercase() && cs.clone().count() >= 1 && cs.any(char::is_lowercase) && !has_digit(w)
}

/// Capitalised words that look like names (not stopwords, months or weekdays, not in the
/// question). A sentence-initial word counts only when the next word is capitalised too
/// ("Maria Okafor leads ..." but not "Production runs ...").
fn name_positions(words: &[(usize, &str)], query_stems: &HashSet<String>) -> Vec<usize> {
    let mut out = Vec::new();
    for (k, (_, w)) in words.iter().enumerate() {
        if !is_name_like(w) {
            continue;
        }
        let lower = w.to_lowercase();
        if is_stopword(&lower)
            || MONTHS.contains(&lower.as_str())
            || WEEKDAYS.contains(&lower.as_str())
            || query_stems.contains(&stem(&lower))
        {
            continue;
        }
        if k == 0 && !words.get(1).is_some_and(|(_, n)| is_name_like(n)) {
            continue;
        }
        out.push(k);
    }
    out
}

fn has_answer_type(sentence: &str, t: AnswerType, query_stems: &HashSet<String>) -> bool {
    let words = words_with_pos(sentence);
    match t {
        AnswerType::Person => !name_positions(&words, query_stems).is_empty(),
        AnswerType::Place => {
            let names = name_positions(&words, query_stems);
            let after_locative = names.iter().any(|&k| {
                (k.saturating_sub(2)..k)
                    .any(|j| LOCATIVES.contains(&words[j].1.to_lowercase().as_str()))
            });
            after_locative || locative_phrase_re().is_match(sentence)
        }
        AnswerType::Time => {
            time_re().is_match(sentence)
                || words.iter().enumerate().any(|(k, (_, w))| {
                    let lower = w.to_lowercase();
                    WEEKDAYS.contains(&lower.as_str())
                        || TIME_WORDS.contains(&lower.as_str())
                        // "may" is usually the verb; count months only when capitalised mid-sentence
                        || (MONTHS.contains(&lower.as_str()) && (lower != "may" || (k > 0 && w.starts_with('M'))))
                        || lower == "every" && words.get(k + 1).is_some()
                })
        }
        AnswerType::Quantity => words.iter().any(|(_, w)| {
            let lower = w.to_lowercase();
            (has_digit(w) && !query_stems.contains(&lower))
                || NUMBER_WORDS.contains(&lower.as_str())
        }),
    }
}

const CONTINUATION_STARTS: &[&str] = &[
    "it",
    "its",
    "this",
    "that",
    "these",
    "those",
    "they",
    "their",
    "them",
    "he",
    "she",
    "his",
    "her",
    "however",
    "but",
    "also",
    "then",
    "so",
    "thus",
    "therefore",
    "otherwise",
    "instead",
    "afterwards",
    "both",
    "each",
    "which",
];

fn continues(prev: &str, next: &str) -> bool {
    if prev.trim_end().ends_with(':') {
        return true;
    }
    let first = words_with_pos(next).first().map(|(_, w)| w.to_lowercase());
    first.is_some_and(|w| CONTINUATION_STARTS.contains(&w.as_str()))
}

fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

// ── Scoring ─────────────────────────────────────────────────────────────────

struct Candidate {
    hit: usize,
    idx: usize,
    stems: HashSet<String>,
    words: usize,
    /// Stems of a plain-text heading above it, or of its table's header row (credited like
    /// heading-path terms).
    context: HashSet<String>,
}

/// The question's answer type, and the stem of the noun that a sentence with an answer of that
/// type covers even without repeating it ("time" in "What time ...", "year", "port",
/// "temperature"). Only for times and quantities, whose cues (dates, clock times, numbers) are
/// precise; place and person cues are capitalised words, and their nouns are often half of a
/// compound ("email address", "team lead").
fn credited_type_noun(question: &str) -> (Option<AnswerType>, Option<String>) {
    match answer_type_and_noun(question) {
        Some((t @ (AnswerType::Time | AnswerType::Quantity), noun)) => {
            (Some(t), noun.map(|w| stem(&w)))
        }
        Some((t, _)) => (Some(t), None),
        None => (None, None),
    }
}

/// The best answer sentence(s) from `hits` (best first), or `None` to abstain.
pub(crate) fn best_answer(
    question: &str,
    hits: &[&Hit],
    params: &ExtractiveParams,
) -> Option<Pick> {
    let terms = query_terms(question, params);
    if terms.is_empty() || hits.is_empty() {
        return None;
    }
    let query_stems: HashSet<String> = terms.iter().map(|t| t.stem.clone()).collect();
    let (atype, type_noun) = credited_type_noun(question);
    let is_type_noun = |t: &QueryTerm| type_noun.as_deref() == Some(t.stem.as_str());

    let units: Vec<Vec<(String, UnitKind)>> = hits.iter().map(|h| split_units(&h.text)).collect();
    let sentences: Vec<Vec<String>> = units.iter().map(|u| u.iter().map(|(s, _)| s.clone()).collect()).collect();
    let heading_stems: Vec<HashSet<String>> = hits
        .iter()
        .map(|h| {
            let mut s = stems_of(&h.title);
            for part in &h.heading_path {
                s.extend(stems_of(part));
            }
            s
        })
        .collect();

    // Plain-text headings ("Backup retention policy" on a line of its own) aren't answers;
    // like a heading path, they give context to the sentences under them. So does a table's
    // header row to the rows below it.
    let mut local_heading_stems: HashSet<String> = HashSet::new();
    let mut cands = Vec::new();
    for (hi, us) in units.iter().enumerate() {
        let mut under: HashSet<String> = HashSet::new();
        for (si, (s, kind)) in us.iter().enumerate() {
            if kind.local_heading {
                under = stems_of(s);
                local_heading_stems.extend(under.iter().cloned());
                continue;
            }
            let mut context = under.clone();
            if let Some(h) = kind.table_header.filter(|&h| h != si) {
                context.extend(stems_of(&us[h].0));
            }
            if kind.key_value {
                // "Host: orion-db-01 / Admin: Priya Nair": the lines of one block describe
                // one thing.
                for (j, (o, ok)) in us.iter().enumerate() {
                    if j != si && ok.key_value && ok.para == kind.para {
                        context.extend(stems_of(o));
                    }
                }
            }
            let stems = stems_of(s);
            // A label that only repeats the question (and its context) carries no answer.
            let terminated = s.ends_with(['.', '!', '?']);
            if !terminated && !stems.is_empty() && stems.iter().all(|st| query_stems.contains(st) || context.contains(st) || heading_stems[hi].contains(st)) {
                continue;
            }
            cands.push(Candidate {
                hit: hi,
                idx: si,
                stems,
                words: word_count(s),
                context,
            });
        }
    }
    if cands.is_empty() {
        return None;
    }

    // Terms that pick out fewer sentences weigh a little more (×1 to ×1.5); terms found
    // nowhere in the passages weigh `absent_term_weight` times more.
    let n = cands.len() as f32;
    let mut df: HashMap<&str, usize> = HashMap::new();
    for t in &terms {
        df.insert(
            &t.stem,
            cands.iter().filter(|c| c.stems.contains(&t.stem)).count(),
        );
    }
    let absent: HashSet<&str> = terms
        .iter()
        .filter(|t| {
            df[t.stem.as_str()] == 0
                && !heading_stems.iter().any(|h| h.contains(&t.stem))
                && !local_heading_stems.contains(&t.stem)
        })
        .map(|t| t.stem.as_str())
        .collect();
    let weight = |t: &QueryTerm| {
        let idf = if n > 1.0 {
            ((n + 1.0) / (df[t.stem.as_str()] as f32 + 1.0)).ln() / (n + 1.0).ln()
        } else {
            0.0
        };
        let absent_factor = if absent.contains(t.stem.as_str()) {
            params.absent_term_weight
        } else {
            1.0
        };
        t.base_weight * (1.0 + 0.5 * idf) * absent_factor
    };
    let total: f32 = terms.iter().map(weight).sum();
    let is_attribute = |t: &QueryTerm| !t.specific && !is_type_noun(t);
    let has_attributes = terms.iter().any(is_attribute);

    let mut best: Option<(f32, &Candidate)> = None;
    for c in &cands {
        let has_type = atype.map(|t| has_answer_type(&sentences[c.hit][c.idx], t, &query_stems));
        let in_heading = |t: &QueryTerm| heading_stems[c.hit].contains(&t.stem) || c.context.contains(&t.stem);
        let matched = |t: &QueryTerm| c.stems.contains(&t.stem) || in_heading(t);
        let covered: f32 = terms
            .iter()
            .map(|t| {
                if c.stems.contains(&t.stem) || (is_type_noun(t) && has_type == Some(true)) {
                    weight(t)
                } else if in_heading(t) {
                    weight(t) * params.heading_credit
                } else {
                    0.0
                }
            })
            .sum();
        let coverage = covered / total;
        let attribute_factor =
            if has_attributes && !terms.iter().any(|t| is_attribute(t) && matched(t)) {
                params.no_attribute_factor
            } else {
                1.0
            };
        let type_factor = match has_type {
            Some(true) => 1.0 + params.answer_type_bonus,
            Some(false) => 1.0 - params.answer_type_penalty,
            None => 1.0,
        };
        let length_factor = if c.words > params.long_sentence_words {
            (params.long_sentence_words as f32 / c.words as f32).sqrt()
        } else {
            1.0
        };
        let hit_factor =
            params.rank_decay.powi(c.hit as i32) * params.relevance_weight(hits[c.hit].relevance);
        let score = coverage * attribute_factor * type_factor * length_factor * hit_factor;
        if best.is_none_or(|(b, _)| score > b) {
            best = Some((score, c));
        }
    }

    let (score, c) = best?;
    if score < params.floor {
        return None;
    }
    let us = &units[c.hit];
    let mut text = us[c.idx].0.clone();
    let following_items = us[c.idx + 1..].iter().take_while(|(_, k)| k.list_item).count();
    if text.trim_end().ends_with(':') && following_items > 0 {
        // "You need the following:" answers with the list, not with its first item.
        let mut items: Vec<&str> = Vec::new();
        let mut words = word_count(&text);
        for (item, _) in &us[c.idx + 1..c.idx + 1 + following_items] {
            if words + word_count(item) > params.max_answer_words && !items.is_empty() {
                break;
            }
            words += word_count(item);
            items.push(item.trim_end_matches(';'));
        }
        let more = following_items - items.len();
        text = format!("{text} {}", items.join("; "));
        if more > 0 {
            text.push_str(&format!("; and {more} more"));
        }
    } else if let Some((next, _)) = us.get(c.idx + 1) {
        if continues(&text, next) && word_count(&text) + word_count(next) <= params.max_answer_words
        {
            text = format!("{text} {next}");
        }
    }
    // A table row reads with its header row: "kestrel-06 | 10.0.0.16 | 8448 (Host | Address | Port)".
    if let Some(h) = us[c.idx].1.table_header.filter(|&h| h != c.idx) {
        text = format!("{text} ({})", us[h].0);
    }
    Some(Pick {
        text,
        hit_index: c.hit,
        score,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stemming_meets_common_inflections() {
        assert_eq!(stem("approved"), stem("approve"));
        assert_eq!(stem("approves"), stem("approve"));
        assert_eq!(stem("moving"), stem("move"));
        assert_eq!(stem("running"), stem("run"));
        assert_eq!(stem("stopped"), stem("stop"));
        assert_eq!(stem("batteries"), stem("battery"));
        assert_eq!(stem("deployment"), stem("deploy"));
        assert_eq!(stem("added"), "add");
        assert_eq!(stem("8443"), "8443");
        assert_eq!(stem("status"), "status");
    }

    #[test]
    fn query_terms_drop_stopwords_and_answer_type_words() {
        let p = ExtractiveParams::default();
        let terms: Vec<String> =
            query_terms("How many volunteers does the Elm Hollow garden have?", &p)
                .into_iter()
                .map(|t| t.stem)
                .collect();
        assert_eq!(terms, vec!["volunteer", "elm", "hollow", "garden"]);
        let specific: Vec<f32> = query_terms("What port does KES-1418 use?", &p)
            .into_iter()
            .map(|t| t.base_weight)
            .collect();
        // port (ordinary), KES (capitalised), 1418 (digits), use (ordinary; "use" is short)
        assert_eq!(specific, vec![1.0, 1.5, 1.5, 1.0]);
    }

    #[test]
    fn answer_type_nouns() {
        let noun = |q: &str| answer_type_and_noun(q).and_then(|(_, n)| n);
        assert_eq!(
            noun("What time does the backup start?").as_deref(),
            Some("time")
        );
        assert_eq!(
            noun("In what year was the bridge built?").as_deref(),
            Some("year")
        );
        assert_eq!(
            noun("Which port does staging use?").as_deref(),
            Some("port")
        );
        assert_eq!(
            noun("At what oven temperature is the cake baked?").as_deref(),
            Some("temperature")
        );
        assert_eq!(
            noun("Which city hosts the summit?").as_deref(),
            Some("city")
        );
        // A type noun found late is the head of a compound attribute: no noun.
        assert_eq!(
            answer_type_and_noun("What is Maria Okafor's phone number?"),
            Some((AnswerType::Quantity, None))
        );
        assert_eq!(noun("Who approved the budget?"), None);
        assert_eq!(noun("How many plots are there?"), None);
        assert_eq!(noun("What does the fee cover?"), None);
        assert_eq!(answer_type_and_noun("Why did it fail?"), None);

        // Only time and quantity nouns earn credit.
        // (as stems, the form query terms are matched in)
        assert_eq!(
            credited_type_noun("What time does the job start?"),
            (Some(AnswerType::Time), Some(stem("time")))
        );
        assert_eq!(
            credited_type_noun("Which port does staging use?"),
            (Some(AnswerType::Quantity), Some(stem("port")))
        );
        assert_eq!(
            credited_type_noun("Which city hosts the summit?"),
            (Some(AnswerType::Place), None)
        );
        assert_eq!(
            credited_type_noun("What is the email address of the keeper?"),
            (Some(AnswerType::Place), None)
        );
        assert_eq!(
            credited_type_noun("Which engineer approved it?"),
            (Some(AnswerType::Person), None)
        );
        assert_eq!(
            credited_type_noun("What is Maria Okafor's phone number?"),
            (Some(AnswerType::Quantity), None)
        );
    }

    fn hit(text: &str, headings: &[&str]) -> Hit {
        Hit {
            chunk_id: 1,
            source: "/docs/ops.md".into(),
            title: "Ops Runbook".into(),
            heading_path: headings.iter().map(|h| h.to_string()).collect(),
            text: text.into(),
            context: None,
            dense_score: None,
            lexical_score: None,
            rerank_score: None,
            score: 1.0,
            relevance: Confidence::Medium,
            superseded_by: None,
        }
    }

    #[test]
    fn a_time_or_quantity_answer_satisfies_the_type_noun() {
        let p = ExtractiveParams::default();
        let h = hit(
            "The settlement job runs every night. It starts at 02:15 UTC and finishes within forty minutes. \
             Its logs are kept for a week.",
            &["Jobs", "Settlement job"],
        );
        // "time" never occurs in the passage; the clock time answers it.
        let pick = best_answer(
            "What time does the nightly settlement job start?",
            &[&h],
            &p,
        )
        .expect("answers");
        assert!(pick.text.contains("02:15"), "{}", pick.text);
        let h = hit(
            "The oven should be at 180 degrees for the bread. Let it cool on a rack.",
            &["Bread"],
        );
        let pick = best_answer("At what oven temperature is the bread baked?", &[&h], &p)
            .expect("answers");
        assert!(pick.text.contains("180 degrees"), "{}", pick.text);
        // A sentence without a time doesn't get the credit.
        let h = hit(
            "The settlement job starts after the import finishes.",
            &["Jobs"],
        );
        let with_time = hit(
            "The settlement job starts at 02:15 after the import finishes.",
            &["Jobs"],
        );
        let a = best_answer("What time does the settlement job start?", &[&h], &p)
            .map(|p| p.score)
            .unwrap_or(0.0);
        let b = best_answer(
            "What time does the settlement job start?",
            &[&with_time],
            &p,
        )
        .unwrap()
        .score;
        assert!(b > a * 1.3, "{b} vs {a}");
    }

    #[test]
    fn compound_attributes_get_no_type_credit() {
        // "number" in "phone number" is part of what is asked about: a sentence that merely
        // has a number must not count as covering it, so the sentence about the person wins.
        let p = ExtractiveParams {
            floor: 0.0,
            ..ExtractiveParams::default()
        };
        let h = hit(
            "Maria Okafor leads the project and chairs the weekly review. The team has nine engineers.",
            &["Team"],
        );
        let pick = best_answer("What is Maria Okafor's phone number?", &[&h], &p).unwrap();
        assert!(pick.text.starts_with("Maria Okafor"), "{}", pick.text);
        assert!(best_answer(
            "What is Maria Okafor's phone number?",
            &[&h],
            &ExtractiveParams::default()
        )
        .is_none());
    }

    #[test]
    fn answer_types() {
        assert_eq!(
            answer_type("Who approved the budget?"),
            Some(AnswerType::Person)
        );
        assert_eq!(
            answer_type("When does the market open?"),
            Some(AnswerType::Time)
        );
        assert_eq!(
            answer_type("What year was the club founded?"),
            Some(AnswerType::Time)
        );
        assert_eq!(
            answer_type("How many plots are there?"),
            Some(AnswerType::Quantity)
        );
        assert_eq!(
            answer_type("How long does a rollback take?"),
            Some(AnswerType::Quantity)
        );
        assert_eq!(
            answer_type("Which port does staging use?"),
            Some(AnswerType::Quantity)
        );
        assert_eq!(
            answer_type("What is the fee for a half plot?"),
            Some(AnswerType::Quantity)
        );
        assert_eq!(
            answer_type("Where is the spare key kept?"),
            Some(AnswerType::Place)
        );
        assert_eq!(
            answer_type("Which city hosts the summit?"),
            Some(AnswerType::Place)
        );
        assert_eq!(
            answer_type("What is Maria Okafor's phone number?"),
            Some(AnswerType::Quantity)
        );
        assert_eq!(
            answer_type("What is the deployment port for staging?"),
            Some(AnswerType::Quantity)
        );
        assert_eq!(answer_type("What does the fee cover?"), None);
        assert_eq!(answer_type("What does the flag do?"), None);
        assert_eq!(
            answer_type("What does a half plot cost?"),
            Some(AnswerType::Quantity)
        );
        assert_eq!(answer_type("How do I reset it?"), None);
    }

    #[test]
    fn splits_sentences_lists_and_abbreviations() {
        let text = "Dr. Smith arrived at 9 a.m. on Monday. He left early!\n\
                    The fee is $4.50 per day. See e.g. the annex.\n\n\
                    - Port: 8443\n- Host: kestrel-prod-01\n\
                    1. Stop the service.\n2) Restore the backup.";
        let s = split_sentences(text);
        assert_eq!(
            s,
            vec![
                "Dr. Smith arrived at 9 a.m. on Monday.",
                "He left early!",
                "The fee is $4.50 per day.",
                "See e.g. the annex.",
                "Port: 8443",
                "Host: kestrel-prod-01",
                "Stop the service.",
                "Restore the backup.",
            ]
        );
    }

    #[test]
    fn table_rows_and_key_value_lines_stand_alone() {
        assert_eq!(
            split_sentences("Host | Address\nkestrel-01 | 10.0.0.11\nkestrel-02 | 10.0.0.12"),
            vec!["Host | Address", "kestrel-01 | 10.0.0.11", "kestrel-02 | 10.0.0.12"]
        );
        assert_eq!(split_sentences("Host: orion-db-01\nAdmin: Priya Nair"), vec!["Host: orion-db-01", "Admin: Priya Nair"]);
        // A wrapped prose line with a colon is still joined.
        assert_eq!(
            split_sentences("For the trip we bought\nthe following items: apples and pears."),
            vec!["For the trip we bought the following items: apples and pears."]
        );
    }

    fn ask(question: &str, h: &Hit) -> Option<String> {
        best_answer(question, &[h], &ExtractiveParams::default()).map(|p| p.text)
    }

    #[test]
    fn a_colon_lead_in_answers_with_the_whole_list() {
        let h = hit(
            "You need the following before installing:\n- Rust 1.80 or newer\n- At least 2 GB of free disk space\n- An internet connection for the first run\n\nThe installer takes a minute.",
            &["Setup"],
        );
        let a = ask("What do I need before installing?", &h).unwrap();
        for item in ["Rust 1.80 or newer", "At least 2 GB of free disk space", "An internet connection for the first run"] {
            assert!(a.contains(item), "{a}");
        }
        // A list too long for one answer says how much is left out.
        let items: Vec<String> = (1..=30).map(|i| format!("- Package number {i} of the base system")).collect();
        let h = hit(&format!("You need the following before installing:\n{}", items.join("\n")), &["Setup"]);
        let a = ask("What do I need before installing?", &h).unwrap();
        assert!(a.contains("Package number 1 ") && a.contains("more"), "{a}");
        assert!(word_count(&a) <= ExtractiveParams::default().max_answer_words + 3, "{a}");
    }

    #[test]
    fn plain_text_heading_lines_are_context_not_answers() {
        let h = hit(
            "Ops notes for the Kestrel team\n\nBackup retention policy\n\nNightly backups are kept for fourteen days. Monthly snapshots are kept for a year.\n\nEscalation contacts\n\nIf the on-call engineer cannot resolve an outage within an hour, escalate to Maria Okafor.",
            &[],
        );
        let a = ask("What is the backup retention policy?", &h).unwrap();
        assert!(a.contains("fourteen days"), "{a}");
        let a = ask("Who are the escalation contacts?", &h).unwrap();
        assert!(a.contains("Maria Okafor"), "{a}");
    }

    #[test]
    fn table_rows_are_answered_one_row_at_a_time_with_their_header() {
        let rows: Vec<String> = (1..=8).map(|i| format!("kestrel-0{i} | 10.0.0.1{i} | 844{i}")).collect();
        let h = hit(&format!("Host | Address | Port\n{}", rows.join("\n")), &["Hosts"]);
        let a = ask("What is the address of kestrel-06?", &h).unwrap();
        assert!(a.starts_with("kestrel-06 | 10.0.0.16 | 8446"), "{a}");
        assert!(!a.contains("kestrel-05") && a.contains("Host | Address | Port"), "{a}");
        // A large table no longer abstains.
        let rows: Vec<String> = (1..=120).map(|i| format!("host-{i:03} | 10.5.{}.{i} | 80{i:02} | team-{}", i / 9, ["a", "b", "c"][i % 3])).collect();
        let h = hit(&format!("Host | Address | Port | Team\n{}", rows.join("\n")), &["Fleet"]);
        let a = ask("What is the address of host-005?", &h).expect("answers instead of abstaining");
        assert!(a.starts_with("host-005 |"), "{a}");
    }

    #[test]
    fn key_value_lines_are_answered_alone() {
        let h = hit("Host: orion-db-01\nAddress: 10.4.0.7\nAdmin: Priya Nair\nBackup: nightly at 02:00", &["Servers"]);
        let a = ask("Who is the admin of orion-db-01?", &h).unwrap();
        assert_eq!(a, "Admin: Priya Nair");
    }

    #[test]
    fn generic_question_verbs_do_not_cause_abstentions() {
        let h = hit("Rollbacks use the blue-green switch. A rollback takes about seven minutes.", &["Kestrel deployment", "Rollbacks"]);
        for q in ["How do Kestrel rollbacks work?", "How are Kestrel rollbacks done?", "What happens during a Kestrel rollback?"] {
            let a = ask(q, &h).unwrap_or_else(|| panic!("{q} abstained"));
            assert!(a.contains("blue-green") || a.contains("seven minutes"), "{q}: {a}");
        }
        // "use" still matters: it is the attribute asked about.
        assert!(ask("What do Kestrel rollbacks use?", &h).unwrap().contains("blue-green"));
        // Something that isn't there still abstains.
        let h = hit("Maria Okafor leads the garden committee. She lives on Elm Street.", &["Contacts"]);
        assert_eq!(ask("What is Maria's phone number?", &h), None);
    }

    #[test]
    fn joins_hard_wrapped_lines() {
        let s =
            split_sentences("The ferry leaves from the north\npier at dawn. It returns\nat dusk.");
        assert_eq!(
            s,
            vec![
                "The ferry leaves from the north pier at dawn.",
                "It returns at dusk."
            ]
        );
    }

    #[test]
    fn cues() {
        let q = HashSet::new();
        assert!(has_answer_type(
            "The budget was approved by Tomas Brennan.",
            AnswerType::Person,
            &q
        ));
        assert!(!has_answer_type(
            "The budget was approved last week.",
            AnswerType::Person,
            &q
        ));
        assert!(!has_answer_type(
            "Production runs on port 8443.",
            AnswerType::Person,
            &q
        ));
        assert!(has_answer_type(
            "It opened on 14 March 2021.",
            AnswerType::Time,
            &q
        ));
        assert!(has_answer_type("Doors open at 7:30.", AnswerType::Time, &q));
        assert!(!has_answer_type(
            "You may bring a guest.",
            AnswerType::Time,
            &q
        ));
        assert!(has_answer_type(
            "It takes about seven minutes.",
            AnswerType::Quantity,
            &q
        ));
        assert!(has_answer_type(
            "Staging listens on 9443.",
            AnswerType::Quantity,
            &q
        ));
        assert!(!has_answer_type(
            "Staging listens on the usual port.",
            AnswerType::Quantity,
            &q
        ));
        assert!(has_answer_type(
            "The servers moved to Oslo last year.",
            AnswerType::Place,
            &q
        ));
        assert!(has_answer_type(
            "The key is kept under the blue flowerpot.",
            AnswerType::Place,
            &q
        ));
        assert!(!has_answer_type(
            "The key is kept safe.",
            AnswerType::Place,
            &q
        ));
    }
}
