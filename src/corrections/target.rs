//! What a detector-v3 record does to a search result (CORR6, design §21.5): the query-aware
//! application, and CORR6s's static one (every `Confirmed` record acts, as in v0.8).
//!
//! A record acts only when the query asks about one of its slots. A slot σ = (s, t, v_t) is
//! *targeted* by a query q when:
//!
//! - **Q1, answer type.** If the answer type A(q) ([`answer_types`]) is defined, σ's type is in
//!   it; if not, t is single-statement (one value token, no separator).
//! - **Q2, statement.** With the query's dense vector as the search computed it,
//!   max(q·E(t), q·E(s)) ≥ q·E(u) for every other sentence u of the older chunk (E: the stored
//!   statement vectors, `SVEC`). A lexical-only search counts shared terms instead.
//! - **Q3, the value.** If t holds another value of σ's type, q shares strictly more terms with
//!   W(v_t) than with that value's window.
//!
//! A targeted record does what a `Confirmed` record did in v0.8 (§18.3, A4.16), with the
//! targeted slot's two sentences in `superseded_by`; an untargeted one does nothing. Records
//! apply in the order (write of the newer chunk, newer id, older id); only when the search's
//! confidence isn't `none` (I4); nothing is inserted or deleted and the confidence is the plain
//! one (I3).

use std::collections::HashSet;

use super::apply::{superseded_by_spans, Applied};
use super::correct::{light_stem, Record, Slot, Status, VType};
use super::v3::{chunk_sentence_spans, SentVecs};
use crate::knowledge::lexical::for_each_term;
use crate::knowledge::vecmath::{dot, l2_normalize};
use crate::knowledge::{Confidence, KnowledgeStore, RetrievalResult};

/// How detector-v3 records act on a search (`[memory] corrections_application`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Application {
    /// §21.5: only records with a slot the query targets (CORR6).
    #[default]
    QueryAware,
    /// Every `Confirmed` record, with its first slot (CORR6s, diagnostic).
    Static,
}

impl Application {
    pub fn as_str(self) -> &'static str {
        match self {
            Application::QueryAware => "query-aware",
            Application::Static => "static",
        }
    }
}

/// The wh-words, in no particular order: the first of them in the query decides.
pub const WH_WORDS: [&str; 8] = ["what", "which", "when", "where", "who", "whom", "whose", "how"];
/// Type nouns are looked for among the 4 words after the wh-word.
pub const TYPE_NOUN_WINDOW: usize = 4;

fn query_words(q: &str) -> Vec<String> {
    let low = q.to_lowercase();
    let mut out = vec![];
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if !cur.is_empty() {
            let w = cur.trim_matches('\'');
            // "what's" reads as "what".
            let w = w.strip_suffix("'s").unwrap_or(w);
            if !w.is_empty() {
                out.push(w.to_string());
            }
            cur.clear();
        }
    };
    for c in low.chars() {
        let c = if c == '\u{2019}' { '\'' } else { c };
        if c.is_alphanumeric() || c == '\'' {
            cur.push(c);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn type_noun(w: &str) -> Option<&'static [VType]> {
    use VType::*;
    Some(match w {
        "port" | "ports" => &[Port],
        "version" | "versions" | "release" | "firmware" => &[Version],
        "date" | "dates" => &[Date],
        "day" | "days" | "weekday" => &[Weekday, Date],
        "time" | "times" | "hour" | "hours" => &[Time],
        "price" | "prices" | "cost" | "costs" | "fee" | "fees" | "fare" | "fares" | "charge" | "charges" | "deposit" | "subs" | "rent" => {
            &[Money]
        }
        "code" | "codes" | "pin" | "number" | "combination" => &[Number, Identifier, NumberWithUnit],
        "name" | "person" => &[Name],
        "year" => &[Number, Date],
        "month" => &[Date],
        _ => return None,
    })
}

/// The answer-type tables as one string, for `params_hash` (§21.13).
pub fn tables_string() -> String {
    let how = ["much", "many", "long", "often", "early", "late", "soon", "old", "far"]
        .iter()
        .map(|w| format!("{w}={}", answer_types(&format!("how {w}")).unwrap_or_default().iter().map(|t| t.as_str()).collect::<Vec<_>>().join("+")))
        .collect::<Vec<_>>()
        .join(",");
    let nouns = [
        "port", "ports", "version", "versions", "release", "firmware", "date", "dates", "day", "days", "weekday", "time", "times", "hour",
        "hours", "price", "prices", "cost", "costs", "fee", "fees", "fare", "fares", "charge", "charges", "deposit", "subs", "rent", "code",
        "codes", "pin", "number", "combination", "name", "person", "year", "month",
    ]
    .iter()
    .map(|w| format!("{w}={}", type_noun(w).unwrap_or_default().iter().map(|t| t.as_str()).collect::<Vec<_>>().join("+")))
    .collect::<Vec<_>>()
    .join(",");
    let wh = ["when", "where", "who", "whom", "whose", "what", "which"]
        .iter()
        .map(|w| format!("{w}={}", answer_types(w).unwrap_or_default().iter().map(|t| t.as_str()).collect::<Vec<_>>().join("+")))
        .collect::<Vec<_>>()
        .join(",");
    format!("how:{how};nouns:{nouns};wh:{wh}")
}

/// A(q), the answer type of a query (§21.5): `None` when it is undefined.
pub fn answer_types(q: &str) -> Option<Vec<VType>> {
    use VType::*;
    let words = query_words(q);
    let i = words.iter().position(|w| WH_WORDS.contains(&w.as_str()))?;
    let wh = words[i].as_str();
    if wh == "how" {
        let next = words.get(i + 1)?;
        let t: &[VType] = match next.as_str() {
            "much" => &[Money, NumberWithUnit],
            "many" => &[Number, NumberWord, NumberWithUnit],
            "long" => &[Duration],
            "often" => &[Duration, Weekday, Number, NumberWord],
            "early" | "late" | "soon" => &[Time, Date],
            "old" => &[Number, Duration],
            "far" => &[NumberWithUnit, Number],
            _ => return None,
        };
        return Some(t.to_vec());
    }
    if let Some(t) = words.iter().skip(i + 1).take(TYPE_NOUN_WINDOW).find_map(|w| type_noun(w)) {
        return Some(t.to_vec());
    }
    match wh {
        "when" => Some(vec![Date, Time, Weekday]),
        "where" | "who" | "whom" | "whose" => Some(vec![Name]),
        _ => None,
    }
}

fn stems(text: &str) -> HashSet<String> {
    let mut s = HashSet::new();
    for_each_term(text, |t| {
        s.insert(light_stem(t));
    });
    s
}

/// A query as the application reads it: A(q), its light-stemmed terms, and its dense vector when
/// the search was hybrid.
pub struct Query {
    pub types: Option<Vec<VType>>,
    pub terms: HashSet<String>,
    pub vec: Option<Vec<f32>>,
}

impl Query {
    pub fn new(q: &str, qvec: Option<&[f32]>) -> Query {
        let vec = qvec.map(|v| {
            let mut v = v.to_vec();
            l2_normalize(&mut v);
            v
        });
        Query { types: answer_types(q), terms: stems(q), vec }
    }
}

/// Why a slot isn't targeted (for tests and diagnostics), or `None` when it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    Q1,
    Q2,
    Q3,
    /// A statement vector Q2 needs isn't stored (a damaged or partial file): not targeted.
    NoVector,
}

/// Whether slot `sl` of record `r` is targeted by `q` (§21.5).
pub fn slot_targeted(store: &KnowledgeStore, r: &Record, sl: &Slot, svec: &[SentVecs], q: &Query) -> Result<(), Miss> {
    // Q1.
    match &q.types {
        Some(types) if !types.contains(&sl.vtype) => return Err(Miss::Q1),
        None if !sl.single_statement => return Err(Miss::Q1),
        _ => {}
    }
    // Q2.
    let (Some(o), Some(n)) = (store.chunk(r.old), store.chunk(r.new)) else { return Err(Miss::NoVector) };
    let others: Vec<(u32, u32)> = chunk_sentence_spans(&o.text).into_iter().filter(|&sp| sp != sl.old_span).collect();
    match &q.vec {
        Some(qv) => {
            let e = |id: u64, sp: (u32, u32)| -> Result<f32, Miss> {
                let v = SentVecs::get_in(svec, id, sp).ok_or(Miss::NoVector)?;
                if v.len() != qv.len() {
                    return Err(Miss::NoVector);
                }
                Ok(dot(qv, v))
            };
            let mine = e(r.old, sl.old_span)?.max(e(r.new, sl.new_span)?);
            for sp in others {
                if e(r.old, sp)? > mine {
                    return Err(Miss::Q2);
                }
            }
        }
        None => {
            let span = |text: &str, (a, l): (u32, u32)| text.get(a as usize..(a + l) as usize).unwrap_or("").to_string();
            let mut ts = stems(&span(&o.text, sl.old_span));
            ts.extend(stems(&span(&n.text, sl.new_span)));
            let mine = q.terms.intersection(&ts).count();
            for sp in others {
                if q.terms.intersection(&stems(&span(&o.text, sp))).count() > mine {
                    return Err(Miss::Q2);
                }
            }
        }
    }
    // Q3.
    if !sl.rival_windows.is_empty() {
        let own = sl.old_window.iter().filter(|w| q.terms.contains(*w)).count();
        if sl.rival_windows.iter().any(|rw| rw.iter().filter(|w| q.terms.contains(*w)).count() >= own) {
            return Err(Miss::Q3);
        }
    }
    Ok(())
}

/// The first slot of `r` that `q` targets.
pub fn targeted_slot(store: &KnowledgeStore, r: &Record, svec: &[SentVecs], q: &Query) -> Option<usize> {
    r.slots.iter().position(|sl| slot_targeted(store, r, sl, svec, q).is_ok())
}

/// Live `Confirmed` detector-3 or -4 records (the caller passes one detector's) in application
/// order (newer chunk's write, newer id, older id).
pub fn confirmed_live_v3<'a>(store: &KnowledgeStore, records: &'a [Record]) -> Vec<&'a Record> {
    let mut v: Vec<&Record> =
        records.iter().filter(|r| r.status == Status::Confirmed && r.detector >= 3 && !r.slots.is_empty()).collect();
    v.sort_by_key(|r| (r.new_write, r.new, r.old));
    v.retain(|r| store.row_of(r.old).is_some() && store.row_of(r.new).is_some());
    v
}

/// Apply detector-v3 `records` to `result` in place, for its query (with the dense vector the
/// search computed, `qvec`; `None` for a lexical-only search) and the stored statement vectors
/// `svec` (`cube.index.bin`'s and `cube.bin`'s). See the module docs.
pub fn apply_records_v3(
    store: &KnowledgeStore,
    records: &[Record],
    svec: &[SentVecs],
    result: &mut RetrievalResult,
    qvec: Option<&[f32]>,
    app: Application,
) -> Applied {
    let conf = confirmed_live_v3(store, records);
    let mut out = Applied { records: conf.len(), ..Applied::default() };
    if result.confidence == Confidence::None || conf.is_empty() {
        return out;
    }
    let q = Query::new(&result.query, qvec);
    // The records that act, each with the slot it acts with.
    let returned: HashSet<u64> = result.hits.iter().map(|h| h.chunk_id).collect();
    let mut acting: Vec<(&Record, usize)> = vec![];
    for r in conf {
        if !returned.contains(&r.old) {
            continue;
        }
        let slot = match app {
            Application::Static => Some(0),
            Application::QueryAware => targeted_slot(store, r, svec, &q),
        };
        match slot {
            Some(k) => {
                out.targeted.push((r.old, r.new, k));
                acting.push((r, k));
            }
            None => out.untargeted.push((r.old, r.new)),
        }
    }
    let hits = &mut result.hits;
    for h in hits.iter_mut() {
        if let Some((r, k)) = acting.iter().find(|(r, _)| r.old == h.chunk_id) {
            let sl = &r.slots[*k];
            h.superseded_by = Some(superseded_by_spans(store, r, sl.new_span, sl.old_span));
            out.superseded.push((h.chunk_id, r.new));
        }
    }
    for (r, _) in &acting {
        let po = hits.iter().position(|h| h.chunk_id == r.old);
        let pn = hits.iter().position(|h| h.chunk_id == r.new);
        if let (Some(po), Some(pn)) = (po, pn) {
            if pn > po {
                let x = hits.remove(pn);
                hits.insert(po, x);
                out.moved.push((r.old, r.new, pn + 1, po + 1));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use VType::*;

    #[test]
    fn the_answer_type_follows_the_registered_table() {
        assert_eq!(answer_types("How long does the crossing take?"), Some(vec![Duration]));
        assert_eq!(answer_types("How much does adult membership cost?"), Some(vec![Money, NumberWithUnit]));
        assert_eq!(answer_types("How many seats are there?"), Some(vec![Number, NumberWord, NumberWithUnit]));
        assert_eq!(answer_types("How often do the bins go out?"), Some(vec![Duration, Weekday, Number, NumberWord]));
        assert_eq!(answer_types("How early can I check in?"), Some(vec![Time, Date]));
        assert_eq!(answer_types("How can I book a car?"), None, "any other word after how");
        assert_eq!(answer_types("how"), None);
        assert_eq!(answer_types("Which port does the console use?"), Some(vec![Port]));
        assert_eq!(answer_types("What time does the ferry leave?"), Some(vec![Time]));
        assert_eq!(answer_types("What's the fare for adults?"), Some(vec![Money]), "what's reads as what");
        assert_eq!(answer_types("Which day are bins collected?"), Some(vec![Weekday, Date]));
        assert_eq!(answer_types("What is the locker code?"), Some(vec![Number, Identifier, NumberWithUnit]));
        assert_eq!(answer_types("When does the pilot start?"), Some(vec![Date, Time, Weekday]));
        assert_eq!(answer_types("Where are the backups copied to?"), Some(vec![Name]));
        assert_eq!(answer_types("Who leads the choir?"), Some(vec![Name]));
        assert_eq!(answer_types("What does the gateway do?"), None, "what without a type noun");
        // The type noun must be among the 4 words after the wh-word.
        assert_eq!(answer_types("What do the members of the club pay as a fee?"), None);
        assert_eq!(answer_types("Tell me the port."), None, "no wh-word");
        // The first wh-word decides.
        assert_eq!(answer_types("When is the release that changes which port?"), Some(vec![Version]));
    }
}
