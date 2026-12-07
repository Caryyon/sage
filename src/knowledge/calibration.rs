//! Turning retrieval features into [`Confidence`] levels.
//!
//! **With a reranker** ([`crate::knowledge::Retriever::with_reranker`]), a hit it judged gets
//! its relevance from the cross-encoder's score alone, through thresholds per reranker
//! (`rerank` table, keyed by reranker-id prefix). The cross-encoder reads query and passage
//! together, which the signals below only approximate.
//!
//! **Without one** (or for a hit outside the reranked head), three signals, each mapped to a
//! level by thresholds:
//! 1. **Dense cosine** of the hit, with thresholds per embedder (cosine ranges differ a lot
//!    between models: BGE-small rates unrelated text around 0.5–0.65, MiniLM around 0.0–0.3).
//!    Keyed by embedder-id prefix; the longest matching prefix wins. An embedder without an
//!    entry contributes no dense signal (confidence then rests on lexical evidence).
//! 2. **Lexical coverage**: the IDF-weighted fraction of the query's terms present in the hit
//!    (title and headings included). Only counts when the hit has a positive BM25 score.
//! 3. **Agreement**: the hit is in the top `agreement_max_rank` of both the dense and the
//!    lexical ranking. Agreement raises an already non-None level by one step.
//!
//! A hit's relevance is then `max(dense level, lexical level)`, plus one step on agreement
//! (capped at High). The overall confidence of a result is the best relevance among its hits,
//! so `None` (abstain) needs every returned hit to be weak.
//!
//! # Where the numbers come from
//!
//! Tuned on the **dev** eval split only (eval/results/tuning-v0.7.md has every experiment).
//! - jina-reranker-v1-turbo-en: its score is a relevance logit, so `medium` = 0 (p = 0.5) and
//!   `high` = 2 (p ≈ 0.88) are fixed by its meaning. `low` = −1.6 is the one fitted number:
//!   the threshold that abstains on the most unanswerable dev questions at three times the
//!   cost per false abstention, over the plain and the scaled (20 distractor books) dev runs.
//!   On dev the best reranked hit scored −3.0…−2.3 for out-of-domain questions (−1.9…−1.3 with
//!   the books loaded) and ≥ −1.45 for every answerable one. 5-fold CV over dev questions
//!   (stratified): false abstention 0.016 plain / 0.015 scaled, out-of-domain abstention 1.00 /
//!   0.72; in sample 0.000 / 0.000 and 1.00 / 0.60 (before: 0.032 / 0.015 and 1.00 / 0.40).
//!   Near-miss questions (a real entity, an attribute the documents never state) score
//!   −1.4…+1.9, inside the answerable range, so no score threshold abstains on them; the
//!   key-term check below catches most of them instead.
//! - Dense and lexical thresholds: unchanged. Chosen from the models' typical similarity
//!   ranges; with linear fusion and no reranker they abstain on all out-of-domain dev questions
//!   with one false abstention in 62, and no setting separated near-miss questions from
//!   paraphrased answerable ones (CV over dense cosine, cosine relative to the store's
//!   background distribution, coverage, unknown-term mass, agreement and margins).
//!
//! # Key terms (0.9)
//!
//! After the scores, one check that no score makes: a returned hit that lacks one of the
//! question's key terms (a name, code, version or number; see [`super::key_terms`]), or the
//! detail it asks for by name (a phone number, an email address, an amount after "how much
//! ... cost"), gets relevance `None` whatever it scored. "What port does the Falcon API use in
//! staging?" then abstains instead of answering with the Kestrel API's port. `key_terms =
//! false` turns it off. Designed and checked on the `tune` half of `eval/abstain-dev` (search
//! abstained on 1 of 33 near-miss questions before, 23 after; no answerable question lost,
//! hit@5 unchanged); the `holdout` half was run once before and once after: near-miss
//! abstention 2/33 → 22/33, out-of-domain 20/22 → 22/22, false abstention 0 → 0, hit@1 and
//! hit@5 unchanged (eval/results/abstention-v0.9.md).
//!
//! Load overrides from JSON or TOML with [`Calibration::load`]; fields left out keep their
//! defaults (the `dense` and `rerank` tables, if given, replace the default tables).
//!
//! ```toml
//! agreement_max_rank = 3
//! key_terms = true
//! [lexical]
//! high = 0.8
//! medium = 0.6
//! low = 0.4
//! [dense."fastembed:bge-small"]
//! high = 0.80
//! medium = 0.72
//! low = 0.65
//! [rerank."fastembed:jina-reranker-v1-turbo-en"]
//! high = 2.0
//! medium = 0.0
//! low = -1.6
//! ```

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::types::Confidence;

/// Score thresholds: a value ≥ `high` is High, ≥ `medium` Medium, ≥ `low` Low, else None.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thresholds {
    pub high: f32,
    pub medium: f32,
    pub low: f32,
}

impl Thresholds {
    pub fn level(&self, x: f32) -> Confidence {
        if x >= self.high {
            Confidence::High
        } else if x >= self.medium {
            Confidence::Medium
        } else if x >= self.low {
            Confidence::Low
        } else {
            Confidence::None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Calibration {
    /// Dense cosine thresholds keyed by embedder-id prefix (longest prefix wins).
    pub dense: BTreeMap<String, Thresholds>,
    /// Thresholds on a cross-encoder's score, keyed by reranker-id prefix (longest prefix
    /// wins). A hit the reranker judged gets its relevance from these alone.
    pub rerank: BTreeMap<String, Thresholds>,
    /// Thresholds on IDF-weighted query-term coverage.
    pub lexical: Thresholds,
    /// A hit ranked within this many places by both retrievers counts as agreement.
    pub agreement_max_rank: usize,
    /// Key-entity coverage: a returned hit that lacks one of the question's key terms (names,
    /// codes, numbers; see [`super::key_terms`]) is relevance `None`, whatever its scores.
    pub key_terms: bool,
}

impl Default for Calibration {
    fn default() -> Self {
        let mut dense = BTreeMap::new();
        // BGE-small v1.5 compresses similarities into a high band: unrelated passages commonly
        // score 0.5–0.65, relevant ones 0.75+.
        dense.insert("fastembed:bge-small".to_string(), Thresholds { high: 0.80, medium: 0.72, low: 0.65 });
        // all-MiniLM-L6-v2: unrelated ≈ 0.0–0.3, paraphrases 0.6+.
        dense.insert("fastembed:all-minilm".to_string(), Thresholds { high: 0.60, medium: 0.45, low: 0.35 });
        // nomic-embed-text with search_query/search_document prefixes: unrelated ≈ 0.3–0.5.
        dense.insert("ollama:nomic-embed-text".to_string(), Thresholds { high: 0.70, medium: 0.60, low: 0.50 });
        // hash:v1 is a bag of words: cosine ≈ shared-term overlap.
        dense.insert("hash:".to_string(), Thresholds { high: 0.50, medium: 0.30, low: 0.15 });
        let mut rerank = BTreeMap::new();
        // jina-reranker-v1-turbo-en scores are relevance logits: medium from p = 0.5, high from
        // p ≈ 0.88. `low` (below it: abstain) was fitted on the dev split; see the module docs.
        rerank.insert(
            "fastembed:jina-reranker-v1-turbo-en".to_string(),
            Thresholds { high: 2.0, medium: 0.0, low: JINA_TURBO_LOW },
        );
        Calibration {
            dense,
            rerank,
            lexical: Thresholds { high: 0.80, medium: 0.60, low: 0.40 },
            agreement_max_rank: 3,
            key_terms: true,
        }
    }
}

/// Abstention threshold on jina-reranker-v1-turbo-en's logit (see the module docs).
const JINA_TURBO_LOW: f32 = -1.6;

/// The features [`Calibration::relevance`] judges one hit by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Evidence {
    pub dense_cosine: Option<f32>,
    /// 1-based rank among dense candidates.
    pub dense_rank: Option<usize>,
    pub bm25: Option<f32>,
    /// 1-based rank among lexical candidates.
    pub bm25_rank: Option<usize>,
    pub coverage: Option<f32>,
    /// The reranker's score, if it judged this hit.
    pub rerank: Option<f32>,
}

#[derive(Debug)]
pub struct CalibrationError(pub String);

impl std::fmt::Display for CalibrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid calibration: {}", self.0)
    }
}

impl std::error::Error for CalibrationError {}

fn longest_prefix<'a>(table: &'a BTreeMap<String, Thresholds>, id: &str) -> Option<&'a Thresholds> {
    table.iter().filter(|(prefix, _)| id.starts_with(prefix.as_str())).max_by_key(|(prefix, _)| prefix.len()).map(|(_, t)| t)
}

fn step_up(c: Confidence) -> Confidence {
    match c {
        Confidence::None => Confidence::None,
        Confidence::Low => Confidence::Medium,
        Confidence::Medium | Confidence::High => Confidence::High,
    }
}

impl Calibration {
    pub fn from_json(s: &str) -> Result<Self, CalibrationError> {
        serde_json::from_str::<Self>(s).map_err(|e| CalibrationError(e.to_string()))?.validated()
    }

    pub fn from_toml(s: &str) -> Result<Self, CalibrationError> {
        toml::from_str::<Self>(s).map_err(|e| CalibrationError(e.to_string()))?.validated()
    }

    /// Load from a `.json` or `.toml` file.
    pub fn load(path: &Path) -> Result<Self, CalibrationError> {
        let text = std::fs::read_to_string(path).map_err(|e| CalibrationError(format!("{}: {e}", path.display())))?;
        match path.extension().and_then(|e| e.to_str()) {
            Some("json") => Self::from_json(&text),
            Some("toml") => Self::from_toml(&text),
            _ => Err(CalibrationError(format!("{}: expected a .json or .toml file", path.display()))),
        }
    }

    fn validated(self) -> Result<Self, CalibrationError> {
        let check = |name: &str, t: &Thresholds| {
            if !(t.high >= t.medium && t.medium >= t.low) || !t.high.is_finite() || !t.low.is_finite() {
                return Err(CalibrationError(format!("{name}: need high ≥ medium ≥ low, got {t:?}")));
            }
            Ok(())
        };
        check("lexical", &self.lexical)?;
        for (k, t) in &self.dense {
            check(&format!("dense.{k}"), t)?;
        }
        for (k, t) in &self.rerank {
            check(&format!("rerank.{k}"), t)?;
        }
        Ok(self)
    }

    /// Dense thresholds for `embedder_id` (longest matching prefix).
    pub fn dense_for(&self, embedder_id: &str) -> Option<&Thresholds> {
        longest_prefix(&self.dense, embedder_id)
    }

    /// Reranker thresholds for `reranker_id` (longest matching prefix).
    pub fn rerank_for(&self, reranker_id: &str) -> Option<&Thresholds> {
        longest_prefix(&self.rerank, reranker_id)
    }

    /// Relevance of one hit. `dense` = the store embedder's thresholds, `rerank` = the
    /// reranker's (if any). A hit with a rerank score and reranker thresholds is judged by the
    /// reranker alone: it reads query and passage together, which the other signals only
    /// approximate.
    pub fn relevance(&self, dense: Option<&Thresholds>, rerank: Option<&Thresholds>, e: &Evidence) -> Confidence {
        if let (Some(t), Some(s)) = (rerank, e.rerank) {
            return t.level(s);
        }
        let dense_level = match (dense, e.dense_cosine) {
            (Some(t), Some(c)) => t.level(c),
            _ => Confidence::None,
        };
        let lexical_level = match (e.bm25, e.coverage) {
            (Some(b), Some(c)) if b > 0.0 => self.lexical.level(c),
            _ => Confidence::None,
        };
        let base = dense_level.max(lexical_level);
        let agree = |r: Option<usize>| r.is_some_and(|r| r <= self.agreement_max_rank);
        if agree(e.dense_rank) && agree(e.bm25_rank) {
            step_up(base)
        } else {
            base
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_prefix_wins() {
        let mut c = Calibration::default();
        c.dense.insert("fastembed:".into(), Thresholds { high: 0.9, medium: 0.8, low: 0.7 });
        assert_eq!(c.dense_for("fastembed:bge-small-en-v1.5").unwrap().low, 0.65);
        assert_eq!(c.dense_for("fastembed:other").unwrap().low, 0.7);
        assert_eq!(c.dense_for("hash:v1").unwrap().low, 0.15);
        assert!(c.dense_for("unknown:model").is_none());
    }

    #[test]
    fn relevance_combines_signals() {
        let c = Calibration::default();
        let t = c.dense_for("fastembed:bge-small-en-v1.5").copied();
        let ev = |cos: f32, cov: f32, dr: usize, lr: usize| Evidence {
            dense_cosine: Some(cos),
            dense_rank: Some(dr),
            bm25: Some(if cov > 0.0 { 5.0 } else { 0.0 }),
            bm25_rank: (cov > 0.0).then_some(lr),
            coverage: Some(cov),
            rerank: None,
        };
        // Unrelated on both counts → None, even when ranked first by both.
        assert_eq!(c.relevance(t.as_ref(), None, &ev(0.55, 0.0, 1, 1)), Confidence::None);
        assert_eq!(c.relevance(t.as_ref(), None, &ev(0.55, 0.2, 1, 1)), Confidence::None);
        // Either signal alone.
        assert_eq!(c.relevance(t.as_ref(), None, &ev(0.82, 0.0, 9, 9)), Confidence::High);
        assert_eq!(c.relevance(t.as_ref(), None, &ev(0.50, 0.65, 9, 9)), Confidence::Medium);
        // Agreement raises a level.
        assert_eq!(c.relevance(t.as_ref(), None, &ev(0.66, 0.1, 2, 3)), Confidence::Medium);
        assert_eq!(c.relevance(t.as_ref(), None, &ev(0.66, 0.1, 2, 4)), Confidence::Low);
        // Coverage without a positive BM25 doesn't count; no dense thresholds → lexical only.
        let no_bm25 = Evidence { coverage: Some(1.0), bm25: Some(0.0), ..Default::default() };
        assert_eq!(c.relevance(None, None, &no_bm25), Confidence::None);
        assert_eq!(c.relevance(None, None, &ev(0.99, 0.9, 1, 1)), Confidence::High);

        // A reranker's score, when there is one, decides alone: strong dense and lexical
        // evidence doesn't rescue a passage the cross-encoder rejects, and the reverse.
        let r = c.rerank_for("fastembed:jina-reranker-v1-turbo-en").copied();
        assert!(r.is_some());
        let with_rr = |e: Evidence, s: f32| Evidence { rerank: Some(s), ..e };
        assert_eq!(c.relevance(t.as_ref(), r.as_ref(), &with_rr(ev(0.95, 1.0, 1, 1), -3.0)), Confidence::None);
        assert_eq!(c.relevance(t.as_ref(), r.as_ref(), &with_rr(ev(0.40, 0.0, 9, 9), -1.0)), Confidence::Low);
        assert_eq!(c.relevance(t.as_ref(), r.as_ref(), &with_rr(ev(0.40, 0.0, 9, 9), 0.5)), Confidence::Medium);
        assert_eq!(c.relevance(t.as_ref(), r.as_ref(), &with_rr(ev(0.40, 0.0, 9, 9), 2.5)), Confidence::High);
        // Without a score (a hit the reranker didn't judge), or without thresholds for it, the
        // other signals decide.
        assert_eq!(c.relevance(t.as_ref(), r.as_ref(), &ev(0.82, 0.0, 9, 9)), Confidence::High);
        assert_eq!(c.relevance(t.as_ref(), None, &with_rr(ev(0.82, 0.0, 9, 9), -3.0)), Confidence::High);
        assert!(c.rerank_for("fastembed:other-reranker").is_none());
    }

    #[test]
    fn loads_json_and_toml_with_defaults_for_missing_fields() {
        let c = Calibration::from_json(r#"{"lexical": {"high": 0.9, "medium": 0.7, "low": 0.5}}"#).unwrap();
        assert_eq!(c.lexical.low, 0.5);
        assert_eq!(c.dense, Calibration::default().dense);
        assert_eq!(c.agreement_max_rank, 3);

        let toml = "agreement_max_rank = 5\n[dense.\"test:\"]\nhigh = 0.6\nmedium = 0.4\nlow = 0.2\n";
        let c = Calibration::from_toml(toml).unwrap();
        assert_eq!(c.agreement_max_rank, 5);
        assert_eq!(c.dense.len(), 1);
        assert_eq!(c.dense_for("test:bow").unwrap().medium, 0.4);
        assert_eq!(c.lexical, Calibration::default().lexical);

        assert!(Calibration::from_json(r#"{"lexical": {"high": 0.1, "medium": 0.7, "low": 0.5}}"#).is_err());
        assert!(Calibration::from_toml("lexical = 3").is_err());

        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("cal.json");
        std::fs::write(&p, serde_json::to_string(&Calibration::default()).unwrap()).unwrap();
        assert_eq!(Calibration::load(&p).unwrap(), Calibration::default());
        let p = dir.path().join("cal.yaml");
        std::fs::write(&p, "x").unwrap();
        assert!(Calibration::load(&p).is_err());
    }
}
