//! The Memory Cube, research build only (`--features cube`).
//!
//! What is built is amendment A3 of `docs/research/memory-cube-design.md` (§18), with the
//! implementation readings of amendment A4, and amendment A5 (§20): the bridge gate GB5′
//! (`--cube-gate a5`, [`recall`]) and corrections detector v2 (`--cube-corr a5`, [`correct`]).
//! A3's flags keep A3's behaviour.
//!
//! - [`concepts`]: extractor v2 (§18.2) and the concept index (the fast layer);
//! - [`index`]: `cube.index.bin` (concept index, online supersession records);
//! - [`correct`]: corrections win (CORR, §18.3): the online check and the dream's pass;
//! - [`bridges`]: bridge memories (§18.5) and their retrieval;
//! - [`recall`]: the `corr`, `bridge` and `bridge-corr` arms (§18.3, §18.6);
//! - [`dream`]: the A3 dream (§18.4) and `cube.bin`;
//! - [`format`]: the shared file container (§4.1).
//!
//! The default build has none of this; plain commands never open a cube file (I10), and
//! `knowledge.bin` is never written by cube code (I1).

pub mod bridges;
pub mod concepts;
pub mod correct;
pub mod dream;
pub mod format;
pub mod index;
pub mod recall;
pub mod text;

pub use correct::Detector;
pub use dream::DreamOptions;
pub use recall::{Arm, CubeOptions, Gate, HitCube};

/// A hash of every A3 parameter (and the gate in force), recorded in the files, the digest and
/// each `--cube` search (`params_hash`). With an A3 gate and detector v1 it is A3's hash exactly;
/// with A5's gate or detector v2 it also covers every A5 parameter, the gate and the detector.
pub fn params_hash(gate: recall::Gate, detector: correct::Detector) -> u64 {
    let (floor, delta) = gate.values();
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
        bridges::GROUP_IDF_MIN,
        bridges::GROUP_DF_MAX,
        bridges::MIN_MENTION_TERMS,
        bridges::NEAR_DUP,
        bridges::KEYS_PER_GROUP,
        bridges::MAX_KEYS,
        bridges::HALF_TOKENS,
        bridges::EMBED_BATCH,
        bridges::KEY_TOP,
        bridges::KEY_FUSION_W,
        recall::N_SEEDS,
        recall::L_SEED,
        recall::N_JUDGED,
        floor,
        delta,
    );
    if !gate.is_a5() && detector == correct::Detector::V1 {
        return text::fnv64(p.as_bytes());
    }
    let a5 = format!(
        "{p};a5;gate={};margin_ref=displaced;free_place=-inf;no_logit=+inf;keys_tried=decreasing_r;order=floor,slot,margin;\
         detector={};value_types=port,version,date,time,money,duration,number_with_unit,number_word,weekday,identifier,number,name;\
         thousands=1;date_ranges=1;slots=both_filled;tau={};sent_tokens={};sent_batch={};stem={};stem_min={};cue_pos=sentence|title|heading",
        gate.as_str(),
        detector.version(),
        correct::TAU,
        correct::SENT_TOKENS,
        correct::SENT_BATCH,
        correct::STEM_SUFFIXES.join("|"),
        correct::STEM_MIN_CHARS,
    );
    text::fnv64(a5.as_bytes())
}

#[cfg(test)]
mod tests;
