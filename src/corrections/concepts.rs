//! The fast layer: concept extraction (§5.1 with A1's readings, amended by A3's extractor v2,
//! §18.2) and the concept index built from it.
//!
//! The index is a pure function of the store: every store-wide statistic the extractor reads
//! (case ratios, the set of acronyms seen outside shouted lines, df, sdf) is computed from all
//! chunks in one build. `learn/remember/forget --cube` rebuild it under the store's write lock,
//! so the persisted index always equals a rebuild (I11) by construction.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::text::{classify, collapse_ws, is_shouted, sentences_with_offsets, title_case, token_spans, Lines, Tc};
use crate::knowledge::lexical::for_each_term;
use crate::knowledge::KnowledgeStore;

/// `extractor_version` (A3: extractor v2, §18.2).
pub const EXTRACTOR_VERSION: u32 = 2;
/// Case ratio for name words and name-like components.
pub const CASE_RATIO: f32 = 0.8;
/// HUB: df > 64. GENERIC (acronyms): df > 32. Numbers are bridge concepts only if df ≤ 8.
pub const HUB_DF: u32 = 64;
pub const GENERIC_DF: u32 = 32;
pub const NUMBER_MAX_DF: u32 = 8;
/// Bridge concepts per seed (A1.11).
pub const CONCEPTS_PER_SEED: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum Kind {
    Phrase,
    Name,
    Identifier,
    Acronym,
    Number,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Phrase => "phrase",
            Kind::Name => "name",
            Kind::Identifier => "identifier",
            Kind::Acronym => "acronym",
            Kind::Number => "number",
        }
    }
    fn idx(self) -> usize {
        self as usize
    }
    fn from_idx(i: usize) -> Kind {
        [Kind::Phrase, Kind::Name, Kind::Identifier, Kind::Acronym, Kind::Number][i]
    }
}

const STOPLIST: &[&str] = &[
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "mon", "tue", "tues", "wed", "thu",
    "thur", "thurs", "fri", "sat", "sun", "january", "february", "march", "april", "may", "june", "july", "august",
    "september", "october", "november", "december", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept",
    "oct", "nov", "dec", "mr", "mrs", "ms", "dr", "i", "chapter", "part", "book", "section", "step", "table", "figure",
    "note", "gutenberg", "gutenberg-tm", "ebook", "ebooks",
];
const CONNECTORS: &[&str] = &["of", "the", "de", "van", "von", "da", "del"];

fn roman_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^M{0,4}(CM|CD|D?C{0,3})(XC|XL|L?X{0,3})(IX|IV|V?I{0,3})$").unwrap())
}

/// STOP by list (§5.1, A1.10): weekdays, months, titles, "I", heading words, Gutenberg
/// boilerplate, single letters, Roman numerals.
pub fn stoplisted(s: &str) -> bool {
    let letters = s.chars().filter(|c| c.is_alphabetic()).count();
    if letters <= 1 {
        return true;
    }
    let low = s.to_lowercase();
    if STOPLIST.contains(&low.as_str()) {
        return true;
    }
    let up = s.to_uppercase();
    up == s && roman_re().is_match(s)
}

/// What the extractor reads of one chunk.
#[derive(Clone, Copy)]
pub struct ChunkInput<'a> {
    pub id: u64,
    /// Index of the chunk's source (any numbering; only equality matters).
    pub source: u32,
    pub text: &'a str,
    pub title: &'a str,
    pub headings: &'a [String],
}

/// One occurrence of a concept in a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occ {
    pub concept: u32,
    /// Index of the body sentence (`chunk::split_sentences`), or [`HEADER`].
    pub sent: u32,
    /// A Phrase, a Name outside any Phrase, or any other kind (not a Phrase component).
    pub standalone: bool,
    /// The occurrence's own kind.
    pub kind: Kind,
}

/// `Occ::sent` of an occurrence in the title or a heading.
pub const HEADER: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Concept {
    /// Normalised form: lower case, whitespace collapsed (NFKC is the identity here, A1.8).
    pub norm: String,
    pub kind: Kind,
    pub display: String,
    /// Chunks with any occurrence; sources with any occurrence.
    pub df: u32,
    pub sdf: u32,
    pub stop: bool,
    pub hub: bool,
    pub generic: bool,
    pub ambiguous: bool,
    /// Kind Name, at least 3 letters, and a name word (X3).
    pub name_like: bool,
    /// Phrase → its component Names; Name → the Phrases it is a component of.
    pub comps: Vec<u32>,
    pub phrases: Vec<u32>,
    /// Rows with a standalone occurrence (text, title or headings).
    pub postings: Vec<u32>,
}

/// The concept index over one store snapshot (rows = store rows at build time).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConceptIndex {
    pub version: u32,
    /// Chunk id of each row.
    pub chunk_ids: Vec<u64>,
    /// Source index of each row.
    pub row_source: Vec<u32>,
    pub n_sources: u32,
    /// Sorted by `norm`; a concept's id is its position.
    pub concepts: Vec<Concept>,
    /// Per row, every occurrence in extraction order.
    pub occ: Vec<Vec<Occ>>,
    /// Lines (body lines, titles, headings; one per chunk that holds them) that are shouted.
    pub shouted_lines: u64,
}

#[derive(Clone, Debug)]
struct RawOcc {
    norm: String,
    kind: Kind,
    surface: String,
    standalone: bool,
    sent: u32,
    comps: Vec<String>,
}

/// A body sentence or a header line of a chunk.
struct Unit<'a> {
    text: &'a str,
    /// Byte offset of `text` in the chunk text (body only).
    base: usize,
    header: bool,
    sent: u32,
}

struct Layout<'a> {
    units: Vec<Unit<'a>>,
    lines: Lines,
    shouted_line: Vec<bool>,
    /// Byte starts (in the chunk text) of line-initial tokens.
    line_initial: HashSet<usize>,
}

fn layout<'a>(c: &ChunkInput<'a>) -> Layout<'a> {
    let lines = Lines::of(c.text);
    let shouted_line: Vec<bool> = lines.spans.iter().map(|&(a, b)| is_shouted(&c.text[a..b])).collect();
    let mut line_initial = HashSet::new();
    let mut pending = false;
    let mut prev_end = 0;
    for (a, b) in token_spans(c.text) {
        if lines.hard_between(prev_end, a) {
            pending = true;
        }
        if pending && c.text[a..b].chars().any(|ch| ch.is_alphabetic()) {
            line_initial.insert(a);
            pending = false;
        }
        prev_end = b;
    }
    let mut units: Vec<Unit> = sentences_with_offsets(c.text)
        .into_iter()
        .enumerate()
        .map(|(i, (base, s))| Unit { text: s, base, header: false, sent: i as u32 })
        .collect();
    if !c.title.trim().is_empty() {
        units.push(Unit { text: c.title, base: 0, header: true, sent: HEADER });
    }
    for h in c.headings {
        units.push(Unit { text: h.as_str(), base: 0, header: true, sent: HEADER });
    }
    Layout { units, lines, shouted_line, line_initial }
}

/// A token as the extractor sees it.
struct Tok<'a> {
    raw: &'a str,
    /// Unit-relative byte range.
    a: usize,
    b: usize,
    /// Class after X2 (an unknown all-capital word in a shouted line reads as Cap).
    tc: Tc,
    /// The surface used for the token (Title Case for such words; else the raw token, borrowed).
    surface: std::borrow::Cow<'a, str>,
    initial: bool,
    shouted: bool,
}

impl Layout<'_> {
    fn unit_shouted(&self, u: &Unit) -> bool {
        if u.header {
            is_shouted(u.text)
        } else {
            false
        }
    }

    /// Tokens of unit `u`. `acronyms` = the store's acronyms outside shouted lines (None while
    /// counting them: classes are then left as they are).
    fn tokens<'u>(&self, u: &'u Unit, acronyms: Option<&HashSet<String>>) -> Vec<Tok<'u>> {
        let header_shouted = self.unit_shouted(u);
        let spans = token_spans(u.text);
        let first_letter = spans.iter().position(|&(a, b)| u.text[a..b].chars().any(|c| c.is_alphabetic()));
        spans
            .iter()
            .enumerate()
            .map(|(i, &(a, b))| {
                let raw = &u.text[a..b];
                let shouted = if u.header { header_shouted } else { self.shouted_line[self.lines.line_of(u.base + a)] };
                let initial = u.header || shouted || Some(i) == first_letter || self.line_initial.contains(&(u.base + a));
                let mut tc = classify(raw);
                let mut surface = std::borrow::Cow::Borrowed(raw);
                if shouted && tc == Tc::Acronym {
                    if let Some(acr) = acronyms {
                        if !acr.contains(raw) {
                            tc = Tc::Cap;
                            surface = std::borrow::Cow::Owned(title_case(raw));
                        }
                    }
                }
                Tok { raw, a, b, tc, surface, initial, shouted }
            })
            .collect()
    }

    /// Whether a hard line break separates two unit-relative positions.
    fn hard_gap(&self, u: &Unit, a: usize, b: usize) -> bool {
        !u.header && self.lines.hard_between(u.base + a, u.base + b)
    }
}

/// Store-wide case statistics: lower-cased word → (capitalised non-initial in body text,
/// lower case anywhere). Words in shouted lines count in neither (X2).
#[derive(Default)]
struct CaseStats {
    m: HashMap<String, (u32, u32)>,
    /// Name words by X3(b).
    b_words: HashSet<String>,
}

impl CaseStats {
    fn counts(&self, w: &str) -> (u32, u32) {
        self.m.get(w).copied().unwrap_or((0, 0))
    }
    /// X3(a).
    fn name_a(&self, w: &str) -> bool {
        let (cm, lo) = self.counts(w);
        cm + lo > 0 && cm as f32 / (cm + lo) as f32 >= CASE_RATIO
    }
    /// X3: (a), or (b) no case evidence and opens a two-word name somewhere.
    fn name_word(&self, w: &str) -> bool {
        if self.name_a(w) {
            return true;
        }
        let (cm, lo) = self.counts(w);
        cm + lo == 0 && self.b_words.contains(w)
    }
}

struct PassA {
    case: HashMap<String, (u32, u32)>,
    acronyms: HashSet<String>,
    shouted: u64,
}

fn pass_a(c: &ChunkInput) -> PassA {
    let l = layout(c);
    let mut out = PassA { case: HashMap::new(), acronyms: HashSet::new(), shouted: 0 };
    out.shouted += l.shouted_line.iter().filter(|&&s| s).count() as u64;
    for u in &l.units {
        if u.header && is_shouted(u.text) {
            out.shouted += 1;
        }
        for t in l.tokens(u, None) {
            if t.shouted {
                continue;
            }
            match t.tc {
                Tc::Acronym => {
                    out.acronyms.insert(t.raw.to_string());
                }
                Tc::Cap if !t.initial && !u.header => out.case.entry(t.raw.to_lowercase()).or_default().0 += 1,
                // Look up before allocating a key: most lower-case words repeat within a chunk.
                Tc::Lower => match out.case.get_mut(t.raw) {
                    Some(e) => e.1 += 1,
                    None => {
                        out.case.insert(t.raw.to_string(), (0, 1));
                    }
                },
                _ => {}
            }
        }
    }
    out
}

/// X3(b) candidates of one chunk: initial capitalised words with no case evidence directly
/// followed (only spaces between) by a capitalised name word under (a).
fn pass_b(c: &ChunkInput, case: &CaseStats, acronyms: &HashSet<String>) -> HashSet<String> {
    let l = layout(c);
    let mut out = HashSet::new();
    for u in &l.units {
        let toks = l.tokens(u, Some(acronyms));
        for i in 0..toks.len().saturating_sub(1) {
            let (t, n) = (&toks[i], &toks[i + 1]);
            if !t.initial || t.tc != Tc::Cap || n.tc != Tc::Cap {
                continue;
            }
            let w = t.surface.to_lowercase();
            let (cm, lo) = case.counts(&w);
            if cm + lo != 0 {
                continue;
            }
            let gap = &u.text[t.b..n.a];
            if gap.is_empty() || !gap.chars().all(|ch| ch == ' ' || ch == '\t') {
                continue;
            }
            if case.name_a(&n.surface.to_lowercase()) {
                out.insert(w);
            }
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum El {
    Name(usize),
    Conn(usize),
    Amp,
}

fn extract_unit(l: &Layout, u: &Unit, case: &CaseStats, acronyms: &HashSet<String>, out: &mut Vec<RawOcc>) {
    let toks = l.tokens(u, Some(acronyms));
    let is_name = |i: usize| -> bool {
        let t = &toks[i];
        if t.tc != Tc::Cap || stoplisted(&t.surface) {
            return false;
        }
        !t.initial || case.name_word(&t.surface.to_lowercase())
    };
    let flush = |run: &mut Vec<El>, out: &mut Vec<RawOcc>| {
        while matches!(run.last(), Some(El::Conn(_)) | Some(El::Amp)) {
            run.pop();
        }
        if let Some(El::Name(i)) = run.first() {
            if toks[*i].surface == "The" {
                run.remove(0);
                while matches!(run.first(), Some(El::Conn(_)) | Some(El::Amp)) {
                    run.remove(0);
                }
            }
        }
        let names: Vec<usize> = run.iter().filter_map(|e| if let El::Name(i) = e { Some(*i) } else { None }).collect();
        if names.is_empty() {
            run.clear();
            return;
        }
        let name_occ = |i: usize, standalone: bool| RawOcc {
            norm: toks[i].surface.to_lowercase(),
            kind: Kind::Name,
            surface: toks[i].surface.to_string(),
            standalone,
            sent: u.sent,
            comps: vec![],
        };
        if names.len() == 1 || names.len() > 5 {
            for &i in &names {
                out.push(name_occ(i, true));
            }
        } else {
            let words: Vec<String> = run
                .iter()
                .map(|e| match e {
                    El::Name(i) => toks[*i].surface.to_lowercase(),
                    El::Conn(i) => toks[*i].raw.to_lowercase(),
                    El::Amp => "&".to_string(),
                })
                .collect();
            let surface = run
                .iter()
                .map(|e| match e {
                    El::Name(i) => toks[*i].surface.to_string(),
                    El::Conn(i) => toks[*i].raw.to_string(),
                    El::Amp => "&".to_string(),
                })
                .collect::<Vec<_>>()
                .join(" ");
            out.push(RawOcc {
                norm: words.join(" "),
                kind: Kind::Phrase,
                surface: collapse_ws(&surface),
                standalone: true,
                sent: u.sent,
                comps: names.iter().map(|&i| toks[i].surface.to_lowercase()).collect(),
            });
            for &i in &names {
                out.push(name_occ(i, false));
            }
        }
        run.clear();
    };
    let mut run: Vec<El> = vec![];
    for i in 0..toks.len() {
        let (gap, hard) = if i > 0 {
            (u.text[toks[i - 1].b..toks[i].a].trim(), l.hard_gap(u, toks[i - 1].b, toks[i].a))
        } else {
            ("", false)
        };
        if hard {
            flush(&mut run, out);
        }
        let t = &toks[i];
        if is_name(i) {
            if !run.is_empty() && (gap.is_empty() || gap == "&") {
                if gap == "&" {
                    run.push(El::Amp);
                }
                run.push(El::Name(i));
            } else {
                flush(&mut run, out);
                run.push(El::Name(i));
            }
            continue;
        }
        if t.tc == Tc::Lower && CONNECTORS.contains(&t.raw) && !run.is_empty() && gap.is_empty() {
            run.push(El::Conn(i));
            continue;
        }
        flush(&mut run, out);
        let kind = match t.tc {
            Tc::Identifier => Some(Kind::Identifier),
            Tc::Acronym if !stoplisted(t.raw) => Some(Kind::Acronym),
            Tc::Number => Some(Kind::Number),
            _ => None,
        };
        if let Some(k) = kind {
            out.push(RawOcc {
                norm: t.raw.to_lowercase(),
                kind: k,
                surface: t.raw.to_string(),
                standalone: true,
                sent: u.sent,
                comps: vec![],
            });
        }
    }
    flush(&mut run, out);
}

/// Add `b`'s case statistics, acronyms and shouted-line count to `a` (sums and a union, so the
/// result doesn't depend on the order parts are merged in).
fn merge_two(mut a: PassA, mut b: PassA) -> PassA {
    if a.case.len() < b.case.len() {
        std::mem::swap(&mut a, &mut b);
    }
    for (k, v) in b.case {
        let e = a.case.entry(k).or_default();
        e.0 += v.0;
        e.1 += v.1;
    }
    a.acronyms.extend(b.acronyms);
    a.shouted += b.shouted;
    a
}

impl ConceptIndex {
    /// The index of a store (every chunk, in row order).
    pub fn build(store: &KnowledgeStore) -> Self {
        let mut src_ids: HashMap<&str, u32> = HashMap::new();
        // The index title: a note's date is never a concept.
        let titles: HashMap<&str, std::borrow::Cow<'_, str>> =
            store.source_records().iter().map(|s| (s.source.as_str(), s.index_title())).collect();
        let inputs: Vec<ChunkInput> = store
            .chunks()
            .iter()
            .map(|c| {
                let k = src_ids.len() as u32;
                let s = *src_ids.entry(c.source.as_str()).or_insert(k);
                ChunkInput {
                    id: c.id,
                    source: s,
                    text: &c.text,
                    title: titles.get(c.source.as_str()).map_or("", |t| t.as_ref()),
                    headings: &c.heading_path,
                }
            })
            .collect();
        Self::build_from(&inputs)
    }

    /// The index of `chunks` (rows in the given order).
    pub fn build_from(chunks: &[ChunkInput]) -> Self {
        let n = chunks.len();
        let n_sources = chunks.iter().map(|c| c.source).collect::<HashSet<_>>().len();
        // Pass A: case statistics and the acronyms seen outside shouted lines.
        // Merged in parallel: the statistics are sums and a union, the same in any order.
        let empty = || PassA { case: HashMap::new(), acronyms: HashSet::new(), shouted: 0 };
        let merged = chunks.par_iter().map(pass_a).reduce(empty, merge_two);
        let (m, acronyms, shouted_lines) = (merged.case, merged.acronyms, merged.shouted);
        let mut case = CaseStats { m, b_words: HashSet::new() };
        // Pass B: X3(b) name words.
        let b_parts: Vec<HashSet<String>> = chunks.par_iter().map(|c| pass_b(c, &case, &acronyms)).collect();
        for p in b_parts {
            case.b_words.extend(p);
        }
        // Pass C: occurrences.
        let occs: Vec<Vec<RawOcc>> = chunks
            .par_iter()
            .map(|c| {
                let l = layout(c);
                let mut out = vec![];
                for u in &l.units {
                    extract_unit(&l, u, &case, &acronyms, &mut out);
                }
                out
            })
            .collect();
        // Concept ids in normalised order.
        let mut norms: BTreeSet<&str> = BTreeSet::new();
        for list in &occs {
            for o in list {
                norms.insert(&o.norm);
                for c in &o.comps {
                    norms.insert(c);
                }
            }
        }
        let ids: HashMap<&str, u32> = norms.iter().enumerate().map(|(i, s)| (*s, i as u32)).collect();
        let nc = norms.len();
        let mut kinds: Vec<[u32; 5]> = vec![[0; 5]; nc];
        let mut surfaces: Vec<BTreeMap<String, u32>> = vec![BTreeMap::new(); nc];
        let mut rows: Vec<Vec<u32>> = vec![vec![]; nc];
        let mut postings: Vec<Vec<u32>> = vec![vec![]; nc];
        let mut comps: Vec<Vec<u32>> = vec![vec![]; nc];
        let mut phrases: Vec<Vec<u32>> = vec![vec![]; nc];
        let mut occ: Vec<Vec<Occ>> = vec![vec![]; n];
        for (row, list) in occs.iter().enumerate() {
            for o in list {
                let id = ids[o.norm.as_str()];
                kinds[id as usize][o.kind.idx()] += 1;
                *surfaces[id as usize].entry(o.surface.clone()).or_default() += 1;
                rows[id as usize].push(row as u32);
                if o.standalone {
                    postings[id as usize].push(row as u32);
                }
                occ[row].push(Occ { concept: id, sent: o.sent, standalone: o.standalone, kind: o.kind });
                for c in &o.comps {
                    let cid = ids[c.as_str()];
                    comps[id as usize].push(cid);
                    phrases[cid as usize].push(id);
                }
            }
        }
        let row_source: Vec<u32> = chunks.iter().map(|c| c.source).collect();
        let stop_sdf = 50usize.max((n_sources as f64 * 0.02).ceil() as usize);
        let mut concepts = Vec::with_capacity(nc);
        for (id, norm) in norms.iter().enumerate() {
            let mut r = std::mem::take(&mut rows[id]);
            r.sort_unstable();
            r.dedup();
            let mut post = std::mem::take(&mut postings[id]);
            post.sort_unstable();
            post.dedup();
            let mut cs = std::mem::take(&mut comps[id]);
            cs.sort_unstable();
            cs.dedup();
            let mut ps = std::mem::take(&mut phrases[id]);
            ps.sort_unstable();
            ps.dedup();
            let k = &kinds[id];
            let mut best = 1usize;
            let mut bc = 0;
            for (i, &c) in k.iter().enumerate() {
                if c > bc {
                    bc = c;
                    best = i;
                }
            }
            let kind = Kind::from_idx(best);
            let display = surfaces[id]
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(s, _)| s.clone())
                .unwrap_or_default();
            let srcs: HashSet<u32> = r.iter().map(|&x| row_source[x as usize]).collect();
            let df = r.len() as u32;
            let letters = norm.chars().filter(|c| c.is_alphabetic()).count();
            concepts.push(Concept {
                norm: norm.to_string(),
                kind,
                display,
                df,
                sdf: srcs.len() as u32,
                stop: srcs.len() > stop_sdf,
                hub: df > HUB_DF,
                generic: kind == Kind::Acronym && df > GENERIC_DF,
                ambiguous: kind == Kind::Name && ps.len() >= 2,
                name_like: kind == Kind::Name && letters >= 3 && case.name_word(norm),
                comps: cs,
                phrases: ps,
                postings: post,
            });
        }
        ConceptIndex {
            version: EXTRACTOR_VERSION,
            chunk_ids: chunks.iter().map(|c| c.id).collect(),
            row_source,
            n_sources: n_sources as u32,
            concepts,
            occ,
            shouted_lines,
        }
    }

    pub fn n_rows(&self) -> usize {
        self.chunk_ids.len()
    }

    /// The concept with this normalised form.
    pub fn find(&self, norm: &str) -> Option<u32> {
        self.concepts.binary_search_by(|c| c.norm.as_str().cmp(norm)).ok().map(|i| i as u32)
    }

    pub fn concept(&self, c: u32) -> &Concept {
        &self.concepts[c as usize]
    }

    /// A1.11's IDF: the BM25 formula over chunks, `ln(1 + (N − df + 0.5)/(df + 0.5))`.
    pub fn idf_df(&self, df: u32) -> f32 {
        let n = self.n_rows() as f32;
        let df = df as f32;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }

    pub fn idf(&self, c: u32) -> f32 {
        self.idf_df(self.concept(c).df)
    }

    /// Not STOP, HUB, GENERIC or AMBIGUOUS; Numbers only with df ≤ 8 (A1.11).
    pub fn eligible(&self, c: u32) -> bool {
        let k = self.concept(c);
        !k.stop && !k.hub && !k.generic && !k.ambiguous && !(k.kind == Kind::Number && k.df > NUMBER_MAX_DF)
    }

    /// Matching rules 1–3 of §5.1: rows of `c`'s standalone occurrences; for a Phrase, the
    /// standalone occurrences of its name-like eligible components; for a name-like Name that is a
    /// component of exactly one Phrase, that Phrase's occurrences.
    pub fn matches(&self, c: u32) -> Vec<u32> {
        let k = self.concept(c);
        let mut out: Vec<u32> = k.postings.clone();
        if k.kind == Kind::Phrase {
            for &comp in &k.comps {
                if self.concept(comp).name_like && self.eligible(comp) {
                    out.extend(self.concept(comp).postings.iter().copied());
                }
            }
        }
        if k.kind == Kind::Name && k.name_like && k.phrases.len() == 1 {
            let p = k.phrases[0];
            if self.eligible(p) {
                out.extend(self.concept(p).postings.iter().copied());
            }
        }
        out
    }

    /// Concepts with a standalone occurrence in `row` (text, title or headings).
    pub fn standalone_concepts(&self, row: usize) -> Vec<u32> {
        let mut v: Vec<u32> = self.occ[row].iter().filter(|o| o.standalone).map(|o| o.concept).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Every concept with an occurrence in `row`.
    pub fn row_concepts(&self, row: usize) -> Vec<u32> {
        let mut v: Vec<u32> = self.occ[row].iter().map(|o| o.concept).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Concepts with an occurrence (standalone or as a component) in body sentence `sent`.
    pub fn sentence_concepts(&self, row: usize, sent: u32) -> Vec<u32> {
        let mut v: Vec<u32> = self.occ[row].iter().filter(|o| o.sent == sent).map(|o| o.concept).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// A1.11's `bridge_concepts(s)`: eligible concepts with a standalone occurrence in `row`,
    /// none of whose index terms is a query term; the best 12 by IDF (lowest df; ties by
    /// normalised form).
    pub fn bridge_concepts(&self, row: usize, qterms: &HashSet<String>) -> Vec<u32> {
        let mut all = self.standalone_concepts(row);
        all.sort_by(|&a, &b| {
            self.concept(a).df.cmp(&self.concept(b).df).then_with(|| self.concept(a).norm.cmp(&self.concept(b).norm))
        });
        let mut keep = vec![];
        for c in all {
            if !self.eligible(c) {
                continue;
            }
            let mut hit = false;
            for_each_term(&self.concept(c).norm, |t| hit |= qterms.contains(t));
            if hit {
                continue;
            }
            keep.push(c);
            if keep.len() >= CONCEPTS_PER_SEED {
                break;
            }
        }
        keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Doc {
        title: &'static str,
        headings: Vec<String>,
        text: String,
    }

    fn doc(title: &'static str, text: &str) -> Doc {
        Doc { title, headings: vec![], text: text.to_string() }
    }

    fn index(docs: &[Doc]) -> ConceptIndex {
        let inputs: Vec<ChunkInput> = docs
            .iter()
            .enumerate()
            .map(|(i, d)| ChunkInput { id: i as u64, source: i as u32, text: &d.text, title: d.title, headings: &d.headings })
            .collect();
        ConceptIndex::build_from(&inputs)
    }

    fn has(idx: &ConceptIndex, norm: &str) -> Option<Kind> {
        idx.find(norm).map(|c| idx.concept(c).kind)
    }

    fn standalone(idx: &ConceptIndex, norm: &str) -> bool {
        idx.find(norm).map(|c| !idx.concept(c).postings.is_empty()).unwrap_or(false)
    }

    #[test]
    fn x1_hard_breaks_end_phrases_and_soft_wraps_keep_them() {
        let wrap = "w".repeat(80);
        let idx = index(&[
            doc("Travel", "Passenger: R. Achterberg\nFinnair AY 0073 departs from Helsinki."),
            doc("Galena", "Background\nFemi Adeyemi-Clarke leads Galena for Pemberton."),
            doc("Water", &format!("{wrap} and the Vale of\nTarrow Water Board met Pemberton and Finnair staff.")),
        ]);
        assert!(has(&idx, "achterberg finnair").is_none());
        assert_eq!(has(&idx, "achterberg"), Some(Kind::Name));
        assert!(!idx.concept(idx.find("achterberg").unwrap()).ambiguous);
        assert!(has(&idx, "background femi adeyemi-clarke").is_none());
        assert!(has(&idx, "background").is_none(), "a line-initial word with no case evidence is no Name");
        assert_eq!(has(&idx, "femi adeyemi-clarke"), Some(Kind::Phrase));
        assert_eq!(has(&idx, "vale of tarrow water board"), Some(Kind::Phrase));
    }

    #[test]
    fn x2_shouted_lines() {
        let idx = index(&[
            doc("Notes", "GALENA: BATTERY REDESIGN, DESIGN REVIEW NOTES\nThe pack was reviewed on site."),
            doc("Notice", "CHANGE NOTICE\nThe console moves next week."),
            doc("Team", "Ask our QA lead about it. Mid-sentence Galena is fine, and so is Galena again."),
            doc("Board", "QA SIGN-OFF REQUIRED BEFORE RELEASE NOTES SHIP"),
        ]);
        assert!(has(&idx, "review").is_none() && has(&idx, "notes").is_none() && has(&idx, "battery").is_none());
        assert!(has(&idx, "change").is_none() && has(&idx, "notice").is_none());
        assert_eq!(has(&idx, "qa"), Some(Kind::Acronym));
        // "QA" in the shouted line stays an Acronym because of "our QA lead".
        let qa = idx.find("qa").unwrap();
        assert!(idx.concept(qa).postings.contains(&3), "{:?}", idx.concept(qa));
        // "GALENA" reads as the Title Case word "Galena", a name word (capitalised mid-sentence).
        let g = idx.find("galena").unwrap();
        assert_eq!(idx.concept(g).kind, Kind::Name);
        assert!(idx.concept(g).postings.contains(&0));
        assert!(idx.shouted_lines >= 3);
    }

    #[test]
    fn x2_shouted_words_without_name_evidence_make_no_concept() {
        let idx = index(&[doc("Notes", "GALENA: BATTERY REDESIGN, DESIGN REVIEW NOTES\nThe galena ore was grey.")]);
        assert!(has(&idx, "galena").is_none(), "galena is a common noun here");
    }

    #[test]
    fn x3_name_words() {
        let idx = index(&[
            doc("Minutes", "Decisions\nPresent: Ana Lind, Bo Ekberg.\nSwitching supplier would cost more. Teo, who joined in May, agreed."),
            doc("Attendees", "Attendees:\nYusuf Demirci\nNo decisions were taken and nothing is present yet; switching is hard."),
            doc("Rota", "- Bram: lamb stew\n- Ana: bread"),
            doc("Letter", "Bram Oosterhuis opens the shop at nine."),
        ]);
        for w in ["decisions", "present", "switching", "teo"] {
            assert!(has(&idx, w).is_none(), "{w} must not be a Name");
        }
        assert_eq!(has(&idx, "ana lind"), Some(Kind::Phrase));
        assert_eq!(has(&idx, "yusuf demirci"), Some(Kind::Phrase));
        assert!(standalone(&idx, "bram"), "Bram opens a two-word name elsewhere");
        assert_eq!(has(&idx, "bram oosterhuis"), Some(Kind::Phrase));
    }

    #[test]
    fn components_ambiguity_and_matching() {
        let idx = index(&[
            doc("A", "Our lead is Maria Okafor. Hugo Brannigan signs the budget."),
            doc("B", "Maria Lindqvist runs the lab and will ask Hugo about the invoice."),
            doc("C", "The Tallinn office opens at nine. Hugo is in the Tallinn office today."),
        ]);
        let maria = idx.find("maria").unwrap();
        assert!(idx.concept(maria).ambiguous);
        let hb = idx.find("hugo brannigan").unwrap();
        let rows = idx.matches(hb);
        assert!(rows.contains(&0) && rows.contains(&1) && rows.contains(&2), "{rows:?}");
        let hugo = idx.find("hugo").unwrap();
        assert!(idx.concept(hugo).name_like);
        assert!(idx.matches(hugo).contains(&0), "component → phrase");
    }

    #[test]
    fn build_is_deterministic() {
        let docs = [doc("A", "Hugo Brannigan signs. KES-1418 ships v2.3 on port 8443/tcp."), doc("B", "Ask Hugo. QA owns KES-1418.")];
        assert_eq!(index(&docs), index(&docs));
    }
}
