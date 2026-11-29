//! Reading an LLM reply: `[n]` citations and "I don't know" detection.

use regex::Regex;
use std::collections::BTreeSet;
use std::sync::OnceLock;

use super::DONT_KNOW;

/// Widest range accepted in a citation like `[1-3]`; wider ones are ignored as noise.
const MAX_CITATION_RANGE: usize = 20;

fn citation_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // [1]  [1, 2]  [1,2;3]  [1-3]  [1–3]  [1 and 2]  [Source 2]  [sources 1, 3]
        Regex::new(
            r"(?i)\[\s*((?:sources?\s*)?\d{1,3}(?:\s*(?:,|;|&|-|–|—|\band\b)\s*(?:sources?\s*)?\d{1,3})*)\s*\]",
        )
        .unwrap()
    })
}

fn think_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<think>.*?(</think>|\z)").unwrap())
}

/// Source numbers cited in `text`, ascending and de-duplicated. Accepts `[1]`, `[1][2]`,
/// `[1, 2]`, `[1-2]` (and en/em dashes), `[1 and 2]`, `[Source 1]`. Numbers outside
/// `1..=n_sources` are dropped.
pub fn parse_citation_numbers(text: &str, n_sources: usize) -> Vec<usize> {
    let mut found = BTreeSet::new();
    let in_range = |n: usize| (1..=n_sources).contains(&n);
    for cap in citation_re().captures_iter(text) {
        let inner = cap[1]
            .to_lowercase()
            .replace("sources", " ")
            .replace("source", " ");
        let inner = inner.replace(" and ", ",").replace(['&', ';'], ",");
        for part in inner.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let range = part
                .split_once('-')
                .or_else(|| part.split_once('–'))
                .or_else(|| part.split_once('—'));
            match range {
                Some((a, b)) => {
                    if let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                        if a <= b && b - a <= MAX_CITATION_RANGE {
                            found.extend((a..=b).filter(|&n| in_range(n)));
                        }
                    }
                }
                None => {
                    if let Ok(n) = part.parse::<usize>() {
                        if in_range(n) {
                            found.insert(n);
                        }
                    }
                }
            }
        }
    }
    found.into_iter().collect()
}

/// Strip what isn't part of the answer: `<think>…</think>` blocks (reasoning models
/// served without a separate reasoning channel), a leading `Answer:` label, and
/// surrounding whitespace.
pub(crate) fn clean_model_text(raw: &str) -> String {
    let no_think = think_re().replace_all(raw, "");
    let t = no_think.trim();
    let t = match t.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("answer:") => t[7..].trim_start(),
        _ => t,
    };
    t.to_string()
}

/// Lower-case, straight apostrophes, citations removed, whitespace collapsed, leading
/// quote/emphasis characters dropped.
fn normalize(text: &str) -> String {
    let t = text
        .replace(['\u{2019}', '\u{2018}', '`'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"");
    let t = citation_re().replace_all(&t, " ");
    let t = t.to_lowercase();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.trim_start_matches(|c: char| {
        c == '"' || c == '*' || c == '_' || c == '>' || c.is_whitespace()
    })
    .trim_end_matches(|c: char| c == '"' || c == '*' || c == '_' || c.is_whitespace())
    .to_string()
}

/// Lead-ins models put before a refusal ("Unfortunately, the sources don't say").
const LEAD_INS: &[&str] = &[
    "unfortunately",
    "sorry",
    "i'm sorry",
    "i am sorry",
    "based on the provided sources",
    "based on the sources provided",
    "based on the sources",
    "based on what i've learned",
    "according to the sources",
    "from the sources",
];

/// How refusals start (after lead-ins), as opposed to answers.
const REFUSAL_STARTS: &[&str] = &[
    "i don't know",
    "i do not know",
    "i dont know",
    "i don't have",
    "i do not have",
    "i haven't learned",
    "i have not learned",
    "i couldn't find",
    "i could not find",
    "i can't find",
    "i cannot find",
    "i can't answer",
    "i cannot answer",
    "i can't determine",
    "i cannot determine",
    "i'm unable to",
    "i am unable to",
    "i'm not sure",
    "i am not sure",
    "the sources don't",
    "the sources do not",
    "the sources provided don't",
    "the sources provided do not",
    "the provided sources don't",
    "the provided sources do not",
    "the given sources don't",
    "the given sources do not",
    "these sources don't",
    "these sources do not",
    "none of the sources",
    "no source",
    "there is no information",
    "there's no information",
    "there is no mention",
    "there's no mention",
    "the information is not",
    "this information is not",
    "that information is not",
    "the answer is not",
    "no information",
    "not mentioned",
    "not stated",
    "not specified",
];

/// Whole replies that are refusals on their own (too ambiguous as prefixes:
/// "Unknown Pleasures was released in 1979 [1].").
const REFUSAL_WHOLE: &[&str] = &["unknown", "n/a", "none given", "not available"];

fn strip_lead_ins(mut s: &str) -> &str {
    loop {
        let before = s.len();
        for lead in LEAD_INS {
            if let Some(rest) = s.strip_prefix(lead) {
                s = rest.trim_start_matches(|c: char| {
                    c == ',' || c == ':' || c == '-' || c == '—' || c.is_whitespace()
                });
                s = s.strip_prefix("but ").unwrap_or(s);
            }
        }
        if s.len() == before {
            return s;
        }
    }
}

/// Number of sentences (rough: terminal punctuation followed by a space or the end).
fn sentence_count(norm: &str) -> usize {
    let mut n = 0;
    let chars: Vec<char> = norm.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if matches!(c, '.' | '!' | '?') && chars.get(i + 1).is_none_or(|n| n.is_whitespace()) {
            n += 1;
        }
    }
    n.max(1)
}

/// Is this reply a "the sources don't contain it" refusal?
///
/// True for the exact sentence the prompt asks for ([`DONT_KNOW`]) and close variants
/// ("I do not know.", "The sources don't mention a phone number.", "Unfortunately, none of
/// the sources say."), when the reply is just the refusal or cites nothing. A reply that
/// starts with a hedge but goes on to state cited facts ("I'm not sure of the exact day,
/// but it was in May [2].") is an answer, not a refusal.
pub fn is_dont_know(text: &str, has_valid_citations: bool) -> bool {
    let norm = normalize(text);
    let canonical = normalize(DONT_KNOW);
    let bare = |s: &str| s.trim_end_matches(['.', '!']).trim().to_string();
    if bare(&norm) == bare(&canonical) {
        return true;
    }
    if norm.contains(canonical.trim_end_matches('.')) && !has_valid_citations {
        return true;
    }
    let body = strip_lead_ins(&norm);
    if REFUSAL_WHOLE.contains(&bare(body).as_str()) {
        return true;
    }
    if !REFUSAL_STARTS.iter().any(|p| body.starts_with(p)) {
        return false;
    }
    if !has_valid_citations {
        return true;
    }
    // Cited, and more than the refusal: "I don't know the day, but it was in May [2]."
    let goes_on = body.contains(" but ") || body.contains("however");
    sentence_count(body) <= 1 && !goes_on
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citation_variants() {
        assert_eq!(parse_citation_numbers("Port 8443 [1].", 3), vec![1]);
        assert_eq!(parse_citation_numbers("Yes [1][2].", 3), vec![1, 2]);
        assert_eq!(parse_citation_numbers("Yes [2, 1].", 3), vec![1, 2]);
        assert_eq!(parse_citation_numbers("Yes [1-3].", 3), vec![1, 2, 3]);
        assert_eq!(parse_citation_numbers("Yes [1–2].", 3), vec![1, 2]);
        assert_eq!(parse_citation_numbers("Yes [1 and 3].", 3), vec![1, 3]);
        assert_eq!(parse_citation_numbers("Yes [Source 2].", 3), vec![2]);
        assert_eq!(
            parse_citation_numbers("Yes [sources 1, 3; 2].", 3),
            vec![1, 2, 3]
        );
        assert_eq!(
            parse_citation_numbers("A [3]. B [1]. A again [3].", 3),
            vec![1, 3]
        );
    }

    #[test]
    fn out_of_range_and_noise_are_dropped() {
        assert_eq!(
            parse_citation_numbers("See [0] and [4].", 3),
            Vec::<usize>::new()
        );
        assert_eq!(parse_citation_numbers("See [2-5].", 3), vec![2, 3]);
        assert_eq!(parse_citation_numbers("See [3-1].", 3), Vec::<usize>::new());
        assert_eq!(
            parse_citation_numbers("See [1-999].", 3),
            Vec::<usize>::new()
        );
        assert_eq!(
            parse_citation_numbers("No citation here.", 3),
            Vec::<usize>::new()
        );
        assert_eq!(
            parse_citation_numbers("Array [x] and [a, b].", 3),
            Vec::<usize>::new()
        );
        assert_eq!(
            parse_citation_numbers("Anything [1].", 0),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn exact_and_variant_refusals() {
        assert!(is_dont_know(
            "I don't know based on what I've learned.",
            false
        ));
        assert!(is_dont_know(
            "I don\u{2019}t know based on what I\u{2019}ve learned",
            false
        ));
        assert!(is_dont_know(
            "  **I don't know based on what I've learned.** [1]",
            true
        ));
        assert!(is_dont_know("I do not know.", false));
        assert!(is_dont_know(
            "The sources don't mention a phone number for Maria Okafor.",
            false
        ));
        assert!(is_dont_know(
            "Unfortunately, the provided sources do not contain this information.",
            false
        ));
        assert!(is_dont_know("Based on the sources, I don't know.", false));
        assert!(is_dont_know(
            "None of the sources say when it was founded.",
            false
        ));
        assert!(is_dont_know(
            "I'm sorry, but I couldn't find that in the sources.",
            false
        ));
        assert!(is_dont_know(
            "Sorry. I don't know based on what I've learned.",
            false
        ));
        // Refusal plus a hedge, still nothing cited.
        assert!(is_dont_know(
            "I don't know. The sources only cover the 2024 budget.",
            false
        ));
    }

    #[test]
    fn answers_are_not_refusals() {
        assert!(!is_dont_know("The production port is 8443 [1].", true));
        assert!(!is_dont_know("No [2].", true));
        assert!(!is_dont_know("Nobody has signed it yet [1].", true));
        assert!(!is_dont_know(
            "Unknown Pleasures was released in 1979 [1]. It was their debut [2].",
            true
        ));
        // Starts with a hedge but goes on to give cited facts.
        assert!(!is_dont_know(
            "I'm not sure of the exact day. It happened in May [2].",
            true
        ));
        assert!(!is_dont_know(
            "I don't know the exact day, but it was in May [2].",
            true
        ));
        assert!(!is_dont_know(
            "Unknown Pleasures was released in 1979 [1].",
            true
        ));
        assert!(is_dont_know("Unknown.", false));
        assert!(!is_dont_know(
            "The knowledge base mentions Oslo as the new site [1].",
            true
        ));
    }

    #[test]
    fn cleans_think_blocks_and_labels() {
        assert_eq!(
            clean_model_text("<think>hmm\nlet me see</think>\n\nPort 8443 [1]."),
            "Port 8443 [1]."
        );
        assert_eq!(clean_model_text("Answer: Port 8443 [1]."), "Port 8443 [1].");
        assert_eq!(
            clean_model_text("<think>never closed, ran out of tokens"),
            ""
        );
        assert_eq!(clean_model_text("  plain  "), "plain");
    }
}
