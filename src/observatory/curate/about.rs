//! Questions about SAGE itself ("what is the point of SAGE?", "how do you remember things?",
//! "who made you?"): [`recall`](super::recall) answers them from the About SAGE shelf first
//! (`--source self`), and keeps that shelf out of every other question's search, so pages about
//! SAGE never crowd out the answer to an ordinary question.
//!
//! Deliberately narrow: "sage" the herb, a plant, a bird or a wise person ("a sage"), a
//! character named Sage ("Who is Sage in …?"), and questions that only say "you" in passing
//! ("how do you bake bread?", "can you tell me about Rome?", "why do you think Rome fell?") are
//! ordinary questions.

use std::sync::LazyLock;

use regex::Regex;

/// Whether `source` (a store source id) is a page of the About SAGE shelf.
pub fn is_about_source(source: &str) -> bool {
    let s = source.replace('\\', "/");
    s.starts_with("public/self/") || s.contains("/public/self/")
}

/// Words that make "sage" something else: the herb, a plant, a bird, a character in a story.
const ELSEWHERE: &[&str] = &[
    "herb", "herbs", "herbal", "plant", "plants", "leaf", "leaves", "salvia", "cook", "cooking", "recipe", "recipes", "tea",
    "garden", "gardening", "grouse", "smudge", "smudging", "spice", "spices", "seasoning", "flavor", "flavour", "stuffing",
    "sausage", "sagebrush", "flower", "flowers", "character", "novel", "poem", "play", "chapter", "story",
];

/// Verbs of "how do you …?" that ask how SAGE works, when nothing but "things", "exactly" and
/// the like follows ("how do you remember things?", not "how do you remember names better?").
const HOW_VERBS: &str = "work|remember|learn|store|forget|read|search|think|answer|recall|know|find|decide|choose|cite|rank|retrieve|index|organise|organize|keep|save|update|grow|improve|run|handle|abstain|compare|differ|sleep|consolidate|understand";
const HOW_TAIL: &str = "things|stuff|everything|anything|it all|so much|so well|exactly|that|this|them|what you read|what youve read|what you know|information|knowledge|facts|memories|data|documents|books|passages|text|sources|answers|over time|internally|under the hood|inside|now|today|anyway|at all";

/// "Do you …?" about SAGE, likewise only with nothing else after ("do you use an LLM?", not
/// "do you need a visa?").
const DO_VERBS: &str = "use|need|store|keep|learn|forget|hallucinate|make things up|make stuff up|run|cite|abstain|send|track|collect|cost|require|index|embed|compress|scale|lie|guess|sleep|dream|work offline|phone home|remember";
const DO_TAIL: &str = "an llm|ai|a database|a gpu|the cloud|the internet|offline|my questions|my data|my files|me|what i ask|on my machine|locally|anything|things|money|a lot|forever";

static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\bsage\b".to_string(),
        r"\b(?:who|what) (?:are|r) (?:you|u)\b".into(),
        r"\b(?:your|yours|yourself|youre)\b".into(),
        r"\bwho (?:made|built|created|wrote|designed|makes|builds|develops|developed|maintains|runs|owns|trained|programmed|is behind) (?:you|u|this)\b".into(),
        format!(r"\bhow (?:do|does|did|can|will|would|are) (?:you|u|this) (?:{HOW_VERBS})(?: (?:{HOW_TAIL}))*$"),
        r"\bwhy (?:do|did|does|are|were|would|should|can|cant|dont|didnt|doesnt|wont|not) (?:you|u)\b".into(),
        r"^(?:are|were) (?:you|u)\b".into(),
        format!(r"\b(?:do|does|can|did|will|would) (?:you|u) (?:{DO_VERBS})(?: (?:{HOW_TAIL}|{DO_TAIL}))*$"),
        r"\bthis (?:site|page|cube|demo|project|observatory|website|app|tool|system|thing)\b".into(),
        r"\bthe (?:cube|observatory)\b".into(),
        r"\b(?:knowledge bin|learning memory|memory cube|whatssage)\b".into(),
    ]
    .iter()
    .map(|p| Regex::new(p).expect("about: a valid pattern"))
    .collect()
});

/// `text` lowercased, apostrophes dropped ("what's" → "whats"), anything else not a letter or a
/// digit a space, spaces collapsed.
fn normalized(text: &str) -> String {
    let s: String = text
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '\'' | '’' | '‘' | 'ʼ' | '`'))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `question` asked about SAGE in the third person, as its own pages speak of it ("how do you
/// remember things?" → "how does SAGE remember things?"), for searching those pages: the
/// cross-encoder reads "you" and "SAGE" as different people.
pub fn as_about_sage(question: &str) -> String {
    static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        [
            (r"(?i)\b(?:do|does) (?:you|u)\b", "does SAGE"),
            (r"(?i)\bdid (?:you|u)\b", "did SAGE"),
            (r"(?i)\b(?:are|r) (?:you|u)\b", "is SAGE"),
            (r"(?i)\bwere (?:you|u)\b", "was SAGE"),
            (r"(?i)\bhave (?:you|u)\b", "has SAGE"),
            (r"(?i)\b(?:you|u) are\b|\byou['’]re\b|\byoure\b", "SAGE is"),
            (r"(?i)\byou['’]ve\b", "SAGE has"),
            (r"(?i)\byourself\b", "itself"),
            (r"(?i)\byour own\b", "its own"),
            (r"(?i)\byours?\b", "SAGE's"),
            (r"(?i)\b(?:you|u)\b", "SAGE"),
        ]
        .into_iter()
        .map(|(p, to)| (Regex::new(p).expect("about: a valid rule"), to))
        .collect()
    });
    RULES.iter().fold(question.to_string(), |q, (re, to)| re.replace_all(&q, *to).into_owned())
}

/// Whether `question` is clearly addressed to SAGE or about SAGE.
pub fn is_about_sage(question: &str) -> bool {
    let q = normalized(question);
    if q.is_empty() || q.len() > 300 {
        return false;
    }
    let words: Vec<&str> = q.split(' ').collect();
    if words.iter().any(|w| ELSEWHERE.contains(w)) {
        return false;
    }
    // "a sage", "the sage" (a wise person, the herb), "Sage in Moby Dick" (a character).
    let sage_elsewhere = words.windows(2).any(|w| matches!(w, ["a" | "an" | "the", "sage"] | ["sage", "in"]));
    // "Why do you think Rome fell?": the asker wants an opinion on something else.
    let opinion = words.windows(2).any(|w| matches!(w, ["you" | "u", "think" | "believe" | "feel" | "suppose" | "reckon"]));
    PATTERNS.iter().enumerate().any(|(i, p)| match i {
        0 => !sage_elsewhere && p.is_match(&q),
        5 => !opinion && p.is_match(&q),
        _ => p.is_match(&q),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_about_sage_itself() {
        for q in [
            "what is the point of sage?",
            "What's the point of SAGE?",
            "How do you remember things?",
            "how do you work?",
            "How does this work exactly?",
            "Why did you build your own database?",
            "Why did SAGE build its own storage?",
            "who made you?",
            "Who built this site?",
            "Tell me about yourself",
            "Are you open source?",
            "Do you hallucinate?",
            "Can you forget things?",
            "Do you use an LLM?",
            "Do you remember my questions?",
            "How does SAGE learn?",
            "What is knowledge.bin?",
            "what's the point of this cube",
            "Who are you?",
            "Is SAGE private?",
        ] {
            assert!(is_about_sage(q), "{q}");
        }
    }

    #[test]
    fn ordinary_questions_stay_ordinary() {
        for q in [
            "What is sage (the herb)?",
            "How do I grow sage in my garden?",
            "Who is Sage in Moby Dick?",
            "What is a sage?",
            "Was Socrates a sage?",
            "How do you bake bread?",
            "How do you remember names better?",
            "How do you learn a language?",
            "Do you need a visa to visit Japan?",
            "Do you remember what happened to Ahab?",
            "how do you work out the area of a circle?",
            "What do you know about photosynthesis?",
            "Can you tell me about the French Revolution?",
            "Why do you think the Roman Empire fell?",
            "Who is Queequeg?",
            "How does the immune system work?",
            "How many books have you read?",
            "",
        ] {
            assert!(!is_about_sage(q), "{q}");
        }
    }

    #[test]
    fn questions_to_sage_are_asked_about_sage() {
        assert_eq!(as_about_sage("How do you remember things?"), "How does SAGE remember things?");
        assert_eq!(as_about_sage("Why did you build your own database?"), "Why did SAGE build its own database?");
        assert_eq!(as_about_sage("who made you?"), "who made SAGE?");
        assert_eq!(as_about_sage("Are you open source? Tell me about yourself"), "is SAGE open source? Tell me about itself");
        assert_eq!(as_about_sage("What is the point of SAGE?"), "What is the point of SAGE?");
    }

    #[test]
    fn shelf_sources() {
        assert!(is_about_source("/data/public/self/memory.md"));
        assert!(!is_about_source("/data/public/docs/rust/ch01.md"));
        assert!(!is_about_source("/data/public/gutenberg/pg2701.txt"));
    }

    /// A store with a page about SAGE and an encyclopedia article about memory: a question to
    /// SAGE is answered from its page; an ordinary question never sees that page.
    #[test]
    fn recall_answers_questions_about_sage_from_its_own_pages_only() {
        use crate::observatory::server::{open_reader, public_config};
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let write = |key: &str, text: String| {
            let p = data.join("public").join(key);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        };
        let page: String = (0..12).map(|i| format!("I remember things by storing every passage it reads in one file, knowledge.bin, with its embedding and its source ({i}).\n\n")).collect();
        let article: String = (0..12).map(|i| format!("Human memory stores things in the hippocampus; people remember things better with sleep and repetition ({i}).\n\n")).collect();
        let files = vec![write("self/memory.md", format!("# How SAGE remembers\n\n{page}")), write("wikipedia/Memory.md", format!("# Memory\n\n{article}"))];
        let mut sage = crate::app::Sage::open_at(data).unwrap().with_config(public_config());
        let opts = crate::app::LearnOptions { embedder: Some(crate::embed::HASH_V1.into()), ..Default::default() };
        sage.learn(&files, &opts).unwrap();
        let reader = open_reader(data, false);
        let shelves = |q: &str| {
            let r = super::super::recall(&reader, q).unwrap();
            (r.retrieval.confidence, r.retrieval.hits.iter().map(|h| is_about_source(&h.source)).collect::<Vec<_>>())
        };
        let (conf, hits) = shelves("How do you remember things?");
        assert!(conf != crate::knowledge::Confidence::None && !hits.is_empty() && hits.iter().all(|&s| s), "{conf:?} {hits:?}");
        let (_, hits) = shelves("How do people remember things?");
        assert!(!hits.is_empty() && hits.iter().all(|&s| !s), "{hits:?}");
    }
}
