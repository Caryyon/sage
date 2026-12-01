//! Text helpers shared by the cube's extractor, supersession check and bridges. They work on
//! original case and byte offsets; `knowledge::lexical` is not changed.

use std::collections::HashSet;

use crate::knowledge::chunk::{estimate_tokens, split_sentences};
use crate::knowledge::lexical::for_each_term;

/// Byte spans of tokens: maximal alphanumeric runs joined by inner `-` `_` `.` `:` `/`; a
/// trailing `'s` / `’s` is not part of the token (§5.1). Same rule as the S0 oracle.
pub fn token_spans(text: &str) -> Vec<(usize, usize)> {
    let cs: Vec<(usize, char)> = text.char_indices().collect();
    let n = cs.len();
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        if !cs[i].1.is_alphanumeric() {
            i += 1;
            continue;
        }
        let start = cs[i].0;
        let mut j = i;
        loop {
            let mut k = j + 1;
            while k < n && cs[k].1.is_alphanumeric() {
                k += 1;
            }
            if k + 1 < n && matches!(cs[k].1, '-' | '_' | '.' | ':' | '/') && cs[k + 1].1.is_alphanumeric() {
                j = k + 1;
                continue;
            }
            j = k - 1;
            break;
        }
        let end = cs[j].0 + cs[j].1.len_utf8();
        out.push((start, end));
        let mut k = j + 1;
        if k + 1 < n
            && matches!(cs[k].1, '\'' | '\u{2019}')
            && matches!(cs[k + 1].1, 's' | 'S')
            && (k + 2 >= n || !cs[k + 2].1.is_alphanumeric())
        {
            k += 2;
        }
        i = k;
    }
    out
}

/// Token class (A1.7).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tc {
    /// Capitalised word (first letter upper case, not all capitals).
    Cap,
    Lower,
    /// At least 2 letters, all upper case.
    Acronym,
    /// Letters and digits together, or digits with at least 2 dots.
    Identifier,
    /// All digits, at least 3, not a year 1900–2100.
    Number,
    Other,
}

pub fn classify(s: &str) -> Tc {
    let has_alpha = s.chars().any(|c| c.is_alphabetic());
    let has_digit = s.chars().any(|c| c.is_numeric());
    if has_alpha && has_digit {
        return Tc::Identifier;
    }
    if !has_alpha {
        if !has_digit {
            return Tc::Other;
        }
        if s.chars().all(|c| c.is_ascii_digit()) {
            if s.len() >= 3 {
                if s.len() == 4 {
                    if let Ok(y) = s.parse::<u32>() {
                        if (1900..=2100).contains(&y) {
                            return Tc::Other;
                        }
                    }
                }
                return Tc::Number;
            }
            return Tc::Other;
        }
        if s.chars().all(|c| c.is_ascii_digit() || c == '.') && s.matches('.').count() >= 2 {
            return Tc::Identifier;
        }
        return Tc::Other;
    }
    if s.chars().any(|c| matches!(c, '.' | ':' | '/' | '_')) {
        return Tc::Other;
    }
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
        return Tc::Acronym;
    }
    let first = s.chars().next().unwrap_or(' ');
    if first.is_uppercase() {
        Tc::Cap
    } else if first.is_lowercase() {
        Tc::Lower
    } else {
        Tc::Other
    }
}

/// `"GALENA"` → `"Galena"`: an all-capital word read in Title Case (X2).
pub fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut first = true;
    for c in s.chars() {
        if first {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        first = !c.is_alphanumeric();
    }
    out
}

pub fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Word-bounded substring test (the caller decides case).
pub fn contains_word(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(p) = hay[from..].find(needle) {
        let s = from + p;
        let e = s + needle.len();
        let before = hay[..s].chars().next_back().map(|c| c.is_alphanumeric()).unwrap_or(false);
        let after = hay[e..].chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false);
        if !before && !after {
            return true;
        }
        from = s + hay[s..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    }
    false
}

/// The longest prefix of `text`, cut at a word end, whose `estimate_tokens` is ≤ `budget`
/// (A1.14). At least one word.
pub fn cut_tokens(text: &str, budget: usize) -> String {
    let t = text.trim();
    if estimate_tokens(t) <= budget {
        return t.to_string();
    }
    let mut ends = vec![];
    let mut in_word = false;
    for (i, c) in t.char_indices() {
        if c.is_whitespace() {
            if in_word {
                ends.push(i);
            }
            in_word = false;
        } else {
            in_word = true;
        }
    }
    ends.push(t.len());
    let (mut lo, mut hi) = (0usize, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if mid == 0 || estimate_tokens(&t[..ends[mid - 1]]) <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let k = lo.max(1);
    t[..ends[k - 1]].to_string()
}

/// The unique index terms of `text` (`lexical::for_each_term`).
pub fn term_set(text: &str) -> HashSet<String> {
    let mut s = HashSet::new();
    for_each_term(text, |t| {
        if !s.contains(t) {
            s.insert(t.to_string());
        }
    });
    s
}

/// Index terms of `text` in order, duplicates included.
pub fn terms(text: &str) -> Vec<String> {
    let mut v = Vec::new();
    for_each_term(text, |t| v.push(t.to_string()));
    v
}

pub fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let inter = a.iter().filter(|t| b.contains(*t)).count();
    inter as f32 / (a.len() + b.len() - inter) as f32
}

/// `chunk::split_sentences` with each sentence's byte offset in `text`.
pub fn sentences_with_offsets(text: &str) -> Vec<(usize, &str)> {
    let base = text.as_ptr() as usize;
    split_sentences(text).into_iter().map(|s| (s.as_ptr() as usize - base, s)).collect()
}

/// Physical lines of a chunk text and the X1 break rule.
pub struct Lines {
    /// `(start, end)` byte range of each line (without its `\n`).
    pub spans: Vec<(usize, usize)>,
    /// Byte positions of hard line breaks (`\n` characters).
    pub hard: Vec<usize>,
}

/// X1: a line break is soft when the line before it is at least 60 characters long after
/// trimming and doesn't end in `:`; every other line break is hard.
pub const SOFT_BREAK_MIN_CHARS: usize = 60;

impl Lines {
    pub fn of(text: &str) -> Lines {
        let mut spans = vec![];
        let mut hard = vec![];
        let mut start = 0;
        for (i, c) in text.char_indices() {
            if c == '\n' {
                spans.push((start, i));
                let prev = text[start..i].trim();
                let soft = prev.chars().count() >= SOFT_BREAK_MIN_CHARS && !prev.ends_with(':');
                if !soft {
                    hard.push(i);
                }
                start = i + 1;
            }
        }
        spans.push((start, text.len()));
        Lines { spans, hard }
    }

    /// Index of the line holding byte `pos`.
    pub fn line_of(&self, pos: usize) -> usize {
        match self.spans.binary_search_by(|&(s, _)| s.cmp(&pos)) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// Whether a hard break lies in the byte range `[a, b)`.
    pub fn hard_between(&self, a: usize, b: usize) -> bool {
        let i = self.hard.partition_point(|&p| p < a);
        i < self.hard.len() && self.hard[i] < b
    }
}

/// X2: a line is shouted when it has at least 2 tokens made only of letters, each with at least
/// 2 letters, and more than half of those tokens are all upper case.
pub fn is_shouted(line: &str) -> bool {
    let mut n = 0usize;
    let mut caps = 0usize;
    for (a, b) in token_spans(line) {
        let t = &line[a..b];
        if t.chars().all(|c| c.is_alphabetic()) && t.chars().count() >= 2 {
            n += 1;
            if t.chars().all(|c| c.is_uppercase()) {
                caps += 1;
            }
        }
    }
    n >= 2 && 2 * caps > n
}

/// 64-bit FNV-1a (hashes, never security).
pub fn fnv64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_classes() {
        let t = "Hugo's KES-1418 v2.3 10.0.0.5 8443/tcp e.g. QA lead";
        let toks: Vec<&str> = token_spans(t).into_iter().map(|(a, b)| &t[a..b]).collect();
        assert_eq!(toks, vec!["Hugo", "KES-1418", "v2.3", "10.0.0.5", "8443/tcp", "e.g", "QA", "lead"]);
        assert_eq!(classify("KES-1418"), Tc::Identifier);
        assert_eq!(classify("10.0.0.5"), Tc::Identifier);
        assert_eq!(classify("2024"), Tc::Other);
        assert_eq!(classify("7643"), Tc::Number);
        assert_eq!(classify("e.g"), Tc::Other);
        assert_eq!(classify("QA"), Tc::Acronym);
        assert_eq!(classify("Adeyemi-Clarke"), Tc::Cap);
        assert_eq!(title_case("GALENA"), "Galena");
        assert_eq!(title_case("MEI-LIN"), "Mei-Lin");
    }

    #[test]
    fn soft_and_hard_breaks() {
        let wrap = "x".repeat(70);
        let t = format!("Passenger: R. Achterberg\nFinnair AY 0073\n{wrap} the Vale of\nTarrow Water Board");
        let l = Lines::of(&t);
        assert_eq!(l.spans.len(), 4);
        assert_eq!(l.hard.len(), 2, "the first two breaks are hard, the 70+ column wrap is soft");
        assert!(l.hard_between(0, t.find("Finnair").unwrap()));
        assert!(!l.hard_between(t.find("Vale").unwrap(), t.find("Tarrow").unwrap()));
        let colon = "y".repeat(70) + ":\nNext";
        assert_eq!(Lines::of(&colon).hard.len(), 1, "a line ending in ':' ends with a hard break");
    }

    #[test]
    fn shouted_lines() {
        assert!(is_shouted("GALENA: BATTERY REDESIGN, DESIGN REVIEW NOTES"));
        assert!(is_shouted("CHANGE NOTICE"));
        assert!(!is_shouted("our QA lead"));
        assert!(!is_shouted("QA"));
        assert!(!is_shouted("The QA Process"));
    }

    #[test]
    fn cut_at_word_end() {
        let s = "one two three four five six seven eight nine ten eleven twelve";
        let c = cut_tokens(s, 6);
        assert!(estimate_tokens(&c) <= 6 && s.starts_with(&c) && !c.ends_with(' '));
        assert_eq!(cut_tokens("short", 48), "short");
    }
}
