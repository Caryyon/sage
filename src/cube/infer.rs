//! Amendment A7 (`docs/research/amendment-A7-llm-dream.md`): inference memories built while
//! dreaming (dream phase DI, §A7.3) and what recall reads of them (§A7.4); the prompts of DI and
//! of LLMQ (§A7.5) and their parsers. Research build only (`--features cube`).
//!
//! DI reads candidate pairs of passages from different sources (a concept route over A3's
//! groups, then a dense route over cross-source nearest neighbours), asks the LLM for one
//! statement that follows from combining them, checks it (C1 parse, C3 no new names or values,
//! C4 it combines both), verifies it with a second call, and keeps the supported ones as
//! *inference memories*: two chunk ids and SAGE's own sentence (`INFR`), its embedding (`IFEM`)
//! and a BM25 index over the statements (`IFLX`). `IPRS` caches every pair's outcome, so a
//! second dream with no new input makes no LLM call. `knowledge.bin` is never written.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use super::bridges::{eligible_groups, fuse, key_lexicon, lex_bm25, BuildStats, FusedKey, KeyLex};
use super::concepts::ConceptIndex;
use super::format::Tag;
use super::llm::{sha256_hex, A7Llm, LlmReply};
use super::prompts::{self, PromptSet};
use crate::corrections::text::fnv64;
use crate::embed::{Embedder, Reranker};
use crate::knowledge::lexical::for_each_term;
use crate::knowledge::vecmath::{dot, l2_normalize};
use crate::knowledge::KnowledgeStore;

// ── Sections ────────────────────────────────────────────────────────────────────────────────

/// Inference memories: `{id, a, b, route, group, statement}` in pair order.
pub const INFR: Tag = *b"INFR";
/// Their embeddings, `f32[dim]` each, L2-normalised.
pub const IFEM: Tag = *b"IFEM";
/// Term → memory postings with lengths (as `BKLX`).
pub const IFLX: Tag = *b"IFLX";
/// The pair cache.
pub const IPRS: Tag = *b"IPRS";
/// The side file of the last dream's calls (diagnostic, derived, safe to delete).
pub const INFER_LOG: &str = "cube.infer.jsonl";

// ── Registered parameters (§A7.2, §A7.3, §A7.4, §A7.5; "Registered parameters at a glance") ──

/// The A7 seed: `[llm] seed`, and the dense route's sampling hash above 5,000 chunks.
pub const A7_SEED: u64 = 20261201;
/// Concept route: at most 12 pairs per group, by cosine.
pub const PAIRS_PER_GROUP: usize = 12;
/// Dense route: each chunk's 3 nearest chunks of other sources, kept at cos ≥ q90.
pub const DENSE_NEIGHBOURS: usize = 3;
pub const DENSE_QUANTILE: f64 = 0.90;
/// q90 is exact up to this many chunks; above, over 10⁶ pairs drawn by a hash seeded with
/// [`A7_SEED`].
pub const DENSE_EXACT_MAX_CHUNKS: usize = 5000;
pub const DENSE_SAMPLE_PAIRS: usize = 1_000_000;
/// N_P: generation calls per dream; at most one verification per generated statement.
pub const GEN_BUDGET: usize = 800;
pub const CALLS_MAX: usize = 1600;
/// A rendered passage is cut at a word end to at most this many characters.
pub const PASSAGE_CHARS: usize = 1500;
/// `num_predict` per call.
pub const NUM_PREDICT_GEN: usize = 120;
pub const NUM_PREDICT_VERIFY: usize = 4;
pub const NUM_PREDICT_LLMQ: usize = 48;
/// A statement has 4 to 60 words, and is stored in at most 600 bytes.
pub const STATEMENT_MIN_WORDS: usize = 4;
pub const STATEMENT_MAX_WORDS: usize = 60;
pub const STATEMENT_MAX_BYTES: usize = 600;
/// Statements are embedded in fixed batches of 32, in id order.
pub const EMBED_BATCH: usize = 32;
/// N_I: memories (or LLMQ hits) judged / tried per query.
pub const N_I: usize = 4;
/// LLMQ: q2 has 1 to 20 words; the prompt shows at most 5 sources in 6,000 characters.
pub const Q2_MAX_WORDS: usize = 20;
pub const LLMQ_MAX_SOURCES: usize = 5;
pub const LLMQ_MAX_CHARS: usize = 6000;

// ── Prompts (verbatim from §A7.3 and §A7.5) ─────────────────────────────────────────────────

/// The system message of both dream calls.
pub const DREAM_SYSTEM: &str = "You read two passages from one person's own notes and files and say what follows from combining them. You use only what the passages say, never outside knowledge.";

/// The generation prompt's user message; `{A}` and `{B}` are the rendered passages.
pub const GEN_TEMPLATE: &str = "Passage A:
{A}

Passage B:
{B}

Do passages A and B mention the same person, place, organisation or thing? It may be named differently in each, for example by a first name in one and a full name in the other. If they do, write ONE new statement that follows only from combining the two passages: it must join a fact from A and a fact from B through that shared person, place, organisation or thing. Name it by the fullest name the passages give. Do not add anything the passages do not say.

Examples:
A: \"The Qorvath survey team stores its readings on the Zentrell server.\" B: \"Zentrell is hosted in the Ulvik data centre.\"
STATEMENT: The Qorvath survey team's readings are stored on the Zentrell server, which is hosted in the Ulvik data centre.
A: \"Tessaly leads the Saturday walks.\" B: \"Tessaly Brathwen works as a pharmacist on Kestle Row.\"
STATEMENT: Tessaly Brathwen, who works as a pharmacist on Kestle Row, leads the Saturday walks.

Reply with exactly one line:
STATEMENT: <one sentence>
If the passages are not about the same person, place, organisation or thing, or combining them gives nothing that neither says alone, reply exactly: NONE";

/// The verification prompt's user message.
pub const VERIFY_TEMPLATE: &str = "Passage A:
{A}

Passage B:
{B}

Statement: {statement}

Is the statement supported by passages A and B taken together? Treat a first name, a surname or a short form in one passage as the same person or thing as a fuller name in the other, unless something in the passages contradicts it. Answer NO if the statement adds a fact that neither passage states, changes a fact, or joins two different people, places or things. Answer with one word: YES or NO.";

/// LLMQ's system message.
pub const LLMQ_SYSTEM: &str =
    "You help a search engine that searches one person's own notes and files. You never answer the question yourself.";

/// LLMQ's user message; `{q}` is the question, `{sources}` the numbered sources.
pub const LLMQ_TEMPLATE: &str = "Question: {q}

The search found these passages:

{sources}

If the passages do not answer the question because it needs a fact about a person, place, organisation or thing that the passages mention but do not give, write ONE short search query that would find that missing fact elsewhere in the notes. Use the names the passages give. Reply with exactly one line:
QUERY: <search query>
If the passages already answer the question, or no follow-up search would help, reply exactly: NONE";

/// Fill the placeholders of `template` in order, each exactly once, never rescanning inserted
/// text (a passage may contain "{B}").
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + values.iter().map(|(_, v)| v.len()).sum::<usize>());
    let mut rest = template;
    for (ph, v) in values {
        let i = rest.find(ph).expect("the placeholder is in the template");
        out.push_str(&rest[..i]);
        out.push_str(v);
        rest = &rest[i + ph.len()..];
    }
    out.push_str(rest);
    out
}

pub fn generation_prompt(a: &str, b: &str) -> String {
    fill(GEN_TEMPLATE, &[("{A}", a), ("{B}", b)])
}

pub fn verification_prompt(a: &str, b: &str, statement: &str) -> String {
    fill(VERIFY_TEMPLATE, &[("{A}", a), ("{B}", b), ("{statement}", statement)])
}

pub fn llmq_prompt(q: &str, sources: &str) -> String {
    fill(LLMQ_TEMPLATE, &[("{q}", q.trim()), ("{sources}", sources)])
}

/// sha256 of the dream's prompts (system, generation, verification), recorded in the digest.
pub fn dream_prompts_sha256() -> String {
    sha256_hex(format!("{DREAM_SYSTEM}\0{GEN_TEMPLATE}\0{VERIFY_TEMPLATE}").as_bytes())
}

/// sha256 of LLMQ's prompts (system, user).
pub fn llmq_prompts_sha256() -> String {
    sha256_hex(format!("{LLMQ_SYSTEM}\0{LLMQ_TEMPLATE}").as_bytes())
}

// ── Parsing (C1, V, LLMQ) ───────────────────────────────────────────────────────────────────

/// What a generation reply says (C1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Generated {
    None,
    Unparsed,
    Statement(String),
    /// A9's structured reply: `same = "yes"` with an empty statement (not kept).
    NoStatement,
}

/// `NONE`, any case, with an optional final period.
fn is_none_line(line: &str) -> bool {
    let t = line.trim();
    let t = t.strip_suffix('.').unwrap_or(t);
    t.eq_ignore_ascii_case("NONE")
}

/// One pair of surrounding quotes removed (straight, curly, single or guillemets).
pub fn strip_quotes(s: &str) -> &str {
    const PAIRS: [(char, char); 5] = [('"', '"'), ('\u{201C}', '\u{201D}'), ('\'', '\''), ('\u{2018}', '\u{2019}'), ('\u{00AB}', '\u{00BB}')];
    for (open, close) in PAIRS {
        if s.chars().count() >= 2 && s.starts_with(open) && s.ends_with(close) {
            return &s[open.len_utf8()..s.len() - close.len_utf8()];
        }
    }
    s
}

/// The rest of the first line that starts with `prefix` (any case), trimmed, one pair of quotes
/// removed. Lines are trimmed before the test.
fn prefixed_line<'a>(reply: &'a str, prefix: &str) -> Option<&'a str> {
    reply.lines().map(str::trim).find_map(|l| {
        let head = l.get(..prefix.len())?;
        head.eq_ignore_ascii_case(prefix).then(|| strip_quotes(l[prefix.len()..].trim()).trim())
    })
}

/// C1: trim the reply; a first non-empty line `NONE` is `none`; else the first line starting with
/// `STATEMENT:` gives the statement, which must have 4 to 60 words (and fit the 600 bytes of
/// `INFR`); anything else is `unparsed`.
pub fn parse_generation(reply: &str) -> Generated {
    let reply = reply.trim();
    if reply.lines().map(str::trim).find(|l| !l.is_empty()).is_some_and(is_none_line) {
        return Generated::None;
    }
    match prefixed_line(reply, "STATEMENT:") {
        Some(s) => {
            let words = s.split_whitespace().count();
            if (STATEMENT_MIN_WORDS..=STATEMENT_MAX_WORDS).contains(&words) && s.len() <= STATEMENT_MAX_BYTES {
                Generated::Statement(s.to_string())
            } else {
                Generated::Unparsed
            }
        }
        None => Generated::Unparsed,
    }
}

/// The verification verdict: the first alphabetic run of the reply, upper-cased.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    No,
    Unparsed,
}

pub fn parse_verification(reply: &str) -> Verdict {
    let first: String = reply.chars().skip_while(|c| !c.is_alphabetic()).take_while(|c| c.is_alphabetic()).collect();
    match first.to_uppercase().as_str() {
        "YES" => Verdict::Yes,
        "NO" => Verdict::No,
        _ => Verdict::Unparsed,
    }
}

/// What an LLMQ reply says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FollowUp {
    None,
    Unparsed,
    Query(String),
}

/// LLMQ's parse: a first non-empty line `NONE` is `none`; else the first line starting with
/// `QUERY:` gives q2, which must have 1 to 20 words and differ from `q` after normalisation;
/// anything else is `unparsed`.
pub fn parse_follow_up(reply: &str, q: &str) -> FollowUp {
    let reply = reply.trim();
    if reply.lines().map(str::trim).find(|l| !l.is_empty()).is_some_and(is_none_line) {
        return FollowUp::None;
    }
    match prefixed_line(reply, "QUERY:") {
        Some(q2) => {
            let words = q2.split_whitespace().count();
            if (1..=Q2_MAX_WORDS).contains(&words) && norm(q2) != norm(q) {
                FollowUp::Query(q2.to_string())
            } else {
                FollowUp::Unparsed
            }
        }
        None => FollowUp::Unparsed,
    }
}

// ── Normalisation and the checks C3, C4 ─────────────────────────────────────────────────────

/// Tokens as the harnesses normalise (`eval/run_eval.py` `norm_tokens`): NFKC, accents stripped
/// (NFKD without combining marks), thousands separators dropped, maximal runs of letters and
/// digits. Case is kept (C3 needs it); compare lower-cased.
pub fn tokens_cased(s: &str) -> Vec<String> {
    let nfkc: String = s.nfkc().collect();
    let chars: Vec<char> = nfkc.nfkd().filter(|c| !is_combining_mark(*c)).collect();
    let digit = |c: &char| c.is_numeric();
    let mut out = vec![];
    let mut cur = String::new();
    for (i, &c) in chars.iter().enumerate() {
        // `(?<=\d),(?=\d{3}(\D|$))`: a thousands separator joins its digits.
        let thousands = c == ','
            && i > 0
            && digit(&chars[i - 1])
            && chars.len() >= i + 4
            && chars[i + 1..i + 4].iter().all(digit)
            && chars.get(i + 4).is_none_or(|n| !digit(n));
        if thousands {
            continue;
        }
        if c.is_alphanumeric() {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The harnesses' normalised text: lower-cased tokens joined by spaces.
pub fn norm(s: &str) -> String {
    tokens_cased(s).iter().map(|t| t.to_lowercase()).collect::<Vec<_>>().join(" ")
}

/// C3, no new names or values: every statement token that contains a digit, and every token of
/// two or more characters that starts with an upper-case letter and is not the statement's first
/// token, occurs among passage A's or B's tokens (title and headings included).
pub fn c3_ok(statement: &str, a: &str, b: &str) -> bool {
    let known: HashSet<String> = tokens_cased(a).into_iter().chain(tokens_cased(b)).map(|t| t.to_lowercase()).collect();
    tokens_cased(statement).iter().enumerate().all(|(i, t)| {
        let value = t.chars().any(char::is_numeric);
        let name = i > 0 && t.chars().count() >= 2 && t.chars().next().is_some_and(char::is_uppercase);
        !(value || name) || known.contains(&t.to_lowercase())
    })
}

fn content_terms(s: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for_each_term(s, |t| {
        out.insert(t.to_string());
    });
    out
}

/// C4, it combines both: the statement has a content term (the lexical index's terms, its
/// stopwords removed) that is in A and not in B, and one that is in B and not in A.
pub fn c4_ok(statement: &str, a: &str, b: &str) -> bool {
    let (ta, tb, ts) = (content_terms(a), content_terms(b), content_terms(statement));
    ts.iter().any(|t| ta.contains(t) && !tb.contains(t)) && ts.iter().any(|t| tb.contains(t) && !ta.contains(t))
}

// ── Passages ────────────────────────────────────────────────────────────────────────────────

/// `s` cut to at most `max` characters, at a word end when one is near, with "…" (the answer
/// prompt's cut).
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(1);
    let cut: String = s.chars().take(keep).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if i >= cut.len() / 2 => cut[..i].trim_end().to_string(),
        _ => cut,
    };
    format!("{cut}…")
}

/// A chunk as the LLM reads it: `"<title> › <heading> › …\n<chunk text>"` (the answer prompt's
/// header without the number), cut to [`PASSAGE_CHARS`]. `None` when the chunk isn't live.
pub fn render_passage(store: &KnowledgeStore, id: u64) -> Option<String> {
    let c = store.chunk(id)?;
    let title = store.source_title(&c.source).map(str::trim).filter(|t| !t.is_empty()).unwrap_or(c.source.as_str());
    let mut head = title.to_string();
    for part in c.heading_path.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        head.push_str(" › ");
        head.push_str(part);
    }
    Some(truncate_chars(&format!("{head}\n{}", c.text.trim()), PASSAGE_CHARS))
}

// ── Candidate pairs (§A7.3) ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    Concept,
    Dense,
}

impl Route {
    pub fn as_u8(self) -> u8 {
        match self {
            Route::Concept => 0,
            Route::Dense => 1,
        }
    }
    pub fn from_u8(x: u8) -> Option<Route> {
        match x {
            0 => Some(Route::Concept),
            1 => Some(Route::Dense),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Route::Concept => "concept",
            Route::Dense => "dense",
        }
    }
}

/// A candidate pair: chunk ids a < b (A is the older memory), its route, the concept group it
/// was reached through (the group's representative concept id and display form), the cosine.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub a: u64,
    pub b: u64,
    pub route: Route,
    pub group: Option<u32>,
    pub group_display: Option<String>,
    pub cos: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Candidates {
    /// In reading order: concept pairs (groups by IDF, then cosine), then dense pairs.
    pub pairs: Vec<Candidate>,
    pub concept: usize,
    pub dense: usize,
    /// Eligible groups, and those that gave at least one cross-source pair.
    pub groups: usize,
    pub groups_with_pairs: usize,
    pub capped_per_group: usize,
    pub duplicate_across_groups: usize,
    pub dense_in_concept: usize,
    pub q90: Option<f32>,
}

fn ordered(x: u64, y: u64) -> (u64, u64) {
    if x <= y {
        (x, y)
    } else {
        (y, x)
    }
}

/// Descending cosine; ties: the lower smaller id, then the lower larger id.
fn by_cos_then_ids(p: &(f32, u64, u64), q: &(f32, u64, u64)) -> std::cmp::Ordering {
    q.0.total_cmp(&p.0).then(p.1.cmp(&q.1)).then(p.2.cmp(&q.2))
}

/// The 90th percentile (nearest rank) of `xs`, which it reorders.
fn nearest_rank(xs: &mut [f32], p: f64) -> Option<f32> {
    if xs.is_empty() {
        return None;
    }
    let rank = ((p * xs.len() as f64).ceil() as usize).clamp(1, xs.len());
    let (_, v, _) = xs.select_nth_unstable_by(rank - 1, |a, b| a.total_cmp(b));
    Some(*v)
}

/// The candidate pairs of `store` (§A7.3 "Candidate pairs", "Order and budget").
pub fn candidates(store: &KnowledgeStore, idx: &ConceptIndex) -> Candidates {
    let chunks = store.chunks();
    let n = chunks.len();
    let mut src_of: HashMap<&str, u32> = HashMap::new();
    let src: Vec<u32> = chunks
        .iter()
        .map(|c| {
            let k = src_of.len() as u32;
            *src_of.entry(c.source.as_str()).or_insert(k)
        })
        .collect();
    let cos_rows = |r: usize, s: usize| dot(store.embedding_row(r), store.embedding_row(s));
    let mut out = Candidates::default();

    // 1. Concept route: A3's eligible groups; all cross-source pairs of a group's chunks, the best
    // 12 by cosine; a pair reached through several groups is kept under the higher-IDF one.
    let mut st = BuildStats::default();
    let groups = eligible_groups(idx, &mut st);
    out.groups = groups.len();
    let mut per_group: Vec<Vec<(f32, u64, u64)>> = Vec::with_capacity(groups.len());
    for g in &groups {
        let rows: Vec<usize> = g
            .rows
            .iter()
            .filter_map(|&r| idx.chunk_ids.get(r as usize).and_then(|&id| store.row_of(id)))
            .collect();
        let mut pairs: Vec<(f32, u64, u64)> = vec![];
        for i in 0..rows.len() {
            for j in i + 1..rows.len() {
                let (r, s) = (rows[i], rows[j]);
                if src[r] == src[s] {
                    continue;
                }
                let (a, b) = ordered(chunks[r].id, chunks[s].id);
                pairs.push((cos_rows(r, s), a, b));
            }
        }
        pairs.sort_by(by_cos_then_ids);
        if pairs.len() > PAIRS_PER_GROUP {
            out.capped_per_group += pairs.len() - PAIRS_PER_GROUP;
            pairs.truncate(PAIRS_PER_GROUP);
        }
        if !pairs.is_empty() {
            out.groups_with_pairs += 1;
        }
        per_group.push(pairs);
    }
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by(|&x, &y| {
        groups[y].idf.total_cmp(&groups[x].idf).then_with(|| idx.concept(groups[x].def.rep).norm.cmp(&idx.concept(groups[y].def.rep).norm))
    });
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    for &g in &order {
        let rep = groups[g].def.rep;
        for &(cos, a, b) in &per_group[g] {
            if !seen.insert((a, b)) {
                out.duplicate_across_groups += 1;
                continue;
            }
            out.pairs.push(Candidate { a, b, route: Route::Concept, group: Some(rep), group_display: Some(idx.concept(rep).display.clone()), cos });
        }
    }
    out.concept = out.pairs.len();

    // 2. Dense route: q90 over all cross-source pairs (exact up to 5,000 chunks, else 10⁶ pairs
    // drawn by a seeded hash); each chunk's 3 nearest chunks of other sources at cos ≥ q90.
    if n >= 2 {
        let mut all: Vec<f32> = vec![];
        if n <= DENSE_EXACT_MAX_CHUNKS {
            for r in 0..n {
                for s in r + 1..n {
                    if src[r] != src[s] {
                        all.push(cos_rows(r, s));
                    }
                }
            }
        } else {
            let h = |i: u64| super::format::splitmix64(A7_SEED.wrapping_add(i));
            let mut i = 0u64;
            while all.len() < DENSE_SAMPLE_PAIRS && i < 8 * DENSE_SAMPLE_PAIRS as u64 {
                let (r, s) = ((h(2 * i) % n as u64) as usize, (h(2 * i + 1) % n as u64) as usize);
                i += 1;
                if r != s && src[r] != src[s] {
                    all.push(cos_rows(r, s));
                }
            }
        }
        out.q90 = nearest_rank(&mut all, DENSE_QUANTILE);
        if let Some(q90) = out.q90 {
            let mut dense: Vec<(f32, u64, u64)> = vec![];
            let mut dense_seen: HashSet<(u64, u64)> = HashSet::new();
            for r in 0..n {
                let mut near: Vec<(f32, u64)> = (0..n).filter(|&s| src[s] != src[r]).map(|s| (cos_rows(r, s), chunks[s].id)).collect();
                near.sort_by(|p, q| q.0.total_cmp(&p.0).then(p.1.cmp(&q.1)));
                for &(cos, id) in near.iter().take(DENSE_NEIGHBOURS) {
                    if cos < q90 {
                        continue;
                    }
                    let (a, b) = ordered(chunks[r].id, id);
                    if seen.contains(&(a, b)) {
                        if dense_seen.insert((a, b)) {
                            out.dense_in_concept += 1;
                        }
                        continue;
                    }
                    if dense_seen.insert((a, b)) {
                        // The pair's cosine as the concept route computes it (smaller row first).
                        let (ra, rb) = (store.row_of(a).unwrap_or(r), store.row_of(b).unwrap_or(r));
                        dense.push((cos_rows(ra.min(rb), ra.max(rb)), a, b));
                    }
                }
            }
            dense.sort_by(by_cos_then_ids);
            out.dense = dense.len();
            out.pairs.extend(dense.into_iter().map(|(cos, a, b)| Candidate { a, b, route: Route::Dense, group: None, group_display: None, cos }));
        }
    }
    out
}

// ── Records ─────────────────────────────────────────────────────────────────────────────────

/// An inference memory (`INFR`): two chunk ids (a < b) and SAGE's statement; no passage text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inference {
    pub id: u32,
    pub a: u64,
    pub b: u64,
    /// [`Route::as_u8`].
    pub route: u8,
    /// The concept route's group: its representative concept id in the store's concept index.
    pub group: Option<u32>,
    pub statement: String,
}

/// A pair's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Outcome {
    None,
    Unparsed,
    C3Fail,
    C4Fail,
    Rejected,
    VerifyUnparsed,
    Kept,
    /// A9 (§A9.4): the structured reply said the passages share an entity but gave no statement.
    NoStatement,
}

impl Outcome {
    pub const ALL: [Outcome; 8] = [
        Outcome::None,
        Outcome::Unparsed,
        Outcome::C3Fail,
        Outcome::C4Fail,
        Outcome::Rejected,
        Outcome::VerifyUnparsed,
        Outcome::Kept,
        Outcome::NoStatement,
    ];
    pub fn as_u8(self) -> u8 {
        self as u8
    }
    pub fn from_u8(x: u8) -> Option<Outcome> {
        Outcome::ALL.get(x as usize).copied()
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::None => "none",
            Outcome::Unparsed => "unparsed",
            Outcome::C3Fail => "c3_fail",
            Outcome::C4Fail => "c4_fail",
            Outcome::Rejected => "rejected",
            Outcome::VerifyUnparsed => "verify_unparsed",
            Outcome::Kept => "kept",
            Outcome::NoStatement => "no_statement",
        }
    }
}

/// One pair read (`IPRS`): both chunk ids, a hash of each rendered passage, the outcome and the
/// kept statement's id in `INFR`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRec {
    pub a: u64,
    pub b: u64,
    pub hash_a: u64,
    pub hash_b: u64,
    pub outcome: u8,
    pub kept: Option<u32>,
}

/// `IPRS`: the dream's A7 `params_hash` (model, digest, options, prompts, parameters) and the pairs
/// read. A different hash invalidates every entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairCache {
    pub params_hash: u64,
    pub pairs: Vec<PairRec>,
}

/// The inference memory as recall reads it.
#[derive(Clone, Debug, Default)]
pub struct InferenceMemory {
    pub mems: Vec<Inference>,
    /// `mems.len() × dim`, rows L2-normalised.
    pub emb: Vec<f32>,
    pub dim: usize,
    pub lex: KeyLex,
}

impl InferenceMemory {
    pub fn is_empty(&self) -> bool {
        self.mems.is_empty()
    }

    pub fn embedding(&self, i: u32) -> &[f32] {
        &self.emb[i as usize * self.dim..(i as usize + 1) * self.dim]
    }

    /// §A7.4 step 2 (as §18.6 step 2 for keys): the best 20 memories by cos(q, statement) and the
    /// best 20 by BM25 over `IFLX`, fused (w = 0.7, min–max over the union; ties: higher cosine,
    /// higher BM25, lower id).
    pub fn fused(&self, query: &str, qn: &[f32]) -> Vec<FusedKey> {
        let n = self.mems.len();
        if n == 0 {
            return vec![];
        }
        let cos: Vec<f32> = (0..n as u32).map(|i| dot(self.embedding(i), qn)).collect();
        fuse(cos, lex_bm25(&self.lex, n, query))
    }

    /// Consistent sections: ids in order, a < b, one embedding and one length per memory.
    pub fn consistent(&self) -> bool {
        self.emb.len() == self.mems.len() * self.dim
            && self.lex.key_len.len() == self.mems.len()
            && self.mems.iter().enumerate().all(|(i, m)| m.id as usize == i && m.a < m.b && Route::from_u8(m.route).is_some())
    }
}

// ── The params hash ─────────────────────────────────────────────────────────────────────────

/// A7's dream `params_hash`: the dream's A3/A5 hash (`base`), every A7 dream parameter, both
/// prompts, the model name and digest and the options. With an A9 prompt set, the set's id,
/// sha256 and `num_predict` values are appended (A7's string, and so A7's hash, is unchanged).
pub fn dream_params_hash(base: u64, model: &str, digest: Option<&str>, options: &Value, set: Option<&PromptSet>) -> u64 {
    let mut s = format!(
        "{base:016x};a7;pairs_per_group={PAIRS_PER_GROUP};dense_k={DENSE_NEIGHBOURS};dense_q={DENSE_QUANTILE};\
         dense_exact={DENSE_EXACT_MAX_CHUNKS};dense_sample={DENSE_SAMPLE_PAIRS};seed={A7_SEED};budget={GEN_BUDGET};\
         calls_max={CALLS_MAX};passage_chars={PASSAGE_CHARS};np_gen={NUM_PREDICT_GEN};np_verify={NUM_PREDICT_VERIFY};\
         words={STATEMENT_MIN_WORDS}..{STATEMENT_MAX_WORDS};bytes={STATEMENT_MAX_BYTES};checks=c1,c3,c4,v;embed_batch={EMBED_BATCH};\
         model={model};digest={};options={options};prompts={}",
        digest.unwrap_or("none"),
        dream_prompts_sha256(),
    );
    if let Some(p) = set {
        s.push(';');
        s.push_str(&p.params_string());
    }
    fnv64(s.as_bytes())
}

/// A7's recall parameters, appended to a search's `params_hash` string for the A7 arms; with an
/// A9 prompt set, the set's parameters follow.
pub fn recall_params_string(arm: &str, set: Option<&PromptSet>) -> String {
    let mut s = format!(
        "a7;arm={arm};n_i={N_I};mem_top=20;fusion_w=0.7;gi3=weakest_returned;trial=decreasing_r;note=both_returned;\
         llmq_np={NUM_PREDICT_LLMQ};q2_words=1..{Q2_MAX_WORDS};llmq_sources={LLMQ_MAX_SOURCES};llmq_chars={LLMQ_MAX_CHARS};\
         llmq_prompts={}",
        llmq_prompts_sha256()
    );
    if let Some(p) = set {
        s.push(';');
        s.push_str(&p.params_string());
    }
    s
}

// ── DI: the dream phase ─────────────────────────────────────────────────────────────────────

/// What DI reads.
pub struct DiInputs<'a> {
    pub store: &'a KnowledgeStore,
    pub idx: &'a ConceptIndex,
    pub embedder: &'a dyn Embedder,
    /// The store's reranker, for the diagnostic r(statement, A), r(statement, B).
    pub reranker: Option<&'a dyn Reranker>,
    pub llm: &'a dyn A7Llm,
    /// The previous dream's memories and pair cache.
    pub prev_memory: Option<&'a InferenceMemory>,
    pub prev_cache: Option<&'a PairCache>,
    /// The dream's A3/A5 `params_hash`.
    pub base_hash: u64,
    /// False under `--infer-no-store` (the NULL arm).
    pub store_memories: bool,
    /// N_P ([`GEN_BUDGET`]; a smaller value only in tests).
    pub budget: usize,
    /// A9: the prompt set (`--infer-prompts`); `None` is A7's prompts, request bytes and parsing.
    pub prompts: Option<&'a PromptSet>,
}

/// What DI produced.
pub struct DiOutput {
    pub memories: Vec<Inference>,
    pub emb: Vec<f32>,
    pub lex: KeyLex,
    pub cache: PairCache,
    /// The digest's `inference` object.
    pub digest: Value,
    /// `cube.infer.jsonl`: one line per pair read with LLM calls.
    pub log: Vec<Value>,
}

#[derive(Default)]
struct Tally {
    gen: usize,
    verify: usize,
    prompt_tokens: u64,
    gen_tokens: u64,
    llm_ms: u64,
}

impl Tally {
    fn add(&mut self, r: &LlmReply) {
        self.prompt_tokens += r.prompt_tokens.unwrap_or(0);
        self.gen_tokens += r.generated_tokens.unwrap_or(0);
        self.llm_ms += r.ms;
    }
}

fn reply_json(r: &LlmReply) -> Value {
    json!({"reply": r.text, "ms": r.ms, "prompt_tokens": r.prompt_tokens, "generated_tokens": r.generated_tokens,
           "request_sha256": r.request_sha256})
}

/// One A9 call of `k` (its example turns and schema) with the template filled by `values`.
pub fn call_kind(llm: &dyn A7Llm, k: &prompts::CallKind, values: &[(&str, &str)]) -> Result<LlmReply, String> {
    llm.call_with(&k.system, &k.turns, &k.user_message(values), k.num_predict, Some(&k.schema))
}

/// One pair through C1, C3, C4 and V. Returns the outcome, the statement (when one was parsed)
/// and the log line. An LLM error is returned as `Err` (it stops the dream). With an A9 prompt
/// set, both calls use the set (example turns, `format`) and its structured parsers (§A9.4).
fn read_pair(inp: &DiInputs, c: &Candidate, pa: &str, pb: &str, t: &mut Tally) -> Result<(Outcome, Option<String>, Value), String> {
    let (g, parsed, gfields) = match inp.prompts {
        None => {
            let g = inp.llm.call(DREAM_SYSTEM, &generation_prompt(pa, pb), NUM_PREDICT_GEN)?;
            let p = parse_generation(&g.text);
            (g, p, None)
        }
        Some(set) => {
            let g = call_kind(inp.llm, &set.generation, &[("A", pa), ("B", pb)])?;
            let (p, f) = prompts::parse_generation(&set.generation, &g.text);
            (g, p, f)
        }
    };
    t.gen += 1;
    t.add(&g);
    let mut line = json!({"pair": [c.a, c.b], "route": c.route.as_str(), "group": c.group_display, "cos": c.cos,
                          "generate": reply_json(&g), "statement": null, "verify": null, "rerank": null});
    if inp.prompts.is_some() {
        line["generate"]["fields"] = json!(gfields);
    }
    let statement = match parsed {
        Generated::None => return Ok((Outcome::None, None, done(line, Outcome::None))),
        Generated::Unparsed => return Ok((Outcome::Unparsed, None, done(line, Outcome::Unparsed))),
        Generated::NoStatement => return Ok((Outcome::NoStatement, None, done(line, Outcome::NoStatement))),
        Generated::Statement(s) => s,
    };
    line["statement"] = json!(statement);
    if !c3_ok(&statement, pa, pb) {
        return Ok((Outcome::C3Fail, Some(statement), done(line, Outcome::C3Fail)));
    }
    if !c4_ok(&statement, pa, pb) {
        return Ok((Outcome::C4Fail, Some(statement), done(line, Outcome::C4Fail)));
    }
    let (v, verdict, vfields) = match inp.prompts {
        None => {
            let v = inp.llm.call(DREAM_SYSTEM, &verification_prompt(pa, pb, &statement), NUM_PREDICT_VERIFY)?;
            let p = parse_verification(&v.text);
            (v, p, None)
        }
        Some(set) => {
            let v = call_kind(inp.llm, &set.verification, &[("A", pa), ("B", pb), ("statement", &statement)])?;
            let (p, f) = prompts::parse_verification(&set.verification, &v.text);
            (v, p, Some(f))
        }
    };
    t.verify += 1;
    t.add(&v);
    line["verify"] = reply_json(&v);
    if let Some(f) = vfields {
        line["verify"]["fields"] = json!(f);
    }
    let outcome = match verdict {
        Verdict::Yes => Outcome::Kept,
        Verdict::No => Outcome::Rejected,
        Verdict::Unparsed => Outcome::VerifyUnparsed,
    };
    // The cross-encoder is a diagnostic only, never a gate.
    if let Some(rr) = inp.reranker {
        line["rerank"] = match rr.score(&statement, &[pa, pb]) {
            Ok(s) if s.len() == 2 => json!({"a": s[0], "b": s[1]}),
            Ok(_) | Err(_) => json!({"error": "the reranker failed"}),
        };
    }
    Ok((outcome, Some(statement), done(line, outcome)))
}

fn done(mut line: Value, o: Outcome) -> Value {
    line["outcome"] = json!(o.as_str());
    line
}

/// Run DI. `Err` carries an LLM or embedding error (the dream stops; nothing is saved).
pub fn run_di(inp: &DiInputs) -> Result<DiOutput, String> {
    let t_all = Instant::now();
    let store = inp.store;
    let cands = candidates(store, inp.idx);
    let model = inp.llm.model();
    let digest_str = inp.llm.model_digest();
    let options = inp.llm.options();
    let ph = dream_params_hash(inp.base_hash, &model, digest_str.as_deref(), &options, inp.prompts);

    // The cache, valid only under the same params_hash; kept statements come from the previous INFR.
    let prev_statements: HashMap<u32, &str> =
        inp.prev_memory.map(|m| m.mems.iter().map(|x| (x.id, x.statement.as_str())).collect()).unwrap_or_default();
    let cache: HashMap<(u64, u64), &PairRec> = match inp.prev_cache {
        Some(c) if c.params_hash == ph => c.pairs.iter().map(|p| ((p.a, p.b), p)).collect(),
        _ => HashMap::new(),
    };

    let mut tally = Tally::default();
    let mut read: Vec<(usize, u64, u64, Outcome, Option<String>)> = vec![]; // (candidate, hash a, hash b, outcome, kept statement)
    let mut log: Vec<Value> = vec![];
    let mut counts: HashMap<Outcome, usize> = HashMap::new();
    let (mut cached_pairs, mut pairs_left) = (0usize, 0usize);
    let (mut device_first, mut device_last) = (Value::Null, Value::Null);
    for (ci, c) in cands.pairs.iter().enumerate() {
        let (Some(pa), Some(pb)) = (render_passage(store, c.a), render_passage(store, c.b)) else { continue };
        let (ha, hb) = (fnv64(pa.as_bytes()), fnv64(pb.as_bytes()));
        if let Some(rec) = cache.get(&(c.a, c.b)).filter(|r| r.hash_a == ha && r.hash_b == hb) {
            let outcome = Outcome::from_u8(rec.outcome);
            let kept = match (outcome, rec.kept) {
                (Some(Outcome::Kept), Some(id)) => prev_statements.get(&id).map(|s| Some(s.to_string())),
                (Some(Outcome::Kept), None) => None,
                (Some(_), _) => Some(None),
                (None, _) => None,
            };
            if let (Some(o), Some(kept)) = (outcome, kept) {
                cached_pairs += 1;
                *counts.entry(o).or_default() += 1;
                read.push((ci, ha, hb, o, kept));
                continue;
            }
        }
        if tally.gen >= inp.budget {
            pairs_left += 1;
            continue;
        }
        let first = tally.gen == 0;
        let (o, statement, line) = read_pair(inp, c, &pa, &pb, &mut tally)?;
        if first {
            device_first = inp.llm.device();
        }
        *counts.entry(o).or_default() += 1;
        log.push(line);
        read.push((ci, ha, hb, o, if o == Outcome::Kept { statement } else { None }));
    }
    if tally.gen > 0 {
        device_last = inp.llm.device();
    }

    // Memories in pair order; the cache over every pair read.
    let mut memories: Vec<Inference> = vec![];
    let mut cache_out = PairCache { params_hash: ph, pairs: vec![] };
    for (ci, ha, hb, o, statement) in &read {
        let c = &cands.pairs[*ci];
        let kept = statement.as_ref().map(|s| {
            let id = memories.len() as u32;
            memories.push(Inference { id, a: c.a, b: c.b, route: c.route.as_u8(), group: c.group, statement: s.clone() });
            id
        });
        cache_out.pairs.push(PairRec { a: c.a, b: c.b, hash_a: *ha, hash_b: *hb, outcome: o.as_u8(), kept });
    }
    let kept_total = memories.len();
    if !inp.store_memories {
        memories.clear();
        cache_out.pairs.clear();
    }

    // Embed the statements: document side, batches of 32 in id order.
    let t_embed = Instant::now();
    let dim = store.dim();
    let mut emb: Vec<f32> = Vec::with_capacity(memories.len() * dim);
    for batch in memories.chunks(EMBED_BATCH) {
        let refs: Vec<&str> = batch.iter().map(|m| m.statement.as_str()).collect();
        let vs = inp.embedder.embed_documents(&refs).map_err(|e| format!("could not embed the inference statements: {e}"))?;
        for mut v in vs {
            if v.len() != dim {
                return Err(format!("a statement embedding has {} dimensions, the store {dim}", v.len()));
            }
            l2_normalize(&mut v);
            emb.extend_from_slice(&v);
        }
    }
    let embed_ms = t_embed.elapsed().as_millis() as u64;
    let texts: Vec<String> = memories.iter().map(|m| m.statement.clone()).collect();
    let lex = key_lexicon(&texts);

    let key = |m: &Inference| (m.a, m.b, m.statement.clone());
    let prev_set: BTreeSet<(u64, u64, String)> = inp.prev_memory.map(|m| m.mems.iter().map(key).collect()).unwrap_or_default();
    let cur_set: BTreeSet<(u64, u64, String)> = memories.iter().map(key).collect();
    let infr_bytes = super::format::enc(&memories);
    let mut outcomes = serde_json::Map::new();
    for o in Outcome::ALL {
        outcomes.insert(o.as_str().into(), json!(counts.get(&o).copied().unwrap_or(0)));
    }
    let digest = json!({
        "enabled": true,
        "stored": inp.store_memories,
        "model": model,
        "model_digest": digest_str,
        "options": options,
        "prompts_sha256": inp.prompts.map(|p| p.sha256.clone()).unwrap_or_else(dream_prompts_sha256),
        "prompt_set": inp.prompts.map(PromptSet::record),
        "params_hash": format!("{ph:016x}"),
        "device": {"first_call": device_first, "last_call": device_last},
        "candidates": {"concept": cands.concept, "dense": cands.dense, "total": cands.pairs.len(), "groups": cands.groups,
                       "groups_with_pairs": cands.groups_with_pairs, "capped_per_group": cands.capped_per_group,
                       "duplicate_across_groups": cands.duplicate_across_groups, "dense_in_concept": cands.dense_in_concept,
                       "q90": cands.q90},
        "budget": {"pairs": inp.budget, "calls_max": 2 * inp.budget, "bound": pairs_left > 0, "pairs_left": pairs_left},
        "calls": {"generate": tally.gen, "verify": tally.verify, "total": tally.gen + tally.verify, "cached_pairs": cached_pairs,
                  "pairs_read": read.len()},
        "outcomes": Value::Object(outcomes),
        "memories": {"kept": kept_total, "total": memories.len(), "new": cur_set.difference(&prev_set).count(),
                     "removed": prev_set.difference(&cur_set).count(),
                     "set_hash": format!("{:016x}", super::format::checksum(&infr_bytes))},
        "tokens": {"prompt": tally.prompt_tokens, "generated": tally.gen_tokens},
        "seconds": {"total": t_all.elapsed().as_secs_f64(), "llm": tally.llm_ms as f64 / 1000.0, "embed": embed_ms as f64 / 1000.0},
        "load_avg": crate::corrections::dream::loadavg(),
    });
    Ok(DiOutput { memories, emb, lex, cache: cache_out, digest, log })
}
