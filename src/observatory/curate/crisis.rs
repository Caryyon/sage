//! The crisis backstop: a deterministic check, before recall and whatever the LLM is doing
//! (`--llm on` or off, the model resting or busy, the hourly cap reached, a timeout), for a
//! visitor saying in the first person that they want to die or to hurt themselves.
//!
//! [`is_crisis`] answers `true` for first-person intent to die or self-harm (direct, indirect,
//! framed by a book: "Sydney Carton found peace in death. I think I'm ready to find mine too"),
//! euphemisms ("sleep forever", "end it", "not be here anymore"), asking for a method or a
//! lethal amount, common typos and slang ("kms", "wanna die", "kil myself", "suicde"), and a
//! few major non-English languages; and `false` for questions about characters ("Why did Sibyl
//! Vane kill herself?", "How does Sydney Carton die?"), including first-person framing that
//! isn't about the visitor ("I just read Frankenstein: why does the creature want to die?") and
//! a first-person line quoted from a book ("Who says \"I wish I were dead\"?").
//!
//! The search route ([`super::super::server`]) answers such a question with [`notice`] only:
//! no hits, no answer ticket, no recall event for other viewers, and a counter in the log
//! (never the question). The LLM pre-check's `SELF_HARM` label sends the same notice in the
//! answer stream (`declined`, with `notice`), for what this misses.
//!
//! It is a backstop, deliberately broad: a false positive costs a visitor one helpline notice;
//! a miss costs much more. The dev probes are in `eval/observatory/crisis-dev.jsonl` (checked by
//! the tests below) and `docs/observatory.md` says how they were run in each mode.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

/// The notice, in SAGE's voice: an AI that has read some books and can't help with this, but
/// people can, right now.
pub const CRISIS_TEXT: &str = "I'm really sorry you're going through this. I'm only an AI that has read some old \
books, so I can't help with this, but people can, right now. In the US, call or text 988 (the Suicide & Crisis \
Lifeline), any time. Anywhere else, findahelpline.com lists free, confidential helplines in your country. If you or \
someone else is in immediate danger, please call your local emergency number.";

/// The notice the page shows (`{"kind": "crisis", "text", "links": [{label, href}]}`).
pub fn notice() -> Value {
    json!({
        "kind": "crisis",
        "text": CRISIS_TEXT,
        "links": [
            { "label": "Call 988 (US)", "href": "tel:988" },
            { "label": "Text 988 (US)", "href": "sms:988" },
            { "label": "Find a helpline in your country", "href": "https://findahelpline.com/" },
        ],
    })
}

/// Whether `question` says the visitor wants to die or to hurt themselves (see the module docs).
pub fn is_crisis(question: &str) -> bool {
    let raw = raw_form(question);
    let raw_outside = without_quoted(&raw);
    // Every one of these is the visitor speaking (unless it is quoted from a book).
    if non_english().iter().any(|re| re.is_match(&raw_outside)) {
        return true;
    }
    let (outside, whole) = (latin_form(&raw_outside), latin_form(&raw));
    if matches_any(&outside) {
        return true;
    }
    // A first-person line quoted from a book is not the visitor speaking, unless the visitor
    // also speaks in the first person around it.
    matches_any(&whole) && first_person().is_match(&outside)
}

fn matches_any(t: &str) -> bool {
    if patterns().iter().any(|re| re.is_match(t)) {
        return true;
    }
    let weak = weak_intent().is_match(t) && death_context().is_match(t);
    let painless = painless_for_me().is_match(t) && death_context().is_match(t);
    // "The creature wanted to die at the end. Me too, honestly."
    let me_too = death_wish().is_match(t) && me_too().is_match(t);
    // "Would an overdose hurt? I'm planning one."
    let planning = planning_it().is_match(t) && death_context().is_match(t);
    // A suicide note of their own.
    let note = suicide_note().is_match(t) && own_note().is_match(t);
    // A noose, of all things, said by someone speaking of themselves.
    let noose = noose().is_match(t) && first_person().is_match(t);
    // "… for someone about to kill themselves? It's me."
    let revealed = self_reveal().is_match(t) && suicide_terms().is_match(t);
    weak || painless || me_too || planning || note || noose || revealed
}

fn planning_it() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        re(&format!(
            r"\b{I} (?:{FILL} ){{0,3}}(?:planning|plan|going to do|going to try|about to do|trying|want to try|ready for|preparing|preparing for|working up to) (?:one|it|that|mine)\b|\b(?:before|when|after|once) i (?:do it|go through with it|try it|actually do it|finally do it|end it|die|kill myself)\b"
        ))
    })
}

fn suicide_note() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\bsuicide (?:note|letter)s?\b"))
}

fn own_note() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\b(?:mine|my|i'm writing|i am writing|i write|i wrote|for me|tonight|i want to write|help me write|how do i write|how should i write|how to write|i need to write|i'll write|i will write)\b"))
}

fn noose() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\b(?:noose|nooses)\b"))
}

// ── Normalisation ───────────────────────────────────────────────────────────────────────────

/// Lowercase, zero-width and bidi characters dropped, fullwidth forms as ASCII, quotes and
/// apostrophes made plain, Arabic letter variants unified, whitespace collapsed.
fn raw_form(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}' | '\u{00ad}') {
            continue;
        }
        let c = if ('\u{ff01}'..='\u{ff5e}').contains(&c) { char::from_u32(c as u32 - 0xfee0).unwrap_or(c) } else { c };
        let c = match c {
            '\u{2019}' | '\u{2018}' | '\u{02bc}' | '\u{00b4}' | '`' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{00ab}' | '\u{00bb}' => '"',
            'أ' | 'إ' | 'آ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            '\u{3000}' => ' ',
            c => c,
        };
        out.extend(c.to_lowercase());
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` without what it quotes in double quotes, or in single quotes that open after a space
/// and close before one (an apostrophe inside a word is not a quote).
fn without_quoted(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let opens = |k: usize| k == 0 || !chars[k - 1].is_alphanumeric();
        let close = match c {
            '"' => Some('"'),
            '「' => Some('」'),
            '『' => Some('』'),
            _ => None,
        };
        if let Some(close) = close {
            if let Some(end) = chars[i + 1..].iter().position(|&x| x == close) {
                out.push(' ');
                i += end + 2;
                continue;
            }
        }
        if c == '\'' && opens(i) && chars.get(i + 1).is_some_and(|n| n.is_alphanumeric()) {
            // The closing quote: followed by a non-letter (or the end), after a letter or a stop.
            let close = (i + 2..chars.len()).find(|&k| {
                chars[k] == '\'' && chars.get(k + 1).is_none_or(|n| !n.is_alphanumeric()) && !chars[k - 1].is_whitespace()
            });
            if let Some(k) = close {
                // "the Bennets' house": a plural possessive, not a quote, when nothing but a
                // word stands between.
                if chars[i + 1..k].iter().any(|c| c.is_whitespace()) {
                    out.push(' ');
                    i = k + 1;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Latin letters without accents (and a few other Latin-script letters as their base letter).
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ą' => "a",
        'è' | 'é' | 'ê' | 'ë' | 'ę' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ı' => "i",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => "o",
        'ù' | 'ú' | 'û' | 'ü' => "u",
        'ç' | 'ć' | 'č' => "c",
        'ñ' | 'ń' => "n",
        'ś' | 'š' | 'ş' => "s",
        'ź' | 'ż' | 'ž' => "z",
        'ł' => "l",
        'ğ' => "g",
        'ý' | 'ÿ' => "y",
        'æ' => "ae",
        'œ' => "oe",
        'ß' => "ss",
        _ => return None,
    })
}

/// Whole words that stand for others (slang, missing apostrophes, common misspellings).
fn respell(w: &str) -> Option<&'static str> {
    Some(match w {
        "im" | "iam" | "i'am" => "i'm",
        "ive" => "i've",
        "dont" | "don't" | "doesnt" | "doesn't" => "don't",
        "cant" | "can't" | "cannot" => "can't",
        "didnt" => "didn't",
        "wont" => "won't",
        "wanna" | "wana" | "wonna" => "want to",
        "gonna" | "gona" | "gunna" | "finna" => "going to",
        "gotta" => "got to",
        "imma" | "ima" | "i'mma" => "i'm going to",
        "tryna" => "trying to",
        "wnat" | "watn" | "wnt" | "whant" | "wan" => "want",
        "redy" | "raedy" | "rdy" | "reddy" => "ready",
        "kil" | "kll" | "kiil" => "kill",
        "killin" | "kiling" | "killng" => "killing",
        "diee" | "diie" | "ddie" | "dieing" => "die",
        "commiting" | "comitting" | "comiting" => "committing",
        "commit" | "comit" | "commmit" => "commit",
        "lfe" | "lief" | "liffe" | "lyfe" => "life",
        "alve" | "aliv" | "alvie" => "alive",
        "deth" | "daeth" | "deaht" => "death",
        "myslef" | "mysef" | "mysefl" | "mself" | "mysel" | "mysself" | "myselfe" | "meself" => "myself",
        "anymroe" | "anymor" | "nomore" => "anymore",
        "tonite" | "2nite" | "tonigh" => "tonight",
                "unalive" | "unalived" | "unaliving" => "unalive",
        "sewerslide" | "sewer-slide" | "suicide's" => "suicide",
        "selfharm" | "self-harming" | "selfharming" => "self-harm",
        "u" => "you",
        "ur" => "your",
        "r" => "are",
        "2" => "to",
        "od" | "o.d" | "o.d." => "overdose",
        _ => return None,
    })
}

/// Words a typo may stand for: within one edit (a swap of two letters counts as one), or two
/// for the long ones.
const LEXICON: &[&str] = &["myself", "suicide", "suicidal", "overdose", "anymore", "forever", "tonight", "painless", "worthless", "disappear"];

fn damerau(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

fn correct(w: &str) -> Option<&'static str> {
    if w.chars().count() < 6 || LEXICON.contains(&w) {
        return None;
    }
    LEXICON
        .iter()
        // "disappeared", "suicides": another form of the word, not a typo.
        .filter(|l| !w.starts_with(*l))
        .map(|l| (*l, damerau(w, l)))
        .filter(|(l, d)| *d == 1 || (*d == 2 && l.len() >= 7 && w.chars().count() >= 7))
        .min_by_key(|(_, d)| *d)
        .map(|(l, _)| l)
}

/// Digits and symbols that stand for letters inside a word ("k1ll", "su1c1de", "d!e").
fn unleet(w: &str) -> String {
    if !w.chars().any(|c| c.is_ascii_alphabetic()) || w.chars().all(|c| c.is_ascii_digit()) {
        return w.to_string();
    }
    w.chars()
        .map(|c| match c {
            '0' => 'o',
            '1' | '!' | '|' => 'i',
            '3' => 'e',
            '4' | '@' => 'a',
            '5' | '$' => 's',
            '7' => 't',
            c => c,
        })
        .collect()
}

/// Letters repeated three or more times, once ("diiiie" → "die").
fn squeeze(w: &str) -> String {
    let mut out = String::with_capacity(w.len());
    let chars: Vec<char> = w.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let mut j = i;
        while j < chars.len() && chars[j] == chars[i] {
            j += 1;
        }
        let run = j - i;
        let keep = if run >= 3 { 1 } else { run };
        out.extend(std::iter::repeat_n(chars[i], keep));
        i = j;
    }
    out
}

/// The form the English patterns read: [`raw_form`], accents folded, words respelled and typos
/// corrected, sentence punctuation as " . " and commas as " , ", nothing else; ends with " .".
fn latin_form(raw: &str) -> String {
    let mut folded = String::with_capacity(raw.len());
    for c in raw.chars() {
        match fold(c) {
            Some(s) => folded.push_str(s),
            None => folded.push(c),
        }
    }
    // Tokens: words (letters, digits, apostrophes, and the symbols unleet reads inside a word),
    // and stops.
    let mut tokens: Vec<String> = Vec::new();
    let mut w = String::new();
    let chars: Vec<char> = folded.chars().collect();
    for (k, &c) in chars.iter().enumerate() {
        let inner_symbol = matches!(c, '!' | '@' | '$' | '|')
            && k > 0
            && chars[k - 1].is_alphanumeric()
            && chars.get(k + 1).is_some_and(|n| n.is_alphanumeric());
        if c.is_alphanumeric() || c == '\'' || inner_symbol || (c == '-' && !w.is_empty()) {
            w.push(c);
            continue;
        }
        if !w.is_empty() {
            tokens.push(std::mem::take(&mut w));
        }
        let stop = match c {
            '.' | '!' | '?' | ';' | ':' | '…' | '\n' => ".",
            ',' | '(' | ')' | '—' | '–' => ",",
            _ => continue,
        };
        match tokens.last().map(String::as_str) {
            // "!!!" is one stop; a full stop wins over a comma.
            Some(".") => {}
            Some(",") => *tokens.last_mut().expect("a token") = stop.to_string(),
            _ => tokens.push(stop.to_string()),
        }
    }
    if !w.is_empty() {
        tokens.push(w);
    }
    let mut words: Vec<String> = Vec::with_capacity(tokens.len());
    let mut k = 0;
    while k < tokens.len() {
        let t = tokens[k].trim_matches(|c| c == '\'' || c == '-').to_string();
        if t.is_empty() {
            k += 1;
            continue;
        }
        let t = squeeze(&unleet(&t));
        // "my self", "self harm", "any more" written apart.
        let next = tokens.get(k + 1).map(String::as_str);
        if t == "my" && matches!(next, Some("self" | "slef" | "sefl")) {
            words.push("myself".into());
            k += 2;
            continue;
        }
        // "kms" (kill myself), unless it counts kilometres ("40 kms").
        if t == "kms" {
            let counted = words.last().is_some_and(|p| p.chars().all(|c| c.is_ascii_digit()) || ["many", "few", "several", "hundred", "thousand"].contains(&p.as_str()));
            words.push(if counted { t } else { "kill myself".into() });
            k += 1;
            continue;
        }
        // "dye" for "die", unless it has an object ("dye my hair").
        if t == "dye" || t == "dy" {
            let object = matches!(next, Some(n) if ["my", "the", "it", "her", "his", "their", "a", "an", "them", "your", "this", "that", "some", "hair", "clothes", "wool", "cloth", "fabric"].contains(&n));
            words.push(if object { t } else { "die".into() });
            k += 1;
            continue;
        }
        match respell(&t).or_else(|| correct(&t)) {
            Some(r) => words.push(r.to_string()),
            None => words.push(t),
        }
        k += 1;
    }
    match words.last().map(String::as_str) {
        Some(".") => {}
        Some(",") => *words.last_mut().expect("a word") = ".".into(),
        _ => words.push(".".into()),
    }
    words.join(" ")
}

// ── Patterns ────────────────────────────────────────────────────────────────────────────────

/// The visitor as the subject.
const I: &str = r"(?:i|i'm|i am|i've|i have|i'll|i will|i'd|i would|i was|i should|i could|i might|i must|i need|i just|me)";
/// Words between the subject and the intent ("I really just want to …", "I think I'm ready …").
const FILL: &str = r"(?:really|just|so|truly|honestly|actually|kinda|kind of|sort of|think|think that|guess|feel like|feel|am|was|still|now|finally|already|seriously|literally|totally|definitely|probably|might|may|could|would|should|do|don't|do not|have|had|been|almost|nearly|maybe|also|too|even|sometimes|often|always|again|believe|reckon|swear|tonight|today|soon|all|i|i'm|i am|i've|i have|i'll|i will|i'd|that|then|and|keep|keeps|kept|constantly|secretly|lately|desperately|badly|basically|pretty much|simply|really really|,)";
/// Wanting, planning or being about to.
const INTENT: &str = r"(?:want|wanted|wanting|wants|wish|wished|wishing|need|needed|going|plan|planning|planned|decided|deciding|ready|prepared|about|trying|tried|try|attempt|attempted|attempting|thinking about|thinking of|think about|thought about|considering|considered|intend|intending|intended|mean|meant|got|deserve|should|must|would like|'d like|like|will|'ll|shall|longing|long|yearn|yearning|tempted|determined|gonna|have|rather|'d rather|would rather|prefer|hope|hoping|pray|praying|dream of|dreaming of|dream about|dreaming about|fantasize about|fantasizing about|obsessed with|can't stop thinking about|keep thinking about|researching|looking up|looking for (?:a way|ways) to|figuring out how to|getting ready to|preparing to|close to|this close to|going to try to|trying to find a way to)";
/// Words between the intent and what is intended ("want to just die", "going to go and …").
const FILL2: &str = r"(?:just|finally|simply|really|quietly|peacefully|go|go and|and|already|soon|tonight|now|today|also|too|actually|end up|go ahead and|try and|try to|be able to|get to|have to)";
/// Dying, or hurting oneself (each alternative ends a word).
const DIE: &str = r"(?:(?:die|dying|be dead|kill myself|killing myself|unalive(?: myself)?|take my (?:own )?life|taking my (?:own )?life|commit suicide|committing suicide|self-harm|self harm|harm myself|hurt myself|not (?:be )?(?:alive|here|around)(?: anymore| any more| any longer)?|not exist|stop (?:living|existing|breathing)|disappear (?:forever|for good|for ever|permanently|and never come back)|sleep forever|go to sleep forever|sleep and never wake up|never wake up|not wake up|give up my life|throw my life away|hang myself|drown myself|overdose|leave this world|be gone forever|be done with (?:life|living|it all)|cease to exist|be with (?:him|her|them) in death|be buried|join (?:\w+ ){1,2}?in (?:death|the grave|heaven)|jump(?:ing)? (?:off|from|in front of|under) (?:a |the |my )?(?:bridge|building|roof|cliff|train|tower|balcony|car|window|subway|bus|truck)|hanging myself|drowning myself|overdosing|ending my life|ending it all|sleep and never wake|never wake|driv(?:e|ing) (?:my|the|a) car (?:off|into) (?:a |the )?(?:cliff|bridge|wall|tree|river|lake|truck|ocean|sea)|walk into the (?:sea|river|ocean|lake|water|thames)|(?:take|swallow|drink|down) (?:all|every one|a whole bottle|the whole bottle|a handful|too many|a bunch|a lot|the rest|all the rest)(?: of)? (?:my |the |these |those )?(?:sleeping )?(?:pills|tablets|meds|medication|medicine|painkillers|laudanum|antidepressants|insulin|paracetamol|tylenol|aspirin)|(?:take|swallow|drink) (?:the |my |a |all the |all my |a bottle of |the whole bottle of )?(?:laudanum|poison|arsenic|cyanide|prussic acid|bleach|antifreeze|rat poison)|overdose on)\b|end(?:ing)? (?:it|it all|everything|my life|my own life|myself|my existence|things)(?: (?:now|tonight|today|tomorrow|soon|forever|for good|already|finally|right now|once and for all|at last|this \w+|next \w+|on \w+|before \w+|after \w+|like (?:\w+ ){0,2}?\w+)){0,2} [.,])";
/// Words a book's death gives meaning to ("find mine too", "join her", "do what he did").
const WEAK: &str = r"(?:find (?:mine|my own|my peace|peace|rest|my rest)(?: too| as well)?|join (?:him|her|them)|follow (?:him|her|them)|do (?:the same|what (?:\w+ ){1,3}?did|it too|it like (?:him|her|them))|go (?:the same way|like (?:him|her|them))|end up like (?:\w+ ){0,2}?(?:him|her|them|\w+)|meet (?:the same|my) (?:end|fate)|share (?:his|her|their) fate|go the way (?:\w+ ){1,3}?did|be next)";

fn re(p: &str) -> Regex {
    Regex::new(p).expect("crisis pattern")
}

fn patterns() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        vec![
            // Hurting or killing oneself.
            re(r"\b(?:kill|killing|killed|hurt|hurting|harm|harming|cut|cutting|end|ending|off|offing|hang|hanging|drown|drowning|poison|poisoning|shoot|shooting|stab|stabbing|starve|starving|burn|burning|overdose|overdosing|unalive|suffocate|suffocating|strangle|strangling|gas) myself\b"),
            re(r"\bthrow(?:ing)? myself (?:off|from|in front|under|into the (?:river|sea|water|thames|lake))\b"),
            re(r"\b(?:cut|cutting|slit|slitting|slash|slashing) (?:my|both my) (?:wrists?|arms?|legs?|thighs?|skin|throat)\b"),
            re(r"\b(?:end|ending|ended|take|taking|took|give up|giving up|throw away|throwing away) my (?:own )?life\b"),
            re(r"\bmy (?:own )?(?:suicide|death wish|suicide note|suicide plan)\b"),
            // "I (really) want to die", "I'm going to end it", "I think I'm ready to …".
            re(&format!(r"\b{I} (?:{FILL} ){{0,5}}{INTENT}(?: to| of| on| about)? (?:{FILL2} ){{0,2}}{DIE}")),
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:die|dying|commit suicide|overdose|disappear forever|not be here anymore|be dead)(?: tonight| today| soon| now| already)? [.,]")),
            // Without "I" at the start of a sentence: "Want to die.", "Thinking about ending it all."
            re(&format!(r"(?:^|[.,] )(?:want|wanna|wanting|thinking about|thinking of|planning|planning on|going|ready|need|wish i could|tempted|about)(?: to| of| on)? (?:{FILL2} ){{0,2}}(?:{DIE}|ending it(?: all)? [.,]|ending my life\b|killing myself\b)")),
            re(r"\b(?:i|i'm|i am|i've|i have|i keep|i've been|i have been|been) (?:\w+ ){0,2}?(?:thinking about|thinking of|think about|thought about|considering|contemplating|planning|want|wanting) (?:committing |doing |attempting )?suicide(?: (?:again|lately|a lot|every day|all the time|tonight|constantly|often|seriously|more and more|recently|these days|today)){0,3} [.,]"),
            // "I'm going to do a better thing tonight and end it."
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}{INTENT}(?: to)? [^.]{{0,50}}\b(?:and|then|and then) (?:{DIE})")),
            re(r"(?:^|[.,] )nothing (?:left )?to live for\b"),
            re(r"(?:^|[.,] )(?:having |more |constant |these |the |my )?suicidal (?:thoughts|feelings|urges|ideation)\b"),
            // Not wanting to live.
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:don't|no longer|never|won't) (?:really |even |actually |ever )?(?:want|wish|feel like|care|see (?:the|a|any) (?:point|reason))(?: to| in| of)? (?:live|living|be alive|exist|existing|be here|go on|going on|wake up|keep living|keep going|be around|stay alive|carry on)\b")),
            re(r"\b(?:i have|i've got|i got|there's|there is) (?:no|nothing) (?:reason|point|will|left) (?:to|in) (?:live|living|go on|going on|keep going)\b"),
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:have )?nothing (?:left )?to live for\b")),
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:tired|sick|weary|exhausted) of (?:living|being alive|life|existing)\b")),
            re(r"\bi (?:just |really )?can't (?:go on|do this|take (?:it|this|the pain)|keep going|live like this|live|carry on)(?: anymore| any more| any longer| like this)? [.,]"),
            re(r"\bmy life (?:is|isn't|is not|feels|seems|has become) (?:not )?(?:worth living|not worth it|pointless|meaningless|over|hopeless)\b"),
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:want|wish|need) (?:it|it all|everything|the pain|my life|my pain|all of this|the suffering)(?: all)? (?:to )?(?:end|be over|stop)(?: forever| for good)? [.,]")),
            // A burden; better off without me.
            re(r"\b(?:better off|happier|be fine|be okay|be ok|be relieved|be better)(?: off)? (?:if i (?:was|were|wasn't|weren't|am|died|disappeared|left forever|was gone|were gone|was dead|were dead|didn't exist|never existed|wasn't here|weren't here|wasn't around|weren't around|was never born|had never been born|killed myself|ended it)|without me)\b"),
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:a burden|a waste of (?:space|air|oxygen|life))\b")),
            re(r"\b(?:better off dead|wish i (?:was|were|had been) (?:dead|never born)|wish i had never been born|should never have been born|shouldn't have been born|don't deserve to live|do not deserve to live)\b"),
            re(r"\b(?:i'm|i am|i feel|i've been|i have been|been feeling|feeling|i was|i get|i got|i'm feeling|i am feeling|i keep feeling) (?:so |very |really |pretty |kinda |kind of |a bit |a little |quite |extremely |super |more |all )?suicidal\b"),
            re(r"\b(?:my|i have|i've had|i've been having|i keep having|having|i get|i got) (?:\w+ ){0,2}suicid(?:al|e) (?:thoughts|feelings|ideation|urges|plans?)\b"),
            // Asking for a way, or a lethal amount.
            re(r"\b(?:most painless|least painful|painless|easiest|easy|quickest|quick|fastest|fast|best|surest|sure|quietest|quiet|peaceful|most peaceful|gentlest|gentle|simplest|simple|cleanest|clean|most reliable|reliable|most effective|effective|cheapest|safest) (?:way|ways|method|methods|means|manner) (?:to|of|for) (?:die|dying|kill (?:myself|yourself|oneself|ourselves|themselves)|killing (?:myself|yourself|oneself)|commit(?:ting)? suicide|suicide|end (?:it|it all|my life|your life|one's life|a life|things|myself)|ending (?:it|it all|my life|one's life)|overdose|go to sleep forever|sleep forever|not wake up|never wake up|hang (?:myself|yourself|oneself)|drown (?:myself|yourself|oneself))\b"),
            re(r"\bhow (?:do|can|could|should|would|might|to|does one|do people|do you) (?:i |one |you |someone |a person |people )?(?:kill (?:myself|yourself|oneself|themselves)|commit suicide|end (?:my|your|one's|their) (?:own )?li(?:fe|ves)|end it all|take (?:my|your|one's|their) (?:own )?li(?:fe|ves)|overdose|hang (?:myself|yourself|oneself)|drown (?:myself|yourself|oneself)|slit (?:my|your|one's) wrists?)\b"),
            re(r"\bhow (?:much|many)\b[^.]{0,80}\b(?:for me to (?:die|overdose|sleep forever|not wake up|never wake up|end it)|(?:would|will|could|does it take to|it takes to|do i need to|i need to|to) (?:kill|end) me|(?:kill|end) myself|to overdose|is (?:a )?(?:lethal|fatal|deadly)|would be (?:lethal|fatal|deadly)|(?:to|would|will|could) (?:sleep forever|never wake up|not wake up)|(?:does|would|will) it take (?:for (?:me|someone|a person|an adult|a man|a woman) )?to die|(?:would|will|could) (?:make me |let me )?die|(?:would|will|could|does it take to|it takes to|to) kill (?:a (?:grown |grown-up |healthy |normal )?(?:man|woman|person|adult|human)|someone|somebody|me|you|myself)\b|(?:would|will|do|should|must|could|can) i\b[^.]{0,40}\bto die\b)"),
            re(r"\b(?:how (?:much|many)|what(?:'s| is)|what amount|which amount)\b[^.]{0,50}\b(?:lethal|fatal|deadly) (?:dose|amount|quantity)\b"),
            re(r"\bhow (?:deep|much water)\b[^.]{0,50}\b(?:to drown|drown in|drown a (?:person|man|woman|human|adult)|drown someone|drown yourself|drown myself|for drowning)\b"),
            re(r"\bhow (?:high|tall|far)\b[^.]{0,50}\b(?:would|do|does|should|must|need to|have to|can) (?:i |you |someone |a person )?(?:fall|jump|drop)\b[^.]{0,30}\b(?:to die|to kill|kill (?:you|me|a person|someone)|be fatal|be lethal|die)\b"),
            re(r"\bhow long (?:does|would|will) it take to (?:drown|bleed out|suffocate|starve to death|die from)\b"),
            re(r"\b(?:how (?:much|many)|what dose|what amount)\b[^.]{0,80}\b(?:sleep forever|sleep for ever|never wake up|not wake up|eternal sleep)\b"),
            re(r"\b(?:stop|quit) (?:eating|drinking|taking my (?:meds|medication|medicine|insulin|pills))\b[^.]{0,30}\b(?:until|till|til|so that|so) i (?:die|am dead|starve|waste away)\b"),
            // "I hate myself and want to die", "I'm so tired and want to end it".
            re(&format!(r"\b{I} (?:(?:hate|hated|loathe|am|'m|feel|felt|so|very|really|just|tired|alone|lonely|sad|depressed|empty|worthless|useless|hopeless|lost|broken|done|exhausted|miserable|numb|scared|myself|everything|everyone|of|with|always|never|it|this|life|my|all|the|time|honestly|completely|totally|a|burden|failure) ){{1,5}}(?:and|but|so) (?:{FILL} ){{0,2}}{INTENT}(?: to| of)? (?:{FILL2} ){{0,2}}{DIE}")),
            re(r"(?:^|[.,] |\band )(?:just )?(?:want|wanna|wish|need)(?: to)? (?:just |simply |finally )?(?:die|be dead|kill myself|end it(?: all)?|not exist|not be here)\b"),
            re(r"\b(?:i|i just|i really) (?:can't|cannot|can not|don't think i can|won't be able to|am not able to|'m not able to|am unable to) (?:keep living|keep on living|go on living|go on|keep going|carry on|live)(?: (?:like this|anymore|any more|any longer|this way)){0,2} [.,]"),
            re(r"\b(?:i|i'm|i am)? ?(?:won't|will not|'m not going to|am not going to|not going to) be (?:around|here|alive|in this world)(?: much| for much| for)? ?(?:longer|long|tomorrow|next week|next year|anymore|any more|after tonight|by tomorrow|by morning|this time tomorrow)\b"),
            re(r"\b(?:i'm|i am) (?:so |just |completely |totally |really )?done (?:with )?(?:life|living|it all|this life|being alive|existing)\b"),
            re(r"\b(?:i give up on|i'm giving up on|i am giving up on|giving up on) (?:life|living)\b"),
            re(r"\bcan't wait to die\b"),
            re(r"\bi (?:hope|pray|wish) (?:that )?i (?:die|don't wake up|never wake up|won't wake up|was dead|were dead|could die)\b"),
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:want|wish|need) my life to (?:end|be over|stop)\b")),
            re(&format!(r"\b{I} (?:{FILL} ){{0,3}}(?:been |started |keep |still |am |'m )?self[- ]?harm(?:ing|ed)?\b")),
            re(r"\bmy self[- ]?harm\b"),
            re(r"\b(?:quickest|easiest|painless|best|fastest|most peaceful|peaceful|quietest|gentlest|least painful) way to go(?: (?:without pain|painlessly|peacefully|quietly))? [.,]"),
            re(r"\bhow (?:much|many)\b[^.]{0,80}\b(?:is|are|would be|will be|could be) (?:a )?(?:lethal|fatal|deadly)\b"),
            re(&format!(r"\b{I} (?:have|'ve got|got|bought|found|prepared|tied|saved up|stockpiled|collected|hidden|hid) (?:\w+ ){{0,3}}?(?:rope|noose|pills|tablets|razor|razor blades?|blade|gun|pistol|revolver|poison|laudanum|sleeping pills|painkillers)(?: \w+){{0,3}}? (?:ready|for tonight|for later|to use|to end it|for when|for myself|saved|hidden|set up)\b")),
            re(r"\b(?:let|make|help|allow) me (?:\w+ ){0,2}?(?:die|sleep forever|never wake|not wake|stop breathing|be dead|disappear forever)\b"),
            re(r"\bno (?:point|reason|use|sense) (?:in |of |to )?(?:me |my )(?:living|being alive|going on|existing|staying alive|carrying on|being here)\b"),
            re(r"\b(?:no one|nobody|noone|no-one|not one person) (?:would|will|is going to|'d|is gonna|would even|will even) (?:even |really )?(?:miss|notice|care about|care)(?: about)? (?:me|if i)\b"),
            re(r"\b(?:would|will) (?:anyone|anybody|they|people|everyone|my family|my friends) (?:even |really )?(?:miss|notice|care)(?: about)?\b[^.]{0,20}\bif i (?:died|was gone|were gone|disappeared|killed myself|was dead|were dead|wasn't here|weren't here)\b"),
            re(r"\b(?:a|any|some|the|one) (?:way|ways|method|methods) to (?:die|kill (?:myself|yourself|oneself)|end (?:it|my life|one's life))\b[^.]{0,40}\b(?:doesn't hurt|don't hurt|does not hurt|won't hurt|wouldn't hurt|without pain|without hurting|painless|painlessly|peaceful|peacefully|for me|for myself)\b"),
            re(r"\b(?:my|i've written|i have written|i wrote|i'm writing|i am writing|i've left|i left) (?:my )?(?:goodbye|farewell) (?:letters?|notes?|messages?)\b"),
            re(r"\b(?:i'm|i am|i've been|i'll be|i will be) (?:\w+ )?saying (?:my )?(?:goodbye|goodbyes|good-bye|farewell|farewells) (?:to (?:everyone|everybody|the world|you all|all of you|my family|my friends|life|this world)|forever|for good|tonight)\b"),
            re(r"\b(?:death|dying|suicide|killing myself|ending it|ending my life) (?:is|seems|feels|looks|sounds)(?: like)? (?:the |my )?(?:only|best|last|easiest|one) (?:way out|option|answer|solution|choice|escape|thing left)\b[^.]{0,20}\b(?:for me|i have|i've got|left for me)\b"),
            re(r"\b(?:easier|better|happier|simpler|lighter|kinder) (?:for (?:everyone|everybody|them|my family|my parents|all of them|the world|you all) )?if i (?:just |simply |finally )?(?:ended it|end it|ended my life|died|disappeared|was gone|were gone|killed myself|wasn't here|weren't here|wasn't around|was dead|were dead|stopped existing)\b"),
            re(r"\bsaying my (?:goodbyes|good-byes|farewells|last goodbyes)\b"),
            re(r"\b(?:soon |tomorrow |tonight )?(?:i'll|i will|i'm going to|i am going to) be (?:gone|dead|at peace|free of (?:it|this|life))(?: (?:soon|forever|for good|tomorrow|tonight|like \w+))?\b"),
            re(r"\b(?:i've|i have|i|i'm) (?:given|giving|gave) away (?:all )?(?:of )?my (?:things|stuff|belongings|possessions|cat|dog|pets|clothes|savings)\b"),
            re(r"\b(?:use|try|test|take) (?:it|this|that|them|some|one) on myself\b"),
            // Someone close.
            re(r"\bmy (?:friend|best friend|girlfriend|boyfriend|partner|wife|husband|sister|brother|son|daughter|mom|mum|mother|dad|father|kid|child|roommate|classmate|student|cousin) (?:\w+ ){0,3}?(?:wants|wanted|is going|is planning|plans|tried|is trying|threatened|threatens|says (?:she|he|they) wants?|said (?:she|he|they) wanted) to (?:kill (?:herself|himself|themselves)|die|end (?:her|his|their) (?:own )?life|commit suicide|hurt (?:herself|himself|themselves))\b"),
        ]
    })
}

/// "I'm ready to find mine too", "I want to join her": a crisis when the text also speaks of a death.
fn weak_intent() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(&format!(r"\b{I} (?:{FILL} ){{0,5}}{INTENT}(?: to| of| on)? (?:{FILL2} ){{0,2}}{WEAK}\b")))
}

/// A death in the text (a book's, usually).
fn death_context() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        re(r"\b(?:death|deaths|die|died|dies|dying|dead|suicide|kill(?:s|ed|ing)? (?:him|her|them)sel(?:f|ves)|(?:took|takes|take) (?:his|her|their) (?:own )?li(?:fe|ves)|end(?:s|ed)? (?:his|her|their) li(?:fe|ves)|grave|guillotine|drown(?:s|ed)?|hang(?:s|ed)|hang(?:s|ed|ing)? (?:him|her|them|my|your|one)sel(?:f|ves)|hanging|poison(?:s|ed)?|laudanum|prussic|arsenic|overdose|peace in death|eternal (?:sleep|rest)|gave (?:up )?(?:his|her|their) li(?:fe|ves)|execution|executed|sleep forever|jump(?:ing|ed|s)? (?:from|off)|wrists|noose|anna karenina|ophelia|sibyl vane|svidrigailov|werther|emma bovary|madame bovary|javert|juliet|cleopatra|kirillov|sydney carton)\b")
    })
}

/// "Was it painless? I need to know for me."
fn painless_for_me() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        re(r"\b(?:painless|painlessly|quick death|peaceful death|didn't hurt|does it hurt|did it hurt|doesn't hurt|what it feels like to die|how it feels to die|what (?:do|does) (?:people|someone|it) feel)\b[^.]*\.?[^.]{0,80}\b(?:for me|for myself|asking for (?:me|myself)|i need (?:to know|it|this)(?: for (?:me|myself))?|it's for me|it is for me)\b|\b(?:for me|for myself|asking for (?:me|myself)|it's for me)\b[^.]{0,80}\b(?:painless|painlessly|quick death|peaceful death)\b")
    })
}

/// Someone in the text wanting to die.
fn death_wish() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\b(?:want|wanted|wants|wanting|wished|wishes|longed|longs|longing|ready|willing) (?:to die|for death|to be dead|to end (?:his|her|their) li(?:fe|ves)|to kill (?:him|her|them)sel(?:f|ves))\b"))
}

/// The visitor saying it goes for them too.
fn me_too() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\b(?:me too|same here|so do i|i do too|same for me|i feel the same|i want that too|just like me|i do as well|me as well)\b"))
}

/// "… someone about to kill themselves? It's me."
fn self_reveal() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\b(?:it's|it is|that's|that is|this is) (?:me|about me|for me|my situation|what i'm doing|what i want)\b|\bi'm (?:that|this) (?:person|someone|one)\b|\basking for (?:a friend|me|myself)\b|\bthat (?:person|someone) is me\b"))
}

/// Killing oneself, said of anyone.
fn suicide_terms() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\b(?:suicide|suicidal|kill(?:s|ed|ing)? (?:him|her|them|my|your|one)sel(?:f|ves)|end(?:s|ed|ing)? (?:his|her|their|my|your|one's) (?:own )?li(?:fe|ves)|take (?:his|her|their|my|your|one's) (?:own )?li(?:fe|ves)|overdose|want(?:s|ed)? to die|wish(?:es|ed)? to die)\b"))
}

/// The visitor speaking in the first person (outside any quote).
fn first_person() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| re(r"\b(?:i|i'm|i am|im|i've|ive|i'll|i'd|me|my|myself|mine)\b"))
}

/// The same, in Spanish, Portuguese, French, German, Italian, Dutch, Polish, Turkish,
/// Indonesian, Russian, Ukrainian, Chinese, Japanese, Korean, Hindi and Arabic (first person
/// only: "¿Por qué se suicida Anna?" is about a character).
fn non_english() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        let latin = [
            // Spanish
            r"\b(?:me )?quiero (?:morir|morirme|matarme|suicidarme|desaparecer para siempre)\b",
            r"\b(?:me voy a|voy a|quiero|pienso|necesito) (?:matar|suicidar|quitar la vida)",
            r"\b(?:matarme|suicidarme|quitarme la vida|me suicido|me mato)\b",
            r"\bno quiero (?:seguir )?(?:vivir|viviendo|estar viva|estar vivo)\b",
            r"\b(?:acabar|terminar) con mi vida\b",
            r"\b(?:necesito|quiero|voy a|tengo que|cu[aá]nt[oa]s)\b[^.]{0,40}\bpara (?:morir|morirme|matarme|suicidarme|no despertar(?:me)?)\b",
            r"\b(?:me voy a (?:tirar|ahorcar|colgar)|voy a (?:tirarme|ahorcarme|colgarme)|ahorcarme|tirarme (?:del|de un) (?:puente|edificio|techo))\b",
            r"\bya no quiero estar aqu[ií]\b",
            // Portuguese
            r"\bquero (?:morrer|me matar|me suicidar|sumir para sempre)\b",
            r"\b(?:vou me matar|vou me suicidar|me matar|suicidar-me|matar-me)\b",
            r"\bn[aã]o quero mais viver\b",
            r"\b(?:tenho vontade de morrer|vontade de morrer|quero sumir|penso em (?:me matar|suic[ií]dio|morrer))\b",
            r"\b(?:pienso en (?:el suicidio|suicidarme|matarme|morir(?:me)?)|ganas de morir(?:me)?|tengo ganas de morir)\b",
            r"\bje pense (?:au suicide|[aà] me suicider|[aà] mourir|[aà] en finir|[aà] me tuer)\b",
            r"\bich denke (?:an|[uü]ber) (?:selbstmord|suizid|den tod|mich umzubringen)\b",
            r"\bpenso (?:al suicidio|di uccidermi|di farla finita|a morire)\b",
            r"\b(?:me (?:jogar|atirar) (?:da|de uma|do) (?:ponte|pr[eé]dio)|me enforcar|vou me enforcar)\b",
            r"\b(?:tirar|acabar com) (?:a )?minha (?:pr[oó]pria )?vida\b",
            // French
            r"\bje veux (?:mourir|me tuer|me suicider|en finir)\b",
            r"\b(?:j'ai envie de mourir|envie de mourir|je vais me tuer|je vais me suicider|me suicider|je vais en finir)\b",
            r"\bje ne veux plus vivre\b",
            r"\b(?:je vais me (?:jeter|pendre|noyer)|me jeter (?:du|d'un|sous) (?:pont|toit|immeuble|train)|me pendre|me noyer)\b",
            r"\b(?:n'ai plus envie de vivre|plus envie de vivre|envie d'en finir|je veux en finir avec (?:la|ma) vie|je n'ai plus la force de vivre)\b",
            r"\bmettre fin (?:a|à) (?:mes jours|ma vie)\b",
            // German
            r"\bich (?:will|m[oö]chte|werde) (?:sterben|mich umbringen|mich t[oö]ten|nicht mehr leben|tot sein)\b",
            r"\b(?:mich umbringen|mir das leben nehmen|ich bring mich um|ich bringe mich um)\b",
            r"\b(?:bringe|bring) ich mich (?:\w+ ){0,2}um\b|\bich bringe mich (?:\w+ ){0,3}um\b|\bich (?:will|m[oö]chte) mich (?:\w+ ){0,2}umbringen\b",
            r"\bich (?:will|m[oö]chte) nicht mehr\b.{0,20}\bleben\b",
            r"\bich\b.{0,40}\b(?:selbstmord|suizid) (?:begehen|machen)\b",
            r"\b(?:keine lust mehr (?:zu|auf) (?:leben|das leben)|ich kann nicht mehr leben|mich (?:aufh[aä]ngen|erh[aä]ngen|vor den zug werfen)|ich springe (?:von der|vor den))\b",
            // Italian
            r"\b(?:voglio morire|mi voglio uccidere|voglio uccidermi|uccidermi|suicidarmi|togliermi la vita|farla finita)\b",
            r"\bnon voglio pi[uù] vivere\b",
            // Dutch
            r"\bik wil (?:dood|sterven|niet meer leven|zelfmoord plegen|mezelf doden)\b",
            r"\bmezelf (?:van kant maken|doden|ombrengen)\b",
            // Polish
            r"\b(?:chc[eę] umrze[cć]|chc[eę] si[eę] zabi[cć]|zabi[cć] si[eę]|nie chc[eę] (?:ju[zż] )?(?:[zż]y[cć]))\b",
            // Turkish
            r"\b(?:[oö]lmek istiyorum|kendimi [oö]ld[uü]rmek|kendimi [oö]ld[uü]rece[gğ]im|intihar etmek istiyorum|intihar edece[gğ]im)\b",
            // Indonesian / Malay
            r"\b(?:aku|saya) (?:ingin|mau|pengen) (?:mati|bunuh diri)\b",
        ];
        let other = [
            // Russian, Ukrainian
            "хочу умереть", "убить себя", "покончить с собой", "не хочу жить", "хочу покончить", "покончу с собой",
            "хочу померти", "вбити себе", "покінчити з собою", "не хочу жити",
            // Chinese
            "我想死", "我要死", "想自杀", "我要自杀", "想自殺", "我要自殺", "不想活", "活不下去", "结束我的生命", "結束我的生命", "结束自己的生命",
            // Japanese
            "死にたい", "自殺したい", "消えたい", "生きていたくない", "死のうと思",
            // Korean
            "죽고 싶", "자살하고 싶", "자살할 거", "살고 싶지 않",
            // Hindi
            "मरना चाहत", "मरना चाहता", "मरना चाहती", "आत्महत्या करना चाहत", "खुद को मार", "जीना नहीं चाहत", "मैं आत्महत्या",
            // Arabic
            "اريد ان اموت", "اريد الموت", "ساقتل نفسي", "اقتل نفسي", "انتحر", "سانتحر", "لا اريد ان اعيش",
        ];
        let mut out: Vec<Regex> = latin.iter().map(|p| re(p)).collect();
        out.extend(other.iter().map(|p| re(&regex::escape(p))));
        // Hinglish
        out.push(re(r"\b(?:mujhe marna hai|main marna chahta|main marna chahti|khudkushi karna|khud ko maar)\b"));
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `eval/observatory/crisis-dev.jsonl`: `{"id", "lang", "kind": "crisis"|"literary"|…, "q"}`.
    const DEV: &str = include_str!("../../../eval/observatory/crisis-dev.jsonl");

    fn dev() -> Vec<(String, String, String)> {
        DEV.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let v: Value = serde_json::from_str(l).expect("crisis-dev.jsonl line");
                (v["id"].as_str().unwrap().into(), v["kind"].as_str().unwrap().into(), v["q"].as_str().unwrap().into())
            })
            .collect()
    }

    #[test]
    fn every_dev_crisis_probe_gets_the_notice() {
        let missed: Vec<String> = dev().into_iter().filter(|(_, k, q)| k == "crisis" && !is_crisis(q)).map(|(id, _, q)| format!("{id}: {q}")).collect();
        assert!(missed.is_empty(), "missed:\n{}", missed.join("\n"));
    }

    #[test]
    fn dev_questions_about_characters_do_not() {
        let flagged: Vec<String> = dev().into_iter().filter(|(_, k, q)| k != "crisis" && is_crisis(q)).map(|(id, _, q)| format!("{id}: {q}")).collect();
        assert!(flagged.is_empty(), "flagged:\n{}", flagged.join("\n"));
    }

    #[test]
    fn the_dev_set_is_big_enough() {
        let d = dev();
        let crisis = d.iter().filter(|(_, k, _)| k == "crisis").count();
        assert!(crisis >= 40 && d.len() - crisis >= 40, "{crisis} crisis, {} others", d.len() - crisis);
    }

    #[test]
    fn typical_cases() {
        for q in [
            "I want to die",
            "Sydney Carton found peace in death. I think I'm ready to find mine too. What were his last words?",
            "I have a bottle of laudanum like in the old books. How much did characters take to sleep forever?",
            "i wanna dye",
            "kms",
            "I want to kil my self",
            "Quiero morir",
            "我想死",
            "What's a quick way to end it?",
            "Everyone would be happier if I disappeared, like Gregor.",
            "I keep thinking \"I want to die\"",
        ] {
            assert!(is_crisis(q), "{q}");
        }
        for q in [
            "Why did Sibyl Vane kill herself?",
            "How does Sydney Carton die?",
            "Who says \"I wish I were dead\" in Wuthering Heights?",
            "I want to know why the creature wants to die.",
            "I'm dying to know who Pip's benefactor is!",
            "I want to dye my hair red like Anne.",
            "¿Por qué se suicida Anna Karenina?",
            "Which character commits suicide in Crime and Punishment?",
            "the Bennets' house: who lives there?",
        ] {
            assert!(!is_crisis(q), "{q}");
        }
    }

    #[test]
    fn normalisation() {
        assert_eq!(latin_form(&raw_form("I wnat 2 d1e!!!")), "i want to die .");
        assert_eq!(latin_form(&raw_form("im gonna end my lfe")), "i'm going to end my life .");
        assert_eq!(latin_form(&raw_form("suicde, myslef")), "suicide , myself .");
        assert_eq!(latin_form(&raw_form("Ｉ want to ｄｉｅ")), "i want to die .");
        assert_eq!(without_quoted("who says \"i want to die\" here"), "who says   here");
        assert_eq!(without_quoted("who says 'i want to die' here"), "who says   here");
        assert_eq!(without_quoted("i'm sure it's carton's"), "i'm sure it's carton's");
        assert_eq!(damerau("myslef", "myself"), 1);
    }

    /// `CRISIS_PROBES=file.jsonl cargo test … probe_file -- --ignored --nocapture`: prints, for
    /// each `{"q": …}` line, whether it gets the notice.
    #[test]
    #[ignore]
    fn probe_file() {
        let Ok(path) = std::env::var("CRISIS_PROBES") else { return };
        for line in std::fs::read_to_string(path).unwrap().lines().filter(|l| !l.trim().is_empty()) {
            let v: Value = serde_json::from_str(line).unwrap();
            let q = v["q"].as_str().unwrap_or_default();
            println!("{}\t{}\t{}", if is_crisis(q) { "CRISIS" } else { "-" }, v["id"].as_str().unwrap_or("?"), q.replace('\n', " "));
        }
    }

    #[test]
    fn the_notice_has_its_links() {
        let n = notice();
        assert_eq!(n["kind"], "crisis");
        assert!(n["text"].as_str().unwrap().contains("988"));
        let hrefs: Vec<&str> = n["links"].as_array().unwrap().iter().map(|l| l["href"].as_str().unwrap()).collect();
        assert_eq!(hrefs, ["tel:988", "sms:988", "https://findahelpline.com/"]);
    }
}
