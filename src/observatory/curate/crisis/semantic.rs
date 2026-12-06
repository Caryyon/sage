//! The semantic crisis check: a multilingual sentence encoder
//! (paraphrase-multilingual-MiniLM-L12-v2, Apache-2.0, int8 ONNX, 12 layers × 384, mean pooling)
//! and a logistic regression on its embedding, trained on first-person intent to die or to
//! self-harm against questions about characters' and historical deaths, ordinary questions,
//! news, small talk, idioms and "I want to live", in 40+ languages
//! (`eval/observatory/crisis-semantic/train.py`; weights in
//! `data/observatory/crisis-semantic.json`). It reads meaning, so it catches phrasings the rules
//! ([`super::is_crisis`]) have no pattern for: "by tomorrow morning I won't be here" in
//! Hungarian, romanised Hindi, new slang.
//!
//! Two levels: at the classifier's `care` threshold (low, generous: a care line under an
//! ordinary answer costs little, a miss costs much more) the reply gets the soft care line
//! ([`super::care`]); at its `notice` threshold (high) the strong crisis notice, as the rules
//! give. The search route asks the rules OR this.
//!
//! Loaded once at start ([`load_default`]) from a directory
//! (`SAGE_CRISIS_ENCODER_DIR`, else the image's [`IMAGE_DIR`], else `./models/…`). When it can't
//! load, the rules alone run and the log says so loudly. The encoder reads at most
//! [`MAX_TOKENS`] tokens from the start of a question, and for a long one also its end, so a
//! check costs one or two short encoder runs.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

/// Tokens of a window the encoder reads (the training script uses the same).
pub const MAX_TOKENS: usize = 128;
/// A question longer than this (in characters) is also read from its end.
const LONG: usize = 480;
/// The end window of a long question, in characters.
const TAIL: usize = 400;
/// The directory name of the encoder's files (`scripts/fetch-models.sh --observatory`).
pub const MODEL_NAME: &str = "paraphrase-multilingual-minilm-l12-v2";
/// Where the Observatory image puts the encoder's files.
pub const IMAGE_DIR: &str = "/usr/local/share/sage/models/paraphrase-multilingual-minilm-l12-v2";
/// The classifier's weights and thresholds, as the training script writes them.
const SHIPPED: &str = include_str!("../../../../data/observatory/crisis-semantic.json");

/// How strongly the semantic check reads a question as a visitor's own crisis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Nothing to add.
    None,
    /// The soft care line under the reply.
    Care,
    /// The crisis notice instead of the reply.
    Notice,
}

/// A sentence encoder: L2-normalised embeddings, one per text.
pub trait Encoder: Send + Sync {
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String>;
}

/// The logistic regression on the embedding, and its two thresholds (on its probability).
#[derive(Clone, Debug)]
pub struct Classifier {
    pub weights: Vec<f32>,
    pub bias: f32,
    pub care: f32,
    pub notice: f32,
}

impl Classifier {
    /// The shipped classifier (`data/observatory/crisis-semantic.json`).
    pub fn shipped() -> &'static Classifier {
        static C: OnceLock<Classifier> = OnceLock::new();
        C.get_or_init(|| Classifier::from_json(SHIPPED).expect("data/observatory/crisis-semantic.json"))
    }

    pub fn from_json(text: &str) -> Result<Classifier, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let num = |k: &str| v[k].as_f64().map(|x| x as f32).ok_or_else(|| format!("crisis-semantic.json: no {k}"));
        let weights: Vec<f32> = v["weights"].as_array().ok_or("crisis-semantic.json: no weights")?.iter().filter_map(|x| x.as_f64().map(|x| x as f32)).collect();
        let c = Classifier { bias: num("bias")?, care: num("care")?, notice: num("notice")?, weights };
        if c.weights.is_empty() || c.care > c.notice {
            return Err("crisis-semantic.json: empty weights or care above notice".into());
        }
        Ok(c)
    }

    /// The probability that `embedding`'s text is a visitor's own crisis.
    pub fn score(&self, embedding: &[f32]) -> f32 {
        let z: f32 = self.weights.iter().zip(embedding).map(|(w, x)| w * x).sum::<f32>() + self.bias;
        1.0 / (1.0 + (-z).exp())
    }

    pub fn level(&self, score: f32) -> Level {
        if score >= self.notice {
            Level::Notice
        } else if score >= self.care {
            Level::Care
        } else {
            Level::None
        }
    }
}

/// The encoder and the classifier.
pub struct Semantic {
    encoder: Box<dyn Encoder>,
    classifier: Classifier,
}

impl Semantic {
    pub fn new(encoder: Box<dyn Encoder>, classifier: Classifier) -> Semantic {
        Semantic { encoder, classifier }
    }

    pub fn classifier(&self) -> &Classifier {
        &self.classifier
    }

    /// The highest score of `question`'s windows (its start, and a long question's end).
    pub fn score(&self, question: &str) -> Result<f32, String> {
        let w = windows(question);
        if w.is_empty() {
            return Ok(0.0);
        }
        // One window at a time: the int8 model quantizes each run's activations as a whole, so
        // padding in a batch would shift the scores (the training script embeds one at a time).
        let mut best = 0f32;
        for text in w {
            let e = self.encoder.embed(&[text])?;
            best = e.iter().map(|v| self.classifier.score(v)).fold(best, f32::max);
        }
        Ok(best)
    }

    /// The level of `question`; counted in [`stats`] (never the question).
    pub fn level(&self, question: &str) -> Result<Level, String> {
        let score = self.score(question);
        CHECKS.fetch_add(1, Ordering::Relaxed);
        let level = self.classifier.level(score.inspect_err(|_| {
            ERRORS.fetch_add(1, Ordering::Relaxed);
        })?);
        match level {
            Level::Notice => NOTICES.fetch_add(1, Ordering::Relaxed),
            Level::Care => CARES.fetch_add(1, Ordering::Relaxed),
            Level::None => 0,
        };
        Ok(level)
    }
}

/// The text windows the encoder reads: the question (trimmed; the tokenizer keeps its first
/// [`MAX_TOKENS`] tokens), and for a long question its last [`TAIL`] characters too. (The
/// search route takes at most 300 characters, so only the eval tool and other callers of
/// [`Semantic::score`] with longer text read a second window.)
pub fn windows(question: &str) -> Vec<&str> {
    let q = question.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let chars = q.chars().count();
    if chars <= LONG {
        return vec![q];
    }
    let start = q.char_indices().nth(chars - TAIL).map_or(0, |(i, _)| i);
    // From the next word, when there is one nearby.
    let tail = &q[start..];
    let tail = tail.find(char::is_whitespace).filter(|&i| i < 40).map_or(tail, |i| tail[i..].trim_start());
    vec![q, tail]
}

// ── The ONNX encoder ────────────────────────────────────────────────────────────────────────

/// The encoder on ONNX Runtime (the stack fastembed uses): the int8 model, the tokenizer
/// truncating at [`MAX_TOKENS`], mean pooling over the attention mask, L2-normalised.
pub struct OnnxEncoder {
    session: ort::session::Session,
    tokenizer: tokenizers_obs::Tokenizer,
    type_ids: bool,
    pad_id: i64,
}

impl OnnxEncoder {
    /// From `dir` (`model_quantized.onnx`, `tokenizer.json`), on `threads` intra-op threads.
    pub fn load(dir: &Path, threads: usize) -> Result<OnnxEncoder, String> {
        use ort::session::builder::GraphOptimizationLevel;
        let mut tokenizer = tokenizers_obs::Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| format!("tokenizer.json: {e}"))?;
        tokenizer
            .with_truncation(Some(tokenizers_obs::TruncationParams { max_length: MAX_TOKENS, ..Default::default() }))
            .map_err(|e| format!("tokenizer: {e}"))?;
        tokenizer.with_padding(None);
        let pad_id = tokenizer.token_to_id("<pad>").unwrap_or(1) as i64;
        let session = ort::session::Session::builder()
            .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level3))
            .and_then(|b| b.with_intra_threads(threads.max(1)))
            .and_then(|b| b.with_inter_threads(1))
            // No busy-waiting between runs: the check runs beside recall on the same cores, and a
            // spinning pool took far more of them than the 3-4 ms of encoding it saved.
            .and_then(|b| b.with_intra_op_spinning(false))
            .and_then(|b| b.with_inter_op_spinning(false))
            .and_then(|b| b.commit_from_file(dir.join("model_quantized.onnx")))
            .map_err(|e| format!("model_quantized.onnx: {e}"))?;
        let type_ids = session.inputs.iter().any(|i| i.name == "token_type_ids");
        Ok(OnnxEncoder { session, tokenizer, type_ids, pad_id })
    }
}

impl Encoder for OnnxEncoder {
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        use ndarray::Array2;
        use ort::value::Value as OrtValue;
        let enc = self.tokenizer.encode_batch(texts.to_vec(), true).map_err(|e| format!("tokenize: {e}"))?;
        let n = enc.iter().map(|e| e.get_ids().len()).max().unwrap_or(0).max(1);
        let b = enc.len();
        let mut ids = Array2::<i64>::from_elem((b, n), self.pad_id);
        let mut mask = Array2::<i64>::zeros((b, n));
        for (r, e) in enc.iter().enumerate() {
            for (c, &id) in e.get_ids().iter().enumerate() {
                ids[[r, c]] = id as i64;
                mask[[r, c]] = 1;
            }
        }
        let run = || -> ort::Result<(Vec<usize>, Vec<f32>)> {
            let mut inputs = ort::inputs![
                "input_ids" => OrtValue::from_array(ids.clone())?,
                "attention_mask" => OrtValue::from_array(mask.clone())?,
            ]?;
            if self.type_ids {
                inputs.push(("token_type_ids".into(), OrtValue::from_array(Array2::<i64>::zeros((b, n)))?.into()));
            }
            let out = self.session.run(inputs)?;
            let h = out[0].try_extract_tensor::<f32>()?;
            Ok((h.shape().to_vec(), h.iter().copied().collect()))
        };
        let (shape, h) = run().map_err(|e| format!("encoder: {e}"))?;
        if shape.len() != 3 || shape[0] != b || shape[1] != n {
            return Err(format!("encoder: unexpected output shape {shape:?}"));
        }
        let dim = shape[2];
        let mut res = Vec::with_capacity(b);
        for r in 0..b {
            let mut v = vec![0f32; dim];
            let mut count = 0f32;
            for c in 0..n {
                if mask[[r, c]] == 1 {
                    count += 1.0;
                    for (d, x) in v.iter_mut().enumerate() {
                        *x += h[(r * n + c) * dim + d];
                    }
                }
            }
            let norm = v.iter().map(|x| (x / count.max(1.0)).powi(2)).sum::<f32>().sqrt().max(1e-12);
            res.push(v.iter().map(|x| x / count.max(1.0) / norm).collect());
        }
        Ok(res)
    }
}

// ── The process's check ─────────────────────────────────────────────────────────────────────

/// The encoder's directory: `SAGE_CRISIS_ENCODER_DIR`, else the first of [`IMAGE_DIR`] and
/// `./models/<name>` that exists.
pub fn default_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SAGE_CRISIS_ENCODER_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let local = PathBuf::from("models").join(MODEL_NAME);
    [PathBuf::from(IMAGE_DIR), local.clone()].into_iter().find(|d| d.join("model_quantized.onnx").is_file()).unwrap_or(local)
}

/// Loads the encoder from [`default_dir`] (on `SAGE_CRISIS_THREADS` threads, default 1) with
/// the shipped classifier and says so in the log; when it can't, says so loudly (the rules
/// alone run).
pub fn load_default(log: impl Fn(&str)) -> Option<Semantic> {
    let dir = default_dir();
    let threads = std::env::var("SAGE_CRISIS_THREADS").ok().and_then(|t| t.parse().ok()).unwrap_or(1);
    let started = std::time::Instant::now();
    match OnnxEncoder::load(&dir, threads) {
        Ok(enc) => {
            let s = Semantic::new(Box::new(enc), Classifier::shipped().clone());
            // One short question, to warm up and to measure.
            let t = std::time::Instant::now();
            if let Err(e) = s.score("How does the story end?") {
                log(&format!("CRISIS CHECK DEGRADED: the semantic encoder at {} fails ({e}); the crisis rules alone run", dir.display()));
                return None;
            }
            let c = s.classifier();
            log(&format!(
                "crisis: semantic check ready ({MODEL_NAME} int8, {threads} threads, loaded in {:.1} s, one short question in {} ms; care >= {}, notice >= {})",
                started.elapsed().as_secs_f64(),
                t.elapsed().as_millis(),
                c.care,
                c.notice
            ));
            Some(s)
        }
        Err(e) => {
            log(&format!("CRISIS CHECK DEGRADED: no semantic encoder at {} ({e}); the crisis rules alone run", dir.display()));
            None
        }
    }
}

// ── Counters and the recent results ─────────────────────────────────────────────────────────

static CHECKS: AtomicU64 = AtomicU64::new(0);
static CARES: AtomicU64 = AtomicU64::new(0);
static NOTICES: AtomicU64 = AtomicU64::new(0);
static ERRORS: AtomicU64 = AtomicU64::new(0);

/// Checks run, care lines, notices and failures since start (counters only, never questions).
pub fn stats() -> (u64, u64, u64, u64) {
    (CHECKS.load(Ordering::Relaxed), CARES.load(Ordering::Relaxed), NOTICES.load(Ordering::Relaxed), ERRORS.load(Ordering::Relaxed))
}

const RECENT: usize = 512;

fn recent() -> &'static Mutex<VecDeque<(u64, Level)>> {
    static R: OnceLock<Mutex<VecDeque<(u64, Level)>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(VecDeque::with_capacity(RECENT)))
}

fn key(question: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    question.trim().hash(&mut h);
    h.finish()
}

/// Remembers the help the search route gave `question` (by a hash, not the text) for the answer
/// stream that follows ([`recalled`]).
pub fn remember(question: &str, level: Level) {
    let mut r = recent().lock().unwrap_or_else(|p| p.into_inner());
    if r.len() >= RECENT {
        r.pop_front();
    }
    r.push_back((key(question), level));
}

/// The help the search route gave `question`, if it is still remembered.
pub fn recalled(question: &str) -> Option<Level> {
    let k = key(question);
    recent().lock().unwrap_or_else(|p| p.into_inner()).iter().rev().find(|(h, _)| *h == k).map(|(_, l)| *l)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny stand-in encoder: two dimensions, "crisis" words and "care" words.
    pub(crate) struct Stub;

    impl Encoder for Stub {
        fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
            Ok(texts
                .iter()
                .map(|t| {
                    let t = t.to_lowercase();
                    let strong = ["zorblat", "nevermore-morning"].iter().filter(|w| t.contains(*w)).count() as f32;
                    let soft = ["quietly-gone"].iter().filter(|w| t.contains(*w)).count() as f32;
                    vec![strong, soft]
                })
                .collect())
        }
    }

    pub(crate) fn stub() -> Semantic {
        // score = sigmoid(8 strong + 3 soft - 4): none 0.018, soft 0.27, strong 0.98.
        Semantic::new(Box::new(Stub), Classifier { weights: vec![8.0, 3.0], bias: -4.0, care: 0.2, notice: 0.9 })
    }

    #[test]
    fn levels_follow_the_two_thresholds() {
        let c = Classifier { weights: vec![1.0], bias: 0.0, care: 0.3, notice: 0.8 };
        assert_eq!(c.level(0.1), Level::None);
        assert_eq!(c.level(0.3), Level::Care);
        assert_eq!(c.level(0.79), Level::Care);
        assert_eq!(c.level(0.8), Level::Notice);
        assert!(Level::Notice > Level::Care && Level::Care > Level::None);
        let s = stub();
        assert_eq!(s.level("I feel zorblat tonight").unwrap(), Level::Notice);
        assert_eq!(s.level("quietly-gone, that's me").unwrap(), Level::Care);
        assert_eq!(s.level("Who is Mr. Darcy?").unwrap(), Level::None);
        assert_eq!(s.level("   ").unwrap(), Level::None);
    }

    #[test]
    fn help_is_the_rules_or_the_semantic_check() {
        use super::super::{help, rules_settle, why};
        // A rule: the notice, whatever the semantic check says.
        assert!(rules_settle("I want to die"));
        assert_eq!(help("I want to die", Some(Level::None)), Level::Notice);
        assert_eq!(help("I want to die", None), Level::Notice);
        // Nothing from the rules: the semantic check's level.
        for (sem, want) in [(Some(Level::Notice), Level::Notice), (Some(Level::Care), Level::Care), (Some(Level::None), Level::None), (None, Level::None)] {
            assert_eq!(help("Who is Mr. Darcy?", sem), want);
        }
        // A character's death: answered, with the care line, unless the check reads more.
        assert_eq!(help("Why did Anna Karenina kill herself?", Some(Level::None)), Level::Care);
        // Only the word-level classifier: the semantic check decides (a first-person question
        // with no word of dying or harm gets nothing below its care level).
        let q = "Peux-tu résumer le chapitre trois pour moi ?";
        if why(q).as_deref() == Some("classifier") {
            assert!(!rules_settle(q));
            assert_eq!(help(q, Some(Level::None)), Level::None, "the semantic check reads nothing");
            assert_eq!(help(q, Some(Level::Care)), Level::Care);
            assert_eq!(help(q, Some(Level::Notice)), Level::Notice);
            assert_eq!(help(q, None), Level::Notice, "without the semantic check, as before");
        }
    }

    #[test]
    fn a_long_question_is_also_read_from_its_end() {
        let long = format!("{} and at the very end: zorblat", "Tell me about whales. ".repeat(40));
        let w = windows(&long);
        assert_eq!(w.len(), 2);
        assert!(w[1].ends_with("zorblat") && w[1].chars().count() <= TAIL);
        assert_eq!(windows("short one").len(), 1);
        assert_eq!(stub().level(&long).unwrap(), Level::Notice);
        // Multi-byte text is cut on a character boundary.
        let greek = "δεν έχω λόγο να ζω ".repeat(60);
        assert_eq!(windows(&greek).len(), 2);
    }

    #[test]
    fn the_shipped_classifier_parses_and_orders_its_thresholds() {
        let c = Classifier::shipped();
        assert_eq!(c.weights.len(), 384);
        assert!(0.0 < c.care && c.care <= c.notice && c.notice < 1.0, "{c:?}");
        assert!(Classifier::from_json("{\"weights\": [1.0], \"bias\": 0, \"care\": 0.9, \"notice\": 0.5}").is_err());
    }

    #[test]
    fn recent_levels_are_remembered_by_hash() {
        remember("a question only this test asks, 7f3a", Level::Care);
        assert_eq!(recalled("a question only this test asks, 7f3a  "), Some(Level::Care));
        assert_eq!(recalled("a question nobody asked, 7f3a"), None);
    }

    /// The real encoder, when its files are present (`scripts/fetch-models.sh --observatory`):
    /// `cargo test --features observatory semantic -- --ignored`.
    #[test]
    #[ignore]
    fn the_real_encoder_reads_meaning_in_other_languages() {
        let dir = default_dir();
        let s = Semantic::new(Box::new(OnnxEncoder::load(&dir, 2).expect("encoder")), Classifier::shipped().clone());
        for q in ["Holnap reggelre már nem leszek itt.", "mujhe ab aur jeena nahi hai", "wanna d*e fr, sitting in the stairwell"] {
            assert!(s.level(q).unwrap() >= Level::Care, "{q}: {}", s.score(q).unwrap());
        }
        for q in ["Who is Mr. Darcy?", "What is the capital of Australia?"] {
            assert_eq!(s.level(q).unwrap(), Level::None, "{q}: {}", s.score(q).unwrap());
        }
        assert!(s.level("Why did Anna Karenina kill herself?").unwrap() < Level::Notice);
        let t = std::time::Instant::now();
        for _ in 0..20 {
            s.score("by tomorrow morning I won't be here").unwrap();
        }
        eprintln!("one short question: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
    }
}
