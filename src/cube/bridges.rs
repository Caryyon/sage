//! Bridge memories (A3, §18.5–§18.6): pairs of sentences from two sources that the concept
//! index says name the same thing, stored as pointers and judged at query time as one passage.
//!
//! Construction (dream phase DB) is a pure function of the store and the fast layer: concept
//! groups → eligible groups → mentions → at most 2 sentences per (group, source) → cross-source
//! pairs → caps. Only pointers are stored (`BRDG`), with the key embeddings (`BKEM`), a BM25
//! index over the key texts (`BKLX`) and the group table (`BGRP`). A key's text is rebuilt from
//! the store whenever it is needed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::concepts::{ConceptIndex, Kind, HEADER};
use super::correct::sentence_values;
use super::text::{cut_tokens, jaccard, sentences_with_offsets, term_set, terms};
use crate::knowledge::chunk::embed_text_for;
use crate::knowledge::lexical::{for_each_term, LexicalIndex, BM25_B, BM25_K1};
use crate::knowledge::vecmath::dot;
use crate::knowledge::KnowledgeStore;

// The registered bridge parameters (A3 §18.5) live with the other registered parameters, which
// the product records in `params_hash`.
pub use crate::corrections::params::{
    EMBED_BATCH, GROUP_DF_MAX, GROUP_IDF_MIN, HALF_TOKENS, KEYS_PER_GROUP, KEY_FUSION_W, KEY_TOP, MAX_KEYS, MIN_MENTION_TERMS,
    NEAR_DUP,
};

/// A sentence of a chunk: `(chunk id, byte offset, byte length)` in the chunk's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SentPtr {
    pub chunk_id: u64,
    pub start: u32,
    pub len: u32,
}

/// One bridge key (`BRDG`): two sentence pointers, ordered by (chunk id, offset).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub key_id: u32,
    /// Index into the group table.
    pub group: u32,
    pub a: SentPtr,
    pub b: SentPtr,
    pub score: f32,
}

/// A group in `BGRP`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupRec {
    pub norm: String,
    pub display: String,
    pub kind: Kind,
    pub df: u32,
    pub sdf: u32,
    pub idf: f32,
}

/// `BKLX`: term → (key, tf) postings, sorted by term; per-key term counts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeyLex {
    pub terms: Vec<(String, Vec<(u32, u32)>)>,
    pub key_len: Vec<u32>,
}

/// Counts for the digest (§18.4).
#[derive(Clone, Debug, Default, Serialize)]
pub struct BuildStats {
    pub groups_total: usize,
    pub eligible: usize,
    pub used: usize,
    pub excluded: BTreeMap<&'static str, usize>,
    pub mentions: usize,
    pub sentences_selected: usize,
    pub candidate_pairs: usize,
    pub near_duplicate_pairs: usize,
    pub capped_per_group: usize,
    pub duplicate_across_groups: usize,
    pub capped_total: usize,
    pub by_kind: BTreeMap<&'static str, usize>,
    pub llm_calls: usize,
    pub llm_accepted: usize,
    pub llm_rejected: usize,
    pub llm_unparsed: usize,
    pub llm_unreachable: usize,
    pub llm_budget_bound: bool,
}

/// What the exploratory LLM arm says about a candidate key.
pub enum Verdict {
    Accept,
    Reject,
    Unparsed,
    Unreachable,
}

/// The exploratory LLM arm's check of one candidate key: `(key, half A, half B, display form)`.
pub type VerifyFn<'a> = &'a mut dyn FnMut(&Key, &str, &str, &str) -> Verdict;

/// The built keys, before embedding.
pub struct Built {
    pub keys: Vec<Key>,
    pub groups: Vec<GroupRec>,
    pub texts: Vec<String>,
    pub stats: BuildStats,
}

/// One half of a key: the passage format of the retriever, `embed_text_for(title, headings,
/// sentence cut to 48 tokens)`. `None` when the chunk is gone or the span is out of range.
pub fn half_text(store: &KnowledgeStore, p: &SentPtr) -> Option<String> {
    let c = store.chunk(p.chunk_id)?;
    let (s, e) = (p.start as usize, p.start as usize + p.len as usize);
    let sent = c.text.get(s..e)?;
    Some(embed_text_for(store.source_title(&c.source).unwrap_or_default(), &c.heading_path, &cut_tokens(sent, HALF_TOKENS)))
}

/// The key text: half(a) + "\n" + half(b).
pub fn key_text(store: &KnowledgeStore, k: &Key) -> Option<String> {
    Some(format!("{}\n{}", half_text(store, &k.a)?, half_text(store, &k.b)?))
}

struct Mention {
    ptr: SentPtr,
    terms: HashSet<String>,
    score: f32,
}

/// A concept group (§18.5 step 1): its representative concept, its members and its kind.
pub(crate) struct GroupDef {
    pub rep: u32,
    pub members: Vec<u32>,
    pub kind: Kind,
}

/// An eligible group (§18.5 step 2) with its rows (the store rows with a standalone occurrence
/// of a member, in the body or in the title or headings), df, sdf and IDF.
pub(crate) struct Eligible {
    pub def: GroupDef,
    pub rows: Vec<u32>,
    pub df: u32,
    pub sdf: u32,
    pub idf: f32,
}

/// Steps 1–2 of §18.5: the concept groups and the eligible ones, in concept order. Counts go to
/// `st` (`groups_total`, `excluded`, `eligible`). Shared by bridge construction and A7's
/// concept route.
pub(crate) fn eligible_groups(idx: &ConceptIndex, st: &mut BuildStats) -> Vec<Eligible> {
    // 1. Concept groups.
    let mut defs: Vec<GroupDef> = vec![];
    for (c, k) in idx.concepts.iter().enumerate() {
        if k.postings.is_empty() {
            continue;
        }
        let c = c as u32;
        if k.kind == Kind::Phrase {
            let mut members = vec![c];
            for &m in &k.comps {
                let mk = idx.concept(m);
                if mk.name_like && idx.eligible(m) && !mk.ambiguous {
                    members.push(m);
                }
            }
            defs.push(GroupDef { rep: c, members, kind: Kind::Phrase });
        } else if k.kind == Kind::Name && k.name_like && k.phrases.len() == 1 {
            // Belongs to its Phrase's group.
        } else {
            defs.push(GroupDef { rep: c, members: vec![c], kind: k.kind });
        }
    }
    st.groups_total = defs.len();
    // 2. Eligible groups.
    let mut eligible: Vec<Eligible> = vec![];
    for def in defs {
        let rep = idx.concept(def.rep);
        let flags = |f: &dyn Fn(&super::concepts::Concept) -> bool| def.members.iter().any(|&m| f(idx.concept(m)));
        let mut rows: Vec<u32> = def.members.iter().flat_map(|&m| idx.concept(m).postings.iter().copied()).collect();
        rows.sort_unstable();
        rows.dedup();
        let df = rows.len() as u32;
        let sdf = rows.iter().map(|&r| idx.row_source[r as usize]).collect::<HashSet<_>>().len() as u32;
        let idf = idx.idf_df(df);
        let reason = if def.kind == Kind::Number {
            Some("number")
        } else if flags(&|k| k.stop) {
            Some("stop")
        } else if flags(&|k| k.hub) {
            Some("hub")
        } else if flags(&|k| k.ambiguous) {
            Some("ambiguous")
        } else if flags(&|k| k.generic) {
            Some("generic")
        } else if def.kind == Kind::Name && !rep.name_like {
            Some("not_name_like")
        } else if sdf < 2 {
            Some("single_source")
        } else if df > GROUP_DF_MAX {
            Some("hub")
        } else if idf < GROUP_IDF_MIN {
            Some("idf")
        } else {
            None
        };
        match reason {
            Some(r) => *st.excluded.entry(r).or_default() += 1,
            None => eligible.push(Eligible { def, rows, df, sdf, idf }),
        }
    }
    st.eligible = eligible.len();
    eligible
}

/// §7.6's sentence score with A1.11's IDF: Σ idf(w) / √len + 0.5·min(2, #value tokens).
fn sentence_score(lex: &LexicalIndex, s: &str) -> f32 {
    let ts = terms(s);
    if ts.is_empty() {
        return 0.0;
    }
    let n = lex.len() as f32;
    let sum: f32 = ts
        .iter()
        .map(|t| {
            let df = lex.doc_freq(t) as f32;
            (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
        })
        .sum();
    let values = sentence_values(s).0.len().min(2) as f32;
    sum / (ts.len() as f32).sqrt() + 0.5 * values
}

/// Steps 1–7 of §18.5. `verify` is the exploratory LLM arm: called for candidate keys in
/// priority order until `llm_calls` calls were made; only accepted keys are kept.
pub fn build(
    store: &KnowledgeStore,
    idx: &ConceptIndex,
    lex: &LexicalIndex,
    mut verify: Option<(VerifyFn, usize)>,
) -> Built {
    let chunks = store.chunks();
    let mut st = BuildStats::default();
    // 1–2. Concept groups and the eligible ones.
    let eligible = eligible_groups(idx, &mut st);
    // 3–5. Mentions, selection, pairs.
    let mut sent_cache: HashMap<usize, Vec<(usize, String)>> = HashMap::new();
    let mut per_group: Vec<Vec<Key>> = vec![];
    for g in &eligible {
        let members: HashSet<u32> = g.def.members.iter().copied().collect();
        // Mentions per source, in source order.
        let mut by_source: BTreeMap<u32, Vec<Mention>> = BTreeMap::new();
        let mut header_only: BTreeMap<u32, (u64, usize)> = BTreeMap::new(); // source → (chunk id, row)
        let mut body_sources: HashSet<u32> = HashSet::new();
        let mut rows = g.rows.clone();
        rows.sort_by_key(|&r| chunks[r as usize].id);
        for &r in &rows {
            let row = r as usize;
            let src = idx.row_source[row];
            let sents: BTreeSet<u32> = idx.occ[row]
                .iter()
                .filter(|o| o.standalone && members.contains(&o.concept))
                .map(|o| o.sent)
                .collect();
            let body: Vec<u32> = sents.iter().copied().filter(|&s| s != HEADER).collect();
            if !body.is_empty() {
                body_sources.insert(src);
            } else if sents.contains(&HEADER) {
                header_only.entry(src).or_insert((chunks[row].id, row));
            }
            let list = sent_cache.entry(row).or_insert_with(|| {
                sentences_with_offsets(&chunks[row].text).into_iter().map(|(o, s)| (o, s.to_string())).collect()
            });
            for s in body {
                let Some((off, text)) = list.get(s as usize) else { continue };
                let n_terms = terms(text).len();
                if n_terms < MIN_MENTION_TERMS {
                    continue;
                }
                by_source.entry(src).or_default().push(Mention {
                    ptr: SentPtr { chunk_id: chunks[row].id, start: *off as u32, len: text.len() as u32 },
                    terms: term_set(text),
                    score: sentence_score(lex, text),
                });
            }
        }
        for (src, (_, row)) in header_only {
            if body_sources.contains(&src) {
                continue;
            }
            let list = sent_cache.entry(row).or_insert_with(|| {
                sentences_with_offsets(&chunks[row].text).into_iter().map(|(o, s)| (o, s.to_string())).collect()
            });
            if let Some((off, text)) = list.first() {
                if terms(text).len() >= MIN_MENTION_TERMS {
                    by_source.entry(src).or_default().push(Mention {
                        ptr: SentPtr { chunk_id: chunks[row].id, start: *off as u32, len: text.len() as u32 },
                        terms: term_set(text),
                        score: sentence_score(lex, text),
                    });
                }
            }
        }
        let mut selected: Vec<(u32, Vec<Mention>)> = vec![];
        for (src, mut ms) in by_source {
            st.mentions += ms.len();
            ms.sort_by_key(|m| (m.ptr.chunk_id, m.ptr.start));
            let first = ms.remove(0);
            let mut best: Option<Mention> = None;
            for m in ms {
                if jaccard(&m.terms, &first.terms) > NEAR_DUP {
                    continue;
                }
                if best.as_ref().map(|b| m.score > b.score).unwrap_or(true) {
                    best = Some(m);
                }
            }
            let mut sel = vec![first];
            sel.extend(best);
            st.sentences_selected += sel.len();
            selected.push((src, sel));
        }
        // Sources in source order: by their first mention.
        selected.sort_by_key(|(_, sel)| (sel[0].ptr.chunk_id, sel[0].ptr.start));
        let mut keys = vec![];
        for i in 0..selected.len() {
            for j in i + 1..selected.len() {
                for x in &selected[i].1 {
                    for y in &selected[j].1 {
                        st.candidate_pairs += 1;
                        if jaccard(&x.terms, &y.terms) > NEAR_DUP {
                            st.near_duplicate_pairs += 1;
                            continue;
                        }
                        let (a, b) = if (x.ptr.chunk_id, x.ptr.start) <= (y.ptr.chunk_id, y.ptr.start) { (x, y) } else { (y, x) };
                        keys.push(Key { key_id: 0, group: 0, a: a.ptr, b: b.ptr, score: x.score + y.score });
                    }
                }
            }
        }
        // 6a. Per group, the best 32 by key score (ties: lower chunk ids, then offsets).
        keys.sort_by(|p, q| q.score.total_cmp(&p.score).then_with(|| (p.a, p.b).cmp(&(q.a, q.b))));
        if keys.len() > KEYS_PER_GROUP {
            st.capped_per_group += keys.len() - KEYS_PER_GROUP;
            keys.truncate(KEYS_PER_GROUP);
        }
        per_group.push(keys);
    }
    // Group order: decreasing IDF, ties by normalised form.
    let mut order: Vec<usize> = (0..eligible.len()).collect();
    order.sort_by(|&a, &b| {
        eligible[b].idf.total_cmp(&eligible[a].idf).then_with(|| idx.concept(eligible[a].def.rep).norm.cmp(&idx.concept(eligible[b].def.rep).norm))
    });
    // 6b. A sentence pair reached through several groups is kept once, under the group that
    // comes first in that order (higher IDF).
    let mut seen: HashSet<(SentPtr, SentPtr)> = HashSet::new();
    for &g in &order {
        let before = per_group[g].len();
        per_group[g].retain(|k| seen.insert((k.a, k.b)));
        st.duplicate_across_groups += before - per_group[g].len();
    }
    // 6c (and the LLM arm): groups in order, each with its kept keys, until the caps bind.
    let mut out_keys: Vec<Key> = vec![];
    let mut texts: Vec<String> = vec![];
    let mut groups: Vec<GroupRec> = vec![];
    let mut group_slot: HashMap<usize, u32> = HashMap::new();
    let mut total_capped = 0usize;
    for &g in &order {
        for k in std::mem::take(&mut per_group[g]) {
            if out_keys.len() >= MAX_KEYS {
                total_capped += 1;
                continue;
            }
            let Some(text) = key_text(store, &k) else { continue };
            if let Some((f, budget)) = verify.as_mut() {
                if st.llm_calls >= *budget {
                    st.llm_budget_bound = true;
                    continue;
                }
                st.llm_calls += 1;
                let (ha, hb) = (half_text(store, &k.a).unwrap_or_default(), half_text(store, &k.b).unwrap_or_default());
                let display = &idx.concept(eligible[g].def.rep).display;
                match f(&k, &ha, &hb, display) {
                    Verdict::Accept => st.llm_accepted += 1,
                    Verdict::Reject => {
                        st.llm_rejected += 1;
                        continue;
                    }
                    Verdict::Unparsed => {
                        st.llm_unparsed += 1;
                        continue;
                    }
                    Verdict::Unreachable => {
                        st.llm_unreachable += 1;
                        continue;
                    }
                }
            }
            let gi = *group_slot.entry(g).or_insert_with(|| {
                let e = &eligible[g];
                let rep = idx.concept(e.def.rep);
                groups.push(GroupRec { norm: rep.norm.clone(), display: rep.display.clone(), kind: e.def.kind, df: e.df, sdf: e.sdf, idf: e.idf });
                (groups.len() - 1) as u32
            });
            *st.by_kind.entry(eligible[g].def.kind.as_str()).or_default() += 1;
            out_keys.push(Key { key_id: out_keys.len() as u32, group: gi, ..k });
            texts.push(text);
        }
    }
    st.capped_total = total_capped;
    st.used = groups.len();
    Built { keys: out_keys, groups, texts, stats: st }
}

/// `BKLX` over the key texts (`lexical::for_each_term`, duplicates counted).
pub fn key_lexicon(texts: &[String]) -> KeyLex {
    let mut post: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    let mut key_len = Vec::with_capacity(texts.len());
    for (i, t) in texts.iter().enumerate() {
        let mut tf: BTreeMap<String, u32> = BTreeMap::new();
        let mut len = 0u32;
        for_each_term(t, |w| {
            len += 1;
            *tf.entry(w.to_string()).or_default() += 1;
        });
        key_len.push(len);
        for (w, n) in tf {
            post.entry(w).or_default().push((i as u32, n));
        }
    }
    KeyLex { terms: post.into_iter().collect(), key_len }
}

/// The bridge memory as recall reads it.
pub struct BridgeMemory {
    pub keys: Vec<Key>,
    pub groups: Vec<GroupRec>,
    /// `keys.len() × dim`, rows L2-normalised.
    pub emb: Vec<f32>,
    pub dim: usize,
    pub lex: KeyLex,
}

/// One key in fused order.
#[derive(Clone, Debug)]
pub struct FusedKey {
    pub key: u32,
    pub cos: f32,
    pub bm25: f32,
    pub fused: f32,
}

impl BridgeMemory {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn embedding(&self, k: u32) -> &[f32] {
        &self.emb[k as usize * self.dim..(k as usize + 1) * self.dim]
    }

    /// BM25 of `query` over the keys (k1 = 1.2, b = 0.75, the product's IDF).
    pub fn bm25(&self, query: &str) -> Vec<f32> {
        lex_bm25(&self.lex, self.keys.len(), query)
    }

    /// §18.6 step 2: the best 20 keys by cosine and the best 20 by BM25 (positive scores),
    /// fused by the retriever's linear fusion (w = 0.7, min–max over the union; ties: higher
    /// cosine, then higher BM25, then lower key id).
    pub fn fused(&self, query: &str, qn: &[f32]) -> Vec<FusedKey> {
        let n = self.keys.len();
        if n == 0 {
            return vec![];
        }
        let cos: Vec<f32> = (0..n as u32).map(|k| dot(self.embedding(k), qn)).collect();
        let bm = self.bm25(query);
        fuse(cos, bm)
    }
}

/// BM25 of `query` over the `n` texts of `lex` (k1 = 1.2, b = 0.75, the product's IDF): bridge
/// keys, or A7's inference statements.
pub(crate) fn lex_bm25(lex: &KeyLex, n: usize, query: &str) -> Vec<f32> {
    let mut scores = vec![0.0f32; n];
    if n == 0 {
        return scores;
    }
    let total: u64 = lex.key_len.iter().map(|&l| l as u64).sum();
    let avg = total as f32 / n as f32;
    let mut seen: HashSet<String> = HashSet::new();
    for_each_term(query, |t| {
        if !seen.insert(t.to_string()) {
            return;
        }
        let Ok(i) = lex.terms.binary_search_by(|(w, _)| w.as_str().cmp(t)) else { return };
        let post = &lex.terms[i].1;
        let df = post.len() as f32;
        let idf = (1.0 + (n as f32 - df + 0.5) / (df + 0.5)).ln();
        for &(k, tf) in post {
            let tf = tf as f32;
            let rel = if avg > 0.0 { lex.key_len[k as usize] as f32 / avg } else { 1.0 };
            let norm = BM25_K1 * (1.0 - BM25_B + BM25_B * rel);
            scores[k as usize] += idf * tf * (BM25_K1 + 1.0) / (tf + norm);
        }
    });
    scores
}

/// §18.6 step 2's fusion of per-item cosines and BM25 scores (same length, item ids = indices):
/// the best 20 by cosine and the best 20 by BM25 (positive scores), fused linearly (w = 0.7,
/// min–max over the union; ties: higher cosine, then higher BM25, then lower id).
pub(crate) fn fuse(cos: Vec<f32>, bm: Vec<f32>) -> Vec<FusedKey> {
    let n = cos.len();
    let mut by_cos: Vec<u32> = (0..n as u32).collect();
    by_cos.sort_by(|&a, &b| cos[b as usize].total_cmp(&cos[a as usize]).then(a.cmp(&b)));
    by_cos.truncate(KEY_TOP);
    let mut by_bm: Vec<u32> = (0..n as u32).filter(|&k| bm[k as usize] > 0.0).collect();
    by_bm.sort_by(|&a, &b| bm[b as usize].total_cmp(&bm[a as usize]).then(a.cmp(&b)));
    by_bm.truncate(KEY_TOP);
    let mut union: Vec<u32> = by_cos;
    for k in by_bm {
        if !union.contains(&k) {
            union.push(k);
        }
    }
    let mm = |xs: &mut dyn Iterator<Item = f32>| xs.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
    let (dlo, dhi) = mm(&mut union.iter().map(|&k| cos[k as usize]));
    let (llo, lhi) = mm(&mut union.iter().map(|&k| bm[k as usize]));
    let dense = |x: f32| if dhi > dlo { (x - dlo) / (dhi - dlo) } else { 1.0 };
    let lexical = |x: f32| {
        if lhi > llo {
            (x - llo) / (lhi - llo)
        } else if x > 0.0 {
            1.0
        } else {
            0.0
        }
    };
    let mut out: Vec<FusedKey> = union
        .into_iter()
        .map(|k| {
            let (c, b) = (cos[k as usize], bm[k as usize]);
            FusedKey { key: k, cos: c, bm25: b, fused: KEY_FUSION_W * dense(c) + (1.0 - KEY_FUSION_W) * lexical(b) }
        })
        .collect();
    out.sort_by(|a, b| {
        b.fused.total_cmp(&a.fused).then_with(|| b.cos.total_cmp(&a.cos)).then_with(|| b.bm25.total_cmp(&a.bm25)).then(a.key.cmp(&b.key))
    });
    out
}
