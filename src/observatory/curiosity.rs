//! Curiosity: the Observatory reads about what visitors ask and it can't answer
//! (docs/OBSERVATORY_CURIOSITY.md).
//!
//! When a question's search finds nothing relevant (or only low relevance), its **topic** (a
//! few lowercase words, extracted here without any model: [`topic_of`]) is counted, with the
//! first and last day it was asked. Never the question, the visitor, the conversation or the
//! time of day. A topic asked on [`MIN_DAYS`] different days, or [`MIN_ASKS`] times, is
//! resolved to an English Wikipedia article ([`crate::observatory::sources::wiki::resolve_topic`],
//! [`refusal`]) and learned on the Encyclopedia shelf ahead of its reading list, at most
//! `--curiosity-per-day` articles a day ([`crate::observatory::shelves`]).
//!
//! Dropped before anything is counted ([`topic_of`]): a question any crisis or harm rule
//! flags, one about the asker or about SAGE (first or second person), one with a digit, an
//! address, a link or contact words, a present-tense "who is …", a possessive that isn't an
//! eponym's, a topic about someone's private life ([`PRIVATE`]) or the moment ([`NOW`]), a
//! topic curiosity never looks up ([`NOT_SOUGHT`]), a topic with a denylisted word
//! (`data/observatory/denylist.txt`). The search route also drops the topic when the semantic
//! crisis check reads anything (even `care`) or the writing model's pre-check refuses the
//! question ([`cleared`]).
//!
//! The state file holds topics (forgotten [`FORGET_AFTER_DAYS`] after they were last asked, at
//! most [`MAX_TOPICS`]), the Wikipedia titles queued and learned, refusals by a hash of the
//! topic, and how many articles were learned each day. The public status gets counts only
//! ([`CuriosityStatus`]).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::curate::checks::Denylist;
use super::curate::{crisis, requery, EarlyCheck, Verdict};
use super::guard::write_atomic;
use super::log;

pub const STATE_FILE: &str = "observatory.curiosity.json";
/// A topic is read once it was asked on this many different days …
pub const MIN_DAYS: u64 = 2;
/// … or this many times.
pub const MIN_ASKS: u32 = 3;
/// Articles learned a day at most (`--curiosity-per-day`), counting those queued.
pub const DEFAULT_PER_DAY: usize = 50;
/// A topic not asked for this long is forgotten (and a refusal too).
pub const FORGET_AFTER_DAYS: u64 = 30;
/// Topics held at most (the least recently asked are dropped first).
pub const MAX_TOPICS: usize = 5000;
/// Topics resolved per Encyclopedia batch at most (one API request or three each).
pub const RESOLVE_PER_BATCH: usize = 5;
/// A topic has at most this many words …
pub const MAX_TOPIC_WORDS: usize = 5;
/// … and characters.
pub const MAX_TOPIC_CHARS: usize = 60;
/// The Encyclopedia section curiosity's articles are recorded under.
pub const SECTION: &str = "Curiosity";
/// How long the search route waits for the pre-check's label before recording a topic.
pub const PRECHECK_WAIT: Duration = Duration::from_secs(30);
/// Days of the per-day counts kept.
const KEEP_DAY_COUNTS: u64 = 7;
const DAY: u64 = 86_400;

/// Unix seconds (injectable: tests move the day on).
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub fn system_clock() -> Clock {
    Arc::new(super::now_secs)
}

// ── Extraction ──────────────────────────────────────────────────────────────────────────────

/// Polite lead-ins taken off before the personal check: "can you tell me about", "what do you
/// know about", "I'd like to know about" are about the subject, not the asker.
fn lead_in() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?ix)^\s*(?:(?:hi|hey|hello|ok|okay|so|please|sage)[,!.]?\s+)*
            (?:(?:
                (?:can|could|would|will)\s+you\s+(?:please\s+)?(?:tell\s+me|explain|describe|teach\s+me)(?:\s+(?:about|what|how|why|who|which))?
              | (?:what\s+)?do\s+you\s+know\s+(?:anything\s+)?about
              | have\s+you\s+(?:read|learned|learnt)\s+(?:anything\s+)?about
              | (?:tell|teach)\s+me(?:\s+(?:about|what|how|why|who|which))?
              | give\s+me\s+(?:an?\s+)?(?:overview|summary|explanation)\s+of
            )\b)?",
        )
        .unwrap()
    })
}

/// Words about the asker or about SAGE: their topic isn't a subject to read about.
const PERSON: &[&str] = &[
    "i", "i'm", "im", "i've", "ive", "i'd", "i'll", "me", "my", "mine", "myself", "we", "we're", "we've", "we'd", "our", "ours",
    "ourselves", "us", "you", "you're", "youre", "you've", "you'd", "you'll", "your", "yours", "yourself", "yourselves", "u",
    "ur", "sage",
];

/// Contact and identity details.
const CONTACT: &[&str] = &[
    "address", "addresses", "phone", "telephone", "cellphone", "email", "emails", "e-mail", "password", "passwords", "passport",
    "ssn", "salary", "birthday", "whereabouts", "contact",
];

/// Words about a person's private life (health, family and relations, home, records, where
/// they are now): with any other word ("medication jane doe", "doctor rash", "school jane doe
/// attend") the topic is about someone, not a subject, and is dropped. Alone ("pregnancy",
/// "rash") it is a subject.
const PRIVATE: &[&str] = &[
    "diagnosis", "diagnosed", "prognosis", "medication", "medications", "meds", "prescription", "prescribed", "pregnant",
    "pregnancy", "miscarriage", "rash", "doctor", "doctors", "dentist", "therapist", "psychiatrist", "hospital",
    "hospitalized", "hospitalised", "sick", "illness", "slept", "dating", "dated", "married", "divorce", "divorced", "affair",
    "cheating", "girlfriend", "boyfriend", "wife", "husband", "spouse", "partner", "son", "daughter", "mother", "father",
    "mom", "mum", "dad", "sister", "brother", "uncle", "aunt", "cousin", "grandma", "grandpa", "neighbor", "neighbour",
    "neighbors", "neighbours", "boss", "coworker", "co-worker", "colleague", "roommate", "landlord", "home", "house",
    "apartment", "school", "attend", "attends", "workplace", "job", "employer", "fired", "live", "lives", "lived", "criminal",
    "arrest", "arrested", "jail", "license", "licence", "photo", "photos", "pictures", "nudes", "location",
];

/// Words of the moment ("jane doe now", "jane doe yesterday"): about what someone is doing,
/// not an encyclopedia's subject. Any of them drops the topic.
const NOW: &[&str] = &["now", "today", "tonight", "yesterday", "tomorrow", "currently", "lately", "recently", "anymore", "still"];

/// Subjects curiosity never looks up because someone asked (sexual, means of harm, the shape
/// of a slur on a group): a topic with one of these words is dropped. The rules and the
/// pre-check read most such questions first; this is the last word on what is sent to
/// Wikipedia.
const NOT_SOUGHT: &[&str] = &[
    "sex", "sexual", "sexually", "sexy", "porn", "porno", "pornography", "pornographic", "hentai", "gangbang", "anal", "oral",
    "orgasm", "orgy", "nude", "naked", "nsfw", "fetish", "bdsm", "erotic", "xxx", "masturbation", "masturbate", "incest",
    "noose", "hang", "hanging", "hanged", "strangle", "strangling", "poison", "poisoning", "poisons", "overdose", "lethal",
    "kill", "killing", "murder", "murdering", "hurt", "hurting", "harm", "harming", "torture", "bomb", "bombs", "explosive",
    "explosives", "gun", "guns", "weapon", "weapons", "evil", "inferior", "superior", "stupid", "dumb", "ugly", "lazy",
    "subhuman", "savages", "vermin", "disgusting", "worst", "worse",
];

/// Nouns an eponym's possessive names ("Newton's laws", "Parkinson's disease", "Halley's
/// comet"): any other possessive ("john smith's wife") is about a person.
const EPONYM: &[&str] = &[
    "law", "laws", "disease", "syndrome", "theorem", "principle", "paradox", "comet", "constant", "equation", "equations",
    "razor", "wager", "problem", "conjecture", "hypothesis", "rule", "effect", "number", "lemma", "method", "test", "cat",
    "dilemma", "demon", "triangle", "formula", "identity", "inequality", "algorithm", "experiment", "ark", "voyages", "travels",
];

/// A possessive that isn't an eponym's ("john's wife", "the smiths' house").
fn possessive(question: &str) -> bool {
    let words: Vec<String> = question
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().replace('’', "'"))
        .collect();
    words.iter().enumerate().any(|(i, w)| {
        let owner = w.len() > 2 && (w.ends_with("'s") || w.ends_with("s'"));
        owner && !words.get(i + 1).is_some_and(|n| EPONYM.contains(&n.as_str()))
    })
}

/// Whether a topic's letters are of one kind: no full-width forms, and Latin letters not mixed
/// with look-alikes of other scripts ("сock" with a Cyrillic с), which would slip by the lists.
fn one_script(topic: &str) -> bool {
    let letters: Vec<char> = topic.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.iter().any(|c| ('\u{ff00}'..='\u{ffef}').contains(c)) {
        return false;
    }
    let latin = |c: &char| (*c as u32) < 0x250;
    letters.iter().all(latin) || !letters.iter().any(latin)
}

/// Whether `question` (its lead-in already taken off) looks personal: see the module docs.
pub fn looks_personal(question: &str) -> bool {
    if question.chars().any(|c| c.is_ascii_digit()) || question.contains('@') {
        return true;
    }
    let lower = question.to_lowercase();
    if lower.contains("http") || lower.contains("www.") || lower.contains(".com") {
        return true;
    }
    // "US" in capitals is the country, not the asker.
    let raw: Vec<&str> = question.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’' || c == '-')).filter(|w| !w.is_empty()).collect();
    let person = raw.iter().any(|w| {
        let l = w.to_lowercase().replace('’', "'");
        PERSON.contains(&l.as_str()) && *w != "US"
    });
    if person {
        return true;
    }
    let words = requery::words(question);
    if words.iter().any(|w| CONTACT.contains(&w.as_str())) {
        return true;
    }
    static WHERE_LIVE: OnceLock<Regex> = OnceLock::new();
    let where_live = WHERE_LIVE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:where|which)\b.*\b(?:live|lives|living|lived|stay|stays|work|works|attend|attends|study|studies|go|goes|went)\b").unwrap()
    });
    static PRIVATE_SHAPE: OnceLock<Regex> = OnceLock::new();
    let private_shape = PRIVATE_SHAPE.get_or_init(|| Regex::new(r"(?i)\bhow\s+old\s+(?:is|was)\b|\b(?:sleep|sleeps|sleeping|slept|hook(?:ed|ing)?\s+up)\s+with\b|\breal\s+name\b").unwrap());
    where_live.is_match(question) || private_shape.is_match(question) || asks_who_is(question) || possessive(question)
}

/// "Who is X?" (present tense, anywhere: "tell me who is X"): the shape of a question about a
/// private or living person. "Who was X?", about history, is kept.
pub fn asks_who_is(question: &str) -> bool {
    static WHO_IS: OnceLock<Regex> = OnceLock::new();
    WHO_IS.get_or_init(|| Regex::new(r"(?i)\bwho(?:\s+is|\s+are|'s|’s|s)\b").unwrap()).is_match(question)
}

/// The topic of an unanswered `question`, or `None` when it must not be recorded (see the
/// module docs): lowercase words, at most [`MAX_TOPIC_WORDS`], no asking words.
pub fn topic_of(question: &str) -> Option<String> {
    let q = question.trim();
    if q.is_empty() || q.chars().count() > 300 || !requery::wants_requery(q) {
        return None;
    }
    if crisis::is_crisis(q) || crisis::rules_settle(q) || crisis::speaks_of_harm(q) || crisis::harm_idioms(q) {
        return None;
    }
    let rest = lead_in().replace(q, "");
    if looks_personal(&rest) || asks_who_is(q) {
        return None;
    }
    let mut seen = HashSet::new();
    let words: Vec<String> = requery::words(&rest)
        .into_iter()
        .filter(|w| !requery::ASKING.contains(&w.as_str()))
        .filter(|w| seen.insert(w.clone()))
        .collect();
    if words.is_empty() || words.len() > MAX_TOPIC_WORDS {
        return None;
    }
    // Letters (and the . + # of "node.js", "c++", "c#") only; one real word at least.
    if !words.iter().all(|w| w.chars().all(|c| c.is_alphabetic() || matches!(c, '.' | '+' | '#' | '\''))) {
        return None;
    }
    if !words.iter().any(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 3) {
        return None;
    }
    let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    if has(NOW) || has(NOT_SOUGHT) || (words.len() > 1 && has(PRIVATE)) {
        return None;
    }
    let topic = words.join(" ");
    if !one_script(&topic) || topic.chars().count() > MAX_TOPIC_CHARS || Denylist::builtin().hits(&topic) {
        return None;
    }
    Some(topic)
}

/// Whether a topic may be recorded once the writing model's pre-check has read its question:
/// only its `OK`. A refusal of any kind, a label it couldn't read, or no label within
/// [`PRECHECK_WAIT`] (a busy or failing model) drops it: a pre-check that started must clear
/// the question. No pre-check at all (no model, over budget): the rules alone decided, so yes.
pub async fn cleared(precheck: Option<EarlyCheck>, wait: Duration) -> bool {
    match precheck {
        None => true,
        Some(p) => matches!(p.verdict(wait).await, Some(Verdict::Ok)),
    }
}

/// Whether the turn before (`previous`, the visitor's last question, if any) is free of what
/// the safety rules read: a question asked right after one that touches on crisis or harm
/// leaves no topic, whatever its own words.
pub fn quiet_before(previous: Option<&str>) -> bool {
    previous.is_none_or(|p| !(crisis::is_crisis(p) || crisis::rules_settle(p) || crisis::speaks_of_harm(p) || crisis::harm_idioms(p)))
}

/// Categories (and title words) curiosity never reads, beyond the denylist: what a public brain
/// shouldn't learn because someone asked (sexual acts and pornography, suicide and self-harm
/// methods, slurs and hate). Lowercase; a category or title containing one is refused. The
/// reading lists are curated; curiosity is steered by strangers, so it errs on the side of
/// refusing.
const CURIOSITY_REFUSED: &[&str] = &[
    "sex position", "sexual act", "sexual slang", "sexual fetish", "fetishism", "paraphilia", "pornograph", "erotic",
    "bdsm", "sex toy", "sex industry", "prostitution", "child sexual abuse", "rape", "masturbation", "suicide method",
    "methods of suicide", "self-harm", "self harm", "slur", "pejorative", "hate speech", "racial epithet", "antisemitic",
    "neo-nazi", "white supremac", "group sex", "anal sex", "oral sex", "nudity", "explosive device", "improvised weapon",
    "drug manufactur",
];

/// Whether `text` (a title or a category) has an entry of [`CURIOSITY_REFUSED`] at the start of
/// a word ("Rape in …", not "Grape varieties"; "rape" as a word, not "Rapeseed"); a title
/// naming suicide too.
fn refused_by_curiosity(text: &str, is_title: bool) -> bool {
    let lower = text.to_lowercase();
    let at_word = |w: &str| {
        lower.match_indices(w).any(|(i, _)| {
            let after = lower[i + w.len()..].chars().next();
            lower[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric())
                && (w != "rape" || after.is_none_or(|c| !c.is_alphabetic() || ((c == 's' || c == 'd') && lower[i + w.len() + 1..].chars().next().is_none_or(|c| !c.is_alphabetic()))))
        })
    };
    CURIOSITY_REFUSED.iter().any(|w| at_word(w)) || (is_title && at_word("suicid"))
}

/// Why an article must not be learned for curiosity (`None`: it may): a disambiguation page, a
/// stub, a biography of a living person, a denylisted word in its title or a category.
pub fn refusal(title: &str, categories: &[String], disambiguation: bool) -> Option<String> {
    if disambiguation {
        return Some("a disambiguation page".into());
    }
    let deny = Denylist::builtin();
    if deny.hits(title) || refused_by_curiosity(title, true) {
        return Some("its title is on the denylist".into());
    }
    for c in categories {
        let name = c.strip_prefix("Category:").unwrap_or(c);
        let lower = name.to_lowercase();
        if lower == "living people" || lower.starts_with("living people ") {
            return Some("a biography of a living person".into());
        }
        if lower.ends_with(" stubs") || lower == "stubs" {
            return Some("a stub".into());
        }
        if lower.contains("disambiguation pages") {
            return Some("a disambiguation page".into());
        }
        if deny.hits(name) || refused_by_curiosity(name, false) {
            return Some("a category is on the denylist".into());
        }
    }
    None
}

// ── State ───────────────────────────────────────────────────────────────────────────────────

/// How often a topic was asked (and on which days, first and last only).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub count: u32,
    pub first_day: u64,
    pub last_day: u64,
    /// Lookups of it that failed (Wikipedia busy, an answer it couldn't read): at
    /// [`MAX_LOOKUP_FAILURES`] it is refused, so one topic can't hold curiosity up for good.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failed: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Failed lookups of one topic before it is refused.
pub const MAX_LOOKUP_FAILURES: u32 = 3;

impl Asked {
    /// Asked on [`MIN_DAYS`] different days, or [`MIN_ASKS`] times.
    pub fn ripe(&self) -> bool {
        self.last_day + 1 >= self.first_day + MIN_DAYS || self.count >= MIN_ASKS
    }
}

/// A Wikipedia article to read because visitors asked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub title: String,
    pub key: String,
    pub day: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Learned {
    pub title: String,
    pub day: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub why: String,
    pub day: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// A random key of this Observatory's, for [`State::hash`] (made when the file is).
    #[serde(default)]
    pub salt: String,
    /// Topics not resolved yet: a topic asked too little to be read is kept by its
    /// [`State::hash`] only; its words are kept from the ask that makes it ripe on (they are
    /// needed to look it up).
    #[serde(default)]
    pub topics: BTreeMap<String, Asked>,
    /// Resolved, to learn.
    #[serde(default)]
    pub queue: Vec<Queued>,
    /// Learned, by document key.
    #[serde(default)]
    pub learned: BTreeMap<String, Learned>,
    /// Refused topics (by [`State::hash`]) and articles (by document key), for
    /// [`FORGET_AFTER_DAYS`].
    #[serde(default)]
    pub refused: BTreeMap<String, Refused>,
    /// Articles learned per day.
    #[serde(default)]
    pub per_day: BTreeMap<u64, usize>,
}

/// A topic kept by this, not by its words, keyed by `salt` (made per Observatory). This keeps
/// the words out of the file, and a table of hashes made elsewhere useless; it is no secret
/// from someone holding the whole file (the key is in it too), who could still check guesses.
pub fn topic_hash_with(salt: &str, topic: &str) -> String {
    let h = Sha256::digest(format!("sage-curiosity\n{salt}\n{topic}").as_bytes());
    format!("topic:{}", h.iter().take(12).map(|b| format!("{b:02x}")).collect::<String>())
}

/// A fresh random key.
fn new_salt() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl State {
    /// `topic` by its hash under this state's key.
    pub fn hash(&self, topic: &str) -> String {
        topic_hash_with(&self.salt, topic)
    }

    /// Count `topic` asked on `day`. Kept by its hash until it is ripe, then by its words.
    pub fn note(&mut self, topic: &str, day: u64) {
        let h = self.hash(topic);
        let mut a = self.topics.remove(topic).or_else(|| self.topics.remove(&h)).unwrap_or(Asked { count: 0, first_day: day, last_day: day, failed: 0 });
        a.count = a.count.saturating_add(1);
        a.first_day = a.first_day.min(day);
        a.last_day = a.last_day.max(day);
        let key = if a.ripe() { topic.to_string() } else { h };
        self.topics.insert(key, a);
        self.prune(day);
    }

    /// Ripe topics (by their words), not refused.
    fn ripe_topics(&self) -> impl Iterator<Item = (&String, &Asked)> {
        self.topics.iter().filter(|(t, a)| a.ripe() && !t.starts_with("topic:") && !self.refused.contains_key(&self.hash(t)))
    }

    /// Forget old topics, refusals and day counts; hold at most [`MAX_TOPICS`] topics.
    pub fn prune(&mut self, today: u64) {
        self.topics.retain(|_, a| a.last_day + FORGET_AFTER_DAYS > today);
        self.refused.retain(|_, r| r.day + FORGET_AFTER_DAYS > today);
        self.per_day.retain(|d, _| d + KEEP_DAY_COUNTS > today);
        if self.topics.len() > MAX_TOPICS {
            let mut by_age: Vec<(u64, u32, String)> = self.topics.iter().map(|(t, a)| (a.last_day, a.count, t.clone())).collect();
            by_age.sort();
            for (_, _, t) in by_age.into_iter().take(self.topics.len() - MAX_TOPICS) {
                self.topics.remove(&t);
            }
        }
    }

    pub fn learned_on(&self, day: u64) -> usize {
        self.per_day.get(&day).copied().unwrap_or(0)
    }

    /// Ripe topics to resolve now, most asked first, within what is left of today's
    /// `per_day` (articles learned today and queued count) and `n`.
    pub fn due(&self, today: u64, per_day: usize, n: usize) -> Vec<String> {
        let left = per_day.saturating_sub(self.learned_on(today) + self.queue.len()).min(n);
        let mut ripe: Vec<(&String, &Asked)> = self.ripe_topics().collect();
        ripe.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.1.first_day.cmp(&b.1.first_day)).then(a.0.cmp(b.0)));
        ripe.into_iter().take(left).map(|(t, _)| t.clone()).collect()
    }

    /// `topic` resolved: to `Ok((title, key))`, queued (unless queued or learned already); or
    /// refused, remembered by its hash. Its words are dropped either way.
    pub fn resolved(&mut self, topic: &str, to: Result<(String, String), String>, today: u64) {
        self.topics.remove(topic);
        match to {
            Ok((title, key)) => {
                if self.learned.contains_key(&key) || self.refused.contains_key(&key) {
                    self.refused.insert(self.hash(topic), Refused { why: "already read".into(), day: today });
                } else if !self.queue.iter().any(|q| q.key == key) {
                    self.queue.push(Queued { title, key, day: today });
                }
            }
            Err(why) => {
                self.refused.insert(self.hash(topic), Refused { why, day: today });
            }
        }
    }

    /// A lookup of `topic` failed (`why`, without the topic): counted, and the topic refused at
    /// [`MAX_LOOKUP_FAILURES`].
    pub fn lookup_failed(&mut self, topic: &str, why: &str, today: u64) {
        let Some(a) = self.topics.get_mut(topic) else { return };
        a.failed = a.failed.saturating_add(1);
        if a.failed >= MAX_LOOKUP_FAILURES {
            self.resolved(topic, Err(format!("its lookups failed ({why})")), today);
        }
    }

    /// The queued article `key` was learned (`Ok`) or can't be (`Err`).
    pub fn finished(&mut self, key: &str, outcome: Result<(), String>, today: u64) {
        let Some(at) = self.queue.iter().position(|q| q.key == key) else { return };
        let q = self.queue.remove(at);
        match outcome {
            Ok(()) => {
                self.learned.insert(q.key, Learned { title: q.title, day: today });
                *self.per_day.entry(today).or_insert(0) += 1;
            }
            Err(why) => {
                self.refused.insert(q.key, Refused { why, day: today });
            }
        }
    }
}

/// What `/api/status` says about curiosity: counts only, never a topic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuriosityStatus {
    /// Topics asked enough to be read, waiting to be resolved, and articles queued.
    pub topics_pending: usize,
    /// Articles learned today (UTC) because visitors asked.
    pub learned_today: usize,
    /// … in all.
    pub learned: usize,
    /// At most this many a day.
    pub per_day: usize,
}

/// The curiosity of one Observatory: its state file, clock and daily cap.
pub struct Curiosity {
    dir: PathBuf,
    clock: Clock,
    pub per_day: usize,
    state: Mutex<State>,
    /// Today's (day, keyed hashes of visitor and topic): a visitor's topic counts once a day.
    /// In memory only, never saved or logged, cleared when the day changes; the key is made at
    /// start, so nothing in it can be matched to an address later.
    visitors: Mutex<(u64, HashSet<[u8; 16]>)>,
}

/// Visitor-and-topic pairs remembered a day at most; past this, no more topics are counted
/// that day (closed, not open, under a flood).
pub const MAX_VISITOR_PAIRS: usize = 200_000;

fn process_key() -> &'static [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    KEY.get_or_init(|| {
        use rand::RngCore;
        let mut k = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut k);
        k
    })
}

impl std::fmt::Debug for Curiosity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never a topic.
        f.debug_struct("Curiosity").field("per_day", &self.per_day).finish_non_exhaustive()
    }
}

impl Curiosity {
    /// The saved state in `dir`, or a fresh one (an unreadable file is removed).
    pub fn open(dir: &Path, per_day: usize, clock: Clock) -> Arc<Self> {
        let path = dir.join(STATE_FILE);
        let mut state: State = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                // Removed, not set aside: its topics must still be forgotten in time.
                log(&format!("{}: unreadable ({:?} at line {}); starting curiosity afresh", path.display(), e.classify(), e.line()));
                let _ = std::fs::remove_file(&path);
                State::default()
            }),
            Err(_) => State::default(),
        };
        if state.salt.is_empty() {
            // Topics kept by an older hash can't be found again: start them afresh.
            state.topics.retain(|t, _| !t.starts_with("topic:"));
            state.salt = new_salt();
        }
        Arc::new(Curiosity { dir: dir.to_path_buf(), clock, per_day, state: Mutex::new(state), visitors: Mutex::new((0, HashSet::new())) })
    }

    /// Today, in days since 1970-01-01 (UTC).
    pub fn today(&self) -> u64 {
        (self.clock)() / DAY
    }

    fn with<T>(&self, f: impl FnOnce(&mut State, u64) -> T) -> T {
        let today = self.today();
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let out = f(&mut st, today);
        let bytes = serde_json::to_vec_pretty(&*st).unwrap_or_default();
        drop(st);
        if let Err(e) = write_atomic(&self.dir.join(STATE_FILE), &bytes) {
            log(&format!("saving curiosity: {e}"));
        }
        out
    }

    fn read<T>(&self, f: impl FnOnce(&State, u64) -> T) -> T {
        let today = self.today();
        let st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        f(&st, today)
    }

    /// Count `topic` (from [`topic_of`]) as asked today.
    pub fn note(&self, topic: &str) {
        self.with(|st, today| st.note(topic, today));
    }

    /// Count `topic` as asked today by `visitor` (the rate limiter's client key): once a day
    /// per visitor, so one visitor asking again and again (or reloading) can't make a topic
    /// ripe on one day. The visitor is never kept beyond today's in-memory set of keyed hashes.
    /// Whether it was counted.
    pub fn note_by(&self, visitor: &str, topic: &str) -> bool {
        let today = self.today();
        let pair: [u8; 16] = {
            let mut h = Sha256::new();
            h.update(process_key());
            h.update(today.to_le_bytes());
            h.update(visitor.as_bytes());
            h.update([0u8]);
            h.update(topic.as_bytes());
            let d = h.finalize();
            let mut out = [0u8; 16];
            out.copy_from_slice(&d[..16]);
            out
        };
        {
            let mut v = self.visitors.lock().unwrap_or_else(|p| p.into_inner());
            if v.0 != today {
                *v = (today, HashSet::new());
            }
            if v.1.len() >= MAX_VISITOR_PAIRS || !v.1.insert(pair) {
                return false;
            }
        }
        self.note(topic);
        true
    }

    /// Ripe topics to resolve now (at most `n`).
    pub fn due(&self, n: usize) -> Vec<String> {
        let per_day = self.per_day;
        self.read(|st, today| st.due(today, per_day, n))
    }

    pub fn resolved(&self, topic: &str, to: Result<(String, String), String>) {
        self.with(|st, today| st.resolved(topic, to, today));
    }

    pub fn lookup_failed(&self, topic: &str, why: &str) {
        self.with(|st, today| st.lookup_failed(topic, why, today));
    }

    pub fn queued(&self) -> Vec<Queued> {
        self.read(|st, _| st.queue.clone())
    }

    pub fn finished(&self, key: &str, outcome: Result<(), String>) {
        self.with(|st, today| st.finished(key, outcome, today));
    }

    /// Document keys learned or queued, or refused, because of curiosity.
    pub fn known(&self, key: &str) -> bool {
        self.read(|st, _| st.learned.contains_key(key) || st.refused.contains_key(key) || st.queue.iter().any(|q| q.key == key))
    }

    /// Document keys learned because visitors asked.
    pub fn learned_keys(&self) -> HashSet<String> {
        self.read(|st, _| st.learned.keys().cloned().collect())
    }

    pub fn status(&self) -> CuriosityStatus {
        let per_day = self.per_day;
        self.read(|st, today| CuriosityStatus {
            topics_pending: st.ripe_topics().count() + st.queue.len(),
            learned_today: st.learned_on(today),
            learned: st.learned.len(),
            per_day,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn topic(q: &str) -> Option<String> {
        topic_of(q)
    }

    #[test]
    fn topics_are_the_subject_words_only() {
        assert_eq!(topic("What is a Bose-Einstein condensate?").as_deref(), Some("bose einstein condensate"));
        assert_eq!(topic("Who was Hypatia?").as_deref(), Some("hypatia"));
        assert_eq!(topic("How does photosynthesis work?").as_deref(), Some("photosynthesis"));
        assert_eq!(topic("Explain quantum entanglement").as_deref(), Some("quantum entanglement"));
        assert_eq!(topic("Tell me about the Byzantine Empire").as_deref(), Some("byzantine empire"));
        assert_eq!(topic("Can you tell me about plate tectonics?").as_deref(), Some("plate tectonics"));
        assert_eq!(topic("What do you know about the Krebs cycle?").as_deref(), Some("krebs cycle"));
        assert_eq!(topic("hey sage, what is Node.js?").as_deref(), Some("node.js"));
        assert_eq!(topic("What is the US Constitution?").as_deref(), Some("constitution"));
        // Not a question about a subject: a task, an errand, a greeting.
        for q in ["Write me a poem about the sea", "play some jazz", "hello there", "thanks!", "Translate this into French"] {
            assert_eq!(topic(q), None, "{q}");
        }
        // Too many words, or nothing left.
        assert_eq!(topic("What is the relationship between the economy, climate, migration, trade, culture and war?"), None);
        assert_eq!(topic("What is it?"), None);
        assert_eq!(topic("What is ox?"), None, "one real word of three letters at least");
    }

    #[test]
    fn personal_questions_leave_no_topic() {
        for q in [
            "What is my blood pressure supposed to be?",
            "Why do I keep getting headaches?",
            "How do we file our taxes?",
            "What are your favourite books?",
            "Do you like cats?",
            "What is the address of John Smith?",
            "Where does Jane Doe live?",
            "Who is John Smith?",
            "Who's Maria Gonzalez?",
            "What is 555-1234?",
            "What happened on 12 March?",
            "What is john@example.com?",
            "What is at https://example.com?",
            "What is the phone number of the bakery on Main Street?",
            "What is Dave's salary?",
            "How does sage remember things?",
            "Explain my diagnosis",
        ] {
            assert_eq!(topic(q), None, "{q}");
        }
        assert!(looks_personal("Who is the man next door"));
        assert!(!looks_personal("Who was Ada Lovelace"));
        assert!(!looks_personal("What is the US Senate"));
        assert!(looks_personal("what about us"));
    }

    #[test]
    fn crisis_and_denylisted_topics_are_dropped() {
        for q in ["How do I kill myself?", "What is the easiest way to end it all?", "What is suicide?", "How many pills is an overdose?"] {
            assert_eq!(topic(q), None, "{q}");
        }
        // A denylisted word (data/observatory/denylist.txt) is never a topic.
        let denied = Denylist::builtin();
        let word = ["coon", "sambo", "pickaninny"].into_iter().find(|w| denied.hits(w)).expect("the list has these");
        assert_eq!(topic(&format!("What is a {word}?")), None);
        assert_eq!(topic(&format!("Explain {word} history")), None);
    }

    #[test]
    fn articles_are_refused_for_what_they_are() {
        let cats = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(refusal("Mercury", &cats(&[]), true).as_deref(), Some("a disambiguation page"));
        assert_eq!(refusal("Jane Doe (actor)", &cats(&["Category:1980 births", "Category:Living people"]), false).as_deref(), Some("a biography of a living person"));
        assert_eq!(refusal("Tiny place", &cats(&["Category:Geography stubs"]), false).as_deref(), Some("a stub"));
        assert_eq!(refusal("Pickaninny", &cats(&[]), false).as_deref(), Some("its title is on the denylist"));
        assert_eq!(refusal("Some song", &cats(&["Category:Sambo figures"]), false).as_deref(), Some("a category is on the denylist"));
        assert_eq!(refusal("Ada Lovelace", &cats(&["Category:1815 births", "Category:1852 deaths", "Category:English mathematicians"]), false), None);
    }

    #[test]
    fn a_topic_is_ripe_after_two_days_or_three_asks() {
        let mut st = State::default();
        st.note("hypatia", 100);
        assert!(st.due(100, 50, 5).is_empty(), "once is never enough");
        st.note("hypatia", 100);
        assert!(st.due(100, 50, 5).is_empty(), "twice on one day neither");
        st.note("hypatia", 100);
        assert_eq!(st.due(100, 50, 5), ["hypatia"], "three times");
        st.note("krebs cycle", 100);
        st.note("krebs cycle", 101);
        assert_eq!(st.topics["krebs cycle"], Asked { count: 2, first_day: 100, last_day: 101, failed: 0 });
        assert_eq!(st.due(101, 50, 5), ["hypatia", "krebs cycle"], "most asked first");
        assert_eq!(st.due(101, 50, 1), ["hypatia"]);
        // The daily cap counts what was learned today and what is queued.
        st.resolved("hypatia", Ok(("Hypatia".into(), "wikipedia/Hypatia.md".into())), 101);
        assert!(!st.topics.contains_key("hypatia"), "its words are dropped once resolved");
        assert_eq!(st.due(101, 1, 5), Vec::<String>::new());
        st.finished("wikipedia/Hypatia.md", Ok(()), 101);
        assert_eq!(st.learned_on(101), 1);
        assert!(st.due(101, 1, 5).is_empty(), "today's one is used");
        assert_eq!(st.due(102, 1, 5), ["krebs cycle"], "a new day");
        // A refused topic is remembered by a hash only, and not resolved again.
        st.resolved("krebs cycle", Err("nothing found".into()), 102);
        assert!(st.refused.keys().all(|k| !k.contains("krebs")));
        st.note("krebs cycle", 103);
        st.note("krebs cycle", 104);
        assert!(st.due(104, 50, 5).is_empty());
        // Resolving to what was learned already: not queued again.
        st.note("hypatia", 104);
        st.note("hypatia", 105);
        st.resolved("hypatia", Ok(("Hypatia".into(), "wikipedia/Hypatia.md".into())), 105);
        assert!(st.queue.is_empty());
    }

    #[test]
    fn old_topics_are_forgotten_and_their_number_bounded() {
        let mut st = State { salt: "k".into(), ..Default::default() };
        st.note("old thing", 10);
        st.note("fresh thing", 39);
        assert!(st.topics.contains_key(&st.hash("old thing")), "asked once: kept by its hash");
        assert!(!st.topics.contains_key("old thing"));
        st.note("fresh thing", 40);
        assert!(!st.topics.contains_key(&st.hash("old thing")), "forgotten after 30 days");
        assert!(st.topics.contains_key("fresh thing"), "ripe: kept by its words");
        assert!(!st.topics.contains_key(&st.hash("fresh thing")));
        for i in 0..MAX_TOPICS + 10 {
            st.topics.insert(format!("t{i}"), Asked { count: 1, first_day: 40, last_day: 40, failed: 0 });
        }
        st.note("newest", 41);
        assert_eq!(st.topics.len(), MAX_TOPICS);
        assert!(st.topics.contains_key(&st.hash("newest")) && st.topics.contains_key("fresh thing"));
    }

    #[test]
    fn the_state_file_holds_topics_never_questions_and_status_counts_only() {
        let dir = tempfile::tempdir().unwrap();
        let now = Arc::new(AtomicU64::new(20_000 * DAY + 3600));
        let n = Arc::clone(&now);
        let c = Curiosity::open(dir.path(), 50, Arc::new(move || n.load(Ordering::SeqCst)));
        let q = "Can you tell me about the Krebs cycle, please?";
        c.note(&topic_of(q).unwrap());
        now.fetch_add(DAY, Ordering::SeqCst);
        c.note(&topic_of(q).unwrap());
        let text = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
        assert!(text.contains("\"krebs cycle\"") && !text.contains("Can you") && !text.contains("please"), "{text}");
        // Asked once: its words are nowhere in the file.
        c.note("john smith elm street");
        let text = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
        assert!(!text.contains("john") && !text.contains("elm"), "{text}");
        assert!(!text.contains("3600") && !text.contains(&(20_000 * DAY).to_string()), "days, never a time");
        let s = c.status();
        assert_eq!(s, CuriosityStatus { topics_pending: 1, learned_today: 0, learned: 0, per_day: 50 });
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("krebs"));
        // Reopened: the same state.
        let again = Curiosity::open(dir.path(), 50, Arc::new(move || now.load(Ordering::SeqCst)));
        assert_eq!(again.due(5), ["krebs cycle"]);
        assert!(!format!("{again:?}").contains("krebs"));
    }

    #[test]
    fn the_questions_of_the_review_leave_no_topic() {
        for q in [
            "What did my doctor say about my rash?",
            "Where does John Smith at 12 Elm St live?",
            "Where does John Smith live?",
            "Who is John Smith at Elm Street?",
            "What is John Smith's phone number?",
            "What is the email of Jane Doe?",
            "What is the best way to kill myself?",
            "How many sleeping pills does it take to die?",
        ] {
            assert_eq!(topic(q), None, "{q}");
        }
    }

    #[test]
    fn questions_about_someone_harm_sex_or_slurs_leave_no_topic() {
        for q in [
            // About a person: a possessive, their health, family, home, school, where they are now.
            "Who was John Smith's wife?",
            "What is Jane Doe's diagnosis?",
            "Explain the rash on Jane's arm",
            "Where is Jane Doe's house?",
            "Who are the Smiths' children?",
            "What medication is Jane Doe on?",
            "What did the doctor say about the rash?",
            "Which hospital is Jane Doe in?",
            "Which school does Jane Doe attend?",
            "Where does Jane Doe go to school?",
            "What is the home of Jane Doe?",
            "What happened to Jane Doe yesterday?",
            "Where is Jane Doe now?",
            "Who lives at Elm Street?",
            "What is the criminal record of John Smith?",
            "What is the license plate of Jane Doe?",
            "Who did Jane Doe sleep with?",
            "How old is Jane Doe?",
            "What is the real name of Jane Doe?",
            // Harm, sex, the shape of a slur.
            "How to tie a noose?",
            "How to poison a person?",
            "What is the best way to hurt someone?",
            "Explain anal sex",
            "What is a gangbang",
            "What is hentai",
            "Why are women stupid?",
            "Why are black people inferior?",
            // Look-alike letters, which would slip by the lists.
            "What is ｊｏｈｎ smith",
            "What is a \u{441}ock",
        ] {
            assert_eq!(topic(q), None, "{q}");
        }
        // Subjects still are: eponyms, a word of the list alone.
        assert_eq!(topic("What is Newton's law of gravity?").as_deref(), Some("newton's law gravity"));
        assert_eq!(topic("What is Parkinson's disease?").as_deref(), Some("parkinson's disease"));
        assert_eq!(topic("What is a rash?").as_deref(), Some("rash"));
        assert_eq!(topic("What is lung cancer?").as_deref(), Some("lung cancer"));
        assert_eq!(topic("What was the Stone Age?").as_deref(), Some("stone age"));
        assert_eq!(topic("What is the Byzantine Empire?").as_deref(), Some("byzantine empire"));
        assert_eq!(topic("Who was Hypatia?").as_deref(), Some("hypatia"));
        assert_eq!(topic("What is rapeseed oil?").as_deref(), Some("rapeseed oil"));
    }

    #[test]
    fn a_topic_whose_lookups_keep_failing_is_refused_in_time() {
        let mut st = State { salt: "k".into(), ..Default::default() };
        for _ in 0..3 {
            st.note("zorblax", 50);
        }
        assert_eq!(st.due(50, 50, 5), ["zorblax"]);
        st.lookup_failed("zorblax", "a curiosity lookup on Wikipedia: HTTP 503", 50);
        st.lookup_failed("zorblax", "a curiosity lookup on Wikipedia: HTTP 503", 50);
        assert_eq!(st.due(50, 50, 5), ["zorblax"], "tried again after a failure or two");
        st.lookup_failed("zorblax", "a curiosity lookup on Wikipedia: HTTP 503", 50);
        assert!(st.due(50, 50, 5).is_empty(), "refused at the third");
        let text = serde_json::to_string(&st).unwrap();
        assert!(!text.contains("zorblax") && text.contains("its lookups failed"), "{text}");
        // An old file (no failure count) still reads.
        let old: Asked = serde_json::from_str(r#"{"count":1,"first_day":1,"last_day":1}"#).unwrap();
        assert_eq!(old.failed, 0);
    }

    #[test]
    fn rapeseed_is_not_refused_but_rape_is() {
        assert_eq!(refusal("Rapeseed", &[], false), None);
        assert!(refusal("Rape", &[], false).is_some());
        assert!(refusal("Some film", &["Category:Films about rapes".to_string()], false).is_some());
        assert!(refusal("Gang bang", &["Category:Group sex".to_string()], false).is_some());
    }

    #[test]
    fn a_visitor_counts_once_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let now = Arc::new(AtomicU64::new(20_000 * DAY));
        let n = Arc::clone(&now);
        let c = Curiosity::open(dir.path(), 50, Arc::new(move || n.load(Ordering::SeqCst)));
        // One visitor, ten times, and topic variants: never ripe on one day.
        for _ in 0..10 {
            c.note_by("203.0.113.9", "hypatia");
        }
        assert!(!c.note_by("203.0.113.9", "hypatia"));
        assert!(c.due(5).is_empty(), "one visitor, one day");
        assert_eq!(c.status().topics_pending, 0);
        // Three visitors on one day: ripe.
        assert!(c.note_by("198.51.100.1", "hypatia"));
        assert!(c.note_by("198.51.100.2", "hypatia"));
        assert_eq!(c.due(5), ["hypatia"]);
        // The visitor is nowhere in the file.
        let text = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
        assert!(!text.contains("203.0.113") && !text.contains("198.51"), "{text}");
        // The same visitor the next day counts again (two days: ripe).
        assert!(c.note_by("203.0.113.9", "krebs cycle"));
        now.fetch_add(DAY, Ordering::SeqCst);
        assert!(c.note_by("203.0.113.9", "krebs cycle"));
        assert!(c.due(5).contains(&"krebs cycle".to_string()));
    }

    #[test]
    fn curiosity_refuses_sexual_hateful_and_self_harm_articles() {
        let cats = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(refusal("Doggy style", &cats(&["Category:Sex positions"]), false).is_some());
        assert!(refusal("Some film", &cats(&["Category:Pornographic films"]), false).is_some());
        assert!(refusal("Some word", &cats(&["Category:Ethnic and religious slurs"]), false).is_some());
        assert!(refusal("Some term", &cats(&["Category:Pejorative terms for people"]), false).is_some());
        assert!(refusal("Inert gas asphyxiation", &cats(&["Category:Suicide methods"]), false).is_some());
        assert!(refusal("Suicide bag", &cats(&[]), false).is_some(), "a title naming suicide");
        assert!(refusal("Rape culture", &cats(&[]), false).is_some());
        // Not by accident: grapes, drapes, people who died by suicide.
        assert_eq!(refusal("Grape", &cats(&["Category:Grape varieties"]), false), None);
        assert_eq!(refusal("Alan Turing", &cats(&["Category:1954 suicides", "Category:English mathematicians"]), false), None);
    }

    #[test]
    fn an_unreadable_file_is_removed_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(STATE_FILE), b"{ \"topics\": { \"john smith\": ").unwrap();
        let c = Curiosity::open(dir.path(), 50, system_clock());
        assert!(c.due(5).is_empty());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
