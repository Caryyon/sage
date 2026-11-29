//! Turning retrieval features into [`Confidence`] levels.
//!
//! Three signals, each mapped to a level by thresholds:
//! 1. **Dense cosine** of the hit, with thresholds per embedder (cosine ranges differ a lot
//!    between models: BGE-small rates unrelated text around 0.5–0.65, MiniLM around 0.0–0.3).
//!    Keyed by embedder-id prefix; the longest matching prefix wins. An embedder without an
//!    entry contributes no dense signal (confidence then rests on lexical evidence).
//! 2. **Lexical coverage**: the IDF-weighted fraction of the query's terms present in the hit
//!    (title and headings included). Only counts when the hit has a positive BM25 score.
//! 3. **Agreement**: the hit is in the top `agreement_max_rank` of both the dense and the
//!    lexical ranking. Agreement raises an already non-None level by one step.
//!
//! A hit's relevance is `max(dense level, lexical level)`, plus one step on agreement (capped at
//! High). The overall confidence of a result is the best relevance among its hits, so `None`
//! (abstain) needs every returned hit to be weak on both signals.
//!
//! **The defaults are provisional**: chosen from the models' published/typical similarity
//! ranges, not yet tuned. They are to be tuned on the dev eval split only (use
//! `Retriever::retrieve_with_features` to dump per-candidate features) and the justifying
//! numbers recorded here. Load overrides from JSON or TOML with [`Calibration::load`]; fields
//! left out keep their defaults (the `dense` table, if given, replaces the default table).
//!
//! ```toml
//! agreement_max_rank = 3
//! [lexical]
//! high = 0.8
//! medium = 0.6
//! low = 0.4
//! [dense."fastembed:bge-small"]
//! high = 0.80
//! medium = 0.72
//! low = 0.65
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
    /// Thresholds on IDF-weighted query-term coverage.
    pub lexical: Thresholds,
    /// A hit ranked within this many places by both retrievers counts as agreement.
    pub agreement_max_rank: usize,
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
        Calibration {
            dense,
            lexical: Thresholds { high: 0.80, medium: 0.60, low: 0.40 },
            agreement_max_rank: 3,
        }
    }
}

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
}

#[derive(Debug)]
pub struct CalibrationError(pub String);

impl std::fmt::Display for CalibrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid calibration: {}", self.0)
    }
}

impl std::error::Error for CalibrationError {}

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
        Ok(self)
    }

    /// Dense thresholds for `embedder_id` (longest matching prefix).
    pub fn dense_for(&self, embedder_id: &str) -> Option<&Thresholds> {
        self.dense
            .iter()
            .filter(|(prefix, _)| embedder_id.starts_with(prefix.as_str()))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, t)| t)
    }

    /// Relevance of one hit. `dense` = the store embedder's thresholds (if any).
    pub fn relevance(&self, dense: Option<&Thresholds>, e: &Evidence) -> Confidence {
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
        };
        // Unrelated on both counts → None, even when ranked first by both.
        assert_eq!(c.relevance(t.as_ref(), &ev(0.55, 0.0, 1, 1)), Confidence::None);
        assert_eq!(c.relevance(t.as_ref(), &ev(0.55, 0.2, 1, 1)), Confidence::None);
        // Either signal alone.
        assert_eq!(c.relevance(t.as_ref(), &ev(0.82, 0.0, 9, 9)), Confidence::High);
        assert_eq!(c.relevance(t.as_ref(), &ev(0.50, 0.65, 9, 9)), Confidence::Medium);
        // Agreement raises a level.
        assert_eq!(c.relevance(t.as_ref(), &ev(0.66, 0.1, 2, 3)), Confidence::Medium);
        assert_eq!(c.relevance(t.as_ref(), &ev(0.66, 0.1, 2, 4)), Confidence::Low);
        // Coverage without a positive BM25 doesn't count; no dense thresholds → lexical only.
        let no_bm25 = Evidence { coverage: Some(1.0), bm25: Some(0.0), ..Default::default() };
        assert_eq!(c.relevance(None, &no_bm25), Confidence::None);
        assert_eq!(c.relevance(None, &ev(0.99, 0.9, 1, 1)), Confidence::High);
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
