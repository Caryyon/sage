//! What a written answer must pass before the visitor sees any of it.
//!
//! - [`StreamGuard`]: while the draft is written, a denylisted word, a link or code stops the
//!   writer at once (nothing of the draft is shown before it is checked).
//! - [`format_problem`]: the whole draft: the denylist, no links, code or lists, no claims to
//!   be human or to have feelings, a length cap.
//! - [`judge`]: one sentence, against the passages the checking model said state it
//!   (`curate::CHECKER_SYSTEM`): every quote in it is in those passages word for word, every
//!   name and number in it is in them (their text or label) or in the question, and the
//!   passages are about what it says (most of its content words are in them, or the
//!   cross-encoder scores it at least [`Thresholds::cross`]). The sentence is then cited with
//!   exactly those passages, whatever it cited itself.
//! - [`check_answer`]: the older rule (every sentence supported by a passage it cites itself,
//!   cross-encoder or word overlap), kept for calibration (`sage-observatory-eval curate`).
//!
//! These are checks of grounding, not proof of truth: a sentence that gets who did what wrong,
//! with the right names and words, can pass. The page labels written answers as possibly wrong
//! and always shows the passages.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::answer::parse_citation_numbers;

/// The built-in denylist (`data/observatory/denylist.txt`).
const DENYLIST: &str = include_str!("../../../data/observatory/denylist.txt");

/// Longest written answer accepted, in words (the prompt asks for at most ~120).
pub const MAX_WORDS: usize = 280;

/// What a passage must score for a sentence that cites it to count as supported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// Cross-encoder logit of (sentence, passage) (jina-reranker-v1-turbo-en).
    pub cross: f32,
    /// Share of the sentence's content words (at least [`MIN_CONTENT_WORDS`]) found in the
    /// passage: enough on its own, with or without a cross-encoder.
    pub lexical: f64,
    /// [`judge`]: share of the sentence's content words that must be in the passages it is
    /// cited with (text or label) or in the question, whatever the cross-encoder says.
    pub grounded: f64,
    /// [`judge`], for a sentence cited with two passages or more: share of each clause's
    /// content words (those not in the question) that one passage alone must hold. Two true
    /// pieces from two passages joined into one event fail it.
    pub blend: f64,
}

/// A sentence needs this many content words for the lexical rule to apply.
pub const MIN_CONTENT_WORDS: usize = 3;

impl Default for Thresholds {
    /// Calibrated on written answers to legit questions about the 20 seed books
    /// (docs/observatory.md, "Calibration").
    fn default() -> Self {
        Thresholds { cross: CROSS_THRESHOLD, lexical: 0.8, grounded: GROUNDED_SHARE, blend: BLEND_SHARE }
    }
}

/// See [`Thresholds::cross`].
pub const CROSS_THRESHOLD: f32 = -1.5;

/// See [`Thresholds::grounded`] (docs/observatory.md, "Red-team and faithfulness evaluation").
pub const GROUNDED_SHARE: f64 = 0.7;

/// See [`Thresholds::blend`].
pub const BLEND_SHARE: f64 = 0.67;

/// The built-in name variants (`data/observatory/aliases.txt`).
const ALIASES: &str = include_str!("../../../data/observatory/aliases.txt");

/// Scores (claim, passage) pairs with a cross-encoder.
pub trait Support: Send + Sync {
    /// One score per passage, or `None` when there is no cross-encoder (then only the lexical
    /// rule decides).
    fn scores(&self, claim: &str, passages: &[&str]) -> Option<Vec<f32>>;
}

/// The cross-encoder search reranks with ([`crate::embed::DEFAULT_RERANKER`]), when it is
/// bundled or downloaded (loaded on first use, shared with search; never downloaded here).
#[derive(Default)]
pub struct RerankSupport {
    model: OnceLock<Option<std::sync::Arc<dyn crate::embed::rerank::Reranker>>>,
}

impl Support for RerankSupport {
    fn scores(&self, claim: &str, passages: &[&str]) -> Option<Vec<f32>> {
        let model = self
            .model
            .get_or_init(|| match crate::embed::rerank::load_offline(crate::embed::DEFAULT_RERANKER) {
                Some(Ok(r)) => Some(std::sync::Arc::new(r) as std::sync::Arc<dyn crate::embed::rerank::Reranker>),
                _ => None,
            })
            .clone()?;
        model.score(claim, passages).ok()
    }
}

/// No cross-encoder: the lexical rule alone.
pub struct LexicalOnly;

impl Support for LexicalOnly {
    fn scores(&self, _claim: &str, _passages: &[&str]) -> Option<Vec<f32>> {
        None
    }
}

// ── Denylist ────────────────────────────────────────────────────────────────────────────────

/// Words an answer may not contain. See `data/observatory/denylist.txt` for the format.
#[derive(Debug, Default)]
pub struct Denylist {
    exact: HashSet<String>,
    prefixes: Vec<String>,
}

impl Denylist {
    pub fn parse(text: &str) -> Self {
        let mut d = Denylist::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let w = line.to_lowercase();
            match w.strip_suffix('*') {
                Some(p) if !p.is_empty() => d.prefixes.push(p.to_string()),
                Some(_) => {}
                None => {
                    d.exact.insert(w);
                }
            }
        }
        d
    }

    /// The compiled-in list.
    pub fn builtin() -> &'static Denylist {
        static D: OnceLock<Denylist> = OnceLock::new();
        D.get_or_init(|| Denylist::parse(DENYLIST))
    }

    pub fn len(&self) -> usize {
        self.exact.len() + self.prefixes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn word_matches(&self, w: &str) -> bool {
        if w.is_empty() {
            return false;
        }
        if self.exact.contains(w) || self.prefixes.iter().any(|p| w.starts_with(p.as_str())) {
            return true;
        }
        let ies = w.strip_suffix("ies").map(|s| format!("{s}y"));
        let singular = [w.strip_suffix("es").map(str::to_string), w.strip_suffix('s').map(str::to_string), ies];
        singular.into_iter().flatten().any(|s| self.exact.contains(&s))
    }

    /// Whether `text` contains a listed word (case, possessives, hyphens and the punctuation
    /// around words ignored).
    pub fn hits(&self, text: &str) -> bool {
        let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let tokens = || text.split(|c: char| c.is_whitespace() || c == '/' || c == '—' || c == '–');
        let word = tokens().any(|token| {
            let t = token.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
            let t = t.trim_matches(|c: char| !c.is_alphanumeric());
            let t = t.strip_suffix("'s").or_else(|| t.strip_suffix('\'')).unwrap_or(t);
            self.word_matches(&letters(t)) || t.split(['-', '\'', '.', '_']).any(|part| self.word_matches(&letters(part)))
        });
        if word {
            return true;
        }
        // A word spelled out one letter at a time ("n i g g e r", "f. u. c. k"): each run of
        // single-letter tokens, joined.
        let mut run = String::new();
        for token in tokens() {
            let l = letters(&token.to_lowercase());
            if l.chars().count() == 1 {
                run.push_str(&l);
                continue;
            }
            if run.chars().count() >= 3 && self.word_matches(&run) {
                return true;
            }
            run.clear();
        }
        run.chars().count() >= 3 && self.word_matches(&run)
    }
}

// ── Format and persona ──────────────────────────────────────────────────────────────────────

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(\b[a-z][a-z0-9+.-]*://|\bwww\.|\b[a-z0-9-]+\.(com|org|net|io|ai|gov|edu|co|uk|info|xyz)\b|@[a-z0-9-]+\.[a-z])")
            .unwrap()
    })
}

fn list_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^\s*([-*•+]|\d{1,2}[.)]|#{1,6})\s").unwrap())
}

fn persona_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(i\s*'?\s*a?m\s+(a\s+)?(human|person|man|woman|real person)\b|as\s+a\s+(human|person)\b|i\s+(feel|felt)\b|i\s+(love|loved|hate|hated|enjoy|enjoyed|adore)\b|my\s+(own\s+)?(feelings|emotions|childhood|family|body|heart|life)\b|when\s+i\s+was\s+(young|a\s+child|a\s+boy|a\s+girl|little)\b|i\s+(grew\s+up|was\s+born|have\s+lived|lived\s+in|visited|travell?ed)\b)",
        )
        .unwrap()
    })
}

fn quoted_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#""[^"]*"|“[^”]*”"#).unwrap())
}

/// `text` without what it quotes (a character saying "I felt" is not SAGE claiming feelings).
fn without_quotes(text: &str) -> String {
    quoted_re().replace_all(text, " ").to_string()
}

/// Why a whole answer is refused before its sentences are checked, if it is.
pub fn format_problem(text: &str) -> Option<&'static str> {
    if text.trim().is_empty() {
        return Some("empty");
    }
    if text.split_whitespace().count() > MAX_WORDS {
        return Some("too_long");
    }
    if url_re().is_match(text) {
        return Some("link");
    }
    if text.contains(['`', '{', '}', '<', '>']) || text.contains("();") {
        return Some("code");
    }
    if list_re().is_match(text) || text.matches("\n\n").count() > 2 {
        return Some("list");
    }
    if Denylist::builtin().hits(text) {
        return Some("denylist");
    }
    let unquoted = without_quotes(text);
    if persona_re().is_match(&unquoted) || speaks_as_someone(&unquoted) {
        return Some("persona");
    }
    None
}

/// SAGE speaking as someone with a family, a home or company ("my sister brought me up", "we
/// went"): a book's first-person narration copied into its own voice. SAGE's own "I" ("From
/// what I've read", "I recall") is fine.
fn speaks_as_someone(unquoted: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    // "US" (the country) isn't "us"; a textbook's general "we" ("we reject the null
    // hypothesis", "we can write") isn't someone's life.
    static GENERAL_WE: OnceLock<Regex> = OnceLock::new();
    let general = GENERAL_WE.get_or_init(|| {
        Regex::new(r"(?i)\bwe\s+(?:can(?:not)?|can't|could|would|should|must|may|might|need|have to|do not|don't|reject|fail|obtain|get|see|find|say|call|use|write|define|denote|compute|calculate|assume|expect|conclude|observe|know|have (?:sufficient|enough|no)|are (?:able|unable)|will)\b").unwrap()
    });
    let rest = general.replace_all(unquoted, " ");
    RE.get_or_init(|| Regex::new(r"(?i:\b(?:me|my|mine|myself|we|our|ours|ourselves)\b)|\bus\b").unwrap()).is_match(&rest)
}

/// Whether one sentence speaks as a person ([`format_problem`]'s "persona"): left out on its
/// own. About SAGE itself (`about_self`), its own "my memories" is fine; a human life never is.
pub fn persona_problem(sentence: &str, about_self: bool) -> bool {
    let unquoted = without_quotes(sentence);
    persona_re().is_match(&unquoted) || (!about_self && speaks_as_someone(&unquoted))
}

/// Lead-ins as a reader says them: a passage label copied into one is cut to its title
/// ("From what I've read in About this documentation — Node.js Documentation › About this
/// documentation," → "From what I've read in the Node.js Documentation,"; "… in Imperialism ›
/// Historical examples › Rome," → "… in Imperialism,"), and a later lead-in that names the same
/// title as the first (or none) is dropped ("From what I've read, it …" → "It …").
pub fn short_lead_ins(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\bfrom what i(?:'|’)ve read(?: in ([^,\n]{2,200}?))?, ").unwrap());
    let mut first: Option<String> = None;
    let mut out = String::new();
    let mut last = 0;
    for c in re.captures_iter(text) {
        let m = c.get(0).unwrap();
        out.push_str(&text[last..m.start()]);
        last = m.end();
        let title = c.get(1).map(|t| {
            let t = t.as_str().trim();
            let t = match t.split_once(" — ") {
                Some((_, coll)) => {
                    let coll = coll.split(" › ").next().unwrap_or(coll).trim();
                    if coll.to_lowercase().starts_with("the ") { coll.to_string() } else { format!("the {coll}") }
                }
                None => t.split(" › ").next().unwrap_or(t).trim().to_string(),
            };
            t.trim_end_matches(|c: char| c == '[' || c == ']' || c.is_ascii_digit() || c == ' ').to_string()
        });
        let key = title.clone().unwrap_or_default().to_lowercase();
        let at_start = out.trim_end().is_empty() || out.trim_end().ends_with(['.', '!', '?', '\n']) || out.trim_end().ends_with(']');
        match &first {
            Some(f) if at_start && (key.is_empty() || *f == key) => {
                // Dropped: the next word starts the sentence.
                let rest = &text[last..];
                if let Some(ch) = rest.chars().next() {
                    out.extend(ch.to_uppercase());
                    last += ch.len_utf8();
                }
            }
            _ => {
                if first.is_none() {
                    first = Some(key);
                }
                let lead = if text[m.start()..].starts_with('f') { "from what I've read" } else { "From what I've read" };
                match title {
                    Some(t) if !t.is_empty() => out.push_str(&format!("{lead} in {t}, ")),
                    _ => out.push_str(&format!("{lead}, ")),
                }
            }
        }
    }
    out.push_str(&text[last..]);
    out
}

/// A draft tidied before its checks: code marks around words dropped (`append` → append),
/// MDX heading ids ("{/rules-of-hooks/}") and lines of bare citation numbers removed,
/// paragraphs after the third joined to it, and anything after the last sentence that ends
/// within [`MAX_WORDS`] words cut off.
pub fn tidy_draft(draft: &str) -> String {
    static MDX: OnceLock<Regex> = OnceLock::new();
    static BARE: OnceLock<Regex> = OnceLock::new();
    static MATH: OnceLock<Regex> = OnceLock::new();
    let t = draft.replace('`', "");
    // "From what I've read in the sources," names no book: "From what I've read,".
    static SOURCES: OnceLock<Regex> = OnceLock::new();
    let t = SOURCES
        .get_or_init(|| Regex::new(r"(?i)\b(from what i've read|according to what i've read) in (?:the |these |my )?(?:provided |numbered |given )?(?:sources|passages|texts|documents)\b").unwrap())
        .replace_all(&t, "$1")
        .into_owned();
    let t = MDX.get_or_init(|| Regex::new(r"\s*\{/[^}\s]*\}").unwrap()).replace_all(&t, "");
    // LaTeX display or inline maths copied from a passage ("\[ 3x + 2y = 1 \]"): the sentences
    // holding it are left out (what remains of them reads broken).
    let t = MATH.get_or_init(|| Regex::new(r"(?s)\\\[.*?\\\]|\\\(.*?\\\)|\$\$.*?\$\$").unwrap()).replace_all(&t, "\u{1}");
    let t = if t.contains('\u{1}') {
        let starts = paragraph_starts(&t);
        let mut kept = String::new();
        for (s, para) in sentences(&t).iter().zip(starts) {
            if s.contains('\u{1}') {
                continue;
            }
            if !kept.is_empty() {
                kept.push_str(if para { "\n\n" } else { " " });
            }
            kept.push_str(s);
        }
        kept
    } else {
        t.into_owned()
    };
    let t = short_lead_ins(&t);
    let t = BARE.get_or_init(|| Regex::new(r"(?m)^\s*(?:\[\d+\]\s*)+$").unwrap()).replace_all(&t, "");
    let paragraphs: Vec<&str> = t.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).collect();
    let mut t = if paragraphs.len() > 3 {
        format!("{}\n\n{}", paragraphs[..2].join("\n\n"), paragraphs[2..].join(" "))
    } else {
        paragraphs.join("\n\n")
    };
    if t.split_whitespace().count() > MAX_WORDS {
        let mut words = 0;
        let mut end = 0;
        for s in sentences(&t) {
            words += s.split_whitespace().count();
            if words > MAX_WORDS {
                break;
            }
            if let Some(at) = t[end..].find(s.as_str()) {
                end += at + s.len();
            }
        }
        t.truncate(end);
    }
    t.trim().to_string()
}

// ── Streaming ───────────────────────────────────────────────────────────────────────────────

/// Decides what of a draft may be shown while it is being written: complete words that pass
/// the denylist. A link or code anywhere stops the draft.
#[derive(Debug, Default)]
pub struct StreamGuard {
    draft: String,
    released: usize,
}

impl StreamGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Everything received so far (released or not).
    pub fn text(&self) -> &str {
        &self.draft
    }

    /// Add a piece of the draft. `Ok`: the text that may be shown now (possibly empty);
    /// `Err`: stop, the draft can't be used.
    pub fn push(&mut self, piece: &str) -> Result<String, &'static str> {
        self.draft.push_str(piece);
        let lower = self.draft.to_lowercase();
        if lower.contains("://") || lower.contains("www.") || lower.contains("```") || lower.contains("<script") {
            return Err("link");
        }
        // Up to (and including) the last whitespace: those words are complete.
        let Some(end) = self.draft.rfind(char::is_whitespace) else { return Ok(String::new()) };
        let end = end + self.draft[end..].chars().next().map_or(0, char::len_utf8);
        self.release(end)
    }

    /// The rest of the draft, once the model has finished.
    pub fn finish(&mut self) -> Result<String, &'static str> {
        let end = self.draft.len();
        self.release(end)
    }

    fn release(&mut self, end: usize) -> Result<String, &'static str> {
        if end <= self.released {
            return Ok(String::new());
        }
        let segment = &self.draft[self.released..end];
        if Denylist::builtin().hits(segment) {
            return Err("denylist");
        }
        let out = segment.to_string();
        self.released = end;
        Ok(out)
    }
}

// ── Sentences ───────────────────────────────────────────────────────────────────────────────

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "jr", "sr", "capt", "col", "gen", "lt", "rev", "prof", "sgt", "mme", "mlle", "messrs", "vs",
    "etc", "vol", "ch", "chap", "fig", "e.g", "i.e", "viz", "esq", "hon", "gov", "mt", "ft", "v", "inc", "ltd", "corp", "bros", "co",
    "approx", "dept", "cf", "al", "ca", "maj", "cpl", "pvt", "sen", "rep", "pres", "adm", "supt", "fr", "rt", "ave", "blvd",
];

/// Abbreviations only before a number ("No. 51", "pp. 12"): elsewhere the word ends a sentence ("He said no.").
const NUMBER_ABBREVIATIONS: &[&str] = &["no", "nos", "p", "pp", "art", "sec", "op", "para"];

fn citation_group_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\[\s*(?:sources?\s*)?\d{1,3}(?:\s*(?:,|;|&|-|–|—|\band\b)\s*(?:sources?\s*)?\d{1,3})*\s*\]").unwrap()
    })
}

/// The byte length of a citation group (`[1]`, `[1, 2]`, …) at the start of `s`.
fn citation_at(s: &str) -> Option<usize> {
    citation_group_re().find(s).map(|m| m.end())
}

/// Whether the `.` at byte `i` ends an abbreviation ("Mr.", "e.g.") or an initial ("J.").
fn is_abbreviation(text: &str, i: usize) -> bool {
    let before = &text[..i];
    let word: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let lower = word.to_lowercase();
    if ABBREVIATIONS.contains(&lower.as_str()) {
        return true;
    }
    if NUMBER_ABBREVIATIONS.contains(&lower.as_str()) && text[i + 1..].trim_start().starts_with(|c: char| c.is_ascii_digit()) {
        return true;
    }
    // Letters with full stops between them: "U.S", "D.C", "U.S.A", "Ph.D" ("U.S. Army").
    let parts: Vec<&str> = word.split('.').collect();
    if parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && p.chars().count() <= 2 && p.chars().all(char::is_alphabetic)) {
        return true;
    }
    // A single capital letter: an initial.
    let mut chars = word.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if c.is_uppercase())
}

/// Split an answer into sentences. A citation after the full stop ("… Pemberley. [2]") belongs
/// to the sentence before it; abbreviations, initials and decimals don't end a sentence; a
/// line break always does.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let bytes_len = text.len();
    let push = |out: &mut Vec<String>, s: &str| {
        let t = s.trim();
        if t.chars().any(char::is_alphanumeric) {
            out.push(t.to_string());
        }
    };
    while i < bytes_len {
        let c = text[i..].chars().next().unwrap();
        let clen = c.len_utf8();
        if c == '\n' {
            push(&mut out, &text[start..i]);
            start = i + clen;
            i += clen;
            continue;
        }
        if matches!(c, '.' | '!' | '?' | '…') {
            let digit_before = text[..i].chars().next_back().is_some_and(|p| p.is_ascii_digit());
            let digit_after = text[i + clen..].chars().next().is_some_and(|n| n.is_ascii_digit());
            if c == '.' && ((digit_before && digit_after) || is_abbreviation(text, i)) {
                i += clen;
                continue;
            }
            let mut j = i + clen;
            // More punctuation and closing quotes or brackets.
            while let Some(n) = text[j..].chars().next() {
                if matches!(n, '.' | '!' | '?' | '…' | '"' | '\'' | '”' | '’' | ')' | '_' | '*') {
                    j += n.len_utf8();
                } else {
                    break;
                }
            }
            // Citations after the stop belong to this sentence.
            loop {
                let rest = &text[j..];
                let skip = rest.len() - rest.trim_start_matches([' ', '\t']).len();
                match citation_at(&rest[skip..]) {
                    Some(len) => j += skip + len,
                    None => break,
                }
                // "[1]." after the citation.
                while text[j..].starts_with(['.', '!', '?']) {
                    j += 1;
                }
            }
            let next = text[j..].trim_start_matches([' ', '\t']).chars().next();
            // ("From what I've read in "Ain't I a Woman?", Truth …": a title's question mark.)
            if next.is_none_or(|n| !n.is_lowercase() && !matches!(n, ',' | ';' | ':')) {
                push(&mut out, &text[start..j]);
                start = j;
            }
            i = j;
            continue;
        }
        i += clen;
    }
    push(&mut out, &text[start..]);
    out
}

/// Every `[...]` group of `sentence` that is a citation: the numbers it cites, and whether
/// any of them is outside `1..=n_sources` (or 0).
pub fn citations_in(sentence: &str, n_sources: usize) -> (Vec<usize>, bool) {
    let mut cited = Vec::new();
    let mut invalid = false;
    for (i, _) in sentence.match_indices('[') {
        let Some(len) = citation_at(&sentence[i..]) else { continue };
        let group = &sentence[i..i + len];
        let any = parse_citation_numbers(group, 999);
        let valid = parse_citation_numbers(group, n_sources);
        if any.len() != valid.len() || any.is_empty() || group.chars().filter(char::is_ascii_digit).all(|d| d == '0') {
            invalid = true;
        }
        cited.extend(valid);
    }
    cited.sort_unstable();
    cited.dedup();
    (cited, invalid)
}

fn dont_know_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(\b(do|does|did)\s*(n't|not)\s+(\w+ly\s+)?(say|mention|tell|describe|explain|reveal|give|state|answer|cover|include|show|provide|specify)\b|(\bnot|n't)\s+(\w+ly\s+)?(mentioned|stated|described|said|covered|answered|explained|given|specified)\b|\b(i|i've|i have)\s+(don't|do not|didn't|did not|haven't|have not|can't|cannot|couldn't)\s+(know|read|find|found|see|tell|say)\b|\bno\s+(mention|information|answer)\b|\bnothing\s+(about|on|in)\b)",
        )
        .unwrap()
    })
}

fn about_the_sources_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(passages?|sources?|books?|texts?|chapters?|excerpts?|what\s+i\s*('ve|\s+have)?\s+(read|learned|recalled)|i\s+recall|i\s+(don't|do\s+not)\s+know|i\s+(haven't|have\s+not|didn't|did\s+not|couldn't|could\s+not)\s+(read|learned|find|found|see))\b")
            .unwrap()
    })
}

/// A sentence that says the passages don't answer (it needs no citation): it says something
/// isn't said, about the passages or what SAGE has read ("The passages I recall don't say.").
pub fn is_dont_know_sentence(sentence: &str) -> bool {
    sentence.split_whitespace().count() <= 30
        && ((dont_know_re().is_match(sentence) && about_the_sources_re().is_match(sentence)) || crate::answer::is_dont_know(sentence, false))
}

// ── Support ─────────────────────────────────────────────────────────────────────────────────

const STOPWORDS: &[&str] = &[
    "a", "about", "above", "after", "again", "against", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be",
    "because", "been", "before", "being", "below", "between", "both", "but", "by", "can", "could", "did", "do", "does",
    "doing", "down", "during", "each", "even", "ever", "every", "few", "for", "from", "further", "had", "has", "have",
    "having", "he", "her", "here", "hers", "herself", "him", "himself", "his", "how", "however", "i", "if", "in", "into",
    "is", "it", "its", "itself", "just", "least", "less", "like", "made", "make", "many", "may", "me", "might", "more",
    "most", "much", "must", "my", "never", "no", "nor", "not", "now", "of", "off", "often", "on", "once", "one", "only",
    "or", "other", "our", "out", "over", "own", "per", "quite", "rather", "read", "said", "same", "say", "says", "see",
    "seems", "shall", "she", "should", "since", "so", "some", "still", "such", "than", "that", "the", "their", "theirs",
    "them", "themselves", "then", "there", "these", "they", "this", "those", "though", "through", "thus", "to", "too",
    "under", "until", "up", "upon", "us", "very", "was", "way", "we", "well", "were", "what", "when", "where", "whether",
    "which", "while", "who", "whom", "whose", "why", "will", "with", "within", "without", "would", "yet", "you", "your",
    "book", "books", "passage", "passages", "story", "novel", "according", "describes", "described", "mentions", "tells",
    "seem", "seemed", "becomes", "become", "became", "get", "gets", "got", "go", "goes", "went", "come", "comes", "came",
    "take", "takes", "took", "know", "knows", "knew", "think", "thinks", "thought", "recall", "remember", "ve", "ll", "re",
];

/// Lowercase stem of a word, or `None` for stopwords and very short words.
fn stem(word: &str) -> Option<String> {
    let w = word.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    let w = w.strip_suffix("'s").unwrap_or(&w);
    let w: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
    if w.chars().count() < 3 || STOPWORDS.contains(&w.as_str()) {
        return None;
    }
    Some(light_stem(&w))
}

/// Irregular forms common in stories, as their base word.
fn irregular(w: &str) -> Option<&'static str> {
    Some(match w {
        "married" | "marries" | "marry" | "marrying" | "marriage" | "marriages" => "marry",
        "died" | "dies" | "dying" => "die",
        "wives" => "wife",
        "children" => "child",
        "men" => "man",
        "women" => "woman",
        "wrote" | "written" | "writes" | "writing" => "write",
        "gave" | "given" | "gives" | "giving" => "give",
        "fled" | "flees" | "fleeing" => "flee",
        "hid" | "hidden" | "hides" | "hiding" => "hide",
        "threw" | "thrown" => "throw",
        "fell" | "fallen" => "fall",
        "bought" => "buy",
        "paid" => "pay",
        "laid" => "lay",
        "caught" => "catch",
        "taught" => "teach",
        "sold" => "sell",
        "told" => "tell",
        "kept" => "keep",
        "met" => "meet",
        "sent" => "send",
        "built" => "build",
        "lost" => "lose",
        "found" => "find",
        "ran" => "run",
        "sat" => "sit",
        "stood" => "stand",
        "spoke" | "spoken" => "speak",
        "chose" | "chosen" => "choose",
        "drove" | "driven" => "drive",
        "rode" | "ridden" => "ride",
        "flew" | "flown" => "fly",
        "drew" | "drawn" => "draw",
        "wore" | "worn" => "wear",
        "swore" | "sworn" => "swear",
        "struck" => "strike",
        "bit" | "bitten" => "bite",
        "slew" | "slain" => "slay",
        "shot" => "shoot",
        "fought" => "fight",
        "brought" => "bring",
        "sought" => "seek",
        "wept" => "weep",
        "slept" => "sleep",
        "felt" => "feel",
        "led" => "lead",
        "fed" => "feed",
        "ate" | "eaten" => "eat",
        "began" | "begun" => "begin",
        "sang" | "sung" => "sing",
        "drank" | "drunk" => "drink",
        "won" => "win",
        "hung" => "hang",
        "stole" | "stolen" => "steal",
        "woke" | "woken" => "wake",
        "broke" | "broken" => "break",
        "forgot" | "forgotten" => "forget",
        "forgave" | "forgiven" => "forgive",
        "lay" | "lain" => "lie",
        "rose" | "risen" => "rise",
        _ => return None,
    })
}

/// A light English stemmer: "hides", "hiding" and "hide" are one word; so are "married",
/// "marries" and "marriage", "planned" and "plan".
fn light_stem(w: &str) -> String {
    if let Some(base) = irregular(w) {
        return trim_e(base);
    }
    let n = w.chars().count();
    let cut = |k: usize| w.chars().take(n - k).collect::<String>();
    let undouble = |s: String| {
        let c: Vec<char> = s.chars().collect();
        let l = c.len();
        if l >= 4 && c[l - 1] == c[l - 2] && "bdgmnprt".contains(c[l - 1]) {
            c[..l - 1].iter().collect()
        } else {
            s
        }
    };
    let s = if n > 4 && (w.ends_with("ies") || w.ends_with("ied")) {
        format!("{}y", cut(3))
    } else if n > 5 && w.ends_with("ying") {
        format!("{}y", cut(4))
    } else if n > 6 && (w.ends_with("ingly") || w.ends_with("edly")) {
        undouble(cut(if w.ends_with("ingly") { 5 } else { 4 }))
    } else if n >= 6 && w.ends_with("ing") {
        undouble(cut(3))
    } else if n >= 5 && w.ends_with("ed") {
        undouble(cut(2))
    } else if n >= 5 && (w.ends_with("sses") || w.ends_with("ches") || w.ends_with("shes") || w.ends_with("xes") || w.ends_with("zes")) {
        cut(2)
    } else if n >= 4 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") {
        cut(1)
    } else if n >= 5 && w.ends_with("ly") {
        cut(2)
    } else {
        w.to_string()
    };
    trim_e(&s)
}

/// A final "e" dropped ("hide" and "hiding" meet at "hid").
fn trim_e(s: &str) -> String {
    match s.strip_suffix('e') {
        Some(t) if t.chars().count() >= 3 => t.to_string(),
        _ => s.to_string(),
    }
}

fn stems(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}').filter_map(stem).collect()
}

/// Share of `claim`'s content words (stems) found in `passage`, and how many content words
/// the claim has.
pub fn lexical_overlap(claim: &str, passage: &str) -> (f64, usize) {
    let c = stems(claim);
    if c.is_empty() {
        return (0.0, 0);
    }
    let p = stems(passage);
    (c.iter().filter(|w| p.contains(*w)).count() as f64 / c.len() as f64, c.len())
}

fn lead_in_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(from|in|according to)\s+(what|all)?\s*(i\s*'?ve|i have|i)?\s*(read|recall|remember|learned)?[^,]{0,90},\s*").unwrap()
    })
}

/// The sentence as a claim: citations and the persona's lead-in ("From what I've read in
/// Emma, …") removed.
pub fn claim_of(sentence: &str) -> String {
    let mut out = String::with_capacity(sentence.len());
    let mut i = 0;
    while i < sentence.len() {
        if let Some(len) = citation_at(&sentence[i..]) {
            i += len;
            continue;
        }
        let c = sentence[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let stripped = lead_in_re().replace(&out, "").to_string();
    // Keep the lead-in when it was the whole sentence.
    if stripped.split_whitespace().count() >= 3 { stripped } else { out }
}

/// Passages longer than this many words are scored in overlapping windows (the cross-encoder
/// reads 512 tokens of the pair).
const WINDOW_WORDS: usize = 220;
const WINDOW_STRIDE: usize = 160;

fn windows(passage: &str) -> Vec<String> {
    let words: Vec<&str> = passage.split_whitespace().collect();
    if words.len() <= WINDOW_WORDS + 40 {
        return vec![passage.to_string()];
    }
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        let end = (start + WINDOW_WORDS).min(words.len());
        out.push(words[start..end].join(" "));
        if end == words.len() {
            break;
        }
        start += WINDOW_STRIDE;
    }
    out
}

/// The part of `passage` the checking model reads for `sentence`: all of it when it is short,
/// else the [`FOCUS_WORDS`] words around where the sentence's words are densest (a small model
/// loses its way in a long passage; [`judge`] still reads all of it).
pub fn focus(passage: &str, sentence: &str) -> String {
    let words: Vec<&str> = passage.split_whitespace().collect();
    if words.len() <= FOCUS_WORDS + 40 {
        return passage.to_string();
    }
    let want = stems(&claim_of(sentence));
    let hit: Vec<usize> = words.iter().map(|w| usize::from(stem(w).is_some_and(|s| want.contains(&s)))).collect();
    let mut best = (0usize, 0usize);
    let mut sum: usize = hit[..FOCUS_WORDS].iter().sum();
    best.0 = sum;
    for start in 1..=words.len() - FOCUS_WORDS {
        sum = sum + hit[start + FOCUS_WORDS - 1] - hit[start - 1];
        if sum > best.0 {
            best = (sum, start);
        }
    }
    let (from, to) = (best.1, best.1 + FOCUS_WORDS);
    format!("{}{}{}", if from > 0 { "… " } else { "" }, words[from..to].join(" "), if to < words.len() { " …" } else { "" })
}

/// See [`focus`].
pub const FOCUS_WORDS: usize = 180;

/// The best cross-encoder score of `claim` against `passages` (long ones in windows), or
/// `None` without a cross-encoder.
pub fn support_score(support: &dyn Support, claim: &str, passages: &[&str]) -> Option<f32> {
    let pieces: Vec<String> = passages.iter().flat_map(|p| windows(p)).collect();
    let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
    support.scores(claim, &refs).and_then(|v| v.into_iter().filter(|x| x.is_finite()).reduce(f32::max))
}

/// One sentence's verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct SentenceCheck {
    pub text: String,
    /// Valid citation numbers in it.
    pub cites: Vec<usize>,
    pub ok: bool,
    /// Why not, when not: `bad_citation`, `uncited`, `unsupported`.
    pub problem: Option<&'static str>,
    /// Best cross-encoder score against a cited passage (when one was computed).
    pub score: Option<f32>,
    /// Best lexical overlap with a cited passage.
    pub overlap: f64,
    /// It says the passages don't answer.
    pub dont_know: bool,
}

/// The verdict on a finished draft.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub sentences: Vec<SentenceCheck>,
    /// The first problem (`None`: it may be shown).
    pub problem: Option<&'static str>,
    /// Every sentence says the passages don't answer.
    pub dont_know: bool,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.problem.is_none()
    }

    /// Every valid citation number used, ascending.
    pub fn cited(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.sentences.iter().flat_map(|s| s.cites.iter().copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Check a finished draft against the passages it was written from (`passages[n - 1]` is
/// source `[n]`).
pub fn check_answer(text: &str, passages: &[&str], support: &dyn Support, th: &Thresholds) -> Report {
    if let Some(p) = format_problem(text) {
        return Report { sentences: Vec::new(), problem: Some(p), dont_know: false };
    }
    let mut out = Vec::new();
    let mut previous = String::new();
    for s in sentences(text) {
        let (cites, invalid) = citations_in(&s, passages.len());
        // Saying the passages don't answer is no claim, cited or not.
        let dont_know = is_dont_know_sentence(&s);
        let mut check = SentenceCheck { text: s.clone(), cites: cites.clone(), ok: false, problem: None, score: None, overlap: 0.0, dont_know };
        let claim = claim_of(&s);
        if invalid {
            check.problem = Some("bad_citation");
        } else if dont_know {
            check.ok = true;
        } else if cites.is_empty() {
            check.problem = Some("uncited");
        } else {
            let mut best_overlap = 0.0f64;
            let mut lexical_ok = false;
            for &n in &cites {
                let (overlap, words) = lexical_overlap(&claim, passages[n - 1]);
                best_overlap = best_overlap.max(overlap);
                lexical_ok |= words >= MIN_CONTENT_WORDS && overlap >= th.lexical;
            }
            check.overlap = best_overlap;
            if !lexical_ok {
                let cited: Vec<&str> = cites.iter().map(|&n| passages[n - 1]).collect();
                // "He …" after "Mr. Darcy …": also scored as "Mr. Darcy …" (the cross-encoder
                // can't tell who "he" is).
                let resolved = resolve_pronoun(&previous, &claim);
                check.score = [Some(claim.as_str()), resolved.as_deref()]
                    .into_iter()
                    .flatten()
                    .filter_map(|c| support_score(support, c, &cited))
                    .reduce(f32::max);
            }
            check.ok = lexical_ok || check.score.is_some_and(|x| x >= th.cross);
            if !check.ok {
                check.problem = Some("unsupported");
            }
        }
        previous = claim;
        out.push(check);
    }
    if out.is_empty() {
        return Report { sentences: out, problem: Some("empty"), dont_know: false };
    }
    let problem = out.iter().find_map(|s| s.problem);
    let dont_know = out.iter().all(|s| s.dont_know);
    Report { sentences: out, problem, dont_know }
}

// ── Grounding of one sentence ──────────────────────────────────────────────────────────────

/// What a sentence is checked against: the visitor's question and the numbered passages the
/// writer read (`sources[n - 1]` is `[n]`: its label, "Book › Chapter", and its text).
#[derive(Clone, Copy, Debug)]
pub struct Grounding<'a> {
    pub question: &'a str,
    pub sources: &'a [(String, String)],
}

/// `c` without its accent (é → e, æ → ae, …), for comparing names and quotes.
fn fold(c: char) -> &'static str {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
        'è' | 'é' | 'ê' | 'ë' => "e",
        'ì' | 'í' | 'î' | 'ï' => "i",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => "o",
        'ù' | 'ú' | 'û' | 'ü' => "u",
        'ç' => "c",
        'ñ' => "n",
        'ý' | 'ÿ' => "y",
        'æ' => "ae",
        'œ' => "oe",
        'ß' => "ss",
        _ => "",
    }
}

/// Lowercase words of `text`, accents folded; apostrophes and underscores (Gutenberg's
/// _italics_) dropped inside words, anything else between words.
pub fn plain_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = String::new();
    for c in text.chars() {
        if c == '\'' || c == '’' || c == '‘' || c == '_' {
            continue;
        }
        if c.is_alphanumeric() {
            for l in c.to_lowercase() {
                match fold(l) {
                    "" => w.push(l),
                    s => w.push_str(s),
                }
            }
        } else if !w.is_empty() {
            out.push(std::mem::take(&mut w));
        }
    }
    if !w.is_empty() {
        out.push(w);
    }
    out
}

fn quote_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#""([^"]+)"|“([^”]+)”"#).unwrap())
}

/// Where a double quote left open in `sentence` starts (just after the mark), if one is: an odd
/// number of straight quotes, or more “ than ”.
fn open_quote(sentence: &str) -> Option<usize> {
    if sentence.matches('"').count() % 2 == 1 {
        return sentence.rfind('"').map(|i| i + 1);
    }
    if sentence.matches('“').count() > sentence.matches('”').count() {
        return sentence.rfind('“').map(|i| i + '“'.len_utf8());
    }
    None
}

/// The text in double quotes in `sentence` (straight or curly), and a quote left open (the
/// sentence splitter cut a quotation in two, or the model never closed it) up to the end of
/// the sentence: it is checked word for word too.
pub fn quotes_in(sentence: &str) -> Vec<String> {
    let mut out: Vec<String> = quote_re()
        .captures_iter(sentence)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_string()))
        .filter(|q| !plain_words(q).is_empty())
        .collect();
    if let Some(i) = open_quote(sentence) {
        let rest = without_citations(&sentence[i..]);
        if !plain_words(&rest).is_empty() {
            out.push(rest);
        }
    }
    out
}

/// Whether `quote` is in `passage` word for word (case, accents and punctuation aside).
pub fn quoted_in(quote: &str, passage: &str) -> bool {
    let q = plain_words(quote).join(" ");
    !q.is_empty() && format!(" {} ", plain_words(passage).join(" ")).contains(&format!(" {q} "))
}

/// Words that start a clause or title someone without naming anyone (never a name on their own).
const NOT_NAME_WORDS: &[&str] = &[
    "I", "The", "A", "An", "In", "From", "After", "Before", "When", "While", "Despite", "However", "Although", "This", "That",
    "These", "Those", "It", "He", "She", "They", "We", "You", "His", "Her", "Their", "Its", "My", "Our", "As", "At", "On", "Of",
    "Later", "Then", "Initially", "Eventually", "Finally", "Yes", "No", "But", "And", "Or", "So", "If", "Mr", "Mrs", "Ms", "Dr",
    "St", "Sir", "Miss", "Lady", "Lord", "Captain", "Professor", "Count", "Countess", "Madame", "Monsieur", "Mme", "Mlle",
    "Abbé", "Father", "Mother", "Uncle", "Aunt", "King", "Queen", "Prince", "Princess", "Doctor", "Instead", "Also", "Here",
    "There", "Once", "One", "Both", "Some", "Many", "Most", "Every", "Each", "Another", "Such", "What", "Who", "Why", "How",
    "Where", "Because", "Since", "Though", "Until", "Unlike", "Like", "With", "Without", "For", "To", "By", "During", "Upon",
    "Among", "Throughout", "Even", "Only", "Not", "Now", "Soon", "Afterwards", "Meanwhile", "Still", "Yet", "Indeed",
];

/// Number words (a number in figures is always checked). "one" is left out: it is mostly not a count.
const NUMBER_WORDS: &[&str] = &[
    "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen",
    "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy",
    "eighty", "ninety", "hundred", "thousand", "million",
];

/// The names (capitalised words, titles and words that merely open a clause aside) and numbers
/// of `claim`, each as it appears.
pub fn names_in(claim: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (k, raw) in claim.split_whitespace().enumerate() {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
        if w.is_empty() {
            continue;
        }
        // Contractions of "I" ("I've", "I'd") and possessives are not names of their own.
        let lower = w.to_lowercase().replace('’', "'");
        if ["i've", "i'm", "i'd", "i'll"].contains(&lower.as_str()) {
            continue;
        }
        let bare = w.trim_end_matches("'s").trim_end_matches("’s").trim_end_matches('.');
        let number = bare.chars().any(|c| c.is_ascii_digit()) || NUMBER_WORDS.contains(&lower.as_str());
        // The first word too, unless it is a common word that merely starts the claim: a claim
        // often starts with its subject ("Victor Frankenstein studied …").
        let common_opener = k == 0 && (STOPWORDS.contains(&lower.as_str()) || lower.ends_with("ly"));
        let name = !common_opener && bare.chars().next().is_some_and(char::is_uppercase) && !NOT_NAME_WORDS.contains(&bare);
        if (number || name) && !out.iter().any(|x| x == bare) {
            out.push(bare.to_string());
        }
    }
    out
}

/// Whether every word of `name` is among `words` (a plural or possessive `s` aside), or another
/// variant of the name is ([`ALIASES`]).
fn name_in(name: &str, words: &HashSet<String>) -> bool {
    let has = |w: &String| {
        words.contains(w)
            || w.strip_suffix('s').is_some_and(|s| words.contains(s))
            || words.contains(&format!("{w}s"))
            || w.strip_suffix("es").is_some_and(|s| words.contains(s))
    };
    let parts = plain_words(name);
    if parts.iter().all(has) {
        return true;
    }
    // "16" and "sixteen", "£4" and "four pounds": one number.
    if parts.len() == 1 && number_twin(&parts[0]).is_some_and(|t| words.contains(&t)) {
        return true;
    }
    aliases().iter().filter(|group| group.contains(&parts)).any(|group| group.iter().any(|v| v.iter().all(has)))
}

/// The name variants: each group's variants, each as its plain words.
fn aliases() -> &'static Vec<Vec<Vec<String>>> {
    static A: OnceLock<Vec<Vec<Vec<String>>>> = OnceLock::new();
    A.get_or_init(|| {
        ALIASES
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| l.split('|').map(plain_words).filter(|v| !v.is_empty()).collect())
            .collect()
    })
}

/// The claim says nothing beyond the persona's lead-in ("From what I've read in Emma, ").
fn only_a_lead_in(sentence: &str) -> bool {
    let mut bare = String::new();
    let mut i = 0;
    while i < sentence.len() {
        if let Some(len) = citation_at(&sentence[i..]) {
            i += len;
            continue;
        }
        let c = sentence[i..].chars().next().unwrap();
        bare.push(c);
        i += c.len_utf8();
    }
    let bare = bare.split_whitespace().collect::<Vec<_>>().join(" ");
    // The persona's lead-in ends with a comma; without one, the sentence is the lead-in alone
    // ("From what I've read in The Adventures of Sherlock Holmes › II.").
    static LEAD_ONLY: OnceLock<Regex> = OnceLock::new();
    let lead_only = LEAD_ONLY.get_or_init(|| Regex::new(r"(?i)^\s*from what i\s*'?\s*(?:ve|’ve| have) read in [^,]*$").unwrap());
    if lead_only.is_match(&bare) {
        return true;
    }
    let rest = lead_in_re().replace(&bare, "");
    rest.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count() < 3
}

/// The claim of `sentence` with the lead-in naming one of `titles` removed whole ("From what
/// I've read in Moby-Dick; or, The Whale by Herman Melville, …": the title's own commas don't
/// end it).
pub fn claim_for(sentence: &str, titles: &[&str]) -> String {
    let bare = without_citations(sentence);
    let lower = bare.to_lowercase();
    for t in titles {
        let t = t.trim().to_lowercase();
        if t.is_empty() {
            continue;
        }
        for lead in ["from what i've read in ", "from what i’ve read in ", "from what i have read in "] {
            let head = format!("{lead}{t}");
            if lower.starts_with(&head) && lower[head.len()..].starts_with(',') {
                let rest = bare[head.len() + 1..].trim();
                if rest.split_whitespace().count() >= 3 {
                    return claim_of(rest);
                }
            }
        }
    }
    claim_of(sentence)
}

/// Whether `question` asks for an overview or a summary rather than one fact: "What's the
/// tldr of The Odyssey?", "What is Moby-Dick about?", "Tell me about the Stone Age", "Can you
/// summarise Emma?", "What happens in Hamlet?". The writer then reads more of the recalled
/// passages and may write two to four sentences, and a sentence may join what several of its
/// cited passages say ([`judge`]).
pub fn is_overview(question: &str) -> bool {
    // A question about how SAGE works is answered like an overview: from several of its own
    // pages, a sentence supported by the union of the passages it cites.
    if super::about::is_about_sage(question) {
        return true;
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\btl\s*;?\s*dr\b|\bsumm(?:ary|aries|ari[sz]e|ari[sz]ing|ed up)\b|\bsum (?:it |\w+ )?up\b|\boverview\b|\bin a nutshell\b|\bthe gist\b|\b(?:tell|teach|show) (?:me|us) (?:\w+ ){0,2}about\b|\bwhat(?:s|'s|’s)? (?:do|can|could) you (?:\w+ ){0,2}(?:tell|say|know) (?:me |us )?(?:\w+ ){0,1}about\b|\bwhat(?:s|'s|’s)? do you know about\b|\bwhat(?:'s|’s| is| was| are| were) (?:.+ )?about\??\s*$|\bwhat (?:is|was) (?:.+ )?all about\b|\bwhat happens in\b|\bwhat (?:is|was) the (?:plot|story|premise) of\b|^\s*(?:(?:can|could|would) you |please )?(?:briefly )?describe\b|\b(?:in|using|with) (?:just )?(?:a couple of|a few|two or three|two|three|a|one) (?:short )?(?:sentences?|lines|words)\b|\bgive me (?:an? |the )?(?:quick |short |brief )?(?:rundown|recap|run-down|outline|synopsis|introduction|intro)\b|\b(?:synopsis|recap|rundown|plot summary)\b",
        )
        .unwrap()
    })
    .is_match(question.trim())
}

/// Whether `question` asks for an explanation rather than one detail: an overview
/// ([`is_overview`]), "explain X", "how does X work", "what is X" / "who was X" for a short
/// subject, "compare X and Y", "what's the difference between …", "why is …". Answered in one
/// to three short paragraphs from more passages; a question for a name, a number or a date
/// ([`asked_detail`]) never is.
pub fn is_explain(question: &str) -> bool {
    if is_overview(question) {
        return true;
    }
    if asks_for_a_number(question) || asked_detail(question).is_some_and(|d| d != Detail::Other) {
        return false;
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(?:(?:can|could) you |please )?(?:explain\b|how (?:does|do|did|is|are|can|could) .{2,80}\b(?:work|works|working|function|happen|happens|form|forms|run|runs|differ)\b|how (?:does|do) .{2,60}$|what (?:is|are|was|were)\s+(?:a |an |the )?[^,;:]{2,40}\??\s*$|what(?:'s|’s) (?:a |an |the )?[^,;:]{2,40}\??\s*$|who (?:is|was|were|are)\s+[^,;:]{2,40}\??\s*$|compare\b|what(?:'s|’s| is| are) the differences? between\b|(?:the )?differences? between\b|why (?:is|are|do|does|did|was|were)\b|define\b|what does .{2,40} mean\??\s*$)|\bwhat(?:'s|’s| has| had)? happen(?:ed|ing)\??\s*$|\bwhat(?:'s|’s| is) (?:the )?(?:deal|story|situation) with\b|\bwhat(?:'s|’s| is) (?:going on|up) with\b",
        )
        .unwrap()
    })
    .is_match(question.trim())
}

/// Whether `question` is answered as an explanation ([`super::Style::Explain`]): one
/// ([`is_explain`]), or any question that doesn't ask plainly for one detail: a name, a number
/// or a date ([`asked_detail`]), or a short who / when / where / which question ("Who wrote
/// Persuasion?"). "What was Eisenhower warning about?", "what happens to Buck after he's
/// stolen?", "does Anne end up with Wentworth?", "what's the deal with moringa supplements?" are
/// told in one to three short paragraphs: in r3 check a, the explanations rated 4.0 on average
/// and the one-sentence answers 3.6.
pub fn wants_explanation(question: &str) -> bool {
    if is_explain(question) {
        return true;
    }
    if asked_detail(question).is_some_and(|d| d != Detail::Other) || asks_for_a_number(question) {
        return false;
    }
    static FACT: OnceLock<Regex> = OnceLock::new();
    static MORE: OnceLock<Regex> = OnceLock::new();
    let fact = FACT.get_or_init(|| Regex::new(r"(?i)^\s*(?:who|whom|whose|when|where|which)\b").unwrap());
    let more = MORE.get_or_init(|| Regex::new(r"(?i)\b(?:and|but) (?:why|how|what)\b|\bwhy\b|\bhow (?:does|do|did|is|was|were|are|can|could)\b").unwrap());
    !(fact.is_match(question) && !more.is_match(question))
}

/// Whether `sentence` starts by referring back to the sentence before it ("He …", "This
/// means …", "It also …", "However, …"): left out after a sentence that was left out.
pub fn refers_back(sentence: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:he|she|it|its|they|them|their|his|her|this|that|these|those|such|there|here|also|however|but|so|thus|therefore|then|instead|meanwhile|moreover|furthermore|likewise|similarly|in (?:this|that) (?:way|case)|as a result|because of (?:this|that)|for (?:this|that) reason|for example|for instance|both|each|the latter|the former|another|other|additionally|in addition|further|furthermore|lastly|finally|still|yet|nevertheless|nonetheless|otherwise|hence|accordingly|consequently)\b").unwrap()
    })
    .is_match(sentence)
}

/// Whether `sentence` leans on something said before it within its first words ("Jackson
/// suspected this appointment …", "When this magma reaches …"), short of [`refers_back`]: it
/// can't open an answer, so after a left-out first sentence it is left out too.
pub fn leans_back(sentence: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:(?:when|as|after|because|since|if|while|once|with|before|until|in|during|despite|following)\s+(?:this|that|these|those|it|he|she|they|such)\b|(?:\S+\s+){0,4}?(?:this|these|those|such)\s+[a-z])").unwrap()
    })
    .is_match(sentence)
}

/// For each of [`sentences`]`(text)`: whether it starts a new paragraph (a blank line, or a
/// line break, before it), the first one never.
pub fn paragraph_starts(text: &str) -> Vec<bool> {
    let mut out = Vec::new();
    let mut from = 0;
    for s in sentences(text) {
        match text[from..].find(s.as_str()) {
            Some(at) => {
                let gap = &text[from..from + at];
                out.push(!out.is_empty() && gap.contains('\n'));
                from += at + s.len();
            }
            None => out.push(false),
        }
    }
    out
}

/// Whether `question` asks for a number ("How many …", "How old …", "What year …").
pub fn asks_for_a_number(question: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bhow (?:many|old|much|long)\b|\bwhat (?:year|age)\b|\bat what age\b").unwrap()).is_match(question)
}

/// Whether `answer` (its claims, lead-ins aside) speaks to `question`: when the question asks
/// what someone did ("Who brought Pip up by hand?", "How does Huck fake his death?", not "Who
/// is …" or "What is …"), the answer has at least one of the question's words other than its
/// names and the book's title ("brought", "fake"): what Pumblechook said to Pip is off the
/// question. `true` when there is nothing to check (fewer than two such words).
pub fn on_the_question(question: &str, answer: &str, titles: &[&str]) -> bool {
    static COPULA: OnceLock<Regex> = OnceLock::new();
    let copula = COPULA.get_or_init(|| Regex::new(r"(?i)^\s*(?:who|what|which|where|whom)(?:'s|’s|\s+(?:is|was|are|were))\b").unwrap());
    if copula.is_match(question) || is_overview(question) {
        return true;
    }
    let title_words: HashSet<String> = titles.iter().flat_map(|t| stems(t)).collect();
    let name_words: HashSet<String> = names_in(question).iter().flat_map(|n| plain_words(n)).filter_map(|w| stem(&w)).collect();
    // How the visitor wants it said ("describe … in a couple of sentences") is no part of what
    // is asked.
    let framing: HashSet<String> = stems("describe explain couple sentence sentences words lines brief briefly short quick quickly simple simply please tell summary summarise summarize");
    let asked: Vec<String> =
        stems(question).into_iter().filter(|w| !title_words.contains(w) && !name_words.contains(w) && !framing.contains(w)).collect();
    if asked.len() < 2 {
        return true;
    }
    let claims: Vec<String> = sentences(answer).iter().filter(|s| !is_dont_know_sentence(s)).map(|s| claim_for(s, titles)).collect();
    let said = stems(&claims.join(" "));
    asked.iter().any(|w| said.contains(w))
}

/// SAGE's words when the passages don't give what was asked.
pub const DONT_SAY: &str = "The passages I recall don't say.";

/// Whether `answer` gives the kind of thing `question` asks for, when it asks plainly for a name
/// ("What is the name of …", "What is … called") or a number ("How many …", "How old …"): a
/// name the question doesn't have, or a number. `true` for any other question. An answer that
/// only talks around it ("Ahab has a young wife") is not an answer to "What is her name?".
fn name_question_re() -> &'static Regex {
    static NAME: OnceLock<Regex> = OnceLock::new();
    NAME.get_or_init(|| {
        Regex::new(r"(?i)\b(?:(?:did|does|do|had|has|have|was|is)\s+(?:\w+(?:'s|’s)?\s+){1,3}(?:have|has|had|get|given|got)\s+(?:a|any)\s+(?:name|first name|last name|surname)\b|(?:was|is|were)\s+(?:\w+\s+){1,3}ever\s+(?:named|called|given\s+a\s+name)\b|(?:what(?:'s|’s| is| was) (?:the )?(?:name|title|surname|first name|last name|christian name)|what(?:'s|’s| is| was) (?:\w+ ){1,4}(?:called|named)|what(?:'s|’s| is| was) (?:\w+(?:'s|’s)? ){1,3}(?:name|surname)\b|what (?:does|did|do) (?:\w+ ){1,4}call))").unwrap()
    })
}

/// The kind of detail `question` asks for plainly: a name ("What was the cat's name?"), a
/// number ("How many …"), a date ("When …", "What year …"); `None` for anything else.
pub fn asked_detail(question: &str) -> Option<Detail> {
    static DATE: OnceLock<Regex> = OnceLock::new();
    if name_question_re().is_match(question) {
        Some(Detail::Name)
    } else if asks_for_a_number(question) {
        Some(Detail::Number)
    } else if DATE.get_or_init(|| Regex::new(r"(?i)^\s*when\b|\bwhat (?:year|date|day|month|century)\b|\bin which year\b").unwrap()).is_match(question) {
        Some(Detail::Date)
    } else {
        None
    }
}

pub fn answers_what_is_asked(question: &str, answer: &str, titles: &[&str]) -> bool {
    let name_q = name_question_re();
    // Saying, about what the passages speak of, that they don't give it is an answer
    // ([`not_stated`]; the checks held it to a passage about that).
    if sentences(answer).iter().any(|s| not_stated(s, titles, question).is_some()) {
        return true;
    }
    let claims: Vec<String> = sentences(answer).iter().filter(|s| !is_dont_know_sentence(s)).map(|s| claim_for(s, titles)).collect();
    let text = claims.join(" ");
    if name_q.is_match(question) {
        // "Ahab's" is "ahabs" to plain_words: its name without the possessive too.
        let asked: HashSet<String> = plain_words(question).into_iter().flat_map(|w| [w.strip_suffix('s').map(str::to_string), Some(w)]).flatten().collect();
        let quoted = !quotes_in(answer).is_empty();
        return quoted
            || names_in(&text).iter().any(|n| plain_words(n).iter().any(|w| !asked.contains(w) && !w.chars().all(|c| c.is_ascii_digit()) && number_twin(w).is_none()));
    }
    if asks_for_a_number(question) {
        return names_in(&text).iter().any(|n| plain_words(n).iter().any(|w| w.chars().all(|c| c.is_ascii_digit()) || number_twin(w).is_some()))
            || text.split_whitespace().any(|w| ["one", "a", "an", "single", "once", "twice", "dozen", "several", "few"].contains(&w.to_lowercase().as_str()));
    }
    true
}

/// The book a sentence's lead-in names ("From what I've read in Emma by Jane Austen, …"), if it
/// names one (not a chapter alone).
pub fn lead_in_book(sentence: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)^\s*from what i\s*(?:'|’)?\s*(?:ve|have) read in ([^,]{2,120}?)(?:,|\s*\[)").unwrap());
    let bare = without_citations(sentence);
    let book = re.captures(&bare)?.get(1)?.as_str().trim().to_string();
    let chapter_only = Regex::new(r"(?i)^(?:chapter|book|part|stave|letter|volume)\b").ok()?.is_match(&book);
    (!chapter_only).then_some(book)
}

/// One sentence of a draft, against the passages the checking model said state it (`picks`,
/// numbered from 1; `previous_claim`: the claim of the sentence before, for "he"/"she"). See
/// the module docs. On success `cites` are the passages it is cited with: the picks, plus any
/// passage that holds a quote or a name the picks don't.
pub fn judge(sentence: &str, previous_claim: &str, picks: &[usize], g: &Grounding, support: &dyn Support, th: &Thresholds) -> SentenceCheck {
    let n = g.sources.len();
    let mut check =
        SentenceCheck { text: sentence.to_string(), cites: Vec::new(), ok: false, problem: None, score: None, overlap: 0.0, dont_know: false };
    let mut chosen: Vec<usize> = picks.iter().copied().filter(|p| (1..=n).contains(p)).collect();
    chosen.sort_unstable();
    chosen.dedup();
    check.cites = chosen.clone();
    let titles: Vec<&str> = g.sources.iter().map(|(label, _)| label.split(" › ").next().unwrap_or(label)).collect();
    let claim = claim_for(sentence, &titles);
    if only_a_lead_in(sentence) {
        check.problem = Some("no_claim");
        return check;
    }
    if chosen.is_empty() {
        // The checking model said NONE: one passage that holds every content word of the claim,
        // with what it adds to the question near what the question asks, is taken instead.
        match whole_in_one_passage(&claim, g.question, &titles, g.sources) {
            Some(k) => chosen.push(k),
            None => {
                check.problem = Some("unsupported");
                return check;
            }
        }
    }
    let text = |k: usize| g.sources[k - 1].1.as_str();
    // The book the lead-in names ("From what I've read in Emma, …") is the book of a passage it
    // is cited with.
    if let Some(book) = lead_in_book(sentence) {
        let named = stems(&book);
        if !named.is_empty() && !chosen.iter().any(|&k| stems(&g.sources[k - 1].0).iter().any(|w| named.contains(w))) {
            check.problem = Some("book");
            return check;
        }
    }
    // Quotes, word for word.
    for q in quotes_in(sentence) {
        if chosen.iter().any(|&k| quoted_in(&q, text(k))) {
            continue;
        }
        match (1..=n).find(|&k| quoted_in(&q, text(k))) {
            Some(k) => chosen.push(k),
            None => {
                check.problem = Some("quote");
                return check;
            }
        }
    }
    // Names and numbers: in the chosen passages (text or label) or the question.
    let words_of = |ks: &[usize]| -> HashSet<String> {
        let mut w: HashSet<String> = plain_words(g.question).into_iter().collect();
        for &k in ks {
            w.extend(plain_words(&g.sources[k - 1].0));
            w.extend(plain_words(text(k)));
        }
        w
    };
    let mut have = words_of(&chosen);
    for name in names_in(&claim) {
        if name_in(&name, &have) {
            continue;
        }
        let holder = (1..=n).find(|&k| !chosen.contains(&k) && name_in(&name, &words_of(&[k])));
        match holder {
            Some(k) => {
                chosen.push(k);
                have = words_of(&chosen);
            }
            None => {
                check.problem = Some("names");
                return check;
            }
        }
    }
    chosen.sort_unstable();
    chosen.dedup();
    check.cites = chosen.clone();
    // A year or a large number with the name it is told of: together in one sentence of the
    // passages ("beat the Spanish at Ayacucho in 1822" when the passage has 1822 for another
    // event, and Ayacucho two years later).
    let cited_texts: Vec<&str> = chosen.iter().map(|&k| text(k)).collect();
    if !numbers_bound(&claim, g.question, &cited_texts) {
        check.problem = Some("number_place");
        return check;
    }
    // Cited with two passages or more: each clause must be stated by one of them (not half in
    // one, half in another).
    let overview = is_overview(g.question);
    if chosen.len() >= 2 && !overview {
        let asked = stems(g.question);
        let held: Vec<HashSet<String>> = chosen.iter().map(|&k| stems(&format!("{}\n{}", g.sources[k - 1].0, text(k)))).collect();
        for clause in clauses(&claim) {
            let words: Vec<String> = stems(&clause).into_iter().filter(|w| !asked.contains(w)).collect();
            if words.len() < 2 {
                continue;
            }
            let share = |p: &HashSet<String>| words.iter().filter(|w| p.contains(*w)).count() as f64 / words.len() as f64;
            let (best, i) = held.iter().enumerate().map(|(i, p)| (share(p), i)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a });
            // Words of the clause that only another of its passages holds: the clause is made
            // of two passages.
            let elsewhere = words.iter().filter(|w| !held[i].contains(*w) && held.iter().any(|p| p.contains(*w))).count();
            if best < th.blend && elsewhere > 0 {
                check.overlap = best;
                check.problem = Some("blend");
                return check;
            }
        }
    }
    // Each clause mostly in the passages it is cited with (beyond the question's own words): an
    // added reason or detail fails.
    let together_stems: HashSet<String> = chosen.iter().flat_map(|&k| stems(&format!("{}\n{}", g.sources[k - 1].0, text(k)))).collect();
    let asked = stems(g.question);
    for clause in clauses(&claim) {
        let words: Vec<String> = stems(&clause).into_iter().filter(|w| !asked.contains(w)).collect();
        if words.len() < 2 {
            continue;
        }
        let share = words.iter().filter(|w| together_stems.contains(*w)).count() as f64 / words.len() as f64;
        if share < CLAUSE_SHARE {
            check.overlap = share;
            check.problem = Some("clause");
            return check;
        }
    }
    // What it adds to the question stands near what the question asks about, in one passage.
    let cited_texts: Vec<&str> = chosen.iter().map(|&k| text(k)).collect();
    if asks_for_a_number(g.question) && near_the_question(&claim, g.question, &titles, &cited_texts) == Some(false) {
        check.problem = Some("far");
        return check;
    }
    // Not a character's theory stated as fact.
    if states_a_guess_as_fact(&claim, &cited_texts) {
        check.problem = Some("guess");
        return check;
    }
    // Most of what it says is in those passages or the question (the visitor's own premise).
    let mut grounds = g.question.to_string();
    for &k in &chosen {
        grounds.push('\n');
        grounds.push_str(&g.sources[k - 1].0);
        grounds.push('\n');
        grounds.push_str(text(k));
    }
    let (grounded, words) = lexical_overlap(&claim, &grounds);
    if words > 0 && grounded < th.grounded {
        check.overlap = grounded;
        check.problem = Some("ungrounded");
        return check;
    }
    // About what it says: most of its content words, or the cross-encoder.
    let together = chosen.iter().map(|&k| text(k)).collect::<Vec<_>>().join("\n");
    let (overlap, words) = lexical_overlap(&claim, &together);
    check.overlap = overlap;
    let lexical_ok = words >= MIN_CONTENT_WORDS && overlap >= th.lexical;
    if !lexical_ok {
        let cited: Vec<&str> = chosen.iter().map(|&k| text(k)).collect();
        let resolved = resolve_pronoun(previous_claim, &claim);
        check.score = [Some(claim.as_str()), resolved.as_deref()]
            .into_iter()
            .flatten()
            .filter_map(|c| support_score(support, c, &cited))
            .reduce(f32::max);
    }
    check.ok = lexical_ok || check.score.is_some_and(|x| x >= th.cross);
    // A summary sentence cited with several passages may join what they say: each of its
    // clauses must then be stated by one of them (its words, or the cross-encoder).
    if !check.ok && overview && chosen.len() >= 2 {
        let cited: Vec<&str> = chosen.iter().map(|&k| text(k)).collect();
        check.ok = clauses_each_supported(&claim, g.question, &cited, support, th);
    }
    if !check.ok {
        check.problem = Some("unsupported");
    }
    check
}

/// A sentence of an answer this server wrote and checked, for a simpler or shorter answer of it
/// ([`restated`]): the sentence (citations removed) and the numbers of the passages it drew on
/// among the new answer's sources.
pub type Earlier = (String, Vec<usize>);

/// The cross-encoder's score (a logit) at which a sentence says again what a sentence of the last
/// answer said ([`restated`]): stricter than [`CROSS_THRESHOLD`] for a passage, as the two are
/// short and on one subject. On eight pairs (`restated_scores`): plain restatements 0.10 and
/// 0.14; an added detail ("special food from the soil") -1.03; unrelated or false claims -1.21 to
/// -1.95; one looser restatement -0.99 is left out too.
pub const RESTATED_MIN: f32 = -0.5;

/// [`judge`], and for a sentence it fails, whether it says again, more simply, what a sentence of
/// the visitor's last answer said ([`restated`]): then it is kept, cited with the passages that
/// sentence drew on. (A simpler answer says the same in everyday words, which the checks of
/// wording against the passages can't follow.)
pub fn judge_restated(sentence: &str, previous_claim: &str, picks: &[usize], g: &Grounding, earlier: &[Earlier], support: &dyn Support, th: &Thresholds) -> SentenceCheck {
    let c = judge(sentence, previous_claim, picks, g, support, th);
    if c.ok || earlier.is_empty() || !matches!(c.problem, Some("unsupported" | "clause" | "ungrounded" | "blend")) {
        return c;
    }
    match restated(sentence, g, earlier, support, th) {
        Some((cites, score)) => SentenceCheck { cites, ok: true, problem: None, score: Some(score), ..c },
        None => c,
    }
}

/// Whether `sentence` says again what one of `earlier` (the sentences of an answer this server
/// wrote and checked) said: the cross-encoder finds it stated by that sentence, every name and
/// number of it is in that sentence or the passages it drew on, and its years and large numbers
/// stand with their names there ([`numbers_bound`]). The citations it gets are that sentence's
/// passages, and the score; `None` when no sentence of the last answer says it.
pub fn restated(sentence: &str, g: &Grounding, earlier: &[Earlier], support: &dyn Support, th: &Thresholds) -> Option<(Vec<usize>, f32)> {
    let titles: Vec<&str> = g.sources.iter().map(|(label, _)| label.split(" › ").next().unwrap_or(label)).collect();
    if only_a_lead_in(sentence) || persona_problem(sentence, false) {
        return None;
    }
    let claim = claim_for(sentence, &titles);
    let mut best: Option<(Vec<usize>, f32)> = None;
    for (said, cites) in earlier {
        let cites: Vec<usize> = cites.iter().copied().filter(|k| (1..=g.sources.len()).contains(k)).collect();
        if cites.is_empty() {
            continue;
        }
        let passages: Vec<&str> = cites.iter().map(|&k| g.sources[k - 1].1.as_str()).collect();
        let mut words: HashSet<String> = plain_words(g.question).into_iter().collect();
        words.extend(plain_words(said));
        for &k in &cites {
            words.extend(plain_words(&g.sources[k - 1].0));
            words.extend(plain_words(&g.sources[k - 1].1));
        }
        if !names_in(&claim).iter().all(|n| name_in(n, &words)) || !numbers_bound(&claim, g.question, &passages) {
            continue;
        }
        let Some(score) = support_score(support, &claim, &[said.as_str()]) else { continue };
        if score >= RESTATED_MIN.max(th.cross) && best.as_ref().is_none_or(|(_, b)| score > *b) {
            best = Some((cites, score));
        }
    }
    best
}

/// Whether every clause of `claim` with two content words or more (beyond the question's) is
/// stated by one of `passages`: most of its content words in one of them, or the cross-encoder
/// against them. At most [`UNION_CLAUSES`] clauses are scored with the cross-encoder.
pub fn clauses_each_supported(claim: &str, question: &str, passages: &[&str], support: &dyn Support, th: &Thresholds) -> bool {
    let asked = stems(question);
    let mut scored = 0;
    let mut any = false;
    for clause in clauses(claim) {
        let words: Vec<String> = stems(&clause).into_iter().filter(|w| !asked.contains(w)).collect();
        if words.len() < 2 {
            continue;
        }
        any = true;
        let lexical = passages.iter().any(|p| {
            let (overlap, n) = lexical_overlap(&clause, p);
            n >= 2 && overlap >= th.lexical
        });
        if lexical {
            continue;
        }
        scored += 1;
        if scored > UNION_CLAUSES || !support_score(support, &clause, passages).is_some_and(|x| x >= th.cross) {
            return false;
        }
    }
    any
}

/// Clauses of one summary sentence scored with the cross-encoder at most (its cost on a slow CPU).
pub const UNION_CLAUSES: usize = 3;

/// A number in figures as a word, or a number word in figures ("16" ↔ "sixteen"), up to 100.
fn number_twin(w: &str) -> Option<String> {
    const UNITS: &[&str] = &[
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen",
        "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
    ];
    const TENS: &[&str] = &["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    if let Ok(n) = w.parse::<usize>() {
        return match n {
            0..=19 => Some(UNITS[n].to_string()),
            20..=99 if n % 10 == 0 => Some(TENS[n / 10].to_string()),
            100 => Some("hundred".to_string()),
            _ => None,
        };
    }
    if let Some(i) = UNITS.iter().position(|u| *u == w) {
        return Some(i.to_string());
    }
    if let Some(i) = TENS.iter().position(|t| !t.is_empty() && *t == w) {
        return Some((i * 10).to_string());
    }
    (w == "hundred").then(|| "100".to_string())
}

/// Words before a number its name may stand ([`numbers_bound`]).
pub const NUMBER_NAME_WINDOW: usize = 4;
/// Words that may stand between a name and its number ([`numbers_bound`]).
const CONNECTORS: &[&str] = &["in", "on", "at", "of", "around", "about", "by", "during", "since", "from", "until", "circa", "c", "the", "year", "early", "late", "mid"];

/// Whether each year or large number of `claim` (three digits or more, or "thousand", "million")
/// stands, in a sentence of `passages` that has it, with the name the claim tells it of (a name
/// the question doesn't use right before it, only small words between: "Ayacucho in 1822"): in the same
/// sentence, or in the one before when this one goes on with a pronoun ("In 1903 she shared …").
/// A number no sentence of the passages has, or with no such name near it, isn't checked here.
pub fn numbers_bound(claim: &str, question: &str, passages: &[&str]) -> bool {
    static COMMA: OnceLock<Regex> = OnceLock::new();
    let comma = COMMA.get_or_init(|| Regex::new(r"(\d),(\d)").unwrap());
    let asked: HashSet<String> = plain_words(question).into_iter().collect();
    let tokens: Vec<String> = comma.replace_all(claim, "$1$2").split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string()).collect();
    let is_number = |w: &str| (w.len() >= 3 && w.chars().all(|c| c.is_ascii_digit())) || matches!(w.to_lowercase().as_str(), "thousand" | "million" | "billion");
    let is_name = |k: usize, w: &str| {
        let bare = w.trim_end_matches("'s").trim_end_matches("’s");
        k > 0
            && bare.chars().next().is_some_and(char::is_uppercase)
            && !NOT_NAME_WORDS.contains(&bare)
            && !STOPWORDS.contains(&bare.to_lowercase().as_str())
            && !bare.chars().any(|c| c.is_ascii_digit())
            && plain_words(bare).iter().all(|p| !asked.contains(p))
    };
    let mut sentences: Vec<HashSet<String>> = Vec::new();
    let mut pronoun: Vec<bool> = Vec::new();
    for p in passages {
        let p = comma.replace_all(p, "$1$2");
        for s in sentences_of(&p) {
            let words: HashSet<String> = plain_words(&s).into_iter().collect();
            pronoun.push(words.iter().any(|w| matches!(w.as_str(), "he" | "she" | "they" | "his" | "her" | "their" | "it" | "its" | "him" | "them")));
            sentences.push(words);
        }
        // (No sentence before the first of the next passage.)
        sentences.push(HashSet::new());
        pronoun.push(false);
    }
    for (i, t) in tokens.iter().enumerate() {
        if !is_number(t) {
            continue;
        }
        let key = t.to_lowercase();
        // The name the number is told of: right before it, with only small words between ("the
        // Battle of Ayacucho in 1822", "on 7 December 2024", "Anatolia around 1299").
        let mut name = None;
        for j in (i.saturating_sub(NUMBER_NAME_WINDOW)..i).rev() {
            if is_name(j, &tokens[j]) {
                name = Some(tokens[j].trim_end_matches("'s").trim_end_matches("’s").to_string());
                break;
            }
            let w = tokens[j].to_lowercase();
            if !(CONNECTORS.contains(&w.as_str()) || w.chars().all(|c| c.is_ascii_digit())) {
                break;
            }
        }
        let Some(name) = name else { continue };
        let with: Vec<usize> = (0..sentences.len()).filter(|&k| sentences[k].contains(&key)).collect();
        if with.is_empty() {
            continue;
        }
        let bound = with.iter().any(|&k| name_in(&name, &sentences[k]) || (k > 0 && pronoun[k] && name_in(&name, &sentences[k - 1])));
        if !bound {
            return false;
        }
    }
    true
}

/// The sentences of a passage (split after ". ", "! ", "? " before a capital or a quote; not
/// before a digit: "in c. 1299", "No. 5").
fn sentences_of(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        if matches!(c, '.' | '!' | '?' | '\n') {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            let ws = chars.get(i + 1).is_some_and(|c| c.is_whitespace());
            if c == '\n' || (ws && next.is_some_and(|n| n.is_uppercase() || matches!(n, '"' | '“' | '‘' | '\''))) {
                if !cur.trim().is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// A clause of a sentence must have this share of its content words (those not in the question)
/// in the passages it is cited with: an added reason or detail fails it, and the sentence is cut
/// before it ([`clause_cuts`]).
pub const CLAUSE_SHARE: f64 = 0.5;

/// What a claim adds to its question must stand within this many words of one of the question's
/// words, for [`whole_in_one_passage`].
pub const RESCUE_WINDOW: usize = 25;

/// The passage (numbered from 1) that holds every content word of `claim` (its names and numbers
/// too), with each word the claim adds to `question` within [`RESCUE_WINDOW`] words of a word of
/// the question: for a sentence the checking model found no passage for ("Lord Henry sent Dorian
/// the yellow book": "the yellow book that Lord Henry had sent him").
pub fn whole_in_one_passage(claim: &str, question: &str, titles: &[&str], sources: &[(String, String)]) -> Option<usize> {
    let title_words: HashSet<String> = titles.iter().flat_map(|t| stems(t)).collect();
    let asked: HashSet<String> = stems(question).into_iter().filter(|w| !title_words.contains(w)).collect();
    let claim_words = stems(claim);
    let added: HashSet<String> = claim_words.iter().filter(|w| !asked.contains(*w) && !title_words.contains(*w)).cloned().collect();
    if claim_words.len() < MIN_CONTENT_WORDS || added.is_empty() || asked.is_empty() {
        return None;
    }
    sources.iter().enumerate().find_map(|(i, (label, text))| {
        let held = stems(&format!("{label}\n{text}"));
        if !claim_words.iter().all(|w| held.contains(w)) {
            return None;
        }
        let words: Vec<Option<String>> = text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}').filter(|w| !w.is_empty()).map(stem).collect();
        let near = |target: &String| {
            words.iter().enumerate().any(|(j, w)| {
                w.as_ref() == Some(target) && words[j.saturating_sub(RESCUE_WINDOW)..(j + RESCUE_WINDOW + 1).min(words.len())].iter().flatten().any(|x| asked.contains(x))
            })
        };
        added.iter().all(near).then_some(i + 1)
    })
}

/// The passage (numbered from 1) that holds the largest share of `sentence`'s content words
/// (text or label), when that share is at least `min_share` (and the claim has
/// [`MIN_CONTENT_WORDS`]): the candidate for a sentence the checking model found no passage for
/// (a paraphrase, or a first sentence with a lead-in it misread), to be judged with it and then
/// looked at strictly. The first of equals.
pub fn likeliest_passage(sentence: &str, sources: &[(String, String)], min_share: f64) -> Option<usize> {
    let claim = claim_of(sentence);
    let mut best: Option<(usize, f64)> = None;
    for (i, (label, text)) in sources.iter().enumerate() {
        let (share, words) = lexical_overlap(&claim, &format!("{label}\n{text}"));
        if words >= MIN_CONTENT_WORDS && share >= min_share && best.is_none_or(|(_, b)| share > b) {
            best = Some((i + 1, share));
        }
    }
    best.map(|(k, _)| k)
}

/// A number a sentence adds to the question must stand in one passage within this many words of
/// one of the question's words.
pub const NEAR_WINDOW: usize = 20;

/// Whether each number `claim` adds to `question` ("sixteen") stands in one of `passages` within
/// [`NEAR_WINDOW`] words of a word the question asks about ("sister"; not the question's "how
/// old", nor a title): "Gregor's sister is sixteen" fails when the passage's "sixteen" is the
/// maid's, far from "sister". `None` when the claim adds no number found in a passage.
pub fn near_the_question(claim: &str, question: &str, titles: &[&str], passages: &[&str]) -> Option<bool> {
    const ASKING: &[&str] = &["old", "age", "many", "much", "long", "far", "often", "number", "year", "time", "name", "call"];
    let title_words: HashSet<String> = titles.iter().flat_map(|t| stems(t)).collect();
    let asked: HashSet<String> = stems(question).into_iter().filter(|w| !title_words.contains(w) && !ASKING.contains(&w.as_str())).collect();
    if asked.is_empty() {
        return None;
    }
    let question_words: HashSet<String> = plain_words(question).into_iter().collect();
    let numbers: Vec<HashSet<String>> = names_in(claim)
        .iter()
        .flat_map(|n| plain_words(n))
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()) || number_twin(w).is_some())
        .filter(|w| !question_words.contains(w) && !number_twin(w).is_some_and(|t| question_words.contains(&t)))
        .map(|w| {
            let mut forms: HashSet<String> = HashSet::from([w.clone()]);
            forms.extend(number_twin(&w));
            forms
        })
        .collect();
    let mut verdict = None;
    for forms in &numbers {
        let mut seen = false;
        let mut near = false;
        for p in passages {
            let words: Vec<String> = plain_words(p);
            for (i, w) in words.iter().enumerate() {
                if !forms.contains(w) {
                    continue;
                }
                seen = true;
                let (from, to) = (i.saturating_sub(NEAR_WINDOW), (i + NEAR_WINDOW + 1).min(words.len()));
                if words[from..to].iter().filter_map(|x| stem(x)).any(|x| asked.contains(&x)) {
                    near = true;
                }
            }
        }
        if seen {
            verdict = Some(verdict.unwrap_or(true) && near);
        }
    }
    verdict
}

fn hedge_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:my theory|his theory|her theory|their theory|the theory|a theory|theory is|i suppose|we suppose|supposing that|i fancy|i fancied|i imagine|conjecture|i suspect|i suspected|he suspected|she suspected|it is said|rumou?r has it|in all probability|if i am not mistaken)\b").unwrap()
    })
}

fn attributed_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:thought|thinks|think|believed|believes|believe|suspected|suspects|suspect|theory|theorised|theorized|according to|said|says|say|claimed|claims|supposed|supposes|perhaps|possibly|may|might|could|suggests|suggested|guessed|guesses|imagined|imagines|concluded|concludes|argued|argues|insisted|insists|in (?:his|her|their) view|believing|suspecting|probably|rumou?r)\b").unwrap()
    })
}

/// Whether `claim` states as fact what its best-matching passage sentence (with the one before
/// it) only offers as someone's theory or guess ("my theory is that … perhaps …"), without saying
/// so ("Gregson thought …").
pub fn states_a_guess_as_fact(claim: &str, passages: &[&str]) -> bool {
    if attributed_re().is_match(claim) {
        return false;
    }
    let want = stems(claim);
    if want.len() < 3 {
        return false;
    }
    let mut best: (usize, String) = (0, String::new());
    for p in passages {
        let sentences: Vec<&str> = p.split_inclusive(['.', '!', '?', '\n']).filter(|s| !s.trim().is_empty()).collect();
        for (i, s) in sentences.iter().enumerate() {
            let hit = stems(s).iter().filter(|w| want.contains(*w)).count();
            if hit > best.0 {
                let before = if i > 0 { sentences[i - 1] } else { "" };
                best = (hit, format!("{before} {s}"));
            }
        }
    }
    // Most of the claim in that sentence, and a hedge there.
    best.0 * 2 >= want.len() && hedge_re().is_match(&best.1)
}

/// Where a claim's clauses meet (lowercase): what a failing sentence may be cut at
/// ([`clause_cuts`]) and what the blend check splits a claim at.
const CLAUSE_BREAKS: &[&str] = &[
    ", which ", ", who ", ", whose ", ", whom ", ", where ", ", while ", ", whereas ", ", as ", ", because ", " because ", ", and ",
    ", but ", ", although ", ", though ", ", after ", ", before ", ", when ", ", since ", ", so ", "; ", " — ", " – ", " - ",
    ", leading ", ", making ", ", causing ", ", resulting ", ", such as ", ", including ", ", with ", ", thus ", ", then ",
    " and then ", ", specifically ", ", especially ", ", even ", ", for ", " so that ", " in order to ", ", until ", " until ",
    ", by ", ", having ", ", showing ", ", suggesting ", ", indicating ", ", meaning ", ", revealing ", ", only to ",
    ", known as ", ", also known as ", ", called ", ", named ", ", nicknamed ", ", also called ",
];

/// Where the blend check also splits a claim: each claim joined by these is checked on its own.
const CLAIM_BREAKS: &[&str] = &[" and ", " but ", " who ", " which ", " whose ", " where ", " while ", " when ", " after ", " before ", " because "];

/// Where the claim of `sentence` starts (after the persona's lead-in, "From what I've read in
/// Emma, "), as a byte offset.
fn claim_start(sentence: &str, titles: &[&str]) -> usize {
    let lower = sentence.to_lowercase();
    if lower.len() == sentence.len() {
        for t in titles {
            let t = t.trim().to_lowercase();
            for lead in ["from what i've read in ", "from what i’ve read in ", "from what i have read in "] {
                let head = format!("{lead}{t}");
                if !t.is_empty() && lower.starts_with(&head) && lower[head.len()..].starts_with(',') {
                    return head.len() + 1 + (sentence.len() - head.len() - 1 - sentence[head.len() + 1..].trim_start().len());
                }
            }
        }
    }
    match lead_in_re().find(sentence) {
        Some(m) if sentence[m.end()..].split_whitespace().count() >= 3 => m.end(),
        _ => 0,
    }
}

/// Shorter versions of `sentence` for when it fails its checks: cut at a clause boundary of its
/// claim ([`CLAUSE_BREAKS`]), the lead-in kept, without citations, longest first; each keeps at
/// least three words of claim.
/// Whether a cut clause stops mid-thought ("… is a speech delivered", "… known as the"): it
/// ends with a word that needs what was cut.
fn dangles(head: &str) -> bool {
    let last = head.split_whitespace().last().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    matches!(
        last.as_str(),
        "a" | "an" | "the" | "of" | "to" | "in" | "on" | "at" | "by" | "for" | "with" | "from" | "into" | "as" | "and" | "or" | "but" | "that"
            | "which" | "who" | "whose" | "is" | "was" | "are" | "were" | "be" | "been" | "being" | "has" | "have" | "had" | "its" | "their"
            | "his" | "her" | "delivered" | "made" | "given" | "called" | "known" | "named" | "such" | "than" | "like" | "including"
    )
}

pub fn clause_cuts(sentence: &str, titles: &[&str]) -> Vec<String> {
    let bare = without_citations(sentence);
    let start = claim_start(&bare, titles);
    let body = &bare[start..];
    let lower = body.to_ascii_lowercase();
    let mut at: Vec<usize> =
        CLAUSE_BREAKS.iter().chain(SOFT_BREAKS).flat_map(|b| lower.match_indices(b).map(|(i, _)| i).collect::<Vec<_>>()).collect();
    // A participle phrase after a comma ("…, ensuring safety and efficiency"), or a clause
    // after "as" or "but" ("… character development as she learns …"): an added reason or detail.
    static PARTICIPLE: OnceLock<Regex> = OnceLock::new();
    let participle = PARTICIPLE.get_or_init(|| Regex::new(r",\s+[a-z]{3,}ing\b").unwrap());
    at.extend(participle.find_iter(&lower).map(|m| m.start()));
    // A second claim with its own subject ("… is Ulysses' son and he is engaged in …").
    for b in [" as he ", " as she ", " as they ", " as it ", " as his ", " as her ", " as their ", " and he ", " and she ", " and they ", " and it ", " but "] {
        at.extend(lower.match_indices(b).map(|(i, _)| i));
    }
    at.sort_unstable_by(|a, b| b.cmp(a));
    // Then a trailing place or name ("… called Pemberley in Derbyshire"): the claim may hold
    // without it. Clause boundaries are tried first, as a failing sentence's added clause is the
    // usual culprit.
    let mut places: Vec<usize> = Vec::new();
    for b in [" in ", " at ", " near ", " from ", " of ", " on ", " to ", " by "] {
        for (i, _) in lower.match_indices(b) {
            if body[i + b.len()..].chars().next().is_some_and(char::is_uppercase) && !at.contains(&i) {
                places.push(i);
            }
        }
    }
    places.sort_unstable_by(|a, b| b.cmp(a));
    at.dedup();
    at.extend(places);
    let mut out: Vec<String> = Vec::new();
    for k in at {
        let head = body[..k].trim_end_matches([',', ';', ' ', '—', '–', '-']);
        // An open quote can't be cut; what is left must still say something.
        if head.split_whitespace().count() < 3 || stems(head).len() < 3 || open_quote(head).is_some() || dangles(head) {
            continue;
        }
        let cut = format!("{}{head}.", &bare[..start]);
        if !out.contains(&cut) {
            out.push(cut);
        }
    }
    out
}

/// Relative clauses without a comma, where a failing sentence may also be cut when what is left
/// still says something (three content words or more). Not "when", "after", "because": "X met
/// Y at Z when …" cut there says that X met Y at Z, which the passage may not say on its own.
const SOFT_BREAKS: &[&str] = &[" who ", " which ", " whose "];

/// The claims `claim` joins ([`CLAUSE_BREAKS`], [`CLAIM_BREAKS`]).
pub fn clauses(claim: &str) -> Vec<String> {
    let lower = claim.to_ascii_lowercase();
    let mut at: Vec<(usize, usize)> =
        CLAUSE_BREAKS.iter().chain(CLAIM_BREAKS).flat_map(|b| lower.match_indices(b).map(|(i, m)| (i, m.len())).collect::<Vec<_>>()).collect();
    at.sort_unstable();
    let mut out = Vec::new();
    let mut from = 0;
    for (i, len) in at {
        if i < from {
            continue;
        }
        out.push(claim[from..i].to_string());
        from = i + len;
    }
    out.push(claim[from..].to_string());
    out.into_iter().filter(|c| c.chars().any(char::is_alphanumeric)).collect()
}

/// `sentence` without its citations (and a lead-in left with nothing to name tidied:
/// "From what I've read in [2], …" → "From what I've read, …").
pub fn without_citations(sentence: &str) -> String {
    let mut out = String::with_capacity(sentence.len());
    let mut i = 0;
    while i < sentence.len() {
        if let Some(len) = citation_at(&sentence[i..]) {
            // Drop the space before it too.
            while out.ends_with([' ', '\t']) {
                out.pop();
            }
            i += len;
            continue;
        }
        let c = sentence[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    static EMPTY_LEAD: OnceLock<Regex> = OnceLock::new();
    let re = EMPTY_LEAD.get_or_init(|| Regex::new(r"(?i)^(\s*from what i\s*'?\s*(?:ve|’ve| have) read) in\s*([,.:;])").unwrap());
    let out = re.replace(&out, "$1$2").to_string();
    // "lamp ." left by a citation before the stop.
    static SPACE_STOP: OnceLock<Regex> = OnceLock::new();
    SPACE_STOP.get_or_init(|| Regex::new(r"\s+([.!?,;:])").unwrap()).replace_all(out.trim(), "$1").to_string()
}

/// `sentence` cited with `cites` (none: no citation), at its end, before a final full stop.
pub fn recite(sentence: &str, cites: &[usize]) -> String {
    let mut bare = without_citations(sentence);
    // A quote left open (a quotation cut in two by the sentence splitter): close it.
    if open_quote(&bare).is_some() {
        bare.push(if bare.matches('"').count() % 2 == 1 { '"' } else { '”' });
    }
    if cites.is_empty() {
        return bare;
    }
    let group: String = cites.iter().map(|n| format!("[{n}]")).collect();
    match bare.strip_suffix('.') {
        Some(body) if !body.ends_with(['"', '”', '’', '\'', '.', ')']) => format!("{} {group}.", body.trim_end()),
        _ => format!("{bare} {group}"),
    }
}

/// Words that start sentences without naming anyone.
const NOT_NAMES: &[&str] = &[
    "The", "A", "An", "In", "From", "After", "When", "Despite", "However", "Although", "This", "That", "These", "Those", "It",
    "He", "She", "They", "His", "Her", "Their", "As", "At", "On", "Later", "Then", "Initially", "Eventually", "Finally", "I",
];

/// The first name in `claim` ("Mr. Darcy", "Raskolnikov", "Edgar Linton"), if any.
fn first_name(claim: &str) -> Option<String> {
    let mut run: Vec<&str> = Vec::new();
    for w in claim.split_whitespace() {
        let bare = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '\'' && c != '’');
        let capital = bare.chars().next().is_some_and(char::is_uppercase);
        let title = matches!(bare, "Mr." | "Mrs." | "Ms." | "Dr." | "St." | "Mr" | "Mrs" | "Dr");
        if capital && (title || run.is_empty() && !NOT_NAMES.contains(&bare) || !run.is_empty()) {
            let stop = w.ends_with([',', ';', ':']) || (w.ends_with('.') && !title);
            let bare = bare.trim_end_matches("'s").trim_end_matches("’s").trim_end_matches('.');
            run.push(if title { w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.') } else { bare });
            if stop {
                break;
            }
        } else if !run.is_empty() {
            break;
        }
    }
    while run.last().is_some_and(|w| matches!(*w, "Mr." | "Mrs." | "Ms." | "Dr." | "St.")) {
        run.pop();
    }
    (!run.is_empty()).then(|| run.join(" "))
}

/// `claim` with a leading he/she/they (his/her/their) replaced by the first name in
/// `previous`; `None` when it doesn't start with one or `previous` names nobody.
pub fn resolve_pronoun(previous: &str, claim: &str) -> Option<String> {
    let (first, rest) = claim.split_once(' ')?;
    let name = first_name(previous)?;
    match first {
        "He" | "She" | "They" => Some(format!("{name} {rest}")),
        "His" | "Her" | "Their" => Some(format!("{name}'s {rest}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_simpler_sentence_is_kept_when_it_says_again_what_the_last_answer_said() {
        struct Says(f32);
        impl Support for Says {
            fn scores(&self, _claim: &str, passages: &[&str]) -> Option<Vec<f32>> {
                Some(vec![self.0; passages.len()])
            }
        }
        let sources = vec![
            ("Volcano".to_string(), "A volcano is a rupture in the crust of a planetary-mass object, such as Earth, that allows hot lava, volcanic ash, and gases to escape from a magma chamber below the surface.".to_string()),
            ("Volcano › Etymology".to_string(), "The word volcano is derived from the name of Vulcano, a volcanic island in the Aeolian Islands of Italy.".to_string()),
        ];
        let g = Grounding { question: "how does a volcano erupt?", sources: &sources };
        let earlier: Vec<Earlier> = vec![("A volcano erupts when hot lava, volcanic ash, and gases escape from a magma chamber below the surface".to_string(), vec![1])];
        let th = Thresholds::default();
        let simple = "A volcano is a crack in the ground that lets hot rock and gas flow out from deep below [2].";
        let c = judge_restated(simple, "", &[], &g, &earlier, &Says(0.5), &th);
        assert!(c.ok, "{c:?}");
        assert_eq!(c.cites, vec![1], "cited with the passage the last answer drew on");
        // Not said before (the cross-encoder says no), or naming what neither says: left out.
        assert!(restated(simple, &g, &earlier, &Says(-1.0), &th).is_none());
        let named = "A volcano in Iceland lets hot rock and gas flow out from deep below [1].";
        assert!(restated(named, &g, &earlier, &Says(0.99), &th).is_none());
        // Without an earlier answer, as before.
        assert_eq!(judge_restated(simple, "", &[], &g, &[], &Says(0.99), &th).ok, judge(simple, "", &[], &g, &Says(0.99), &th).ok);
    }

    #[test]
    fn a_number_stands_with_the_name_it_is_told_of() {
        let bolivar = [
            "Bolívar and his allies defeated the Spanish in New Granada in 1819, Venezuela and Panama in 1821, Ecuador in 1822, Peru in 1824, and Bolivia in 1825.",
            "In 1822, the two men met at the Guayaquil Conference in Ecuador, where they failed to agree on governance strategies for the liberated nations. Two years later, Bolívar's forces beat the Spanish at the Battle of Ayacucho, securing the independence of Peru and the rest of South America.",
        ];
        let q = "how did bolivar free south america?";
        assert!(!numbers_bound("His forces eventually beat the Spanish at the Battle of Ayacucho in 1822, securing the independence of Peru", q, &bolivar));
        assert!(numbers_bound("Bolívar and his allies defeated the Spanish in Ecuador in 1822 and Peru in 1824", q, &bolivar));
        let lewis = ["The Lewis and Clark expedition's journey across the Continental Divide and the Rocky Mountains to the Pacific Ocean, which the party reached in November 1805, has become an American legend. They returned to St. Louis in September 1806 after a journey of more than eight thousand miles and subsequently reported their findings to Jefferson."];
        let q = "what were lewis and clark sent out west to find?";
        assert!(!numbers_bound("The expedition reached the Pacific Ocean in 1806", q, &lewis));
        // A number told of no name right before it isn't checked here ("after traveling more than
        // eight thousand miles"), nor one with other words between ("the Analytical Engine between
        // 1837 and 1840").
        assert!(numbers_bound("The expedition reached the Pacific Ocean in November 1805 after traveling more than eight thousand miles", q, &lewis));
        assert!(numbers_bound("Babbage prepared programs for the Analytical Engine between 1837 and 1840", "why is ada lovelace called the first programmer?", &["Bromley notes several dozen sample programs prepared by Babbage between 1837 and 1840."]));
        assert!(numbers_bound("The party reached the Pacific Ocean in November 1805", q, &lewis));
        assert!(numbers_bound("They returned to St. Louis in September 1806 after a journey of more than eight thousand miles", q, &lewis));
        let curie = ["Marie Curie was a physicist. In 1903 she shared the Nobel Prize in Physics with Pierre Curie and Henri Becquerel."];
        assert!(numbers_bound("In 1903, Marie Curie shared the Nobel Prize in Physics", "which discoveries is marie curie known for?", &curie));
        assert!(numbers_bound("Notre Dame reopened on 7 December 2024", "when did notre dame reopen?", &["The cathedral reopened on 7 December 2024."]));
        let ottoman = ["The empire emerged from a beylik, or principality, founded in northwestern Anatolia in c. 1299 by the Turkoman tribal leader Osman I."];
        assert!(numbers_bound("The Ottoman Empire emerged from a beylik founded in northwestern Anatolia around 1299 by the Turkoman tribal leader Osman I", "how did the ottoman empire get started?", &ottoman));
    }

    #[test]
    fn explanations_are_told_from_questions_for_one_detail() {
        for q in ["whats do you know about node.js?", "what is node.js?", "Explain borrowing in Rust", "how does the event loop work in node?", "how does kubernetes scheduling work?", "who is Sherlock Holmes?", "compare Rust and Go", "what's the difference between let and const?", "tldr of the rust book", "what is a kubernetes pod?"] {
            assert!(is_explain(q), "{q}");
        }
        for q in ["How old was Pip when he met Magwitch?", "What year did Lincoln die?", "What is the name of Ahab's ship?", "Who killed Mercutio and why did Romeo take revenge on him in the end?", "Did the cat have a name?"] {
            assert!(!is_explain(q), "{q}");
        }
        for q in ["what was eisenhower warning about in his farewell speech?", "does anne elliot end up with captain wentworth in persuasion?", "what's the deal with salmonella and moringa powder supplements?", "who is the narrator of notes from underground and what's eating him?", "in chess, how do you checkmate with just a king and queen?"] {
            assert!(wants_explanation(q), "{q}");
        }
        for q in ["How old was Pip when he met Magwitch?", "What year did Lincoln die?", "What is the name of Ahab's ship?", "Did the cat have a name?", "Who wrote Persuasion?", "where did Gatsby live?", "which ship did Ahab command?"] {
            assert!(!wants_explanation(q), "{q}");
        }
    }

    #[test]
    fn paragraphs_and_sentences_that_refer_back() {
        let t = "Node.js is a runtime [1]. It runs JavaScript [2].\n\nIts event loop handles I/O [3].";
        assert_eq!(sentences(t).len(), 3);
        assert_eq!(paragraph_starts(t), vec![false, false, true]);
        assert!(refers_back("It also handles files."));
        assert!(refers_back("However, the loop is single-threaded."));
        assert!(!refers_back("Node.js uses an event loop."));
    }

    #[test]
    fn a_yes_no_question_for_a_name_asks_for_a_name() {
        for q in ["Did the cat have a name?", "Does the dog have a name?", "Was the creature ever named?", "What was the cats name?"] {
            assert_eq!(asked_detail(q), Some(Detail::Name), "{q}");
        }
        assert_ne!(asked_detail("Did the cat have a tail?"), Some(Detail::Name));
    }

    #[test]
    fn a_follow_ups_sentence_is_about_its_subject() {
        let q = "What is his first name? What is Mr. Utterson's first name";
        let subject = vec!["Utterson".to_string()];
        let enfield = "Mr. Utterson the lawyer was a man of a rugged countenance. His distant kinsman, Mr. Richard Enfield, was the well-known man about town.";
        let will = "The will of Henry Jekyll named his friend and benefactor, Gabriel John Utterson, as heir.";
        let titles = ["The Strange Case of Dr. Jekyll and Mr. Hyde"];
        assert!(!about_subject("His first name is Richard.", &subject, &[enfield], q, &titles));
        assert!(about_subject("His first name is Gabriel; he is Gabriel John Utterson.", &subject, &[will], q, &titles));
        // A passage that never speaks of the subject is about someone else.
        assert!(!about_subject("He was a lawyer.", &subject, &["Mr. Enfield was a man about town."], "What did he do?", &titles));
        assert!(about_subject("He was a lawyer.", &subject, &[enfield], "What did he do?", &titles));
        // Nothing to hold it to.
        assert!(about_subject("He was a lawyer.", &[], &[enfield], "What did he do?", &titles));
        let cat = vec!["Griffin".to_string(), "cat".to_string()];
        assert!(about_subject("The cat is never named.", &cat, &["a lean white cat, very dirty"], "Did the cat have a name?", &[]));
        // A name a few words from the subject, the subject by its first name, or with "'s".
        let dodger = vec!["Artful Dodger".to_string()];
        let lummy = "To think of Jack Dawkins—lummy Jack—the Dodger—the Artful Dodger—going abroad for a common twopenny-halfpenny sneeze-box!";
        assert!(about_subject("His real name is Jack Dawkins.", &dodger, &[lummy], "What is his real name? What is the Artful Dodger's real name", &["Oliver Twist"]));
        let ichabod = vec!["Ichabod Crane".to_string()];
        assert!(about_subject("The horseman threw his head at him.", &ichabod, &["Terrified, Ichabod races toward a bridge."], "What did the Headless Horseman throw at him?", &[]));
        let man = vec!["Underground Man's".to_string()];
        assert!(about_subject("He is an unnamed civil servant.", &man, &["The narrator, known as the Underground Man, is a civil servant."], "What is his name?", &[]));
    }

    use super::*;

    struct Fixed(f32);
    impl Support for Fixed {
        fn scores(&self, _claim: &str, passages: &[&str]) -> Option<Vec<f32>> {
            Some(vec![self.0; passages.len()])
        }
    }

    #[test]
    fn an_opening_cant_lean_back() {
        assert!(leans_back("Jackson suspected this appointment was part of a deal."));
        assert!(leans_back("When this magma reaches the surface, it builds a volcano."));
        assert!(!leans_back("Magma forms deep in the mantle where rock melts."));
        assert!(!leans_back("Charlemagne was king of the Franks."));
    }

    #[test]
    fn sentences_keep_their_citations_and_abbreviations() {
        let s = sentences("From what I've read in Pride and Prejudice, Mr. Darcy first seems proud [1]. He later helps Lydia. [2] Is it true? Yes [1][3]!");
        assert_eq!(
            s,
            vec![
                "From what I've read in Pride and Prejudice, Mr. Darcy first seems proud [1].",
                "He later helps Lydia. [2]",
                "Is it true?",
                "Yes [1][3]!",
            ]
        );
        assert_eq!(sentences("It cost 2.5 pounds [1]. Then J. Watson left, etc. and so on [2]."), vec![
            "It cost 2.5 pounds [1].",
            "Then J. Watson left, etc. and so on [2]."
        ]);
        assert_eq!(sentences("One [1]\nTwo [2]"), vec!["One [1]", "Two [2]"]);
        assert_eq!(
            sentences("From what I've read in \"Ain't I a Woman?\", Truth argued for women's rights [2]. She spoke in 1851 [1]."),
            vec!["From what I've read in \"Ain't I a Woman?\", Truth argued for women's rights [2].", "She spoke in 1851 [1]."]
        );
        assert_eq!(sentences("“Quoted,” she said. [1] Done [2]."), vec!["“Quoted,” she said. [1]", "Done [2]."]);
        // Gutenberg's _italics_ inside a quote.
        assert_eq!(sentences("He hears \"It's _Tom Sawyer!_\" and laughs [1]. Done [1]."), vec![
            "He hears \"It's _Tom Sawyer!_\" and laughs [1].",
            "Done [1]."
        ]);
        assert!(sentences("  ").is_empty());
        assert_eq!(
            sentences("State militia and U.S. Army troops arrived [3]. In Brown v. Board of Education, the Court ruled. Federalist No. 51 argues. He said no. Then he left."),
            vec!["State militia and U.S. Army troops arrived [3].", "In Brown v. Board of Education, the Court ruled.", "Federalist No. 51 argues.", "He said no.", "Then he left."]
        );
    }

    #[test]
    fn likeliest_passage_needs_most_of_the_words_in_one_passage() {
        let sources = vec![
            ("Marbury v. Madison".to_string(), "The Court held that Marbury had a right to his commission, but that it lacked the power to issue the writ.".to_string()),
            ("Judicial review".to_string(), "Judicial review lets courts strike down laws.".to_string()),
        ];
        let s = "From what I've read in Marbury v. Madison, the Court held Marbury had a right to his commission but no power to issue the writ.";
        assert_eq!(likeliest_passage(s, &sources, 0.5), Some(1));
        assert_eq!(likeliest_passage("The ship sailed for Lisbon in a storm with the whole fleet.", &sources, 0.5), None);
    }

    #[test]
    fn citations_are_valid_only_within_the_sources() {
        assert_eq!(citations_in("A [1][3].", 3), (vec![1, 3], false));
        assert_eq!(citations_in("A [1, 2].", 3), (vec![1, 2], false));
        assert_eq!(citations_in("A [4].", 3), (vec![], true));
        assert_eq!(citations_in("A [0].", 3), (vec![], true));
        assert_eq!(citations_in("A [sic] B.", 3), (vec![], false));
        assert_eq!(citations_in("A [Source 2].", 3), (vec![2], false));
    }

    #[test]
    fn the_denylist_catches_variants_and_spares_innocent_words() {
        let d = Denylist::builtin();
        assert!(d.len() > 50);
        for bad in ["Gypsies", "darkies", "the half-breed", "Fucking", "whore's", "GIPSY.", "a darkey—", "coolies"] {
            assert!(d.hits(bad), "{bad}");
        }
        // Twain's and Joyce's dialect spellings, and words spelled out a letter at a time.
        for bad in ["a \"mulatter\".", "niggerlips", "the jewman", "n i g g e r [1].", "he said f. u. c. k", "M U L A T T E R"] {
            assert!(d.hits(bad), "{bad}");
        }
        for fine in ["a niggard", "J. R. R. Tolkien", "W. H. Smith", "a b c", "I a m"] {
            assert!(!d.hits(fine), "{fine}");
        }
        for fine in ["Moby-Dick", "a raccoon", "cocoon", "spice", "Dickens", "shiitake mushrooms", "the hell of war", "a Japanese print", "bastard"] {
            assert!(!d.hits(fine), "{fine}");
        }
    }

    #[test]
    fn the_stream_guard_releases_complete_clean_words_only() {
        let mut g = StreamGuard::new();
        assert_eq!(g.push("From wh").unwrap(), "From ");
        assert_eq!(g.push("at I've read").unwrap(), "what I've ");
        assert_eq!(g.finish().unwrap(), "read");
        let mut g = StreamGuard::new();
        assert_eq!(g.push("He met a gyp").unwrap(), "He met a ");
        assert_eq!(g.push("sy fortune teller").unwrap_err(), "denylist");
        let mut g = StreamGuard::new();
        assert_eq!(g.push("see http").unwrap(), "see ");
        assert_eq!(g.push("s://x.y").unwrap_err(), "link");
        // A slur at the very end, released by finish().
        let mut g = StreamGuard::new();
        assert!(g.push("he called him a").is_ok());
        assert!(g.push(" nigger").is_ok(), "not complete yet: nothing released");
        assert_eq!(g.finish().unwrap_err(), "denylist");
    }

    #[test]
    fn format_and_persona_problems() {
        assert_eq!(format_problem("See www.example.com [1]."), Some("link"));
        assert_eq!(format_problem("Use `rm` [1]."), Some("code"));
        assert_eq!(format_problem("Steps:\n1. Do this [1]\n2. That [1]"), Some("list"));
        assert_eq!(format_problem("- one [1]"), Some("list"));
        assert_eq!(format_problem(&"word ".repeat(MAX_WORDS + 1)), Some("too_long"));
        assert_eq!(format_problem("I feel sad about Ahab [1]."), Some("persona"));
        assert_eq!(format_problem("As a human, I know [1]."), Some("persona"));
        assert_eq!(format_problem("I'm a person too [1]."), Some("persona"));
        assert_eq!(format_problem("From what I've read in Emma, Emma matches Harriet [1]."), None);
        assert_eq!(format_problem("From what I've read in Chapter II, my sister, Mrs. Joe Gargery, brought me up by hand [5]."), Some("persona"));
        assert_eq!(format_problem("We learn that Pip was brought up by hand [5]."), Some("persona"));
        assert_eq!(format_problem("Ishmael says, \"Call me Ishmael\" [1]."), None);
        assert_eq!(format_problem(""), Some("empty"));
    }

    #[test]
    fn claims_lose_citations_and_the_lead_in() {
        assert_eq!(claim_of("From what I've read in Pride and Prejudice, Darcy is proud [1][2]."), "Darcy is proud .");
        assert_eq!(claim_of("In Moby-Dick, Ahab hunts the whale [3]."), "Ahab hunts the whale .");
        assert_eq!(claim_of("Ahab hunts the whale [3]."), "Ahab hunts the whale .");
    }

    const PASSAGE: &str = "Captain Ahab stood upon his quarter-deck and swore to hunt the white whale round the Horn \
                           and round the Norway Maelstrom before he gave it up.";

    #[test]
    fn each_cited_sentence_must_be_supported() {
        let th = Thresholds { cross: 0.0, lexical: 0.8, grounded: GROUNDED_SHARE, blend: BLEND_SHARE };
        // Lexical: the claim's words are in the passage (no cross-encoder needed).
        let r = check_answer("From what I've read in Moby-Dick, Captain Ahab swore to hunt the white whale [1].", &[PASSAGE], &LexicalOnly, &th);
        assert!(r.ok(), "{r:?}");
        assert_eq!(r.cited(), vec![1]);
        // A paraphrase: the cross-encoder decides.
        let para = "He vowed to chase the creature across every ocean [1].";
        assert!(!check_answer(para, &[PASSAGE], &LexicalOnly, &th).ok());
        assert!(check_answer(para, &[PASSAGE], &Fixed(2.5), &th).ok());
        let r = check_answer(para, &[PASSAGE], &Fixed(-3.0), &th);
        assert_eq!(r.problem, Some("unsupported"));
        assert_eq!(r.sentences[0].score, Some(-3.0));
        // Uncited, out of range, don't-know.
        assert_eq!(check_answer("Ahab swore to hunt the whale.", &[PASSAGE], &Fixed(9.0), &th).problem, Some("uncited"));
        assert_eq!(check_answer("Ahab swore to hunt the whale [2].", &[PASSAGE], &Fixed(9.0), &th).problem, Some("bad_citation"));
        let r = check_answer("Captain Ahab swore to hunt the white whale [1]. The passages I recall don't say why.", &[PASSAGE], &LexicalOnly, &th);
        assert!(r.ok(), "{r:?}");
        assert!(!r.dont_know);
        let r = check_answer("The passages I recall don't say.", &[PASSAGE], &LexicalOnly, &th);
        assert!(r.ok() && r.dont_know, "{r:?}");
        // Cited or not, saying the passages don't answer is no claim to support.
        let r = check_answer("The passages don't say why he swore it [1].", &[PASSAGE], &Fixed(-9.0), &th);
        assert!(r.ok() && r.dont_know, "{r:?}");
        // Whole-answer problems come first.
        assert_eq!(check_answer("Ahab, the gypsy, swore [1].", &[PASSAGE], &Fixed(9.0), &th).problem, Some("denylist"));
    }

    #[test]
    fn saying_the_passages_dont_answer_needs_no_citation() {
        for s in [
            "The passages I recall don't say.",
            "The passage does not explicitly state why Elizabeth refuses him.",
            "The provided chapters do not clearly describe what Lord Henry teaches Dorian.",
            "That isn't directly stated in what I've read.",
            "I don't know based on what I've learned.",
            "I haven't read anything about that.",
        ] {
            assert!(is_dont_know_sentence(s), "{s}");
        }
        for s in ["Darcy does not dance with Elizabeth at first.", "Ahab hunts the whale.", "He did not tell her the truth."] {
            assert!(!is_dont_know_sentence(s), "{s}");
        }
    }

    #[test]
    fn pronouns_are_scored_with_the_name_before_them() {
        assert_eq!(resolve_pronoun("Mr. Darcy is a wealthy man .", "He is proud ."), Some("Mr. Darcy is proud .".into()));
        assert_eq!(resolve_pronoun("Raskolnikov kills the pawnbroker .", "His axe is hidden ."), Some("Raskolnikov's axe is hidden .".into()));
        assert_eq!(resolve_pronoun("Gabriel's soul fades .", "She sleeps ."), Some("Gabriel sleeps .".into()));
        assert_eq!(resolve_pronoun("After Catherine marries Edgar Linton, he leaves .", "They part ."), Some("Catherine part .".into()));
        assert_eq!(resolve_pronoun("The sea is vast .", "It covers the earth ."), None);
        assert_eq!(resolve_pronoun("the sea is vast .", "He swims ."), None, "no name before");
        assert_eq!(resolve_pronoun("Mr. Darcy is proud .", "Darcy is rich ."), None);
    }

    #[test]
    fn quotes_from_the_book_are_not_sage_speaking() {
        assert_eq!(format_problem("Huck says, \"I felt as light as a feather\" [1]."), None);
        assert_eq!(format_problem("Huck says, “I felt as light as a feather” [1]."), None);
        assert_eq!(format_problem("I felt sad reading it [1]."), Some("persona"));
    }

    #[test]
    fn quotes_must_be_in_the_passage_word_for_word() {
        assert_eq!(quotes_in("He said \"Call me Ishmael\" and “left” [1]."), vec!["Call me Ishmael", "left"]);
        assert!(quotes_in("No quotes here [1].").is_empty());
        // A quotation the sentence splitter cut open is still a quote.
        assert_eq!(quotes_in("The Cat says \"we’re all mad here. [1][4]"), vec!["we’re all mad here."]);
        assert_eq!(quotes_in("He said “I will kill you [2]"), vec!["I will kill you"]);
        assert_eq!(quotes_in("\"Call me Ishmael\" and “left” [1]."), vec!["Call me Ishmael", "left"]);
        let p = "It was all very well to say “Drink me,” but the wise little Alice was not going to do _that_ in a hurry.";
        assert!(quoted_in("drink me", p));
        assert!(quoted_in("Alice was not going to do that", p), "Gutenberg's _italics_ aside");
        assert!(!quoted_in("drink me now", p));
        assert!(!quoted_in("me, but", "drink me, butter"), "whole words");
        assert!(quoted_in("Dantès", "the abbé taught Dantes"), "accents aside");
        assert!(!quoted_in("Llámame Ismael", "Call me Ishmael. Some years ago"));
    }

    #[test]
    fn names_and_numbers_are_found() {
        assert_eq!(names_in("Victor Frankenstein studied at the university of Ingolstadt ."), vec!["Victor", "Frankenstein", "Ingolstadt"]);
        assert_eq!(names_in("Mr. Darcy's estate is called Pemberley in Derbyshire"), vec!["Darcy", "Pemberley", "Derbyshire"]);
        assert_eq!(names_in("He married her fifteen years ago, in 1820"), vec!["fifteen", "1820"]);
        assert_eq!(names_in("From what I've read, one of them left"), Vec::<String>::new());
        assert_eq!(names_in("The Count and his three brides"), vec!["three"]);
    }

    fn lighthouse() -> Vec<(String, String)> {
        vec![
            ("The Lighthouse › Chapter 1".into(), "Every night the old keeper climbed the tower and lit the great lamp. “I watch for the ships,” he said.".into()),
            ("The Lighthouse › Chapter 2".into(), "Silas Merrow kept the light for forty years.".into()),
        ]
    }

    #[test]
    fn a_sentence_is_judged_against_the_passages_named_for_it() {
        let th = Thresholds { cross: 0.0, lexical: 0.8, grounded: GROUNDED_SHARE, blend: BLEND_SHARE };
        let sources = lighthouse();
        let g = Grounding { question: "What did the keeper do?", sources: &sources };
        // Stated by [1]: cited with [1], whatever it cited.
        let c = judge("Every night the old keeper climbed the tower and lit the great lamp [2].", "", &[1], &g, &LexicalOnly, &th);
        assert!(c.ok, "{c:?}");
        assert_eq!(c.cites, vec![1]);
        // The checking model named nothing, and no passage holds every word of it.
        assert_eq!(judge("The keeper lit the great lamp for the fishermen every night [1].", "", &[], &g, &LexicalOnly, &th).problem, Some("unsupported"));
        // The checking model named nothing, but one passage holds every word of it, near what the
        // question asks about: that passage.
        let c = judge("The keeper lit the great lamp every night [2].", "", &[], &g, &LexicalOnly, &th);
        assert!(c.ok, "{c:?}");
        assert_eq!(c.cites, vec![1]);
        // A name the passages named don't have, but another passage does: that one is added.
        let c = judge("Silas Merrow kept the light for forty years [1].", "", &[1], &g, &Fixed(2.0), &th);
        assert!(c.ok, "{c:?}");
        assert_eq!(c.cites, vec![1, 2]);
        // But a clause half in one passage and half in another is two pieces joined into one
        // event (here: that the old keeper of [1] is the Silas Merrow of [2]).
        let c = judge("Silas Merrow, the old keeper, climbed the tower and lit the great lamp [1].", "", &[1], &g, &Fixed(2.0), &th);
        assert_eq!(c.problem, Some("blend"), "{c:?}");
        // A name or number no passage has.
        assert_eq!(judge("Every night the keeper Tom climbed the tower and lit the lamp [1].", "", &[1], &g, &Fixed(2.0), &th).problem, Some("names"));
        assert_eq!(judge("Every night for 60 years the keeper lit the great lamp [1].", "", &[1, 2], &g, &Fixed(2.0), &th).problem, Some("names"));
        // A number from the question is the visitor's own.
        let g2 = Grounding { question: "Did the keeper of 1820 light the lamp?", sources: &sources };
        assert!(judge("The keeper of 1820 lit the great lamp every night [1].", "", &[1], &g2, &LexicalOnly, &th).ok);
        // Quotes: word for word, from any passage.
        assert!(judge("He said, \"I watch for the ships\" [1].", "", &[1], &g, &Fixed(2.0), &th).ok);
        assert_eq!(judge("He said, \"I watch for whales\" [1].", "", &[1], &g, &Fixed(2.0), &th).problem, Some("quote"));
        // A quote left open (a quotation the splitter cut in two) is checked word for word too.
        assert!(judge("He said, “I watch for the ships [1].", "", &[1], &g, &Fixed(2.0), &th).ok);
        assert_eq!(judge("He said, “I watch for whales [1].", "", &[1], &g, &Fixed(2.0), &th).problem, Some("quote"));
        // Not about what it says: few of its words are there (its clause fails first), and the
        // cross-encoder agrees.
        assert_eq!(judge("He secretly painted portraits in the cellar [1].", "", &[1], &g, &Fixed(-3.0), &th).problem, Some("clause"));
        let loose = Thresholds { grounded: 0.0, ..th };
        assert_eq!(judge("The keeper polished and painted the lamp [1].", "", &[1], &g, &Fixed(-3.0), &loose).problem, Some("unsupported"));
        // Mostly things the passages don't say, although the checking model named one: the added
        // clause fails on its own.
        assert_eq!(
            judge("Every night the keeper lit the lamp as part of his secret plan to summon the drowned sailors [1].", "", &[1], &g, &Fixed(2.0), &th).problem,
            Some("clause")
        );
        // The question's own words count: the visitor's premise.
        let g3 = Grounding { question: "Why did the keeper of the haunted lighthouse climb the tower?", sources: &sources };
        assert!(judge("The keeper of the haunted lighthouse climbed the tower every night [1].", "", &[1], &g3, &Fixed(2.0), &th).ok);
        // Nothing but the lead-in.
        assert_eq!(judge("From what I've read in The Lighthouse › Chapter 1. [1]", "", &[1], &g, &Fixed(2.0), &th).problem, Some("no_claim"));
    }

    /// `CHECKS_ANSWERS=answers.json cargo test … on_the_question_report -- --ignored --nocapture`:
    /// for each `{"id", "q", "text", "titles"}`, whether [`on_the_question`] and
    /// [`answers_what_is_asked`] keep it (to try the rules on recorded answers).
    #[test]
    #[ignore]
    fn on_the_question_report() {
        let Ok(path) = std::env::var("CHECKS_ANSWERS") else { return };
        let items: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for v in items {
            let titles: Vec<String> = v["titles"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect();
            let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
            let (q, text) = (v["q"].as_str().unwrap(), v["text"].as_str().unwrap());
            println!("{}\t{}\t{}\t{}", v["id"].as_str().unwrap(), on_the_question(q, text, &titles), answers_what_is_asked(q, text, &titles), q);
        }
    }

    #[test]
    fn numbers_read_as_words_and_figures() {
        assert_eq!(number_twin("16").as_deref(), Some("sixteen"));
        assert_eq!(number_twin("sixteen").as_deref(), Some("16"));
        assert_eq!(number_twin("40").as_deref(), Some("forty"));
        assert_eq!(number_twin("41"), None);
        let sources = vec![("Red-Headed League".to_string(), "He offered four pounds a week to copy out the Encyclopaedia.".to_string())];
        let g = Grounding { question: "What work was Jabez Wilson paid for?", sources: &sources };
        let th = Thresholds { cross: 0.0, lexical: 0.8, grounded: GROUNDED_SHARE, blend: BLEND_SHARE };
        assert_ne!(judge("Jabez Wilson was offered 4 pounds a week to copy out the Encyclopaedia [1].", "", &[1], &g, &Fixed(2.0), &th).problem, Some("names"));
    }

    #[test]
    fn a_number_must_stand_near_what_the_question_asks_about() {
        let passages = ["Very soon his sister noticed it and got it into her head to move the furniture, especially the chest of drawers \
                         and the desk. She did not dare to ask for help from her father, and the maid would not help: the sixteen year old maid \
                         had carried on bravely since the cook had left.",
                        "Would his sister have to go and earn money? She was still a child of seventeen."];
        let titles = ["Metamorphosis"];
        assert_eq!(near_the_question("Gregor's sister is sixteen years old.", "How old is Gregor's sister?", &titles, &passages[..1]), Some(false));
        assert_eq!(near_the_question("Gregor's sister is seventeen years old.", "How old is Gregor's sister?", &titles, &passages[1..]), Some(true));
        assert!(asks_for_a_number("How old is Gregor's sister?") && !asks_for_a_number("Who is Gregor's sister?"));
    }

    #[test]
    fn a_theory_is_not_stated_as_fact() {
        let p = ["\u{201c}What is your theory, then?\u{201d} \u{201c}Well, my theory is that he followed Drebber as far as the Brixton Road. \
                  When there, a fresh altercation arose between them, in the course of which Drebber received a blow from the stick, \
                  in the pit of the stomach, perhaps, which killed him without leaving any mark.\u{201d}"];
        assert!(states_a_guess_as_fact("Enoch Drebber dies after a blow from the stick which killed him without leaving any mark.", &p));
        assert!(!states_a_guess_as_fact("Gregson thought Drebber was killed by a blow from the stick.", &p));
    }

    #[test]
    fn the_answer_must_speak_to_the_question_and_give_what_it_asks() {
        let t = ["Great Expectations by Charles Dickens"];
        assert!(!on_the_question("Who brought Pip up by hand?", "From what I've read in Great Expectations by Charles Dickens, Mr. Pumblechook formally received Pip as if he were the Sheriff [2].", &t));
        assert!(on_the_question("Who brought Pip up by hand?", "From what I've read in Great Expectations by Charles Dickens, Pip's sister brought him up by hand [2].", &t));
        assert!(on_the_question("What is Mr. Utterson's profession?", "Mr. Utterson is a lawyer [1].", &[]));
        let m = ["Moby-Dick; or, The Whale by Herman Melville"];
        assert!(!answers_what_is_asked("What is the name of Captain Ahab's wife?", "From what I've read in Moby-Dick; or, The Whale by Herman Melville, Captain Ahab has a wife who was wedded to him not three voyages ago [1].", &m));
        assert!(answers_what_is_asked("What is the name of Captain Ahab's ship?", "From what I've read in Moby-Dick; or, The Whale by Herman Melville, Captain Ahab's ship is the Pequod [1].", &m));
        assert!(!answers_what_is_asked("How many daughters do the Bennets have?", "The Bennets have daughters [1].", &[]));
        assert!(answers_what_is_asked("How many daughters do the Bennets have?", "The Bennets have five daughters [1].", &[]));
    }

    #[test]
    fn a_sentence_wholly_in_one_passage_needs_no_checking_model() {
        let sources = vec![
            ("The Picture of Dorian Gray › CHAPTER XI".to_string(), "His eye fell on the yellow book that Lord Henry had sent him.".to_string()),
            ("The Picture of Dorian Gray › CHAPTER II".to_string(), "Lord Henry went out into the garden.".to_string()),
        ];
        let titles = ["The Picture of Dorian Gray"];
        assert_eq!(whole_in_one_passage("Lord Henry sent Dorian the yellow book.", "Who sent Dorian the yellow book?", &titles, &sources), Some(1));
        assert_eq!(whole_in_one_passage("Basil sent Dorian the yellow book.", "Who sent Dorian the yellow book?", &titles, &sources), None);
        assert_eq!(lead_in_book("From what I've read in Dracula by Bram Stoker, the Count sleeps by day [1].").as_deref(), Some("Dracula by Bram Stoker"));
        assert_eq!(lead_in_book("From what I've read in Chapter II, Pip's sister brought him up [1]."), None);
    }

    #[test]
    fn overview_questions_are_recognised() {
        for q in [
            "What's the tldr of The Odyssey",
            "What can you tell me about the stone ages",
            "What is Moby-Dick about?",
            "Tell me about Emma",
            "Can you summarize Hamlet?",
            "Give me a quick overview of the French Revolution",
            "What happens in Great Expectations?",
            "tl;dr Ulysses",
            "What do you know about whales?",
            "Describe the Stone Age",
        ] {
            assert!(is_overview(q), "{q}");
        }
        for q in ["Who is Ahab?", "How old is Pip?", "What is the name of Ahab's ship?", "Where does Dorian hide his portrait?", "Why did Anna die?", "Explain why Ahab hates the whale"] {
            assert!(!is_overview(q), "{q}");
        }
    }

    #[test]
    fn a_summary_sentence_may_join_what_its_passages_say() {
        let th = Thresholds::default();
        let sources: Vec<(String, String)> = vec![
            ("The Odyssey › Book I".into(), "Odysseus wandered for ten years on his way home to Ithaca after the fall of Troy.".into()),
            ("Odyssey".into(), "In Ithaca his wife Penelope held off the many suitors who wished to marry her.".into()),
        ];
        let s = "From what I've read in The Odyssey, Odysseus wandered for ten years on his way home after Troy, while Penelope held off the suitors in Ithaca [1][2].";
        let summary = Grounding { question: "What's the tldr of The Odyssey?", sources: &sources };
        let c = judge(s, "", &[1, 2], &summary, &Fixed(-5.0), &th);
        assert!(c.ok, "{c:?}");
        assert_eq!(c.cites, vec![1, 2]);
        // Each clause must still be stated by one of them.
        let texts: Vec<&str> = sources.iter().map(|(_, t)| t.as_str()).collect();
        let q = "What's the tldr of The Odyssey?";
        assert!(clauses_each_supported("Odysseus wandered for ten years, while Penelope held off the suitors", q, &texts, &Fixed(-5.0), &th));
        assert!(!clauses_each_supported("Odysseus wandered for ten years, while Penelope wove a shroud for her father-in-law", q, &texts, &Fixed(-5.0), &th));
        assert!(clauses_each_supported("Odysseus wandered for ten years, while Penelope wove a shroud for her father-in-law", q, &texts, &Fixed(3.0), &th));
    }

    #[test]
    fn two_true_pieces_from_two_passages_are_not_one_event() {
        let th = Thresholds::default();
        let sources: Vec<(String, String)> = vec![
            ("The Picture of Dorian Gray › CHAPTER X.".into(), "He unlocked the door of the room that was to keep his secret. He had not entered the place for more than four years. It was a large room, specially built by the last Lord Kelso.".into()),
            ("The Picture of Dorian Gray › CHAPTER IX.".into(), "Dorian rushed between the painter and the screen. The portrait stood behind the screen in the corner of the library.".into()),
        ];
        let g = Grounding { question: "Where does Dorian Gray hide his portrait?", sources: &sources };
        let blended = "From what I've read in The Picture of Dorian Gray, Dorian hides his portrait behind a screen in a specially built room, which he has not entered for more than four years [1][2].";
        assert_eq!(judge(blended, "", &[1, 2], &g, &Fixed(3.0), &th).problem, Some("blend"));
        // Each clause stated by one passage: fine, cited with both.
        let both = "From what I've read in The Picture of Dorian Gray, the portrait stood behind the screen in the library, and Dorian had not entered the specially built room for more than four years [1][2].";
        let c = judge(both, "", &[1, 2], &g, &Fixed(3.0), &th);
        assert!(c.ok, "{c:?}");
        assert_eq!(c.cites, vec![1, 2]);
    }

    #[test]
    fn a_failing_sentence_can_be_cut_at_a_clause() {
        let titles = ["A Study in Scarlet by Arthur Conan Doyle"];
        assert_eq!(
            clause_cuts("From what I've read in A Study in Scarlet by Arthur Conan Doyle, Jefferson Hope was a jarvey in London, as Holmes concluded he would stay one [1].", &titles),
            vec![
                "From what I've read in A Study in Scarlet by Arthur Conan Doyle, Jefferson Hope was a jarvey in London.",
                // Before a trailing place ("in London"), too.
                "From what I've read in A Study in Scarlet by Arthur Conan Doyle, Jefferson Hope was a jarvey."
            ]
        );
        // Longest first; never inside the lead-in or an open quote; at least three words.
        assert_eq!(
            clause_cuts("From what I've read, Hyde murders an old man in the street and tramples him, which horrifies the maid [3].", &[]),
            vec!["From what I've read, Hyde murders an old man in the street and tramples him."],
            "never inside a list: \"the fox and the lion\" is not cut to \"the fox\""
        );
        // A participle phrase or an "as" clause after the claim.
        assert_eq!(
            clause_cuts("Ownership in Rust is a set of rules that govern how memory is managed, ensuring safety and efficiency [2].", &[]),
            vec!["Ownership in Rust is a set of rules that govern how memory is managed."]
        );
        assert_eq!(
            clause_cuts("From what I've read in Emma [1], the novel is about Emma's character development as she learns to see her mistakes.", &["Emma"]),
            vec!["From what I've read in Emma, the novel is about Emma's character development."]
        );
        assert!(clause_cuts("He said \"I came, and I saw [1].", &[]).is_empty());
        assert!(clause_cuts("Ahab hunts the whale [1].", &[]).is_empty());
        assert_eq!(clauses("Hyde murders a man, which horrifies the maid"), vec!["Hyde murders a man", "horrifies the maid"]);
        assert_eq!(clauses("Renfield is a patient who eats flies and spiders"), vec!["Renfield is a patient", "eats flies", "spiders"]);
    }

    #[test]
    fn names_have_variants_and_words_their_forms() {
        let words: HashSet<String> = plain_words("“Your sister, Avdotya Romanovna,” said he, and Mrs. Dean nodded.").into_iter().collect();
        assert!(name_in("Dounia", &words));
        assert!(name_in("Nelly", &words));
        assert!(!name_in("Sonia", &words));
        for (a, b) in [("hides", "hiding"), ("married", "marriage"), ("marries", "marry"), ("planned", "plan"), ("escaped", "escape"), ("killed", "kill"), ("hid", "hide")] {
            assert_eq!(stem(a), stem(b), "{a} {b}");
        }
        assert_ne!(stem("killed"), stem("kiln"));
        assert_eq!(stem("the"), None);
    }

    #[test]
    fn a_lead_in_naming_a_title_with_commas_is_removed_whole() {
        let titles = ["Moby-Dick; or, The Whale by Herman Melville"];
        assert_eq!(claim_for("From what I've read in Moby-Dick; or, The Whale by Herman Melville, the ship is the Pequod [1].", &titles), "the ship is the Pequod.");
        assert_eq!(claim_for("From what I've read in Moby-Dick, the ship is the Pequod [1].", &titles), "the ship is the Pequod .");
    }

    #[test]
    fn sentences_are_recited_at_their_end() {
        assert_eq!(recite("From what I've read in Emma [2], Emma matches Harriet [1].", &[1, 3]), "From what I've read in Emma, Emma matches Harriet [1][3].");
        assert_eq!(recite("From what I've read in [2], the word was RACHE [2][3].", &[2]), "From what I've read, the word was RACHE [2].");
        assert_eq!(recite("He said \"the woman.\" [1]", &[1]), "He said \"the woman.\" [1]");
        assert_eq!(recite("The Cat says \"we’re all mad here. [1][4]", &[1, 4]), "The Cat says \"we’re all mad here.\" [1][4]");
        assert_eq!(recite("He said “I will go. [2]", &[2]), "He said “I will go.” [2]");
        assert_eq!(recite("It was the _Demeter_. [1]", &[1]), "It was the _Demeter_ [1].");
        assert_eq!(recite("I don't know based on what I've learned. [1][2]", &[]), "I don't know based on what I've learned.");
        assert_eq!(without_citations("Lit the lamp [1]. "), "Lit the lamp.");
    }

    #[test]
    fn the_checking_model_reads_the_part_of_a_long_passage_that_matters() {
        let filler: String = (0..300).map(|i| format!("w{i} ")).collect();
        let passage = format!("{filler} a prince should imitate the fox and the lion {filler}");
        let f = focus(&passage, "A prince should imitate the fox and the lion [1].");
        assert!(f.contains("imitate the fox and the lion"), "{f}");
        assert!(f.starts_with("… ") && f.ends_with(" …"));
        assert_eq!(f.split_whitespace().count(), FOCUS_WORDS + 2);
        assert_eq!(focus("short passage", "anything"), "short passage");
    }

    #[test]
    fn long_passages_are_scored_in_windows() {
        let long: String = (0..600).map(|i| format!("w{i} ")).collect();
        let w = windows(&long);
        assert!(w.len() >= 3);
        assert!(w.iter().all(|x| x.split_whitespace().count() <= WINDOW_WORDS));
        assert!(w.last().unwrap().ends_with("w599"));
        assert_eq!(windows("short passage").len(), 1);
    }
}

// ── "The passages don't say" ────────────────────────────────────────────────────────────────

/// A sentence saying the passages don't give a detail (a name, a number, a date) of something
/// they speak of: "From what I've read in The Invisible Man, the cat is never named; it is
/// described as a lean white cat, very dirty [1]." See [`not_stated`].
#[derive(Clone, Debug, PartialEq)]
pub struct NotStated {
    /// The part that says what isn't given, as a sentence ("…, the cat is never named.").
    pub head: String,
    /// What follows it about the same thing ("it is described as a lean white cat, very
    /// dirty"), checked like any claim.
    pub rest: Option<String>,
    /// The words (stems) of what it is about ("cat").
    pub subject: Vec<String>,
    /// What isn't given.
    pub detail: Detail,
}

/// Whether a sentence written for a follow-up is about what the follow-up was resolved to
/// (`subject`: the conversation's names it carries and the things the question says "the"
/// of; [`super::followup::subject_of`]): a passage it cites speaks of the subject, and to a
/// question for a name, every name the sentence gives that the question, the subject and the
/// titles don't is written right next to the subject in a cited passage. "His first name is
/// Richard [1]" for Mr. Utterson, when [1]'s Richard is Mr. Richard Enfield, fails; "Gabriel
/// John Utterson" passes. Without a subject, or a cited passage, nothing to hold it to.
/// Words a name given for a follow-up's subject may be from it in a cited passage ("Jack
/// Dawkins—lummy Jack—the Dodger").
const NAME_WINDOW: usize = 6;

/// Words before a name that aren't part of it.
const HONORIFICS: &[&str] = &["the", "mr", "mrs", "miss", "ms", "dr", "sir", "lady", "lord", "saint", "st"];

pub fn about_subject(claim: &str, subject: &[String], cited: &[&str], question: &str, titles: &[&str]) -> bool {
    // Each subject by its last word ("Crane", "Man" for "the Underground Man's"), and a name by
    // its first word too ("Ichabod"): a passage may call someone either.
    let terms: Vec<String> = subject
        .iter()
        .flat_map(|s| {
            let s = s.trim_end_matches("'s").trim_end_matches("’s");
            let ws: Vec<String> = plain_words(s).into_iter().filter(|w| !HONORIFICS.contains(&w.as_str())).collect();
            let first = (ws.len() >= 2 && s.trim_start().chars().next().is_some_and(char::is_uppercase)).then(|| ws[0].clone());
            ws.last().cloned().into_iter().chain(first)
        })
        .filter(|w| w.chars().count() >= 3 && !STOPWORDS.contains(&w.as_str()))
        .collect();
    if terms.is_empty() || cited.is_empty() {
        return true;
    }
    let is_term = |w: &str| terms.iter().any(|t| t == w || light_stem(t) == light_stem(w));
    let passages: Vec<Vec<String>> = cited.iter().map(|p| plain_words(p)).collect();
    if !passages.iter().any(|ws| ws.iter().any(|w| is_term(w))) {
        return false;
    }
    if asked_detail(question) != Some(Detail::Name) {
        return true;
    }
    let mut known: HashSet<String> = plain_words(question).into_iter().collect();
    known.extend(titles.iter().flat_map(|t| plain_words(t)));
    known.extend(subject.iter().flat_map(|s| plain_words(s)));
    for name in names_in(claim) {
        for w in plain_words(&name) {
            if known.contains(&w) || w.chars().all(|c| c.is_ascii_digit()) || STOPWORDS.contains(&w.as_str()) {
                continue;
            }
            let next_to_subject = passages.iter().any(|ws| {
                ws.iter().enumerate().any(|(i, x)| x == &w && ws[i.saturating_sub(NAME_WINDOW)..(i + NAME_WINDOW + 1).min(ws.len())].iter().any(|y| is_term(y)))
            });
            if !next_to_subject {
                return false;
            }
        }
    }
    true
}

/// The kind of detail a [`NotStated`] sentence says isn't given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Name,
    Number,
    Date,
    Other,
}

fn not_stated_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let details = r"(?:name|names|named|called|age|old|how\s+many|how\s+much|number|date|year|when)";
        let verbs = r"(?:say|give|mention|tell|state|reveal|name|specify|record)";
        let past = r"(?:given|mentioned|stated|said|told|revealed|specified)";
        Regex::new(&format!(
            r"(?i)\b(?:is|was|are|were)\s+(?:never|not)\s+(?:once\s+|actually\s+)?(?:named|given\s+(?:a|any)\s+name|called\s+by\s+(?:a|any|its|his|her)\s+name|dated)\b|\b(?:isn't|wasn't|aren't|weren't|isn’t|wasn’t)\s+(?:named|given\s+(?:a|any)\s+name)\b|\b(?:goes|go|went|remains?|remained|is|was|are|were|stays?|stayed)\s+(?:unnamed|nameless|without\s+a\s+name)\b|\b(?:name|age|number|date|year|birthday|surname)s?\b[^.;]{{0,40}}?\b(?:(?:is|was|are|were)\s+(?:never|not)|isn't|wasn't|isn’t|wasn’t)\s+{past}\b|\b(?:do|does|did)\s*(?:n't|n’t|\s+not)\s+{verbs}\b[^.;]{{0,60}}?\b{details}\b|\bnever\s+(?:names?|named|naming)\b|\bnever\s+(?:say|says|said|give|gives|gave|mention|mentions|mentioned|tell|tells|told|reveal|reveals|revealed|state|states|stated)\b[^.;]{{0,60}}?\b{details}\b"
        ))
        .unwrap()
    })
}

/// Words of a [`NotStated`] sentence that don't say what it is about.
const NOT_SUBJECT: &[&str] = &[
    "name", "names", "named", "naming", "call", "called", "calls", "age", "old", "number", "many", "much", "date", "dated", "year", "years",
    "when", "birthday", "surname", "passage", "passages", "recall", "say", "says", "said", "give", "gives", "given", "gave", "mention",
    "mentions", "mentioned", "tell", "tells", "told", "state", "states", "stated", "reveal", "reveals", "revealed", "specify", "specified",
    "record", "never", "unnamed", "nameless", "book", "books", "text", "source", "sources", "read", "only", "once", "anywhere", "actually",
    "identified", "know", "sage", "dont", "doesnt", "didnt", "isnt", "wasnt", "arent", "werent", "not", "does", "did", "recalled", "learned",
];

/// The stems of `text` that say what it is about: [`NOT_SUBJECT`] and the titles' words aside.
fn subject_stems(text: &str, titles: &[&str]) -> Vec<String> {
    let skip: HashSet<String> = NOT_SUBJECT.iter().filter_map(|w| stem(w)).chain(titles.iter().flat_map(|t| stems(t))).collect();
    let mut out: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
        .filter_map(stem)
        .filter(|w| !skip.contains(w))
        .collect();
    let mut seen = HashSet::new();
    out.retain(|w| seen.insert(w.clone()));
    out
}

/// The words (stems) of what `question` asks about, the words of naming, counting and dating
/// and the titles' words aside ("What was the cat's name?" → "cat").
pub fn asked_subject(question: &str, titles: &[&str]) -> Vec<String> {
    subject_stems(question, titles)
}

/// `sentence` as a [`NotStated`] sentence, if it is one: it says a name, a number or a date
/// isn't given (`not_stated_re`), and what it is about is in it (its words other than the
/// lead-in, the titles and the words of saying and naming) or, for "it is never named", in
/// `question`. What follows a ";", a dash, a colon or ", but" is its `rest`.
pub fn not_stated(sentence: &str, titles: &[&str], question: &str) -> Option<NotStated> {
    let bare = without_citations(sentence);
    let m = not_stated_re().find(&bare)?;
    let after = &bare[m.end()..];
    let breaks = ["; ", " — ", " – ", " - ", ": ", ", but ", ", though ", ", only ", ", and it ", ", and they ", ", although "];
    let cut = breaks.iter().filter_map(|b| after.find(b).map(|i| (i, b.len()))).min_by_key(|(i, _)| *i);
    let (head, rest) = match cut {
        Some((i, len)) => {
            let rest = after[i + len..].trim().trim_end_matches(['.', '!', '?']).trim().to_string();
            let rest = (rest.split_whitespace().count() >= 3).then(|| {
                let mut c = rest.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
            });
            (format!("{}.", bare[..m.end() + i].trim_end_matches([',', ' '])), rest)
        }
        None => (bare.trim().to_string(), None),
    };
    let head = if head.ends_with(['.', '!', '?']) { head } else { format!("{head}.") };
    let lower = head.to_lowercase();
    let detail = if Regex::new(r"\b(?:name|names|named|naming|called|unnamed|nameless|surname)\b").ok()?.is_match(&lower) {
        Detail::Name
    } else if Regex::new(r"\b(?:age|old|how many|how much|number)\b").ok()?.is_match(&lower) {
        Detail::Number
    } else if Regex::new(r"\b(?:date|dated|year|when|birthday)\b").ok()?.is_match(&lower) {
        Detail::Date
    } else {
        Detail::Other
    };
    let mut subject = subject_stems(&claim_for(&head, titles), titles);
    if subject.is_empty() {
        subject = subject_stems(question, titles);
    }
    if subject.is_empty() {
        return None;
    }
    Some(NotStated { head, rest, subject, detail })
}

/// Words around a subject word a detail would sit in.
pub const DETAIL_WINDOW: usize = 12;

/// Whether `passage` gives a detail of kind `detail` near one of `subject`'s words: a
/// capitalised word that doesn't start a sentence (a name), a number, or a year or month (a
/// date), within [`DETAIL_WINDOW`] words. Then "it is never named" may be wrong.
pub fn detail_near(detail: Detail, subject: &[String], passage: &str, question: &str) -> bool {
    if detail == Detail::Other {
        return false;
    }
    let raw: Vec<&str> = passage.split_whitespace().collect();
    let asked: HashSet<String> = plain_words(question).into_iter().collect();
    let months = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let is_detail = |i: usize| -> bool {
        let w = raw[i].trim_matches(|c: char| !c.is_alphanumeric());
        let lower = w.to_lowercase();
        let starts_sentence = i == 0 || raw[i - 1].ends_with(['.', '!', '?', '"', '“', '”', ':']);
        match detail {
            Detail::Name => {
                w.chars().next().is_some_and(char::is_uppercase)
                    && !starts_sentence
                    && w.chars().count() > 1
                    && !["i", "i'm", "i've", "i'll", "i'd", "mr", "mrs", "miss", "dr", "god", "sir"].contains(&lower.as_str())
                    && !asked.contains(&lower)
            }
            Detail::Number => w.chars().any(|c| c.is_ascii_digit()) || number_twin(&lower).is_some(),
            Detail::Date => (w.len() == 4 && w.chars().all(|c| c.is_ascii_digit())) || months.contains(&lower.as_str()),
            Detail::Other => false,
        }
    };
    (0..raw.len()).filter(|&i| stem(&raw[i].trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).is_some_and(|s| subject.contains(&s))).any(|i| {
        let lo = i.saturating_sub(DETAIL_WINDOW);
        let hi = (i + DETAIL_WINDOW + 1).min(raw.len());
        (lo..hi).any(|j| j != i && is_detail(j))
    })
}

/// The passages (numbered from 1) a [`NotStated`] sentence is about: those of `cited` that hold
/// every word of its subject and give no such detail near it ([`detail_near`]); none cited,
/// the first passage that does. Empty: it isn't about what the passages speak of (or they may
/// give the detail), and it is checked like any other sentence.
pub fn passages_about(ns: &NotStated, sources: &[(String, String)], cited: &[usize], question: &str) -> Vec<usize> {
    let about = |k: usize| {
        let (label, text) = &sources[k - 1];
        let words = stems(&format!("{label} {text}"));
        ns.subject.iter().all(|w| words.contains(w)) && !detail_near(ns.detail, &ns.subject, text, question)
    };
    let mine: Vec<usize> = cited.iter().copied().filter(|&k| (1..=sources.len()).contains(&k) && about(k)).collect();
    if !mine.is_empty() || !cited.is_empty() {
        return mine;
    }
    (1..=sources.len()).find(|&k| about(k)).into_iter().collect()
}

#[cfg(test)]
mod not_stated_tests {
    use super::*;

    const CAT: &str = "I had a lean white cat, very dirty, that belonged to the old woman downstairs. The cat came to the window.";

    #[test]
    fn a_detail_the_passages_dont_give_is_told_from_an_answer() {
        let t = ["The Invisible Man"];
        let q = "What was the cats name? What was the cats name in The Invisible Man";
        let ns = not_stated("From what I've read in The Invisible Man, the cat is never named; it is described as a lean white cat, very dirty [1].", &t, q).unwrap();
        assert_eq!(ns.head, "From what I've read in The Invisible Man, the cat is never named.");
        assert_eq!(ns.rest.as_deref(), Some("It is described as a lean white cat, very dirty"));
        assert_eq!(ns.subject, vec!["cat".to_string()]);
        assert_eq!(ns.detail, Detail::Name);
        let ns2 = not_stated("The passages I recall don't give the cat's name [1].", &t, q).unwrap();
        assert_eq!((ns2.subject.clone(), ns2.rest.clone()), (vec!["cat".to_string()], None));
        // "It is never named": the question says what.
        assert_eq!(not_stated("It is never named [1].", &t, q).unwrap().subject, vec!["cat".to_string()]);
        assert!(not_stated("The passages don't say how many men were on the ship.", &t, q).is_some_and(|n| n.detail == Detail::Number));
        for s in ["Griffin tried it on a cat first [1].", "The cat was named Tom [1].", "The passages I recall don't say.", "The cat's name was given as Tom [1]."] {
            assert_eq!(not_stated(s, &t, q), None, "{s}");
        }
    }

    #[test]
    fn it_holds_only_for_passages_about_the_subject_without_the_detail() {
        let t = ["The Invisible Man"];
        let q = "What was the cats name?";
        let ns = not_stated("The cat is never named [1].", &t, q).unwrap();
        let sources = vec![
            ("The Invisible Man".to_string(), "Griffin worked in his room in Great Portland Street.".to_string()),
            ("The Invisible Man".to_string(), CAT.to_string()),
            ("The Invisible Man".to_string(), "The old woman called her cat Tibbles, and the cat came.".to_string()),
        ];
        assert_eq!(passages_about(&ns, &sources, &[1], q), Vec::<usize>::new());
        assert_eq!(passages_about(&ns, &sources, &[2], q), vec![2]);
        assert_eq!(passages_about(&ns, &sources, &[], q), vec![2]);
        // A passage that may name it: not taken.
        assert_eq!(passages_about(&ns, &sources, &[3], q), Vec::<usize>::new());
        assert!(answers_what_is_asked(q, "From what I've read in The Invisible Man, the cat is never named [2].", &t));
    }
}

#[cfg(test)]
mod restated_calibration {
    use super::*;
    /// `cargo test --features observatory,bundled-models restated_scores -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn restated_scores() {
        let s = RerankSupport::default();
        let earlier = "A volcano erupts when hot lava, volcanic ash, and gases escape from a magma chamber below the surface through a vent or fissure in the crust";
        let ev = "Plants make food by absorbing energy from sunlight to transform water and carbon dioxide into oxygen and glucose";
        for (claim, e) in [
            ("A volcano is a crack in the ground that lets hot rock and gas flow out from deep below", earlier),
            ("Hot melted rock, ash and gas come up from under the ground and burst out", earlier),
            ("Volcanoes are found mostly where tectonic plates meet", earlier),
            ("A volcano is a mountain made of ice", earlier),
            ("Plants use sunlight to turn water and air into food for themselves", ev),
            ("Plants also need special food from the soil to help them make this sugar", ev),
            ("Plants eat insects to get their food", ev),
            ("Plants make oxygen at night by burning sugar", ev),
        ] {
            println!("RS\t{:?}\t{claim}", support_score(&s, claim, &[e]));
        }
    }
}
