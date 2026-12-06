//! What a supersession record does to a search result: CORR5's corrections step, unchanged
//! (`docs/research/memory-cube-design.md` §18.3 and readings A4.16, §20.3).
//!
//! - Only `Confirmed` records act, and only when both of their chunks are still live.
//! - Only when the search's confidence isn't `none` (I4): a search that abstains is left alone.
//! - A returned hit whose chunk is a record's older chunk is annotated `superseded_by` (the first
//!   such record in application order), whether or not the newer chunk is returned.
//! - If both chunks are returned and the newer one ranks below the older one, the newer one moves
//!   to directly above the older one; the hits between them move down one. Records apply in the
//!   order (newer source's `learned_at`, newer chunk id, older chunk id).
//! - Nothing is inserted or deleted, and the confidence is unchanged (I3): only the order inside
//!   the returned hits changes.

use super::correct::{Record, Status};
use crate::knowledge::{Confidence, KnowledgeStore, RetrievalResult, SupersededBy};

/// What [`apply_records`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    /// `Confirmed` records whose chunks are both live (the ones that could act).
    pub records: usize,
    /// Moves, in application order: (older chunk, newer chunk, from rank, to rank), 1-based.
    pub moved: Vec<(u64, u64, usize, usize)>,
    /// Annotations, in the order of the hits before any move: (hit's chunk, newer chunk).
    pub superseded: Vec<(u64, u64)>,
    /// Detector v3 ([`super::target`]): records whose older chunk was returned, and the slot each
    /// acted with (older chunk, newer chunk, slot); and those whose slots the query didn't target
    /// (they did nothing). Empty for detector v2.
    pub targeted: Vec<(u64, u64, usize)>,
    pub untargeted: Vec<(u64, u64)>,
}

/// `Confirmed` records whose two chunks are live, in application order (newer source's
/// `learned_at`, newer chunk id, older chunk id).
pub fn confirmed_live<'a>(store: &KnowledgeStore, records: &'a [Record]) -> Vec<&'a Record> {
    let live = |id: u64| store.row_of(id).is_some();
    let mut v: Vec<&Record> = records.iter().filter(|r| r.status == Status::Confirmed).collect();
    v.sort_by_key(|r| (r.new_learned_at, r.new, r.old));
    v.retain(|r| live(r.old) && live(r.new));
    v
}

/// The annotation for a hit superseded by `r`: the newer passage, where it is from, and the two
/// sentences of the record.
pub fn superseded_by(store: &KnowledgeStore, r: &Record) -> SupersededBy {
    superseded_by_spans(store, r, r.new_span, r.old_span)
}

/// [`superseded_by`] with the given sentences of the newer and the older chunk (a detector-v3
/// record's targeted slot).
pub fn superseded_by_spans(store: &KnowledgeStore, r: &Record, new_span: (u32, u32), old_span: (u32, u32)) -> SupersededBy {
    let span = |id: u64, (start, len): (u32, u32)| -> String {
        store
            .chunk(id)
            .and_then(|c| c.text.get(start as usize..(start + len) as usize))
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    };
    let (source, title, learned_at) = match store.chunk(r.new) {
        Some(c) => (
            c.source.clone(),
            store.source_title(&c.source).unwrap_or_default().to_string(),
            store.source(&c.source).map(|s| s.learned_at).unwrap_or(r.new_learned_at),
        ),
        None => (String::new(), String::new(), r.new_learned_at),
    };
    SupersededBy {
        chunk_id: r.new,
        source,
        title,
        learned_at,
        statement: span(r.new, new_span),
        updates: span(r.old, old_span),
    }
}

/// Apply `records` to `result` in place (see the module docs). Hits keep every field except
/// `superseded_by`, which is set on superseded hits.
pub fn apply_records(store: &KnowledgeStore, records: &[Record], result: &mut RetrievalResult) -> Applied {
    let conf = confirmed_live(store, records);
    let mut out = Applied { records: conf.len(), ..Applied::default() };
    if result.confidence == Confidence::None || conf.is_empty() {
        return out;
    }
    let hits = &mut result.hits;
    for h in hits.iter_mut() {
        if let Some(r) = conf.iter().find(|r| r.old == h.chunk_id) {
            h.superseded_by = Some(superseded_by(store, r));
            out.superseded.push((h.chunk_id, r.new));
        }
    }
    for r in &conf {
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

/// The 1-based rank of the hit that supersedes `result.hits[i]`, when it is returned too.
pub fn newer_rank(result: &RetrievalResult, i: usize) -> Option<usize> {
    let by = result.hits.get(i)?.superseded_by.as_ref()?.chunk_id;
    result.hits.iter().position(|h| h.chunk_id == by).map(|p| p + 1)
}
