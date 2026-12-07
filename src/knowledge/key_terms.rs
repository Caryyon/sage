//! Key terms: the words a question cannot be answered without.
//!
//! A passage about the wrong service, person, product, error code or version can look very
//! relevant to every score SAGE has (dense cosine, BM25, even the cross-encoder): "What port
//! does the **Falcon** API listen on in staging?" retrieves the Kestrel API's staging section
//! with a confident reranker score. Those are near-miss questions, and the honest answer is "I
//! don't know". So a hit counts as relevant only if it contains every *key term* of the
//! question (see [`key_terms`]); [`crate::knowledge::Retriever`] gives a returned hit that
//! misses one `Confidence::None`, and abstains when no hit has them all.
//!
//! Key terms are the cheap, explainable kind of distinctive term (no model, no corpus
//! statistics):
//! - **identifiers and codes**: a token with a digit whose letters are all upper case
//!   (`KST-418`, `E9`, `FS4`, `BF-0205`);
//! - **numbers with separators**: versions and ranges (`3.0.0`, `2025-26`);
//! - **numbers** of two or more digits (`27`, `8441`, leading zeros ignored), and any number
//!   right after a name (`Aquila 5`);
//! - **names**: capitalised words (`Maria`, `Delgado`, `QA`, `CoAP`) that don't start a
//!   sentence, minus stopwords, months and weekdays.
//!
//! A question written in title case or capitals ("What Port Does The Kestrel API Use", two or
//! more capitalised stopwords inside a sentence) has no reliable capitals, so only its codes
//! and numbers count. Lower-case questions have no names
//! either: "heron-settler" can't be told from a paraphrase's unusual word. Matching ignores
//! case and possessives, and also matches a passage's hyphenated or dotted compound by its parts
//! (`kestrel-settler` contains `kestrel`). The passage is the hit's source title, heading path
//! and text.

use std::collections::HashSet;

use super::lexical::is_stopword;

const MONTHS_AND_DAYS: &[&str] = &[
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
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Characters that join alphanumeric runs into one token (when between two of them).
fn is_joiner(c: char) -> bool {
    matches!(c, '-' | '.' | '/' | ':' | '_' | '\'' | '\u{2019}')
}

/// A token and whether it starts a sentence.
struct Token<'a> {
    text: &'a str,
    sentence_start: bool,
}

fn tokens(s: &str) -> Vec<Token<'_>> {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = Vec::new();
    let mut sentence_start = true;
    let mut i = 0;
    while i < chars.len() {
        let (start, c) = chars[i];
        if !c.is_alphanumeric() {
            if matches!(c, '.' | '?' | '!' | ':' | ';' | '\n') {
                sentence_start = true;
            }
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() {
            let c = chars[j].1;
            if c.is_alphanumeric() {
                j += 1;
            } else if is_joiner(c) && chars.get(j + 1).is_some_and(|&(_, n)| n.is_alphanumeric()) {
                j += 2;
            } else {
                break;
            }
        }
        let end = chars.get(j).map_or(s.len(), |&(b, _)| b);
        out.push(Token {
            text: &s[start..end],
            sentence_start,
        });
        sentence_start = false;
        i = j;
    }
    out
}

fn strip_possessive(t: &str) -> &str {
    t.strip_suffix("'s")
        .or_else(|| t.strip_suffix("\u{2019}s"))
        .or_else(|| t.strip_suffix("'S"))
        .unwrap_or(t)
}

fn trim_zeros(digits: &str) -> &str {
    let t = digits.trim_start_matches('0');
    if t.is_empty() {
        "0"
    } else {
        t
    }
}

fn is_name_word(t: &str) -> bool {
    let lower = t.to_lowercase();
    t.chars().next().is_some_and(char::is_uppercase)
        && t.chars().all(char::is_alphabetic)
        && t.chars().count() >= 2
        && !is_stopword(&lower)
        && !MONTHS_AND_DAYS.contains(&lower.as_str())
}

/// The question's key terms, lower-cased, in order, without repeats. See the module docs.
pub fn key_terms(question: &str) -> Vec<String> {
    let toks = tokens(question);
    // Prose capitalises a stopword inside a sentence only in a name ("The Four Seasons"); two of
    // them mean title case or capitals, where capitals say nothing.
    let capitalised_stopwords = toks
        .iter()
        .filter(|t| {
            !t.sentence_start
                && t.text.chars().next().is_some_and(char::is_uppercase)
                && is_stopword(&t.text.to_lowercase())
        })
        .count();
    let title_case = capitalised_stopwords >= 2;

    let mut out: Vec<String> = Vec::new();
    for (i, tok) in toks.iter().enumerate() {
        let t = strip_possessive(tok.text);
        let has_digit = t.chars().any(|c| c.is_ascii_digit());
        let term = if has_digit {
            if t.chars().any(char::is_alphabetic) {
                // A code: every letter upper case (KST-418, E9); "15-year-old" or "v2" is not.
                (!t.chars().any(char::is_lowercase)).then(|| t.to_lowercase())
            } else if t.contains(is_joiner) {
                Some(t.to_string())
            } else {
                let after_name = i > 0 && !title_case && is_name_word(strip_possessive(toks[i - 1].text));
                let n = trim_zeros(t);
                (n.len() >= 2 || after_name).then(|| n.to_string())
            }
        } else if !title_case && !tok.sentence_start && is_name_word(t) {
            Some(t.to_lowercase())
        } else {
            None
        };
        if let Some(term) = term {
            if !out.contains(&term) {
                out.push(term);
            }
        }
    }
    out
}

/// A detail with an unmistakable form, asked for by name: a passage that has no phone number
/// can't answer "What is Maria's phone number?", however much it says about Maria.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskedDetail {
    /// "phone number", "telephone number", "mobile number": a run of at least 7 digits.
    Phone,
    /// "email address": an `@` between letters or digits.
    Email,
    /// "how much" with "cost", "price", "fee", "fare", "rent", "pay" or "charge": an amount of
    /// money (a currency symbol or word), or "free".
    Money,
}

impl AskedDetail {
    /// How [`RetrievalTrace`](super::RetrievalTrace) lists it among a hit's missing terms.
    pub fn label(self) -> &'static str {
        match self {
            AskedDetail::Phone => "(a phone number)",
            AskedDetail::Email => "(an email address)",
            AskedDetail::Money => "(an amount of money)",
        }
    }

    /// Whether `text` contains a detail of this kind.
    pub fn found_in(self, text: &str) -> bool {
        match self {
            AskedDetail::Phone => {
                // Runs of digit groups joined by spaces, hyphens, dots, brackets or a plus. An
                // ISO date ("2026-10-02 08:55") is not a phone number.
                let mut digits = 0;
                let mut first_group: Option<usize> = None;
                let mut group = 0;
                let mut date_like = false;
                for c in text.chars().chain(std::iter::once('\n')) {
                    if c.is_ascii_digit() {
                        digits += 1;
                        group += 1;
                    } else if matches!(c, ' ' | '-' | '.' | '(' | ')' | '+') {
                        if group > 0 && first_group.is_none() {
                            first_group = Some(group);
                            date_like = group == 4 && c == '-';
                        }
                        group = 0;
                    } else {
                        if digits >= 7 && !date_like {
                            return true;
                        }
                        (digits, group, first_group, date_like) = (0, 0, None, false);
                    }
                }
                false
            }
            AskedDetail::Email => {
                let chars: Vec<char> = text.chars().collect();
                chars
                    .windows(3)
                    .any(|w| w[1] == '@' && w[0].is_alphanumeric() && w[2].is_alphanumeric())
            }
            AskedDetail::Money => {
                text.contains(['$', '\u{20ac}', '\u{a3}', '\u{a5}'])
                    || tokens(text)
                        .iter()
                        .any(|t| MONEY_WORDS.contains(&t.text.to_lowercase().as_str()))
            }
        }
    }
}

const MONEY_ASKED: &[&str] = &[
    "cost", "costs", "price", "priced", "fee", "fees", "fare", "fares", "rent", "pay", "charge", "charged",
];
const MONEY_WORDS: &[&str] = &[
    "dollar", "dollars", "euro", "euros", "pound", "pounds", "pence", "cent", "cents", "usd", "eur", "gbp", "yen",
    "franc", "francs", "free",
];

/// The detail the question asks for by name, if it is one of the [`AskedDetail`] kinds.
pub fn asked_detail(question: &str) -> Option<AskedDetail> {
    let words: Vec<String> = tokens(question)
        .iter()
        .map(|t| strip_possessive(t.text).to_lowercase())
        .collect();
    let followed_by = |i: usize, w: &str| words.get(i + 1).is_some_and(|n| n == w);
    for (i, w) in words.iter().enumerate() {
        match w.as_str() {
            "phone" | "telephone" | "mobile" if followed_by(i, "number") => return Some(AskedDetail::Phone),
            "email" | "e-mail" if followed_by(i, "address") => return Some(AskedDetail::Email),
            _ => {}
        }
    }
    // "How much does it cost", not "What is customer acquisition cost?" (a definition).
    let how_much = words.windows(2).position(|w| w[0] == "how" && w[1] == "much");
    how_much
        .is_some_and(|i| words[i + 2..].iter().any(|w| MONEY_ASKED.contains(&w.as_str())))
        .then_some(AskedDetail::Money)
}

/// The terms of a passage that key terms are matched against: every token lower-cased and
/// without a possessive, plus the parts of joined tokens (numbers also without leading zeros).
pub struct PassageTerms(HashSet<String>);

impl PassageTerms {
    pub fn new<'a>(parts: impl IntoIterator<Item = &'a str>) -> Self {
        let mut set = HashSet::new();
        for part in parts {
            for tok in tokens(part) {
                let t = strip_possessive(tok.text).to_lowercase();
                for piece in t.split(is_joiner).filter(|p| !p.is_empty()) {
                    if piece.chars().all(|c| c.is_ascii_digit()) {
                        set.insert(trim_zeros(piece).to_string());
                    }
                    set.insert(piece.to_string());
                }
                set.insert(t);
            }
        }
        PassageTerms(set)
    }

    /// The key terms this passage lacks, in the order given.
    pub fn missing(&self, key_terms: &[String]) -> Vec<String> {
        key_terms
            .iter()
            .filter(|t| !self.0.contains(t.as_str()))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kt(q: &str) -> Vec<String> {
        key_terms(q)
    }

    #[test]
    fn names_codes_and_numbers_are_key_terms() {
        assert_eq!(
            kt("What port does the Falcon API listen on in staging?"),
            ["falcon", "api"]
        );
        assert_eq!(kt("What is Maria Delgado's role?"), ["maria", "delgado"]);
        assert_eq!(
            kt("What condition triggers a KST-418 error from the Kestrel API?"),
            ["kst-418", "kestrel", "api"]
        );
        assert_eq!(
            kt("What does error code E9 mean on the Aquila 3?"),
            ["e9", "aquila", "3"]
        );
        assert_eq!(kt("Battery life on firmware 3.0.0?"), ["3.0.0"]);
        assert_eq!(kt("How many volunteer hours in 2023-24?"), ["2023-24"]);
        assert_eq!(kt("What time does the train leave on 27 December?"), ["27"]);
        assert_eq!(kt("Which partitions did backfill job BF-0205 cover?"), ["bf-0205"]);
    }

    #[test]
    fn common_words_are_not_key_terms() {
        // Sentence starts, stopwords, months, single digits, lower case and mixed codes.
        assert!(kt("What time does the heron-settler job start?").is_empty());
        assert!(kt("How much does it cost a 15-year-old to join?").is_empty());
        assert!(kt("How long did the replay on 2 October take?").is_empty());
        assert_eq!(kt("Who composed The Four Seasons?"), ["four", "seasons"]);
        assert!(kt("i need the v2 notes").is_empty());
        assert_eq!(kt("Where is it? Kestrel docs say nothing."), Vec::<String>::new());
    }

    #[test]
    fn title_case_and_capitals_keep_only_codes() {
        assert!(kt("What Port Does The Kestrel Api Use In Staging").is_empty());
        assert_eq!(kt("WHAT DOES KST-418 MEAN FOR THE KESTREL API"), ["kst-418"]);
    }

    #[test]
    fn asked_details_need_their_form() {
        assert_eq!(
            asked_detail("What is Maria Okafor's phone number?"),
            Some(AskedDetail::Phone)
        );
        assert_eq!(
            asked_detail("What is the email address of the keeper?"),
            Some(AskedDetail::Email)
        );
        assert_eq!(
            asked_detail("How much does the whale watching trip cost?"),
            Some(AskedDetail::Money)
        );
        assert_eq!(asked_detail("Who should I email about the rota?"), None);
        assert_eq!(asked_detail("How long does the battery last per charge?"), None);
        assert_eq!(asked_detail("What is customer acquisition cost?"), None);
        assert_eq!(asked_detail("What is the cost of goods sold?"), None);
        assert!(AskedDetail::Phone.found_in("Call +44 (0)1632 960 123."));
        assert!(AskedDetail::Phone.found_in("Ring 555-0142 after six"));
        assert!(!AskedDetail::Phone.found_in("Port 8441 since 2026-10-02 08:55."));
        assert!(AskedDetail::Email.found_in("Write to keeper@example.org."));
        assert!(!AskedDetail::Email.found_in("Ask the keeper @ the AGM."));
        assert!(AskedDetail::Money.found_in("Full membership costs 24 pounds."));
        assert!(AskedDetail::Money.found_in("Tickets are \u{20ac}30."));
        assert!(AskedDetail::Money.found_in("Juniors join free."));
        assert!(!AskedDetail::Money.found_in("Departure at 10:00 from the marina."));
    }

    #[test]
    fn passages_match_case_possessives_compounds_and_zeros() {
        let p = PassageTerms::new([
            "Kestrel API",
            "The kestrel-settler job; Maria Okafor’s team; job BF-0193 ran on 2026-10-02.",
        ]);
        let terms: Vec<String> = ["kestrel", "settler", "okafor", "bf-0193", "2", "10", "2026", "api"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(p.missing(&terms).is_empty(), "{:?}", p.missing(&terms));
        let wanted = kt("What is Priya Okafor's job in the BF-0205 run?");
        assert_eq!(p.missing(&wanted), ["priya", "bf-0205"]);
    }
}
