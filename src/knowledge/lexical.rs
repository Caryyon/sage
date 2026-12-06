//! BM25 lexical index over chunk text, document title and heading path.
//!
//! Built in memory when a [`super::Retriever`] is constructed (nothing persisted). Rows are the
//! store's chunk rows, so a row number means the same chunk in the store and in the index.
//!
//! Tokenizer ([`tokenize`]): lowercase; split on non-alphanumerics; drop a small English
//! stopword list; keep numeric tokens. Identifiers are findable both as parts and joined: a run
//! of alphanumerics glued by `- . / : _` (e.g. `KST-409`, `v2.3`, `10.0.0.12`, `8443/tcp`) also
//! yields the whole run (`kst-409`, `v2.3`, `10.0.0.12`, `8443/tcp`), and, when it is glued only
//! by `-`/`_`, the concatenation too (`kst409`), so `KST409` finds `KST-409`. Text in scripts
//! written without spaces (Han, kana, Thai) is indexed by character and by character pair, so
//! `保险柜` (保 险 柜 保险 险柜) matches inside a longer sentence.
//!
//! Scoring: Okapi BM25 with k1 = 1.2, b = 0.75 and the non-negative IDF
//! `ln(1 + (N − df + 0.5) / (df + 0.5))`. Title and heading terms count as part of each chunk.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use rayon::prelude::*;

use super::chunk::is_cjk;
use super::store::KnowledgeStore;

pub const BM25_K1: f32 = 1.2;
pub const BM25_B: f32 = 0.75;

/// Sorted (binary-searched). Short function words only; numbers are never stopwords.
const STOPWORDS: &[&str] = &[
    "a", "about", "after", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be", "been", "but",
    "by", "can", "could", "d", "did", "do", "does", "for", "from", "had", "has", "have", "he", "her", "his",
    "how", "i", "if", "in", "into", "is", "it", "its", "ll", "m", "me", "my", "of", "on", "or", "our", "re",
    "s", "she", "should", "so", "t", "than", "that", "the", "their", "them", "then", "there", "these",
    "they", "this", "those", "to", "ve", "was", "we", "were", "what", "when", "where", "which", "who",
    "whom", "why", "will", "with", "would", "you", "your",
];

/// Characters that glue alphanumeric parts into one identifier.
fn is_connector(c: char) -> bool {
    matches!(c, '-' | '.' | '/' | ':' | '_')
}

/// Terms longer than this (bytes) are not indexed (base64 blobs and the like).
const MAX_TERM_LEN: usize = 80;

pub fn is_stopword(term: &str) -> bool {
    // Every stopword is at most 6 bytes; most content words are longer.
    term.len() <= 6 && STOPWORDS.binary_search(&term).is_ok()
}

#[inline]
fn push_lower(out: &mut String, c: char) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
    } else {
        out.extend(c.to_lowercase());
    }
}

/// Call `f` for every index term of `text`, in order, duplicates included.
pub fn for_each_term(text: &str, mut f: impl FnMut(&str)) {
    let mut part = String::new();
    let mut scratch = String::new();
    // The current span: alphanumerics glued by connectors, from the first to the last
    // alphanumeric (trailing connectors excluded).
    let mut span_start: Option<usize> = None;
    let mut span_end = 0usize;
    let mut parts = 0usize;
    let mut span_dash_only = true;
    // Connectors seen since the last alphanumeric (they count only if another part follows).
    let mut pending = false;
    let mut pending_non_dash = false;

    #[inline]
    fn finish_part(part: &mut String, parts: &mut usize, f: &mut dyn FnMut(&str)) {
        if !part.is_empty() {
            *parts += 1;
            if part.len() <= MAX_TERM_LEN && !is_stopword(part) {
                f(part);
            }
            part.clear();
        }
    }

    let mut end_span = |start: Option<usize>, end: usize, parts: usize, dash_only: bool, f: &mut dyn FnMut(&str)| {
        let Some(start) = start else { return };
        if parts < 2 || end - start > MAX_TERM_LEN {
            return;
        }
        scratch.clear();
        for c in text[start..end].chars() {
            push_lower(&mut scratch, c);
        }
        f(&scratch);
        if dash_only {
            scratch.retain(|c| c != '-' && c != '_');
            f(&scratch);
        }
    };

    // Scripts written without spaces (Han, kana, Thai): every character is a term, and so is
    // every pair of adjacent characters, so a query word of two or three characters matches
    // inside a longer run of text.
    let mut prev_cjk: Option<char> = None;
    let mut pair = String::new();
    for (i, c) in text.char_indices() {
        if !c.is_ascii() && is_cjk(c) {
            finish_part(&mut part, &mut parts, &mut f);
            end_span(span_start, span_end, parts, span_dash_only, &mut f);
            span_start = None;
            parts = 0;
            span_dash_only = true;
            pending = false;
            pending_non_dash = false;
            let mut buf = [0u8; 4];
            f(c.encode_utf8(&mut buf));
            if let Some(p) = prev_cjk {
                pair.clear();
                pair.push(p);
                pair.push(c);
                f(&pair);
            }
            prev_cjk = Some(c);
            continue;
        }
        prev_cjk = None;
        let alnum = if c.is_ascii() { c.is_ascii_alphanumeric() } else { c.is_alphanumeric() };
        if alnum {
            if span_start.is_none() {
                span_start = Some(i);
            }
            if pending {
                span_dash_only &= !pending_non_dash;
                pending = false;
                pending_non_dash = false;
            }
            push_lower(&mut part, c);
            span_end = i + c.len_utf8();
        } else if span_start.is_some() && is_connector(c) {
            finish_part(&mut part, &mut parts, &mut f);
            pending = true;
            pending_non_dash |= c != '-' && c != '_';
        } else {
            finish_part(&mut part, &mut parts, &mut f);
            end_span(span_start, span_end, parts, span_dash_only, &mut f);
            span_start = None;
            parts = 0;
            span_dash_only = true;
            pending = false;
            pending_non_dash = false;
        }
    }
    finish_part(&mut part, &mut parts, &mut f);
    end_span(span_start, span_end, parts, span_dash_only, &mut f);
}

/// All index terms of `text`, in order, duplicates included.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for_each_term(text, |t| out.push(t.to_string()));
    out
}

// ── Hashing ──────────────────────────────────────────────────────────────────────────────────

/// FxHash (rustc's hasher): fast, not DoS-resistant. Keys here are our own index terms.
#[derive(Default, Clone, Copy)]
pub(crate) struct FxHasher {
    hash: u64,
}

const FX_SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl FxHasher {
    #[inline]
    fn add(&mut self, w: u64) {
        self.hash = (self.hash.rotate_left(5) ^ w).wrapping_mul(FX_SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.add(u64::from_le_bytes(*c));
        }
        if !rest.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(buf) ^ ((rest.len() as u64) << 56));
        }
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }
}

pub(crate) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// Well-mixed 64-bit hash of a term (top bits pick the shard).
pub(crate) fn term_hash(t: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write(t.as_bytes());
    let mut x = h.finish() ^ (t.len() as u64);
    // splitmix64 finaliser
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

const SHARD_BITS: u32 = 6;
const SHARDS: usize = 1 << SHARD_BITS;

#[inline]
fn shard_of(hash: u64) -> usize {
    (hash >> (64 - SHARD_BITS)) as usize
}

// ── Index ────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
struct Posting {
    doc: u32,
    tf: u32,
}

#[derive(Default)]
struct Shard {
    terms: FxMap<Box<str>, u32>,
    postings: Vec<Vec<Posting>>,
}

/// The text fields of one indexed row.
pub struct DocFields<'a> {
    pub text: &'a str,
    pub title: &'a str,
    pub heading_path: &'a [String],
}

/// An in-memory BM25 index.
pub struct LexicalIndex {
    shards: Vec<Shard>,
    /// Per-row length normaliser `k1 · (1 − b + b · dl / avgdl)`.
    norm: Vec<f32>,
    doc_len: Vec<u32>,
    avg_len: f32,
}

/// Rows tokenized per parallel task. Each block scatters its rows' unique terms into
/// per-shard lists while they are hot in cache, so the shard phase reads only its own lists.
const BLOCK_ROWS: usize = 512;

/// The unique terms of a block of rows, bucketed by shard.
struct BlockTerms {
    /// Term text, one copy per (row, term).
    buf: String,
    /// Per shard: (start in `buf`, byte length, row, term frequency).
    shards: Vec<Vec<(u32, u32, u32, u32)>>,
    doc_len: Vec<u32>,
}

/// Count one occurrence of `t` in the current row.
fn add_term(buf: &mut String, row_terms: &mut Vec<(u64, u32, u32, u32)>, seen: &mut FxMap<u64, u32>, t: &str) {
    let h = term_hash(t);
    if let Some(&i) = seen.get(&h) {
        let e = &mut row_terms[i as usize];
        if &buf[e.1 as usize..e.2 as usize] == t {
            e.3 += 1;
            return;
        }
        // 64-bit hash collision inside one row: fall back to a scan.
        if let Some(e) = row_terms.iter_mut().find(|e| e.0 == h && &buf[e.1 as usize..e.2 as usize] == t) {
            e.3 += 1;
            return;
        }
    }
    let start = buf.len() as u32;
    buf.push_str(t);
    seen.entry(h).or_insert(row_terms.len() as u32);
    row_terms.push((h, start, buf.len() as u32, 1));
}

/// Query terms resolved against an index.
#[derive(Clone, Debug)]
pub struct QueryTerms {
    /// Unique query terms with their IDF (terms absent from the index get the maximum IDF).
    pub terms: Vec<QueryTerm>,
    /// Sum of all query-term IDFs (the denominator of coverage).
    pub total_idf: f32,
}

#[derive(Clone, Debug)]
pub struct QueryTerm {
    pub term: String,
    pub idf: f32,
    /// Number of rows containing the term.
    pub df: usize,
    loc: Option<(usize, u32)>,
}

/// Scores of every row for one query.
pub struct LexicalScores {
    /// BM25 score per row (0 for rows sharing no term with the query).
    pub bm25: Vec<f32>,
    /// Sum of IDF of the query terms each row contains.
    pub matched_idf: Vec<f32>,
    pub total_idf: f32,
    /// Rows with a positive score, best first (ties by row).
    pub ranked: Vec<(usize, f32)>,
}

impl LexicalScores {
    /// IDF-weighted fraction of the query's terms present in `row`; `None` if the query has no
    /// index terms (e.g. only stopwords).
    pub fn coverage(&self, row: usize) -> Option<f32> {
        (self.total_idf > 0.0).then(|| (self.matched_idf[row] / self.total_idf).clamp(0.0, 1.0))
    }
}

impl LexicalIndex {
    /// Index every chunk of `store` (chunk text + its document's index title + heading path;
    /// a note's date is not indexed, see [`crate::knowledge::store::SourceRecord::index_title`]).
    pub fn build(store: &KnowledgeStore) -> Self {
        let chunks = store.chunks();
        let titles: std::collections::HashMap<&str, std::borrow::Cow<'_, str>> =
            store.source_records().iter().map(|s| (s.source.as_str(), s.index_title())).collect();
        Self::build_with(chunks.len(), |i| {
            let c = &chunks[i];
            DocFields { text: &c.text, title: titles.get(c.source.as_str()).map_or("", |t| t.as_ref()), heading_path: &c.heading_path }
        })
    }

    /// Index `n` rows whose fields come from `fields(row)`.
    pub fn build_with<'a, F>(n: usize, fields: F) -> Self
    where
        F: Fn(usize) -> DocFields<'a> + Sync,
    {
        // 1. Tokenize blocks of rows in parallel, bucketing each row's unique terms by shard.
        let blocks: Vec<BlockTerms> = (0..n.div_ceil(BLOCK_ROWS))
            .into_par_iter()
            .map(|b| {
                let rows = b * BLOCK_ROWS..((b + 1) * BLOCK_ROWS).min(n);
                let mut out = BlockTerms {
                    buf: String::new(),
                    shards: (0..SHARDS).map(|_| Vec::new()).collect(),
                    doc_len: Vec::with_capacity(rows.len()),
                };
                let mut seen: FxMap<u64, u32> = FxMap::default();
                let mut row_terms: Vec<(u64, u32, u32, u32)> = Vec::new();
                for row in rows {
                    seen.clear();
                    row_terms.clear();
                    let mut len = 0u32;
                    let fl = fields(row);
                    let mut add = |t: &str| {
                        len += 1;
                        add_term(&mut out.buf, &mut row_terms, &mut seen, t);
                    };
                    for_each_term(fl.text, &mut add);
                    for_each_term(fl.title, &mut add);
                    for h in fl.heading_path {
                        for_each_term(h, &mut add);
                    }
                    for &(h, start, end, tf) in &row_terms {
                        out.shards[shard_of(h)].push((start, end - start, row as u32, tf));
                    }
                    out.doc_len.push(len);
                }
                out
            })
            .collect();

        // 2. Build each shard's postings in parallel, reading blocks in row order (so postings
        //    are sorted by row).
        let shards: Vec<Shard> = (0..SHARDS)
            .into_par_iter()
            .map(|s| {
                let mut shard = Shard::default();
                for blk in &blocks {
                    for &(start, len, row, tf) in &blk.shards[s] {
                        let t = &blk.buf[start as usize..(start + len) as usize];
                        let id = match shard.terms.get(t) {
                            Some(&id) => id,
                            None => {
                                let id = shard.postings.len() as u32;
                                shard.terms.insert(t.into(), id);
                                shard.postings.push(Vec::new());
                                id
                            }
                        };
                        shard.postings[id as usize].push(Posting { doc: row, tf });
                    }
                }
                shard
            })
            .collect();

        let doc_len: Vec<u32> = blocks.iter().flat_map(|b| b.doc_len.iter().copied()).collect();
        drop(blocks);
        let total: u64 = doc_len.iter().map(|&l| l as u64).sum();
        let avg_len = if n == 0 { 0.0 } else { total as f32 / n as f32 };
        let norm = doc_len
            .iter()
            .map(|&l| {
                let rel = if avg_len > 0.0 { l as f32 / avg_len } else { 1.0 };
                BM25_K1 * (1.0 - BM25_B + BM25_B * rel)
            })
            .collect();
        LexicalIndex { shards, norm, doc_len, avg_len }
    }

    pub fn len(&self) -> usize {
        self.doc_len.len()
    }

    pub fn is_empty(&self) -> bool {
        self.doc_len.is_empty()
    }

    /// Number of distinct terms.
    pub fn vocabulary_size(&self) -> usize {
        self.shards.iter().map(|s| s.postings.len()).sum()
    }

    pub fn avg_doc_len(&self) -> f32 {
        self.avg_len
    }

    fn lookup(&self, term: &str) -> Option<(usize, u32)> {
        let s = shard_of(term_hash(term));
        self.shards[s].terms.get(term).map(|&id| (s, id))
    }

    /// Number of rows containing `term` (an already-tokenized term).
    pub fn doc_freq(&self, term: &str) -> usize {
        self.lookup(term).map(|(s, id)| self.shards[s].postings[id as usize].len()).unwrap_or(0)
    }

    fn idf(&self, df: usize) -> f32 {
        let n = self.len() as f32;
        (1.0 + (n - df as f32 + 0.5) / (df as f32 + 0.5)).ln()
    }

    /// Tokenize a query into unique terms with IDF.
    pub fn query_terms(&self, query: &str) -> QueryTerms {
        let mut terms: Vec<QueryTerm> = Vec::new();
        for_each_term(query, |t| {
            if terms.iter().any(|q| q.term == t) {
                return;
            }
            let loc = self.lookup(t);
            let df = loc.map(|(s, id)| self.shards[s].postings[id as usize].len()).unwrap_or(0);
            terms.push(QueryTerm { term: t.to_string(), idf: self.idf(df), df, loc });
        });
        let total_idf = terms.iter().map(|t| t.idf).sum();
        QueryTerms { terms, total_idf }
    }

    /// BM25 and matched-term IDF for every row.
    pub fn score(&self, q: &QueryTerms) -> LexicalScores {
        let n = self.len();
        let mut bm25 = vec![0.0f32; n];
        let mut matched_idf = vec![0.0f32; n];
        let mut touched: Vec<usize> = Vec::new();
        for qt in &q.terms {
            let Some((s, id)) = qt.loc else { continue };
            for p in &self.shards[s].postings[id as usize] {
                let d = p.doc as usize;
                let tf = p.tf as f32;
                if bm25[d] == 0.0 {
                    touched.push(d);
                }
                bm25[d] += qt.idf * tf * (BM25_K1 + 1.0) / (tf + self.norm[d]);
                matched_idf[d] += qt.idf;
            }
        }
        touched.sort_unstable();
        touched.dedup();
        let mut ranked: Vec<(usize, f32)> = touched.into_iter().map(|d| (d, bm25[d])).filter(|x| x.1 > 0.0).collect();
        ranked.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        LexicalScores { bm25, matched_idf, total_idf: q.total_idf, ranked }
    }

    /// The `n` best rows for `query`, best first, as `(row, bm25)`.
    pub fn search(&self, query: &str, n: usize) -> Vec<(usize, f32)> {
        let mut r = self.score(&self.query_terms(query)).ranked;
        r.truncate(n);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unspaced_scripts_are_indexed_by_character_and_pair() {
        assert_eq!(tokenize("保险柜"), vec!["保", "险", "保险", "柜", "险柜"]);
        // A long clause is no longer one (dropped) term: its pieces are searchable.
        let clause = "备用钥匙放在书房的保险柜里面密码是四位数并且每月更换一次以防万一";
        let terms = tokenize(clause);
        assert!(terms.contains(&"保险".to_string()) && terms.contains(&"险柜".to_string()), "{terms:?}");
        // Mixed with Latin identifiers, both survive.
        assert_eq!(tokenize("服务器KST-409重启"), vec!["服", "务", "服务", "器", "务器", "kst", "409", "kst-409", "kst409", "重", "启", "重启"]);
    }

    #[test]
    fn stopwords_are_sorted_for_binary_search() {
        assert!(STOPWORDS.windows(2).all(|w| w[0] < w[1]));
        assert!(is_stopword("the") && is_stopword("your") && !is_stopword("kestrel"));
    }

    #[test]
    fn tokenizer_parts_and_joined_identifiers() {
        assert_eq!(tokenize("The Kestrel API, on port 8443!"), vec!["kestrel", "api", "port", "8443"]);
        assert_eq!(tokenize("Ticket KST-409 is open."), vec!["ticket", "kst", "409", "kst-409", "kst409", "open"]);
        assert_eq!(tokenize("upgrade to v2.3."), vec!["upgrade", "v2", "3", "v2.3"]);
        assert_eq!(tokenize("at 10.0.0.12"), vec!["10", "0", "0", "12", "10.0.0.12"]);
        assert_eq!(tokenize("open 8443/tcp"), vec!["open", "8443", "tcp", "8443/tcp"]);
        assert_eq!(tokenize("KST409"), vec!["kst409"]);
        // A trailing connector (sentence-final period) doesn't change the joined forms.
        assert_eq!(tokenize("see KST-409."), vec!["see", "kst", "409", "kst-409", "kst409"]);
        assert_eq!(tokenize("x_y-z"), vec!["x", "y", "z", "x_y-z", "xyz"]);
        // Mixed connectors: joined form but no concatenation.
        assert_eq!(tokenize("a-b.c"), vec!["b", "c", "a-b.c"]);
        // Leading/trailing connectors are trimmed; apostrophes split.
        assert_eq!(tokenize("-flag- Kestrel's"), vec!["flag", "kestrel"]);
        assert_eq!(tokenize("Ünïcode ÉTÉ"), vec!["ünïcode", "été"]);
        assert!(tokenize("the of and to").is_empty());
    }

    fn index_of(texts: &[&str]) -> LexicalIndex {
        LexicalIndex::build_with(texts.len(), |i| DocFields { text: texts[i], title: "", heading_path: &[] })
    }

    #[test]
    fn exact_identifiers_are_findable_as_parts_and_joined() {
        let texts = [
            "Ticket KST-409 tracks the TLS renewal bug.",
            "Ticket KST-410 tracks the login bug.",
            "The gateway listens on 8443/tcp at 10.0.0.12.",
            "The gateway listens on 9443/udp at 10.0.0.13.",
            "Kestrel v2.3 shipped in March.",
            "Kestrel v2.4 shipped in April.",
        ];
        let idx = index_of(&texts);
        assert_eq!(idx.search("KST-409", 1)[0].0, 0);
        assert_eq!(idx.search("kst409", 1)[0].0, 0);
        assert_eq!(idx.search("which ticket is 409?", 1)[0].0, 0);
        assert_eq!(idx.search("8443/tcp", 1)[0].0, 2);
        assert_eq!(idx.search("port 8443", 1)[0].0, 2);
        assert_eq!(idx.search("10.0.0.12", 1)[0].0, 2);
        assert_eq!(idx.search("10.0.0.13", 1)[0].0, 3);
        assert_eq!(idx.search("v2.3", 1)[0].0, 4);
        assert_eq!(idx.search("what shipped in v2.4", 1)[0].0, 5);
        assert!(idx.search("sourdough bread", 5).is_empty());
    }

    #[test]
    fn bm25_matches_hand_computation() {
        let texts = ["apple apple banana", "banana cherry", "cherry date elder fig"];
        let idx = index_of(&texts);
        let n = 3.0f32;
        let avg = (3.0 + 2.0 + 4.0) / 3.0;
        let idf = |df: f32| (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
        let bm = |tf: f32, dl: f32, df: f32| idf(df) * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * dl / avg));
        let q = idx.query_terms("apple banana");
        let s = idx.score(&q);
        assert!((s.bm25[0] - (bm(2.0, 3.0, 1.0) + bm(1.0, 3.0, 2.0))).abs() < 1e-5);
        assert!((s.bm25[1] - bm(1.0, 2.0, 2.0)).abs() < 1e-5);
        assert_eq!(s.bm25[2], 0.0);
        assert_eq!(s.ranked.iter().map(|r| r.0).collect::<Vec<_>>(), vec![0, 1]);
        // Coverage is IDF-weighted.
        assert!((s.coverage(0).unwrap() - 1.0).abs() < 1e-6);
        let expect = idf(2.0) / (idf(1.0) + idf(2.0));
        assert!((s.coverage(1).unwrap() - expect).abs() < 1e-5);
        assert_eq!(s.coverage(2), Some(0.0));
        // A query of stopwords has no coverage at all.
        let s = idx.score(&idx.query_terms("what is the"));
        assert!(s.ranked.is_empty() && s.coverage(0).is_none());
    }

    #[test]
    fn title_and_headings_are_indexed() {
        let heads = vec!["Deployment".to_string()];
        let idx = LexicalIndex::build_with(2, |i| {
            if i == 0 {
                DocFields { text: "It runs on Fridays.", title: "Project Kestrel", heading_path: &heads }
            } else {
                DocFields { text: "It runs on Mondays.", title: "Garden", heading_path: &[] }
            }
        });
        assert_eq!(idx.search("kestrel deployment", 5), vec![(0, idx.search("kestrel deployment", 1)[0].1)]);
        assert_eq!(idx.doc_freq("fridays"), 1);
        assert_eq!(idx.doc_freq("runs"), 2);
    }

    #[test]
    fn many_rows_index_consistently_across_shards() {
        let texts: Vec<String> = (0..2000).map(|i| format!("row{i} common term{} id-{}", i % 7, i)).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let idx = index_of(&refs);
        assert_eq!(idx.doc_freq("common"), 2000);
        assert_eq!(idx.doc_freq("term3"), (0..2000).filter(|i| i % 7 == 3).count());
        for i in [0usize, 1, 999, 1999] {
            assert_eq!(idx.search(&format!("row{i}"), 1)[0].0, i);
            assert_eq!(idx.search(&format!("id-{i}"), 1)[0].0, i);
        }
    }
}
