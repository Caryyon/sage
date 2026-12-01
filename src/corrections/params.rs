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
use super::{target, v3};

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
    let p = a3_string(gate);
    if !gate.a5 && detector == Detector::V1 {
        return text::fnv64(p.as_bytes());
    }
    let a5 = a5_string(&p, gate, detector);
    if detector == Detector::V3 {
        return text::fnv64(v3_string(&a5).as_bytes());
    }
    if detector == Detector::V4 {
        return text::fnv64(v4_string(&v3_string(&a5)).as_bytes());
    }
    text::fnv64(a5.as_bytes())
}

/// A3's string: every A3 parameter and the gate's floor and δ_B.
fn a3_string(gate: &GateParams) -> String {
    format!(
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
    )
}

/// A5's string: A3's followed by every A5 parameter, the gate and the detector.
fn a5_string(p: &str, gate: &GateParams, detector: Detector) -> String {
    format!(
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
    )
}

/// The A6 string (detector v3, design §21; spelled out in the readings note §21.13): A5's string
/// with `detector=3`, followed by every parameter §21 registers. It covers what the records and
/// the stored vectors depend on, and the query-aware application's tables; whether a search
/// applies the records query-aware or statically (`[memory] corrections_application`) is not in
/// it, because the files don't depend on it.
pub fn v3_string(a5: &str) -> String {
    format!(
        "{a5};a6;values={}..{};window={};nearest_value=ties_both;id_shape=lower,digit_runs_0;keyed_ids={};\
         align=one_each|window_overlap>=1,unique_row_col;differing=exactly_one_aligned;exclusive=explicit_old_allowed;\
         attribute=shared_window_term;subject=v2c;names=anchored_in_t|title|heading;modifiers=prev_token_content,absent_other_chunk;\
         days=weekday|weekend|daily,ranges,heading_path;cues={};from_date=1;now_idioms={};explicit_after={};explicit_before={};\
         explicit_reach={};from_x_to_y=after_cue;explicit_of=v1_values;veto_modal={};veto_addition={};veto_exception={};\
         this_only={}+weekday+month;veto_past={};veto_scope=outside_v1_values_and_names;year_range={}..{};years=token,iso,dmy;\
         names_on_v1_values=values_not_names;tau={};select=shared,cos,old_id,t;suspect=dream_only;order=write_seq,second_groups;\
         candidates=concept+stored_top{};svec=old_sentences+new_slots;svec_missing=untargeted;wh={};type_noun_window={};\
         single_statement={};q2_lexical=union;q3=strictly_more;answer_types={}",
        v3::MIN_VALUES,
        v3::MAX_VALUES,
        v3::WINDOW,
        correct::ID_KEYWORDS.join("|"),
        v3::v3_cues().collect::<Vec<_>>().join("|"),
        v3::NOW_IDIOMS.join("|"),
        v3::EXPLICIT_AFTER.join("|"),
        v3::EXPLICIT_BEFORE.join("|"),
        v3::EXPLICIT_REACH,
        v3::VETO_MODAL.join("|"),
        v3::VETO_ADDITION.join("|"),
        v3::VETO_EXCEPTION.join("|"),
        v3::THIS_ONLY_WORDS.join("|"),
        v3::VETO_PAST.join("|"),
        v3::YEAR_MIN,
        v3::YEAR_MAX,
        correct::TAU,
        v3::STORED_CANDIDATES,
        target::WH_WORDS.join("|"),
        target::TYPE_NOUN_WINDOW,
        v3::SEPARATORS.join("|"),
        target::tables_string(),
    )
}

/// The A8 string (detector v4, design §22; spelled out in the readings note §22.10): the v3 string
/// built with `detector=4`, followed by A8's two changes: (d) on windows that only V1 values
/// partition, and (q)'s classes, lists and comparison.
pub fn v4_string(v3: &str) -> String {
    let list = |l: &[(&str, &str)]| l.iter().map(|(e, n)| if e == n { e.to_string() } else { format!("{e}>{n}") }).collect::<Vec<_>>().join("|");
    format!(
        "{v3};a8;attribute=shared_window_plus_term;window_plus=v1_values_partition,names_do_not;select_first=shared_plus;\
         g_windows=a6;q=after_h;q_tokens=outside_v1_values_and_located_names;q_entries=longest_first;\
         q_differ=not_subset|empty_vs_nonempty;q_env={};q_cond={};q_edition={};q_audience={}|under-N|over-N;q_under_over=read_over_v1_values;q_leg={};\
         q_day=h_sets;q_names=located_outside_values_and_cues,not_in_other_sentence,not_own_values,same_head_stem_last_word,\
         neither_contains_other;suspect=a-h,q,j",
        list(&v3::Q_ENV),
        list(&v3::Q_COND),
        list(&v3::Q_EDITION),
        list(&v3::Q_AUDIENCE),
        list(&v3::Q_LEG),
    )
}

/// The hash the product records: detector v2 (CORR5) with the registered gate.
pub fn product_params_hash() -> u64 {
    params_hash(&REGISTERED_GATE, Detector::V2)
}

/// The full v3 string of the registered gate (the readings note §21.13 quotes it).
#[cfg(test)]
pub fn v3_string_for_registered() -> String {
    let g = REGISTERED_GATE;
    let p = a3_string(&g);
    v3_string(&a5_string(&p, &g, Detector::V3))
}

/// The full v4 string of the registered gate (the readings note §22.10 quotes it).
#[cfg(test)]
pub fn v4_string_for_registered() -> String {
    let g = REGISTERED_GATE;
    let p = a3_string(&g);
    v4_string(&v3_string(&a5_string(&p, &g, Detector::V4)))
}

/// The hash a store's corrections files record with `detector` (v2: CORR5's frozen hash; v3:
/// A6's, pinned by a test and named in the readings note §21.13; v4: A8's, §22.10).
pub fn detector_params_hash(detector: Detector) -> u64 {
    params_hash(&REGISTERED_GATE, detector)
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
