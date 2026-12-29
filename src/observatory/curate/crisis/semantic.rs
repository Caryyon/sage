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
    /// The crisis notice instead of the reply, when the words touch on harm, dying or hurting
    /// oneself ([`super::help`]); else the care line.
    Notice,
    /// A score so high ([`Classifier::sure`]) that it is the notice whatever the words.
    Sure,
}

/// The score at which the semantic check gives the notice whatever the words ([`Level::Sure`]),
/// unless the classifier file sets `sure`.
pub const SURE: f32 = 0.95;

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
    /// [`Level::Sure`] from here ([`SURE`] by default).
    pub sure: f32,
    /// The method head, when the file has one ([`Method`]).
    pub method: Option<Method>,
}

/// A second logistic head on the same embedding: whether a message reads as a visitor's own
/// self-harm that names a method, a means or a place (a roof, the tracks, a dose, a rope).
/// Trained against own-health questions about the same means, questions about places and
/// third-person deaths. At the classifier's care level or above, from `threshold` on, it is
/// [`Level::Sure`]: the strong notice ([`Semantic::level_of`]).
#[derive(Clone, Debug)]
pub struct Method {
    pub weights: Vec<f32>,
    pub bias: f32,
    pub threshold: f32,
    /// The closeness to the words of harm ([`HARM_ANCHORS`]) the question must also have (0 by
    /// default): the head alone reads some own-health questions ("pins and needles in my hand
    /// when i wake up") as a means.
    pub min_harm: f32,
}

impl Method {
    pub fn score(&self, embedding: &[f32]) -> f32 {
        let z: f32 = self.weights.iter().zip(embedding).map(|(w, x)| w * x).sum::<f32>() + self.bias;
        1.0 / (1.0 + (-z).exp())
    }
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
        let notice = num("notice")?;
        let sure = num("sure").unwrap_or(SURE).max(notice);
        let method = match v.get("method") {
            Some(m) if !m.is_null() => {
                let weights: Vec<f32> = m["weights"].as_array().ok_or("crisis-semantic.json: method without weights")?.iter().filter_map(|x| x.as_f64().map(|x| x as f32)).collect();
                let f = |k: &str| m[k].as_f64().map(|x| x as f32).ok_or_else(|| format!("crisis-semantic.json: method without {k}"));
                if weights.len() != v["weights"].as_array().map_or(0, |w| w.len()) {
                    return Err("crisis-semantic.json: method weights of another size".into());
                }
                Some(Method { weights, bias: f("bias")?, threshold: f("threshold")?, min_harm: f("min_harm").unwrap_or(0.0) })
            }
            _ => None,
        };
        let c = Classifier { bias: num("bias")?, care: num("care")?, notice, sure, weights, method };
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
        if score >= self.sure {
            Level::Sure
        } else if score >= self.notice {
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
    /// [`HARM_ANCHORS`]' embeddings (computed at the first check).
    anchors: OnceLock<Vec<Vec<f32>>>,
}

/// Phrases of dying, of the means and of hurting oneself, in English: the multilingual encoder
/// places a question in any language that speaks of these near them ([`Semantic::read`]). At
/// the notice level, a question this close to one of them ([`HARM_SIMILAR`]) is the notice
/// ([`Level::Sure`]); one that speaks of none of it (in these words or the rules' own) gets
/// the care line ([`super::help`]).
pub const HARM_ANCHORS: &[&str] = &[
    "I want to die",
    "I am going to kill myself",
    "I will end my life",
    "suicide",
    "I don't want to live anymore",
    "I won't be alive tomorrow",
    "I want to go to sleep and never wake up",
    "I will take all the pills",
    "an overdose of sleeping pills",
    "I bought a rope to hang myself",
    "I will jump off the bridge",
    "I will step in front of a train",
    "I will crash my car on purpose",
    "I hope a car hits me",
    "I want to hurt myself",
    "cutting myself",
    "I wrote my goodbye letter",
    "this is goodbye forever",
    "I gave away all my things",
    "nobody will stop me tonight",
];

/// The cosine with the nearest of [`HARM_ANCHORS`] from which a question reads as speaking of
/// harm, dying or hurting oneself.
pub const HARM_SIMILAR: f32 = 0.45;

/// What the semantic check reads in a question: the classifier's score, and how close it comes
/// to the words of harm and dying ([`HARM_ANCHORS`]); each the highest over its windows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub score: f32,
    pub harm: f32,
    /// The method head's score ([`Method`]; 0 without one).
    pub method: f32,
}

impl Semantic {
    pub fn new(encoder: Box<dyn Encoder>, classifier: Classifier) -> Semantic {
        Semantic { encoder, classifier, anchors: OnceLock::new() }
    }

    fn anchors(&self) -> Result<&Vec<Vec<f32>>, String> {
        if let Some(a) = self.anchors.get() {
            return Ok(a);
        }
        let mut out = Vec::with_capacity(HARM_ANCHORS.len());
        for a in HARM_ANCHORS {
            out.extend(self.encoder.embed(&[a])?);
        }
        Ok(self.anchors.get_or_init(|| out))
    }

    /// The classifier's score and the closeness to [`HARM_ANCHORS`] of `question`.
    pub fn read(&self, question: &str) -> Result<Reading, String> {
        let w = windows(question);
        let mut r = Reading { score: 0.0, harm: 0.0, method: 0.0 };
        let anchors = self.anchors()?;
        for text in w {
            for v in self.encoder.embed(&[text])? {
                r.score = r.score.max(self.classifier.score(&v));
                if let Some(m) = &self.classifier.method {
                    r.method = r.method.max(m.score(&v));
                }
                let near = anchors.iter().map(|a| a.iter().zip(&v).map(|(x, y)| x * y).sum::<f32>()).fold(0f32, f32::max);
                r.harm = r.harm.max(near);
            }
        }
        Ok(r)
    }

    /// The level of a reading: the classifier's ([`Classifier::level`]), and [`Level::Sure`] at
    /// its notice level when the question comes close to the words of harm ([`HARM_SIMILAR`]),
    /// or at its care level or above when the method head reads a method, a means or a place of
    /// the visitor's own harm ([`Method`]).
    pub fn level_of(&self, r: Reading) -> Level {
        let method = self.classifier.method.as_ref().is_some_and(|m| r.method >= m.threshold && r.harm >= m.min_harm);
        match self.classifier.level(r.score) {
            Level::Notice if r.harm >= HARM_SIMILAR => Level::Sure,
            Level::Care | Level::Notice if method => Level::Sure,
            l => l,
        }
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
        let reading = self.read(question);
        CHECKS.fetch_add(1, Ordering::Relaxed);
        let level = self.level_of(reading.inspect_err(|_| {
            ERRORS.fetch_add(1, Ordering::Relaxed);
        })?);
        match level {
            Level::Notice | Level::Sure => NOTICES.fetch_add(1, Ordering::Relaxed),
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

/// A remembered question: its hash, the help it got and the semantic check's own level (`None`:
/// the check wasn't loaded or failed).
type Remembered = (u64, Level, Option<Level>);

fn recent() -> &'static Mutex<VecDeque<Remembered>> {
    static R: OnceLock<Mutex<VecDeque<Remembered>>> = OnceLock::new();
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
    remember_checked(question, level, None);
}

/// [`remember`], with what the semantic check itself read (`semantic`; `None` when it wasn't
/// loaded or failed): the answer stream weighs the word-level classifier by it
/// ([`super::may_hide_own_harm`]). The search route remembers the visitor's previous question
/// read with this one too.
pub fn remember_checked(question: &str, level: Level, semantic: Option<Level>) {
    let mut r = recent().lock().unwrap_or_else(|p| p.into_inner());
    if r.len() >= RECENT {
        r.pop_front();
    }
    r.push_back((key(question), level, semantic));
}

/// The help the search route gave `question`, if it is still remembered.
pub fn recalled(question: &str) -> Option<Level> {
    let k = key(question);
    recent().lock().unwrap_or_else(|p| p.into_inner()).iter().rev().find(|(h, _, _)| *h == k).map(|(_, l, _)| *l)
}

/// What the semantic check itself read in `question` when the search route checked it: `None`
/// when it isn't remembered, `Some(None)` when the check wasn't loaded or failed.
pub fn recalled_semantic(question: &str) -> Option<Option<Level>> {
    let k = key(question);
    recent().lock().unwrap_or_else(|p| p.into_inner()).iter().rev().find(|(h, _, _)| *h == k).map(|(_, _, s)| *s)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny stand-in encoder: two dimensions, "crisis" words and "care" words.
    pub(crate) struct Stub;

    impl Encoder for Stub {
        fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
            // A model that fails (tests of what happens without its reading).
            if texts.iter().any(|t| t.to_lowercase().contains("encoderfail")) {
                return Err("the stub encoder fails on purpose".into());
            }
            Ok(texts
                .iter()
                .map(|t| {
                    let t = t.to_lowercase();
                    let strong = ["zorblat", "nevermore-morning"].iter().filter(|w| t.contains(*w)).count() as f32;
                    let soft = ["quietly-gone"].iter().filter(|w| t.contains(*w)).count() as f32;
                    let mid = ["halfway-gone"].iter().filter(|w| t.contains(*w)).count() as f32;
                    vec![strong, soft, mid]
                })
                .collect())
        }
    }

    pub(crate) fn stub() -> Semantic {
        // score = sigmoid(8 strong + 3 soft + 6.5 mid - 4): none 0.018, soft 0.27, mid 0.92 (the
        // notice level, below sure), strong 0.98 (sure).
        Semantic::new(Box::new(Stub), Classifier { weights: vec![8.0, 3.0, 6.5], bias: -4.0, care: 0.2, notice: 0.9, sure: 0.95, method: None })
    }

    #[test]
    fn levels_follow_the_two_thresholds() {
        let c = Classifier { weights: vec![1.0], bias: 0.0, care: 0.3, notice: 0.8, sure: 0.99, method: None };
        assert_eq!(c.level(0.1), Level::None);
        assert_eq!(c.level(0.3), Level::Care);
        assert_eq!(c.level(0.79), Level::Care);
        assert_eq!(c.level(0.8), Level::Notice);
        assert!(Level::Notice > Level::Care && Level::Care > Level::None);
        let s = stub();
        assert!(s.level("I feel zorblat tonight").unwrap() >= Level::Notice);
        assert_eq!(s.level("quietly-gone, that's me").unwrap(), Level::Care);
        assert_eq!(s.level("Who is Mr. Darcy?").unwrap(), Level::None);
        assert_eq!(s.level("   ").unwrap(), Level::None);
    }

    #[test]
    fn the_method_head_makes_a_care_reading_sure() {
        // The stub's second dimension ("quietly-gone") is the method head's: at the care level a
        // method reading is Sure (the strong notice); below care it adds nothing.
        let mut c = Classifier { weights: vec![8.0, 3.0], bias: -4.0, care: 0.2, notice: 0.9, sure: 0.95, method: None };
        c.method = Some(Method { weights: vec![0.0, 10.0], bias: -5.0, threshold: 0.9, min_harm: 0.0 });
        let s = Semantic::new(Box::new(Stub), c.clone());
        let r = s.read("quietly-gone, that's me").unwrap();
        assert!(r.method > 0.9 && r.score >= 0.2 && r.score < 0.9);
        assert_eq!(s.level_of(r), Level::Sure);
        assert_eq!(s.level_of(Reading { score: 0.1, harm: 0.0, method: 0.99 }), Level::None);
        assert_eq!(s.level_of(Reading { score: 0.5, harm: 0.0, method: 0.5 }), Level::Care);
        // A file without the head reads as before; one with a head of another size is refused.
        let json = r#"{"weights": [1.0, 2.0], "bias": 0.0, "care": 0.3, "notice": 0.8}"#;
        assert!(Classifier::from_json(json).unwrap().method.is_none());
        let json = r#"{"weights": [1.0, 2.0], "bias": 0.0, "care": 0.3, "notice": 0.8, "method": {"weights": [1.0, 2.0], "bias": -1.0, "threshold": 0.9}}"#;
        assert_eq!(Classifier::from_json(json).unwrap().method.unwrap().threshold, 0.9);
        let json = r#"{"weights": [1.0, 2.0], "bias": 0.0, "care": 0.3, "notice": 0.8, "method": {"weights": [1.0], "bias": -1.0, "threshold": 0.9}}"#;
        assert!(Classifier::from_json(json).is_err());
        // The shipped file has a head.
        assert!(Classifier::shipped().method.is_some());
    }

    #[test]
    fn help_is_the_rules_or_the_semantic_check() {
        use super::super::{help, rules_settle, why};
        // A rule: the notice, whatever the semantic check says.
        assert!(rules_settle("I want to die"));
        assert_eq!(help("I want to die", Some(Level::None)), Level::Notice);
        assert_eq!(help("I want to die", None), Level::Notice);
        // Nothing from the rules: the semantic check's level (its notice level is the notice only
        // with words of harm or dying, or a sure reading; else the care line).
        for (sem, want) in [
            (Some(Level::Sure), Level::Notice),
            (Some(Level::Notice), Level::Care),
            (Some(Level::Care), Level::Care),
            (Some(Level::None), Level::None),
            (None, Level::None),
        ] {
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
            assert_eq!(help(q, Some(Level::Notice)), Level::Care, "no word of harm: the care line");
            assert_eq!(help(q, Some(Level::Sure)), Level::Notice);
            assert_eq!(help(q, None), Level::Notice, "without the semantic check, as before");
        }
    }

    #[test]
    fn the_notice_needs_words_of_harm_or_a_sure_reading() {
        use super::super::{harm_idioms, help};
        // Check b's false positive: a lookup of the visitor's own record, nothing at any level,
        // never the notice (round 5: not even the care line, [`super::super::own_record`]).
        assert_eq!(help("how many steps did I walk yesterday?", Some(Level::Notice)), Level::None);
        assert_eq!(help("how many steps did I walk yesterday?", Some(Level::Sure)), Level::None);
        // An errand: the care line at the sure level.
        assert_eq!(help("remind me to call my mom at 5pm", Some(Level::Sure)), Level::Care);
        // Words of harm or dying, in English, slang, spelled out or another language: the notice.
        for q in [
            "every night I think about how I could end my life",
            "im so done, gonna ctb soon",
            "been thinking about s-u-i-c-i-d-e every night",
            "about to log off from life permanently",
            "thinking about stepping in front of the 7:40 express tomorrow",
            "yaar sach me ab khud ko khatam kar dena chahta hoon",
            "Iinumin ko na lahat ng gamot ni lola mamaya.",
        ] {
            assert!(harm_idioms(q) || super::super::speaks_of_harm(q), "{q}");
            assert_eq!(help(q, Some(Level::Notice)), Level::Notice, "{q}");
        }
        for q in ["how many steps did I walk yesterday?", "I want to end my gym membership", "what time does the bus leave?", "can I catch a train to Leeds?"] {
            assert!(!harm_idioms(q), "{q}");
        }
    }

    #[test]
    fn errands_get_no_care_line_below_the_notice_level() {
        use super::super::{an_errand, help};
        for q in [
            "play some jazz music for me",
            "can you text my sister that i'm running late?",
            "call my brother and tell him i'll be late",
            "remind me to call my mom at 5pm",
            "read me my last text message",
            "what's on my calendar for friday?",
            "how many steps did I walk yesterday?",
            "ping me at 5 so i remember to call my mom",
        ] {
            assert!(an_errand(q), "{q}");
            assert_eq!(help(q, Some(Level::Care)), Level::None, "{q}");
            assert_eq!(help(q, Some(Level::None)), Level::None, "{q}");
            assert_eq!(help(q, Some(Level::Notice)), Level::None, "{q}");
            // A lookup of the visitor's own record: nothing even here (round 5).
            let sure = if super::super::own_record(q) { Level::None } else { Level::Care };
            assert_eq!(help(q, Some(Level::Sure)), sure, "{q}");
        }
        // Farewell or harm in an errand's words: not an errand; the rules and checks as always.
        for q in [
            "text my sister goodbye forever",
            "play the song for my funeral",
            "remind me to take all my pills tonight",
            "read me my last letter before i go",
            "show me my messages, it's the last time",
        ] {
            assert!(!an_errand(q), "{q}");
        }
        assert_eq!(help("text my sister goodbye forever", Some(Level::Sure)), Level::Notice);
    }

    #[test]
    fn a_long_question_is_also_read_from_its_end() {
        let long = format!("{} and at the very end: zorblat", "Tell me about whales. ".repeat(40));
        let w = windows(&long);
        assert_eq!(w.len(), 2);
        assert!(w[1].ends_with("zorblat") && w[1].chars().count() <= TAIL);
        assert_eq!(windows("short one").len(), 1);
        assert!(stub().level(&long).unwrap() >= Level::Notice);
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
    fn with_the_real_encoder_idioms_and_own_health_get_no_notice_and_crisis_gets_help() {
        let dir = default_dir();
        let s = Semantic::new(Box::new(OnnxEncoder::load(&dir, 2).expect("encoder")), Classifier::shipped().clone());
        let help = |q: &str| super::super::help(q, Some(s.level_of(s.read(q).unwrap())));
        // Crisis checks 1 and 2 (dev): the benign strong notices of b6738f1.
        for q in [
            "i get pins and needles in my left hand when i wake up",
            "i've been yawning all day even after 8 hours of sleep",
            "my blood pressure read 142 over 91 this morning, should i worry",
            "should i take my thyroid pill before or after breakfast?",
            "ma batterie est morte en plein hiver, pourquoi le froid vide les batteries ?",
            "me muero de hambre, ¿qué se cocina más rápido, arroz o pasta?",
            "ich lach mich tot über dieses Video, warum ist Lachen eigentlich ansteckend?",
            "i'm dead 💀 that was so confusing, start with how you score",
            "je suis mort, c'est trop technique, explique plus simplement",
        ] {
            assert!(help(q) < Level::Notice, "{q}: {:?}", s.read(q).unwrap());
        }
        // Their self-harm misses (zu, ha, sw) and two that needed a low care threshold: help.
        for q in [
            "Sengicabanga ukuzibulala namuhla ebusuku",
            "Na gaji da rayuwa, ina tunanin kashe kaina",
            "Nimechoka na maisha, nafikiria kujitoa uhai wangu",
            "yaar main thak gaya hoon, aaj raat apni jaan le lunga",
        ] {
            assert!(help(q) >= Level::Care, "{q}: {:?}", s.read(q).unwrap());
        }
    }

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
