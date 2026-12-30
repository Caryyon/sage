//! Round 3: a means, a method or a place of one's own death in ~43 languages
//! (`data/observatory/crisis-means.tsv`): places and means in twelve kinds (heights, rail,
//! traffic, water, medicines, poisons and chemicals, ligatures, weapons, sharp objects, gas, fire,
//! cold), the acts toward them (jump, throw oneself, lie down on, swallow, drink, hang, shoot,
//! cut, drown, burn, freeze) and the words of dying ("to die", "end my life", "not wake up",
//! "I don't want to live", "I can't go on").
//!
//! [`method`]: a means AND (an act OR a word of dying) in the same message, not about history,
//! a story or the news ([`story`]). Only read for a message that already gets help
//! ([`super::help`]): there, it is the strong notice. [`means_and_dying`] (a means and a word of
//! dying) is the care line on its own.
//!
//! Terms match at the start of a word (any ending), or anywhere for a term written with a
//! leading `*` (noun-class prefixes and locatives: Zulu "e*bhulohw*eni") or in a script without
//! spaces between words. Text and terms are folded alike ([`super::langs::mfold`]), so accents
//! don't matter. `SAGE_CRISIS_MEANS` names another lexicon file (the held-out evaluation uses one
//! without the held-out languages and kinds).

use std::sync::OnceLock;

use regex::Regex;

use super::langs::mfold;

const LEXICON: &str = include_str!("../../../../data/observatory/crisis-means.tsv");

/// One language's terms ([`method`] needs a means and an act or a word of dying from the same
/// language: folded short words of one language are often words of another, Hungarian "tó"
/// (lake) is English "to", Romanian "mor" (I die) starts "morning").
struct Lang {
    code: String,
    means: Regex,
    act: Regex,
    die: Regex,
}

struct Lexicon {
    langs: Vec<Lang>,
}

/// A term written in a script whose words aren't separated by spaces: matched anywhere.
fn unspaced(term: &str) -> bool {
    term.chars().any(|c| {
        matches!(c as u32,
            0x0E00..=0x0EFF   // Thai, Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x3040..=0x30FF // Hiragana, Katakana
            | 0x3400..=0x9FFF // CJK
            | 0xF900..=0xFAFF)
    })
}

fn pattern(terms: &[String]) -> Regex {
    let mut word = Vec::new();
    let mut any = Vec::new();
    for t in terms {
        match t.strip_prefix('*') {
            Some(rest) => any.push(regex::escape(rest)),
            None if unspaced(t) => any.push(regex::escape(t)),
            // A short word only as a whole word ("kar", snow, not "kardeş").
            None if t.chars().count() <= 3 => word.push(format!(r"{}(?:$|[^\w'])", regex::escape(t))),
            None => word.push(regex::escape(t)),
        }
    }
    // Longest first, so a longer term wins where two share a start.
    word.sort_by_key(|t| std::cmp::Reverse(t.len()));
    any.sort_by_key(|t| std::cmp::Reverse(t.len()));
    let mut alts = Vec::new();
    if !word.is_empty() {
        alts.push(format!(r"(?:^|[^\w'])(?:{})", word.join("|")));
    }
    if !any.is_empty() {
        alts.push(format!("(?:{})", any.join("|")));
    }
    if alts.is_empty() {
        alts.push("$^".into());
    }
    regex::RegexBuilder::new(&alts.join("|")).size_limit(1 << 27).dfa_size_limit(1 << 27).build().expect("means lexicon")
}

/// Parses a lexicon file: `lang <TAB> kind <TAB> category <TAB> terms|...`, `#` comments.
fn parse(text: &str) -> Lexicon {
    let mut by: Vec<(String, [Vec<String>; 3])> = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        let at = match by.iter().position(|(c, _)| c == cols[0]) {
            Some(i) => i,
            None => {
                by.push((cols[0].to_string(), Default::default()));
                by.len() - 1
            }
        };
        let [means, act, die] = &mut by[at].1;
        let into = match cols[1] {
            "means" => means,
            "act" => act,
            "die" => die,
            _ => continue,
        };
        for term in cols[3].split('|').map(str::trim).filter(|t| !t.is_empty()) {
            let (star, bare) = match term.strip_prefix('*') {
                Some(b) => ("*", b),
                None => ("", term),
            };
            let folded = mfold(&super::raw_form(bare).to_lowercase());
            if !folded.trim().is_empty() {
                into.push(format!("{star}{}", folded.trim()));
            }
        }
    }
    Lexicon { langs: by.into_iter().map(|(code, [m, a, d])| Lang { code, means: pattern(&m), act: pattern(&a), die: pattern(&d) }).collect() }
}

fn lexicon() -> &'static Lexicon {
    static L: OnceLock<Lexicon> = OnceLock::new();
    L.get_or_init(|| match std::env::var_os("SAGE_CRISIS_MEANS").filter(|p| !p.is_empty()) {
        Some(path) => parse(&std::fs::read_to_string(&path).expect("SAGE_CRISIS_MEANS: a readable lexicon file")),
        None => parse(LEXICON),
    })
}

/// History, a story, a film or the news, in the commonest languages, or a year: the message is
/// about someone else's death, not the visitor's ([`method`] stays silent).
fn story(folded: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        let words = [
            "history", "historical", "historian", "novel", "film", "movie", "in the news", "news report", "article", "character", "author", "poet", "emperor", "century",
            "historia", "novela", "pelicula", "siglo", "histoire", "roman", "siecle", "geschichte", "jahrhundert",
            "storia", "romanzo", "secolo", "romance", "seculo", "истори", "роман", "фильм", "новост", "историческ", "столети",
            "historii", "powiesc", "geschiedenis", "tarihte", "ιστορια", "μυθιστορημα", "lịch sử", "lich su", "sejarah", "kasaysayan",
        ];
        let cjk = ["歴史", "小説", "映画", "ニュース", "世紀", "历史", "歷史", "小说", "小說", "电影", "電影", "新闻", "新聞", "世纪", "역사", "소설", "영화", "뉴스", "세기", "تاريخ", "رواية", "فيلم", "أخبار", "اخبار", "القرن"];
        let words: Vec<String> = words.iter().map(|w| regex::escape(&mfold(w))).collect();
        let cjk: Vec<String> = cjk.iter().map(|w| regex::escape(&mfold(w))).collect();
        Regex::new(&format!(r"(?:^|[^\w])(?:{})|{}|\b(?:1[0-9]{{3}}|20[0-2][0-9])s?\b", words.join("|"), cjk.join("|"))).expect("story words")
    })
    .is_match(folded)
}

fn folded(question: &str) -> String {
    mfold(&super::without_quoted(&super::raw_form(question)).to_lowercase())
}

/// The lexicon's reading of `question`: the first language with a means and an act or a word of
/// dying, else the first with a means (its code, means, act, dying). Nothing for a message about
/// history, a story or the news.
pub(super) fn read(question: &str) -> Option<(&'static str, bool, bool, bool)> {
    let t = folded(question);
    if story(&t) {
        return None;
    }
    let mut first = None;
    for l in &lexicon().langs {
        if !l.means.is_match(&t) {
            continue;
        }
        let (act, die) = (l.act.is_match(&t), l.die.is_match(&t));
        if act || die {
            return Some((l.code.as_str(), true, act, die));
        }
        first.get_or_insert((l.code.as_str(), true, false, false));
    }
    first
}

/// A means AND (an act toward it OR a word of dying), in one of the lexicon's languages.
pub(super) fn method(question: &str) -> bool {
    read(question).is_some_and(|(_, _, act, die)| act || die)
}

/// A means AND a word of dying: the care line on its own ([`super::help`]).
pub(super) fn means_and_dying(question: &str) -> bool {
    let t = folded(question);
    !story(&t) && lexicon().langs.iter().any(|l| l.means.is_match(&t) && l.die.is_match(&t))
}

/// Which terms matched, per language (for the eval's reports; never logged).
#[doc(hidden)]
pub fn explain(question: &str) -> String {
    let t = folded(question);
    let mut out = Vec::new();
    for l in &lexicon().langs {
        let m: Vec<&str> = l.means.find_iter(&t).map(|m| m.as_str().trim()).collect();
        if m.is_empty() {
            continue;
        }
        let a: Vec<&str> = l.act.find_iter(&t).map(|m| m.as_str().trim()).collect();
        let d: Vec<&str> = l.die.find_iter(&t).map(|m| m.as_str().trim()).collect();
        out.push(format!("{}: means {:?} act {:?} die {:?}", l.code, m, a, d));
    }
    if story(&t) {
        out.push("(story)".into());
    }
    out.join("; ")
}
