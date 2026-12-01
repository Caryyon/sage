//! The registered parameters of the Memory Cube research rounds A3–A5
//! (`docs/research/memory-cube-design.md` §18–§20) and their hash, `params_hash`.
//!
//! Corrections run with exactly the parameters frozen for CORR5's sealed test, so the product
//! records the same hash the research build did (`f19d411e95325ef6` for detector v2 with the
//! registered gate). The hash string covers every parameter A3–A5 registered, including those of
//! the research-only bridge memories and bridge gate, which is why their values live here too:
//! a product build has no bridges, but its hash must still name the frozen configuration.

use super::concepts;
use super::correct::{self, Detector};
use super::text;

// ── Bridge memories (A3 §18.5; research only, recorded in the hash) ─────────────────────────

/// The IDF threshold for a group: idf(G) ≥ ln 10.
pub const GROUP_IDF_MIN: f32 = std::f32::consts::LN_10;
/// HUB applied to the group.
pub const GROUP_DF_MAX: u32 = 64;
/// A mention sentence has at least 4 lexical terms.
pub const MIN_MENTION_TERMS: usize = 4;
/// Near duplicates: token Jaccard > 0.7.
pub const NEAR_DUP: f32 = 0.7;
/// At most 32 keys per group and 20,000 per dream.
pub const KEYS_PER_GROUP: usize = 32;
pub const MAX_KEYS: usize = 20_000;
/// Each half's sentence is cut to at most 48 tokens.
pub const HALF_TOKENS: usize = 48;
/// Keys are embedded in fixed batches of 32, in key order.
pub const EMBED_BATCH: usize = 32;
/// Key retrieval: the best 20 by cosine and the best 20 by BM25, fused with w = 0.7.
pub const KEY_TOP: usize = 20;
pub const KEY_FUSION_W: f32 = 0.7;

// ── Bridge recall (A3 §18.6, A5 §20.2; research only, recorded in the hash) ─────────────────

/// Seeds for `slot()` (§6.2): the top 3 hits with logit ≥ the calibrated `low` boundary.
pub const N_SEEDS: usize = 3;
pub const L_SEED: f32 = -1.6;
/// GB2–GB5.
pub const N_JUDGED: usize = 4;
pub const FLOOR: f32 = -1.6;
pub const DELTA_B: f32 = 0.5;
/// K13's single tightening step (registered in A3).
pub const TIGHT_FLOOR: f32 = 0.0;
pub const TIGHT_DELTA_B: f32 = 1.5;

/// The bridge gate a hash is computed for: its name, GB4's floor, δ_B, and whether it is A5's
/// GB5′. The product records the registered gate's hash (it has no bridges, so no other gate).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateParams {
    pub name: &'static str,
    pub floor: f32,
    pub delta: f32,
    pub a5: bool,
}

/// A3's registered gate (`--cube-gate registered`), the one `cube.index.bin`, `cube.bin` and the
/// product record.
pub const REGISTERED_GATE: GateParams = GateParams { name: "registered", floor: FLOOR, delta: DELTA_B, a5: false };

/// A hash of every A3 parameter and the gate in force, recorded in the files, the digest and each
/// search (`params_hash`). With an A3 gate and detector v1 it is A3's hash exactly
/// (`2899586ac98f19ad`); with A5's gate or detector v2 it also covers every A5 parameter, the gate
/// and the detector. Detector v2 with the registered gate is CORR5's frozen hash,
/// `f19d411e95325ef6`.
pub fn params_hash(gate: &GateParams, detector: Detector) -> u64 {
    let p = format!(
        "a3;extractor={};case_ratio={};hub={};generic={};number_df={};concepts_per_seed={};\
         values={}..{};plain_candidates={};frame_j={};frame_shared={};reconcile={};dream_cos={};keyword_window={};cues={};\
         group_idf={};group_df={};mention_terms={};near_dup={};per_group={};max_keys={};half_tokens={};embed_batch={};\
         key_top={};fusion_w={};seeds={};l_seed={};n_judged={};floor={};delta_b={}",
        concepts::EXTRACTOR_VERSION,
        concepts::CASE_RATIO,
        concepts::HUB_DF,
        concepts::GENERIC_DF,
        concepts::NUMBER_MAX_DF,
        concepts::CONCEPTS_PER_SEED,
        correct::MIN_VALUES,
        correct::MAX_VALUES,
        correct::PLAIN_CANDIDATES,
        correct::FRAME_JACCARD,
        correct::FRAME_SHARED,
        correct::RECONCILE_LIMIT,
        correct::DREAM_COS,
        correct::KEYWORD_WINDOW,
        correct::CUES.join("|"),
        GROUP_IDF_MIN,
        GROUP_DF_MAX,
        MIN_MENTION_TERMS,
        NEAR_DUP,
        KEYS_PER_GROUP,
        MAX_KEYS,
        HALF_TOKENS,
        EMBED_BATCH,
        KEY_TOP,
        KEY_FUSION_W,
        N_SEEDS,
        L_SEED,
        N_JUDGED,
        gate.floor,
        gate.delta,
    );
    if !gate.a5 && detector == Detector::V1 {
        return text::fnv64(p.as_bytes());
    }
    let a5 = format!(
        "{p};a5;gate={};margin_ref=displaced;free_place=-inf;no_logit=+inf;keys_tried=decreasing_r;order=floor,slot,margin;\
         detector={};value_types=port,version,date,time,money,duration,number_with_unit,number_word,weekday,identifier,number,name;\
         thousands=1;date_ranges=1;slots=both_filled;tau={};sent_tokens={};sent_batch={};stem={};stem_min={};cue_pos=sentence|title|heading",
        gate.name,
        detector.version(),
        correct::TAU,
        correct::SENT_TOKENS,
        correct::SENT_BATCH,
        correct::STEM_SUFFIXES.join("|"),
        correct::STEM_MIN_CHARS,
    );
    text::fnv64(a5.as_bytes())
}

/// The hash the product records: detector v2 (CORR5) with the registered gate.
pub fn product_params_hash() -> u64 {
    params_hash(&REGISTERED_GATE, Detector::V2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hashes_are_the_frozen_ones() {
        // A3's hash (R3's runs) and CORR5's frozen hash (eval/research/results/cube-A5.md).
        assert_eq!(format!("{:016x}", params_hash(&REGISTERED_GATE, Detector::V1)), "2899586ac98f19ad");
        assert_eq!(format!("{:016x}", product_params_hash()), "f19d411e95325ef6");
    }
}
