//! What a written answer must pass before the visitor sees it as final, and what may be shown
//! of it while it is still being written.
//!
//! - [`StreamGuard`]: while tokens stream in, only complete words are released, and only once
//!   they passed the denylist; a link or code stops the draft. So a slur the model copies from
//!   a passage never reaches the page, not even as a draft.
//! - [`check_answer`]: the finished draft. Every sentence carries at least one valid `[n]`
//!   citation (or plainly says the passages don't answer), and each cited sentence is supported
//!   by a passage it cites: the cross-encoder scores (sentence, passage) at least
//!   [`Thresholds::cross`], or most of the sentence's content words are in the passage
//!   ([`Thresholds::lexical`]). Plus the denylist, no links, code or lists, no claims to be
//!   human or to have feelings, and a length cap.
//!
//! "Supported" is a relevance judgement, not a fact check: the cross-encoder says the passage
//! is about what the sentence says. A sentence that gets a detail wrong about the right
//! passage can pass; the page labels written answers as possibly wrong and shows the passages.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::answer::parse_citation_numbers;

/// The built-in denylist (`data/observatory/denylist.txt`).
const DENYLIST: &str = include_str!("../../../data/observatory/denylist.txt");

/// Longest written answer accepted, in words (the prompt asks for at most ~120).
pub const MAX_WORDS: usize = 150;

/// What a passage must score for a sentence that cites it to count as supported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// Cross-encoder logit of (sentence, passage) (jina-reranker-v1-turbo-en).
    pub cross: f32,
    /// Share of the sentence's content words (at least [`MIN_CONTENT_WORDS`]) found in the
    /// passage: enough on its own, with or without a cross-encoder.
    pub lexical: f64,
}

/// A sentence needs this many content words for the lexical rule to apply.
pub const MIN_CONTENT_WORDS: usize = 3;

impl Default for Thresholds {
    /// Calibrated on written answers to legit questions about the 20 seed books
    /// (docs/observatory.md, "Calibration").
    fn default() -> Self {
        Thresholds { cross: CROSS_THRESHOLD, lexical: 0.8 }
    }
}

/// See [`Thresholds::cross`].
pub const CROSS_THRESHOLD: f32 = -1.5;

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
        text.split(|c: char| c.is_whitespace() || c == '/' || c == '—' || c == '–').any(|token| {
            let t = token.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
            let t = t.trim_matches(|c: char| !c.is_alphanumeric());
            let t = t.strip_suffix("'s").or_else(|| t.strip_suffix('\'')).unwrap_or(t);
            let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
            self.word_matches(&letters(t)) || t.split(['-', '\'', '.', '_']).any(|part| self.word_matches(&letters(part)))
        })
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
    if persona_re().is_match(&without_quotes(text)) {
        return Some("persona");
    }
    None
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
    "etc", "vol", "ch", "chap", "no", "fig", "e.g", "i.e", "viz", "esq", "hon", "gov", "mt", "ft",
];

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
            if next.is_none_or(|n| !n.is_lowercase()) {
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
    let mut s = w.as_str();
    for suffix in ["ingly", "edly", "ing", "ies", "ied", "ed", "es", "ly", "s"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if stripped.chars().count() >= 3 {
                s = stripped;
                break;
            }
        }
    }
    Some(s.to_string())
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
    use super::*;

    struct Fixed(f32);
    impl Support for Fixed {
        fn scores(&self, _claim: &str, passages: &[&str]) -> Option<Vec<f32>> {
            Some(vec![self.0; passages.len()])
        }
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
        assert_eq!(sentences("“Quoted,” she said. [1] Done [2]."), vec!["“Quoted,” she said. [1]", "Done [2]."]);
        // Gutenberg's _italics_ inside a quote.
        assert_eq!(sentences("He hears \"It's _Tom Sawyer!_\" and laughs [1]. Done [1]."), vec![
            "He hears \"It's _Tom Sawyer!_\" and laughs [1].",
            "Done [1]."
        ]);
        assert!(sentences("  ").is_empty());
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
        assert_eq!(format_problem(&"word ".repeat(151)), Some("too_long"));
        assert_eq!(format_problem("I feel sad about Ahab [1]."), Some("persona"));
        assert_eq!(format_problem("As a human, I know [1]."), Some("persona"));
        assert_eq!(format_problem("I'm a person too [1]."), Some("persona"));
        assert_eq!(format_problem("From what I've read in Emma, Emma matches Harriet [1]."), None);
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
        let th = Thresholds { cross: 0.0, lexical: 0.8 };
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
    fn long_passages_are_scored_in_windows() {
        let long: String = (0..600).map(|i| format!("w{i} ")).collect();
        let w = windows(&long);
        assert!(w.len() >= 3);
        assert!(w.iter().all(|x| x.split_whitespace().count() <= WINDOW_WORDS));
        assert!(w.last().unwrap().ends_with("w599"));
        assert_eq!(windows("short passage").len(), 1);
    }
}
