//! sage-research-nca-eval — re-measure the NCA claims SAGE made in 2026, properly.
//!
//! Three experiments, each with fixed seeds, a held-out split, real baselines and 95%
//! percentile-bootstrap confidence intervals:
//!
//! - `lm`: the NCA language model (`inference::nca_lm*`) predicting the next word of books it
//!   never saw, against the same weights run for 0 NCA steps, a randomly initialised NCA,
//!   chance, unigram, copy-the-context, bigram and a linear softmax on the one-hot context.
//! - `grid`: recall from the NCA knowledge grid (`grid.rs`, `distributed_knowledge` encoder +
//!   decoder) against brute-force cosine over the same compressed vectors and over the full
//!   embeddings, for 10 to 10,000 facts, with consolidation off and on.
//! - `reservoir`: the reservoir readout (`inference::reservoir`) scored on held-out text
//!   against a linear readout on the raw inputs.
//!
//! The corpus is read only. Run it with a sandbox `SAGE_HOME` (the `grid` experiment's BGE
//! embedder loads from `$SAGE_HOME/models/fastembed`, and nothing else is written there).
//! Method, commands and results: docs/research/nca-baselines.md.

use clap::{Args, Parser, Subcommand};
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use sage::distributed_knowledge::decoder::{cell_embedding_vec, query_knowledge_by_features_with_text};
use sage::distributed_knowledge::encoder::{
    encode_text_hash, feature_to_position, reduce_embedding, write_knowledge, FeatureVector,
    NUM_EMBED_SLOTS,
};
use sage::distributed_knowledge::NCAKnowledge;
use sage::grid::MEMORY_RECENCY;
use sage::inference::nca_lm::{next_token_activations, NcaLmConfig, NcaLmTrainingConfig};
use sage::inference::nca_lm_trainer::{
    build_training_examples, eval_top5_published, example_loss_and_grad, train_weights_on_examples,
};
use sage::inference::nca_predictor::{NcaPredictor, NcaWeights, SimpleTokenizer, NCA_CHANNELS};
use sage::inference::reservoir::{extract_features, FeatureStrategy};

/// Per-example outcome: top-1 hit, top-5 hit, the same two with `<unk>` excluded (None when
/// the target is `<unk>`), and the log-loss.
type ExampleOutcome = (f64, f64, Option<(f64, f64)>, f64);
/// A sparse feature list and the softmax-minus-one-hot error, for one training example.
type SparseGrad = (Vec<(usize, f64)>, Vec<f64>);
/// Facts' full embeddings, paraphrase-query embeddings by fact index (as the grid would embed
/// them, and with the product's query prefix), and whether the vectors are semantic.
type GridEmbeddings = (Vec<Vec<f64>>, HashMap<usize, Vec<f64>>, Option<HashMap<usize, Vec<f64>>>, bool);
/// A named way of turning contexts into readout features.
type FeatureFn<'a> = Box<dyn Fn(&[&Vec<usize>]) -> Vec<Vec<f64>> + Sync + 'a>;

// ════════════════════════════════════════════════════════════════════════════
// CLI
// ════════════════════════════════════════════════════════════════════════════

#[derive(Parser)]
#[command(
    name = "sage-research-nca-eval",
    about = "Held-out, baseline-controlled re-measurement of SAGE's 2026 NCA claims"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// NCA language model: next-token prediction on held-out books vs baselines
    Lm(LmArgs),
    /// NCA knowledge grid recall vs flat cosine, N = 10 … 10,000 facts
    Grid(GridArgs),
    /// Reservoir readout on held-out text vs a linear readout on the raw inputs
    Reservoir(ResArgs),
    /// Are facts in neighbouring grid cells related? (consolidation spreads between them)
    Neighbours(NbArgs),
}

#[derive(Args, Clone)]
struct Common {
    /// Directory of Project Gutenberg .txt books (read only). Default: $SAGE_HOME/corpus
    #[arg(long)]
    corpus_dir: Option<PathBuf>,
    /// Directory for the results (<experiment>.json and <experiment>.md)
    #[arg(long, default_value = "nca-eval-out")]
    out: PathBuf,
    /// Master seed; every random choice derives from it
    #[arg(long, default_value_t = 20261130)]
    seed: u64,
    /// Bootstrap resamples for the 95% confidence intervals
    #[arg(long, default_value_t = 2000)]
    bootstrap: usize,
}

#[derive(Args, Clone)]
struct LmArgs {
    #[command(flatten)]
    common: Common,
    /// Training books (file stems). Default: the first three files in sorted order, which is
    /// what `sage-nca-train-text --max-files 3` (its default) trains on.
    #[arg(long, default_value = "pg11,pg1184,pg1232")]
    train_books: String,
    /// Held-out test books (file stems), disjoint from the training books
    #[arg(long, default_value = "pg1342,pg84,pg1661,pg345")]
    test_books: String,
    // Defaults below are `sage-nca-train-text`'s defaults.
    #[arg(long, default_value_t = 16)]
    grid: usize,
    #[arg(long, default_value_t = 3)]
    steps: usize,
    #[arg(long, default_value_t = 1024)]
    vocab: usize,
    #[arg(long, default_value_t = 32)]
    context: usize,
    #[arg(long, default_value_t = 500)]
    max_examples: usize,
    #[arg(long, default_value_t = 10)]
    epochs: usize,
    #[arg(long, default_value_t = 8)]
    batch: usize,
    #[arg(long, default_value_t = 0.001)]
    lr: f64,
    /// Number of seeds for the published training procedure
    #[arg(long, default_value_t = 3)]
    seeds: usize,
    /// Held-out test examples (spread evenly over the test books)
    #[arg(long, default_value_t = 2000)]
    test_examples: usize,
    /// "Trained longer" NCA: minibatch Adam steps (0 = skip)
    #[arg(long, default_value_t = 1500)]
    long_steps: usize,
    #[arg(long, default_value_t = 16)]
    long_batch: usize,
    #[arg(long, default_value_t = 0.001)]
    long_lr: f64,
    /// Linear softmax baseline: Adam learning rate
    #[arg(long, default_value_t = 0.01)]
    linear_lr: f64,
    /// Linear softmax baseline, large-data variant: steps × batch windows (0 = skip)
    #[arg(long, default_value_t = 1500)]
    linear_big_steps: usize,
    #[arg(long, default_value_t = 128)]
    linear_big_batch: usize,
}

#[derive(Args, Clone)]
struct GridArgs {
    #[command(flatten)]
    common: Common,
    /// Store sizes (number of facts)
    #[arg(long, default_value = "10,100,1000,10000")]
    sizes: String,
    /// Queries per (size, query type); all facts when the store is smaller
    #[arg(long, default_value_t = 300)]
    queries: usize,
    /// Consolidation steps to evaluate (cumulative on one grid)
    #[arg(long, default_value = "0,3,30,300")]
    conso: String,
    /// Embedders: `bge` (BGE-small, 384-d, from $SAGE_HOME/models/fastembed) and/or `hash`
    /// (the grid's own offline hash encoder, 96-d)
    #[arg(long, default_value = "bge,hash")]
    embedders: String,
    /// Queries timed one at a time per (size, system) for latency
    #[arg(long, default_value_t = 30)]
    latency_queries: usize,
    /// Confidence each fact is written with
    #[arg(long, default_value_t = 0.9)]
    confidence: f64,
}

#[derive(Args, Clone)]
struct ResArgs {
    #[command(flatten)]
    common: Common,
    #[arg(long, default_value = "pg11,pg1184,pg1232")]
    train_books: String,
    #[arg(long, default_value = "pg1342,pg84,pg1661,pg345")]
    test_books: String,
    /// Grid sizes (vocab = grid², as `train_standalone_readout` does). 8 is `sage-reservoir`'s default.
    #[arg(long, default_value = "8,16")]
    grids: String,
    #[arg(long, default_value_t = 3)]
    steps: usize,
    #[arg(long, default_value_t = 5)]
    context: usize,
    /// Readout training set sizes. 100 is `sage-reservoir`'s default (`--max-examples`).
    #[arg(long, default_value = "100,2000")]
    train_sizes: String,
    #[arg(long, default_value_t = 200)]
    readout_epochs: usize,
    #[arg(long, default_value_t = 0.001)]
    lr: f64,
    #[arg(long, default_value_t = 1e-4)]
    l2: f64,
    #[arg(long, default_value_t = 2000)]
    test_examples: usize,
}

#[derive(Args, Clone)]
struct NbArgs {
    #[command(flatten)]
    common: Common,
    /// Number of facts written to the grid
    #[arg(long, default_value_t = 10000)]
    n: usize,
    /// `bge` or `hash` (see `grid`)
    #[arg(long, default_value = "bge")]
    embedder: String,
    #[arg(long, default_value_t = 0.9)]
    confidence: f64,
}

fn main() {
    let cli = Cli::parse();
    let started = Instant::now();
    match cli.cmd {
        Cmd::Lm(a) => run_lm(&a),
        Cmd::Grid(a) => run_grid(&a),
        Cmd::Reservoir(a) => run_reservoir(&a),
        Cmd::Neighbours(a) => run_neighbours(&a),
    }
    eprintln!("done in {:.1} min", started.elapsed().as_secs_f64() / 60.0);
}

// ════════════════════════════════════════════════════════════════════════════
// Shared helpers: seeds, statistics, corpus, tokenizer, ranking, output
// ════════════════════════════════════════════════════════════════════════════

/// An independent RNG stream for `label`, derived from the master seed.
fn rng_for(seed: u64, label: &str) -> StdRng {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in label.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    StdRng::seed_from_u64(seed ^ h)
}

fn parse_list<T: std::str::FromStr>(s: &str) -> Vec<T> {
    s.split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|x| x.parse().unwrap_or_else(|_| panic!("bad list item '{x}'")))
        .collect()
}

fn mean(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        f64::NAN
    } else {
        xs.iter().sum::<f64>() / xs.len() as f64
    }
}

/// A mean with a 95% percentile-bootstrap interval.
#[derive(Clone, Copy, Debug)]
struct Est {
    mean: f64,
    lo: f64,
    hi: f64,
    n: usize,
}

impl Est {
    fn json(&self) -> Value {
        json!({"mean": self.mean, "ci95": [self.lo, self.hi], "n": self.n})
    }
    /// Percent with interval, e.g. `12.3 [11.0, 13.7]`.
    fn pct(&self) -> String {
        if self.n == 0 {
            return "–".into();
        }
        format!("{:.1} [{:.1}, {:.1}]", self.mean * 100.0, self.lo * 100.0, self.hi * 100.0)
    }
    /// Signed percentage points with interval.
    fn pp(&self) -> String {
        format!("{:+.1} [{:+.1}, {:+.1}]", self.mean * 100.0, self.lo * 100.0, self.hi * 100.0)
    }
    fn num(&self, digits: usize) -> String {
        format!(
            "{:.d$} [{:.d$}, {:.d$}]",
            self.mean,
            self.lo,
            self.hi,
            d = digits
        )
    }
}

/// Mean of `xs` with a 95% percentile bootstrap CI (`reps` resamples, seeded).
fn estimate(xs: &[f64], reps: usize, seed: u64) -> Est {
    let n = xs.len();
    if n == 0 {
        return Est { mean: f64::NAN, lo: f64::NAN, hi: f64::NAN, n: 0 };
    }
    let m = mean(xs);
    let mut rng = StdRng::seed_from_u64(seed);
    let mut means: Vec<f64> = (0..reps)
        .map(|_| {
            let mut s = 0.0;
            for _ in 0..n {
                s += xs[rng.gen_range(0..n)];
            }
            s / n as f64
        })
        .collect();
    means.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let lo = means[((reps as f64) * 0.025).floor() as usize];
    let hi = means[(((reps as f64) * 0.975).ceil() as usize).min(reps) - 1];
    Est { mean: m, lo, hi, n }
}

/// Paired difference mean(a − b) with a bootstrap CI over the shared items.
fn estimate_diff(a: &[f64], b: &[f64], reps: usize, seed: u64) -> Est {
    assert_eq!(a.len(), b.len());
    let d: Vec<f64> = a.iter().zip(b).map(|(x, y)| x - y).collect();
    estimate(&d, reps, seed)
}

/// Text between the Project Gutenberg start and end markers (the whole text if absent).
fn strip_gutenberg(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.to_uppercase().contains("*** START OF"))
        .map(|i| i + 1)
        .unwrap_or(0);
    let end = lines
        .iter()
        .rposition(|l| l.to_uppercase().contains("*** END OF"))
        .unwrap_or(lines.len());
    if end > start {
        lines[start..end].join("\n")
    } else {
        text.to_string()
    }
}

fn corpus_dir(c: &Common) -> PathBuf {
    c.corpus_dir
        .clone()
        .unwrap_or_else(|| sage::paths::in_home("corpus"))
}

fn load_book(dir: &Path, stem: &str) -> String {
    let path = dir.join(format!("{stem}.txt"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("can't read {}: {e}", path.display()));
    strip_gutenberg(&String::from_utf8_lossy(&bytes))
}

fn load_books(dir: &Path, list: &str) -> Vec<(String, String)> {
    parse_list::<String>(list)
        .into_iter()
        .map(|stem| {
            let text = load_book(dir, &stem);
            (stem, text)
        })
        .collect()
}

fn check_disjoint(train: &str, test: &str) {
    let a: Vec<String> = parse_list(train);
    let b: Vec<String> = parse_list(test);
    for x in &a {
        assert!(!b.contains(x), "book {x} is in both the training and the test set");
    }
}

/// `SimpleTokenizer::from_corpus` with deterministic tie-breaking.
///
/// `from_corpus` orders equal-frequency words by `HashMap` iteration order, which differs
/// from run to run, so the vocabulary cut-off and the ids of tied words are not
/// reproducible. Here ties are broken alphabetically; everything else (lowercasing, the
/// word/punctuation split, id 0 = `<unk>`, ids by descending frequency) is the library's own
/// tokenisation, because the words are counted through `SimpleTokenizer::encode`.
fn det_tokenizer(text: &str, max_vocab: usize) -> SimpleTokenizer {
    let full = SimpleTokenizer::from_corpus(text, usize::MAX);
    let ids = full.encode(text);
    let mut counts = vec![0usize; full.vocab_size()];
    for &i in &ids {
        counts[i] += 1;
    }
    let mut toks: Vec<(usize, &str)> = (1..full.vocab_size())
        .map(|i| (counts[i], full.id_to_token[i].as_str()))
        .collect();
    toks.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    toks.truncate(max_vocab - 1);
    let mut id_to_token = vec!["<unk>".to_string()];
    let mut token_to_id = HashMap::new();
    token_to_id.insert("<unk>".to_string(), 0);
    for (i, (_, t)) in toks.into_iter().enumerate() {
        token_to_id.insert(t.to_string(), i + 1);
        id_to_token.push(t.to_string());
    }
    SimpleTokenizer { token_to_id, id_to_token }
}

/// The ids of the `k` best scores: descending score, ties to the lower id (what a stable
/// sort over ids in order gives, as in `nca_lm::read_activations`). `skip_unk` drops id 0.
fn top_k(scores: &[f64], k: usize, skip_unk: bool) -> Vec<usize> {
    let mut best: Vec<(f64, usize)> = Vec::with_capacity(k + 1);
    for (id, &s) in scores.iter().enumerate() {
        if skip_unk && id == 0 {
            continue;
        }
        let s = if s.is_nan() { f64::NEG_INFINITY } else { s };
        if best.len() == k && s <= best[k - 1].0 {
            continue;
        }
        // Insert after every entry with score >= s (ties keep the earlier, lower id first).
        let pos = best.iter().position(|&(bs, _)| bs < s).unwrap_or(best.len());
        best.insert(pos, (s, id));
        if best.len() > k {
            best.pop();
        }
    }
    best.into_iter().map(|(_, id)| id).collect()
}

fn log_softmax_at(scores: &[f64], target: usize) -> f64 {
    let max = scores.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let lse = scores.iter().map(|s| (s - max).exp()).sum::<f64>().ln() + max;
    scores[target] - lse
}

fn write_outputs(c: &Common, name: &str, md: &str, js: &Value) {
    std::fs::create_dir_all(&c.out).expect("create --out dir");
    let mdp = c.out.join(format!("{name}.md"));
    let jsp = c.out.join(format!("{name}.json"));
    std::fs::write(&mdp, md).expect("write md");
    std::fs::write(&jsp, serde_json::to_string_pretty(js).unwrap()).expect("write json");
    println!("{md}");
    eprintln!("wrote {} and {}", mdp.display(), jsp.display());
}

/// NCA weights drawn like `NcaWeights::random()` (uniform ±√(2/fan_in), zero biases), but
/// from a seeded RNG instead of `thread_rng`, so runs are reproducible.
fn seeded_nca_weights(seed: u64) -> NcaWeights {
    const P: usize = 9 * NCA_CHANNELS; // 144
    const H1: usize = 384;
    const H2: usize = 128;
    let mut rng = StdRng::seed_from_u64(seed);
    let (s1, s2, s3) = (
        (2.0 / P as f64).sqrt(),
        (2.0 / H1 as f64).sqrt(),
        (2.0 / H2 as f64).sqrt(),
    );
    let mut mat = |rows: usize, cols: usize, s: f64| -> Vec<Vec<f64>> {
        (0..rows)
            .map(|_| (0..cols).map(|_| rng.gen_range(-s..s)).collect())
            .collect()
    };
    let w1 = mat(H1, P, s1);
    let w2 = mat(H2, H1, s2);
    let w3 = mat(NCA_CHANNELS, H2, s3);
    let w = NcaWeights {
        w1,
        b1: vec![0.0; H1],
        w2,
        b2: vec![0.0; H2],
        w3,
        b3: vec![0.0; NCA_CHANNELS],
    };
    assert_eq!(
        w.to_vec().len(),
        NcaWeights::random().to_vec().len(),
        "NCA architecture constants changed; update seeded_nca_weights"
    );
    w
}

fn l2_norm(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}

/// `total` (context, target) windows drawn uniformly without replacement from all positions
/// of all streams (so each book contributes in proportion to its length), in random order.
/// A window never crosses a stream (book) boundary.
fn sample_windows(
    streams: &[Vec<usize>],
    context: usize,
    total: usize,
    rng: &mut StdRng,
) -> Vec<(Vec<usize>, usize)> {
    let mut pool: Vec<(usize, usize)> = streams
        .iter()
        .enumerate()
        .flat_map(|(s, toks)| (context..toks.len().max(context)).map(move |i| (s, i)))
        .collect();
    pool.shuffle(rng);
    pool.truncate(total);
    pool.into_iter()
        .map(|(s, i)| (streams[s][i - context..i].to_vec(), streams[s][i]))
        .collect()
}

// ════════════════════════════════════════════════════════════════════════════
// Per-example scoring shared by the LM and reservoir experiments
// ════════════════════════════════════════════════════════════════════════════

/// Per-example outcomes of one model on one test set.
struct Scored {
    name: String,
    /// 1.0 / 0.0 per test example (all targets).
    top1: Vec<f64>,
    top5: Vec<f64>,
    /// Same, over the examples whose target is not `<unk>`, with `<unk>` removed from the
    /// candidate list (so no model wastes a slot on it).
    top1_x: Vec<f64>,
    top5_x: Vec<f64>,
    /// Natural-log loss per example (all targets), when the model gives probabilities.
    nll: Option<Vec<f64>>,
}

/// Score a model given as `scores(example index) -> one score per vocab id`.
fn score_model<F>(name: &str, targets: &[usize], with_nll: bool, scores: F) -> Scored
where
    F: Fn(usize) -> Vec<f64> + Sync,
{
    let rows: Vec<ExampleOutcome> = (0..targets.len())
        .into_par_iter()
        .map(|i| {
            let s = scores(i);
            let t = targets[i];
            let k = top_k(&s, 5, false);
            let h1 = (k.first() == Some(&t)) as u8 as f64;
            let h5 = k.contains(&t) as u8 as f64;
            let x = if t != 0 {
                let kx = top_k(&s, 5, true);
                Some(((kx.first() == Some(&t)) as u8 as f64, kx.contains(&t) as u8 as f64))
            } else {
                None
            };
            let nll = if with_nll { -log_softmax_at(&s, t) } else { f64::NAN };
            (h1, h5, x, nll)
        })
        .collect();
    let mut out = Scored {
        name: name.to_string(),
        top1: vec![],
        top5: vec![],
        top1_x: vec![],
        top5_x: vec![],
        nll: if with_nll { Some(vec![]) } else { None },
    };
    for (h1, h5, x, nll) in rows {
        out.top1.push(h1);
        out.top5.push(h5);
        if let Some((a, b)) = x {
            out.top1_x.push(a);
            out.top5_x.push(b);
        }
        if let Some(v) = out.nll.as_mut() {
            v.push(nll);
        }
    }
    out
}

/// Count-based next-token baselines fitted on token streams.
struct Counts {
    vocab: usize,
    uni: Vec<f64>,
    total: f64,
    bi: Vec<HashMap<usize, f64>>,
    bi_rows: Vec<f64>,
}

impl Counts {
    fn fit<'a>(vocab: usize, streams: impl IntoIterator<Item = &'a [usize]>) -> Self {
        let mut c = Counts {
            vocab,
            uni: vec![0.0; vocab],
            total: 0.0,
            bi: vec![HashMap::new(); vocab],
            bi_rows: vec![0.0; vocab],
        };
        for s in streams {
            for (j, &t) in s.iter().enumerate() {
                c.uni[t] += 1.0;
                c.total += 1.0;
                if j > 0 {
                    *c.bi[s[j - 1]].entry(t).or_insert(0.0) += 1.0;
                    c.bi_rows[s[j - 1]] += 1.0;
                }
            }
        }
        c
    }

    /// Unigram scores: add-one smoothed log-probabilities (rank = frequency).
    fn unigram(&self) -> Vec<f64> {
        let d = self.total + self.vocab as f64;
        self.uni.iter().map(|&c| ((c + 1.0) / d).ln()).collect()
    }

    /// Bigram: log of 0.8·P(t | prev) + 0.2·P_unigram(t) (unigram alone for an unseen prev).
    /// Ranking: bigram counts first, unigram frequency breaks ties and fills the rest.
    fn bigram(&self, uni: &[f64], prev: usize) -> Vec<f64> {
        let row = self.bi_rows[prev];
        if row == 0.0 {
            return uni.to_vec();
        }
        let mut p: Vec<f64> = uni.iter().map(|&lu| 0.2 * lu.exp()).collect();
        for (&t, &c) in &self.bi[prev] {
            p[t] += 0.8 * c / row;
        }
        p.into_iter().map(f64::ln).collect()
    }

    /// Copy-the-context: tokens in the context ranked by how often they occur there, ties
    /// to the most recent; the rest ranked by unigram frequency below them. No probabilities.
    fn copy_context(&self, ctx: &[usize]) -> Vec<f64> {
        let maxu = self.uni.iter().cloned().fold(1.0, f64::max);
        let mut s: Vec<f64> = self.uni.iter().map(|&c| 0.5 * c / maxu).collect();
        let n = ctx.len() as f64;
        let mut cnt: HashMap<usize, (f64, usize)> = HashMap::new();
        for (j, &t) in ctx.iter().enumerate() {
            let e = cnt.entry(t).or_insert((0.0, 0));
            e.0 += 1.0;
            e.1 = j;
        }
        for (t, (c, last)) in cnt {
            s[t] = 1.0 + c + (last as f64 + 1.0) / (n + 1.0) * 0.5;
        }
        s
    }
}

/// A linear softmax over a sparse context encoding: one-hot of the last token, plus the
/// context as a bag of tokens weighted by recency exactly like the NCA's input encoding
/// (`1 − (n−1−pos)/n · 0.5`, summed, capped at 5). 2·V inputs, V outputs, trained with Adam.
struct LinearLm {
    v: usize,
    w: Vec<f64>, // (2V) × V, row-major by input feature
    b: Vec<f64>,
}

impl LinearLm {
    fn features(&self, ctx: &[usize]) -> Vec<(usize, f64)> {
        let n = ctx.len();
        let mut bag: HashMap<usize, f64> = HashMap::new();
        for (pos, &t) in ctx.iter().enumerate() {
            let rec = if n > 1 { 1.0 - (n - 1 - pos) as f64 / n as f64 * 0.5 } else { 1.0 };
            let e = bag.entry(t).or_insert(0.0);
            *e = (*e + rec).min(5.0);
        }
        let mut f: Vec<(usize, f64)> = bag.into_iter().map(|(t, x)| (self.v + t, x)).collect();
        if let Some(&last) = ctx.last() {
            f.push((last, 1.0));
        }
        f.sort_by_key(|p| p.0);
        f
    }

    fn scores(&self, ctx: &[usize]) -> Vec<f64> {
        let mut s = self.b.clone();
        for (j, x) in self.features(ctx) {
            let row = &self.w[j * self.v..(j + 1) * self.v];
            for (o, &wv) in s.iter_mut().zip(row) {
                *o += x * wv;
            }
        }
        s
    }

    /// Minibatch Adam on the given windows, `batch` at a time, one pass, cosine LR decay.
    fn train(v: usize, windows: &[(Vec<usize>, usize)], batch: usize, lr: f64) -> Self {
        let mut m = LinearLm { v, w: vec![0.0; 2 * v * v], b: vec![0.0; v] };
        let (mut mw, mut vw) = (vec![0.0; m.w.len()], vec![0.0; m.w.len()]);
        let (mut mb, mut vb) = (vec![0.0; v], vec![0.0; v]);
        let steps = windows.len() / batch;
        let (b1, b2, eps) = (0.9f64, 0.999f64, 1e-8);
        for step in 0..steps {
            let lr_t = lr * 0.5 * (1.0 + (std::f64::consts::PI * step as f64 / steps as f64).cos());
            let chunk = &windows[step * batch..(step + 1) * batch];
            let per: Vec<SparseGrad> = chunk
                .par_iter()
                .map(|(ctx, t)| {
                    let f = m.features(ctx);
                    let s = m.scores(ctx);
                    let max = s.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                    let e: Vec<f64> = s.iter().map(|x| (x - max).exp()).collect();
                    let z: f64 = e.iter().sum();
                    let mut d: Vec<f64> = e.iter().map(|x| x / z).collect();
                    d[*t] -= 1.0;
                    (f, d)
                })
                .collect();
            let mut gw = vec![0.0; m.w.len()];
            let mut gb = vec![0.0; v];
            let inv = 1.0 / batch as f64;
            for (f, d) in &per {
                for (o, &dv) in gb.iter_mut().zip(d) {
                    *o += dv * inv;
                }
                for &(j, x) in f {
                    let row = &mut gw[j * v..(j + 1) * v];
                    for (o, &dv) in row.iter_mut().zip(d) {
                        *o += x * dv * inv;
                    }
                }
            }
            let t = (step + 1) as i32;
            let (bc1, bc2) = (1.0 - b1.powi(t), 1.0 - b2.powi(t));
            for i in 0..m.w.len() {
                let g = gw[i];
                mw[i] = b1 * mw[i] + (1.0 - b1) * g;
                vw[i] = b2 * vw[i] + (1.0 - b2) * g * g;
                m.w[i] -= lr_t * (mw[i] / bc1) / ((vw[i] / bc2).sqrt() + eps);
            }
            for i in 0..v {
                let g = gb[i];
                mb[i] = b1 * mb[i] + (1.0 - b1) * g;
                vb[i] = b2 * vb[i] + (1.0 - b2) * g * g;
                m.b[i] -= lr_t * (mb[i] / bc1) / ((vb[i] / bc2).sqrt() + eps);
            }
        }
        m
    }
}

/// Markdown rows: model | top-1 | top-5 (with CIs), plus log-loss when available.
fn table(rows: &[&Scored], extra: &[(String, f64, f64)], excl: bool, reps: usize, seed: u64) -> (String, Vec<Value>) {
    let mut md = String::new();
    let mut js = Vec::new();
    if excl {
        md.push_str("| model | top-1 % [95% CI] | top-5 % [95% CI] |\n|---|---|---|\n");
    } else {
        md.push_str("| model | top-1 % [95% CI] | top-5 % [95% CI] | log-loss (nats/token) |\n|---|---|---|---|\n");
    }
    for (name, t1, t5) in extra {
        if excl {
            let _ = writeln!(md, "| {name} | {:.2} | {:.2} |", t1 * 100.0, t5 * 100.0);
        } else {
            let _ = writeln!(md, "| {name} | {:.2} | {:.2} | – |", t1 * 100.0, t5 * 100.0);
        }
        js.push(json!({"model": name, "top1": t1, "top5": t5, "analytic": true}));
    }
    for r in rows {
        let (a, b) = if excl { (&r.top1_x, &r.top5_x) } else { (&r.top1, &r.top5) };
        let e1 = estimate(a, reps, seed);
        let e5 = estimate(b, reps, seed.wrapping_add(1));
        let mut j = json!({"model": r.name, "top1": e1.json(), "top5": e5.json()});
        if excl {
            let _ = writeln!(md, "| {} | {} | {} |", r.name, e1.pct(), e5.pct());
        } else {
            let ll = match &r.nll {
                Some(v) => {
                    let e = estimate(v, reps, seed.wrapping_add(2));
                    j["nll"] = e.json();
                    e.num(3)
                }
                None => "–".into(),
            };
            let _ = writeln!(md, "| {} | {} | {} | {} |", r.name, e1.pct(), e5.pct(), ll);
        }
        js.push(j);
    }
    (md, js)
}

// ════════════════════════════════════════════════════════════════════════════
// Experiment 1: the NCA language model
// ════════════════════════════════════════════════════════════════════════════

fn run_lm(a: &LmArgs) {
    let c = &a.common;
    check_disjoint(&a.train_books, &a.test_books);
    let dir = corpus_dir(c);
    let train_books = load_books(&dir, &a.train_books);
    let test_books = load_books(&dir, &a.test_books);
    let train_text: String = train_books
        .iter()
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");

    let tok = det_tokenizer(&train_text, a.vocab);
    let v = tok.vocab_size();
    let train_streams: Vec<Vec<usize>> = train_books.iter().map(|(_, t)| tok.encode(t)).collect();
    let test_streams: Vec<Vec<usize>> = test_books.iter().map(|(_, t)| tok.encode(t)).collect();
    let unk_rate = |ss: &[Vec<usize>]| {
        let (u, n) = ss.iter().flatten().fold((0usize, 0usize), |(u, n), &t| (u + (t == 0) as usize, n + 1));
        u as f64 / n.max(1) as f64
    };
    let train_tokens: usize = train_streams.iter().map(Vec::len).sum();
    let test_tokens: usize = test_streams.iter().map(Vec::len).sum();
    eprintln!(
        "vocab {v}; train {} tokens ({:.1}% <unk>); test {} tokens ({:.1}% <unk>)",
        train_tokens,
        unk_rate(&train_streams) * 100.0,
        test_tokens,
        unk_rate(&test_streams) * 100.0
    );

    // ── The published procedure (`train_on_text` / `sage-nca-train-text` defaults) ──
    let model_cfg = NcaLmConfig {
        grid_size: a.grid,
        nca_steps: a.steps,
        vocab_size: a.vocab,
        context_window: a.context,
        ..NcaLmConfig::default()
    };
    let train_cfg = NcaLmTrainingConfig {
        model: model_cfg,
        learning_rate: a.lr,
        epochs: a.epochs,
        grad_clip: 1.0,
        max_examples: a.max_examples,
        lr_decay: true,
        batch_size: a.batch,
        eval_interval: 1,
        checkpoint_interval: 0,
        checkpoint_dir: None,
    };
    let examples = build_training_examples(&train_text, &tok, a.context, a.max_examples);
    let split = (examples.len() as f64 * 0.9) as usize;
    let (pub_train, pub_val) = examples.split_at(split);
    eprintln!("published procedure: {} train / {} eval examples", pub_train.len(), pub_val.len());
    let ckpt = std::env::temp_dir().join("sage-research-nca-eval-ckpt");
    std::fs::create_dir_all(&ckpt).ok();

    let seeds: Vec<u64> = (0..a.seeds as u64).map(|i| c.seed.wrapping_add(1000 + i)).collect();
    let t0 = Instant::now();
    let runs: Vec<(u64, NcaWeights, sage::inference::nca_lm_trainer::WeightTrainingOutcome)> = seeds
        .par_iter()
        .map(|&s| {
            let init = seeded_nca_weights(s);
            let out = train_weights_on_examples(init.clone(), pub_train, pub_val, v, &train_cfg, &ckpt)
                .expect("training");
            (s, init, out)
        })
        .collect();
    let train_secs = t0.elapsed().as_secs_f64();
    eprintln!("published-procedure training: {:.1} min for {} seeds", train_secs / 60.0, seeds.len());

    // ── Trained longer: minibatch Adam on fresh windows from the training books ──
    let long = if a.long_steps > 0 {
        let mut rng = rng_for(c.seed, "lm-long-windows");
        let windows = sample_windows(&train_streams, a.context, a.long_steps * a.long_batch, &mut rng);
        let init = seeded_nca_weights(c.seed.wrapping_add(2000));
        let t = Instant::now();
        let (w, curve) = train_nca_minibatch(&init, &windows, a.long_batch, a.long_lr, a.grid, a.steps, v);
        eprintln!("long training: {:.1} min", t.elapsed().as_secs_f64() / 60.0);
        Some((init, w, curve, windows, t.elapsed().as_secs_f64()))
    } else {
        None
    };

    // ── Held-out test set ──
    let mut rng = rng_for(c.seed, "lm-test-windows");
    let test = sample_windows(&test_streams, a.context, a.test_examples, &mut rng);
    let targets: Vec<usize> = test.iter().map(|(_, t)| *t).collect();
    let test_unk = targets.iter().filter(|&&t| t == 0).count();
    eprintln!("test examples: {} ({} with an <unk> target)", test.len(), test_unk);

    // ── Baselines ──
    let counts = Counts::fit(v, train_streams.iter().map(|s| s.as_slice()));
    let uni = counts.unigram();
    let pub_windows: Vec<Vec<usize>> = pub_train
        .iter()
        .map(|(ctx, t)| {
            let mut w = ctx.clone();
            w.push(*t);
            w
        })
        .collect();
    let counts_small = Counts::fit(v, pub_windows.iter().map(|s| s.as_slice()));
    let uni_small = counts_small.unigram();

    let mut scored: Vec<Scored> = Vec::new();
    scored.push(score_model("unigram (3 training books)", &targets, true, |_| uni.clone()));
    scored.push(score_model(&format!("unigram (only the {} published training windows)", pub_train.len()), &targets, true, |_| uni_small.clone()));
    scored.push(score_model("copy-context (most frequent context tokens)", &targets, false, |i| {
        counts.copy_context(&test[i].0)
    }));
    scored.push(score_model("bigram (3 training books)", &targets, true, |i| {
        counts.bigram(&uni, *test[i].0.last().unwrap())
    }));
    scored.push(score_model(&format!("bigram (only the {} published training windows)", pub_train.len()), &targets, true, |i| {
        counts_small.bigram(&uni_small, *test[i].0.last().unwrap())
    }));
    if let Some((_, _, _, windows, _)) = &long {
        let lin = LinearLm::train(v, windows, a.long_batch, a.linear_lr);
        scored.push(score_model(
            &format!("linear softmax on one-hot context (same {} windows as NCA trained longer)", windows.len()),
            &targets,
            true,
            |i| lin.scores(&test[i].0),
        ));
    }
    if a.linear_big_steps > 0 {
        let mut rng = rng_for(c.seed, "lm-linear-big-windows");
        let windows = sample_windows(&train_streams, a.context, a.linear_big_steps * a.linear_big_batch, &mut rng);
        let lin = LinearLm::train(v, &windows, a.linear_big_batch, a.linear_lr);
        scored.push(score_model(
            &format!("linear softmax on one-hot context ({} windows)", windows.len()),
            &targets,
            true,
            |i| lin.scores(&test[i].0),
        ));
    }

    // ── NCA variants ──
    let test_ref = &test;
    let grid = a.grid;
    let nca = move |w: &NcaWeights, steps: usize| {
        let w = w.clone();
        move |i: usize| next_token_activations(&w, &test_ref[i].0, grid, steps, v)
    };
    let mut nca_rows: Vec<Scored> = Vec::new();
    let mut diag = Vec::new();
    for (s, init, out) in &runs {
        let trained = &out.best_weights;
        let r_tr = score_model(&format!("NCA-LM trained, published procedure (seed {s})"), &targets, true, nca(trained, a.steps));
        let r_0 = score_model(&format!("  same weights, 0 NCA steps (seed {s})"), &targets, true, nca(trained, 0));
        let r_init = score_model(&format!("  its random init, {} steps, untrained (seed {s})", a.steps), &targets, true, nca(init, a.steps));
        // Diagnostics: do trained and 0-step predict the same thing?
        let top1 = |w: &NcaWeights, steps: usize| -> Vec<usize> {
            (0..test.len())
                .into_par_iter()
                .map(|i| top_k(&next_token_activations(w, &test[i].0, a.grid, steps, v), 1, false)[0])
                .collect()
        };
        let p_tr = top1(trained, a.steps);
        let p_0 = top1(trained, 0);
        let p_init = top1(init, a.steps);
        let agree = |x: &[usize], y: &[usize]| x.iter().zip(y).filter(|(a, b)| a == b).count() as f64 / x.len() as f64;
        let in_ctx = p_tr.iter().zip(&test).filter(|(p, (ctx, _))| ctx.contains(p)).count() as f64 / test.len() as f64;
        let wi = init.to_vec();
        let wt = trained.to_vec();
        let dw: Vec<f64> = wi.iter().zip(&wt).map(|(x, y)| y - x).collect();
        // What the published code reports, and the same metric on the training examples.
        let val_pub = eval_top5_published(trained, pub_val, a.grid, a.steps, v);
        let train_pub = eval_top5_published(trained, pub_train, a.grid, a.steps, v);
        diag.push(json!({
            "seed": s,
            "best_epoch": out.best_epoch,
            "kept_initial_weights": out.best_epoch.is_none(),
            "published_eval_top5_selected_on": out.best_accuracy,
            "published_eval_top5_on_eval_set": val_pub,
            "published_eval_top5_on_training_examples": train_pub,
            "eval_set_size": pub_val.len(),
            "epoch_eval_top5": out.epoch_accuracies,
            "epoch_loss": out.epoch_losses,
            "relative_weight_change": l2_norm(&dw) / l2_norm(&wi),
            "top1_agreement_trained_vs_0_steps": agree(&p_tr, &p_0),
            "top1_agreement_trained_vs_untrained_init": agree(&p_tr, &p_init),
            "top1_prediction_is_a_context_token": in_ctx,
        }));
        nca_rows.push(r_tr);
        nca_rows.push(r_0);
        nca_rows.push(r_init);
    }
    let mut long_diag = Value::Null;
    if let Some((init, w, curve, windows, secs)) = &long {
        nca_rows.push(score_model(
            &format!("NCA-LM trained longer ({} Adam steps × {} windows)", a.long_steps, a.long_batch),
            &targets,
            true,
            nca(w, a.steps),
        ));
        nca_rows.push(score_model("  same weights, 0 NCA steps", &targets, true, nca(w, 0)));
        let wi = init.to_vec();
        let dw: Vec<f64> = wi.iter().zip(w.to_vec()).map(|(x, y)| y - x).collect();
        long_diag = json!({
            "windows": windows.len(),
            "minutes": secs / 60.0,
            "loss_curve": curve,
            "relative_weight_change": l2_norm(&dw) / l2_norm(&wi),
        });
    }

    // ── Tables ──
    let reps = c.bootstrap;
    let bseed = rng_for(c.seed, "lm-bootstrap").gen::<u64>();
    let chance_incl = vec![("uniform chance (k / V)".to_string(), 1.0 / v as f64, 5.0 / v as f64)];
    let chance_excl = vec![("uniform chance (k / (V−1))".to_string(), 1.0 / (v - 1) as f64, 5.0 / (v - 1) as f64)];
    let all_rows: Vec<&Scored> = nca_rows.iter().chain(scored.iter()).collect();
    let (md_x, js_x) = table(&all_rows, &chance_excl, true, reps, bseed);
    let (md_i, js_i) = table(&all_rows, &chance_incl, false, reps, bseed);

    // Paired comparisons for the first seed.
    let mut cmp_md = String::from("| comparison (top-5, `<unk>` targets excluded) | difference, points [95% CI] |\n|---|---|\n");
    let mut cmp_js = Vec::new();
    let find = |prefix: &str| all_rows.iter().find(|r| r.name.starts_with(prefix)).copied();
    if let Some(tr) = find("NCA-LM trained, published") {
        let pairs = [
            ("  same weights, 0 NCA steps", "trained − same weights at 0 steps"),
            ("  its random init", "trained − its untrained init"),
            ("unigram (3 training books)", "trained − unigram"),
            ("copy-context", "trained − copy-context"),
            ("bigram (3 training books)", "trained − bigram"),
        ];
        for (p, label) in pairs {
            if let Some(o) = find(p) {
                let d = estimate_diff(&tr.top5_x, &o.top5_x, reps, bseed.wrapping_add(7));
                let _ = writeln!(cmp_md, "| {label} | {} |", d.pp());
                cmp_js.push(json!({"comparison": label, "top5_excl_unk_diff": d.json()}));
            }
        }
    }
    if let Some(lg) = find("NCA-LM trained longer") {
        for (p, label) in [
            ("unigram (3 training books)", "trained longer − unigram"),
            ("copy-context", "trained longer − copy-context"),
            ("bigram (3 training books)", "trained longer − bigram"),
            ("linear softmax on one-hot context (same", "trained longer − linear softmax (same windows)"),
        ] {
            if let Some(o) = find(p) {
                let d = estimate_diff(&lg.top5_x, &o.top5_x, reps, bseed.wrapping_add(8));
                let _ = writeln!(cmp_md, "| {label} | {} |", d.pp());
                cmp_js.push(json!({"comparison": label, "top5_excl_unk_diff": d.json()}));
            }
        }
    }

    let mut md = String::new();
    let _ = writeln!(md, "## NCA language model — held-out next-token prediction\n");
    let _ = writeln!(
        md,
        "Train books: {} ({} tokens). Test books: {} ({} tokens). Vocabulary {} (SimpleTokenizer, \
         deterministic ties); `<unk>` is {:.1}% of training and {:.1}% of test tokens. Grid {}×{}, {} NCA steps, \
         context {}. Published procedure: {} training / {} eval windows, {} epochs, batch {}, lr {}. \
         Test: {} windows from the test books ({} with an `<unk>` target). Seeds: {:?}. 95% CIs: \
         percentile bootstrap over test windows ({} resamples).\n",
        a.train_books, train_tokens, a.test_books, test_tokens, v,
        unk_rate(&train_streams) * 100.0, unk_rate(&test_streams) * 100.0,
        a.grid, a.grid, a.steps, a.context, pub_train.len(), pub_val.len(), a.epochs, a.batch, a.lr,
        test.len(), test_unk, seeds, reps
    );
    let _ = writeln!(md, "### `<unk>` targets excluded (and `<unk>` removed from every model's candidates)\n\n{md_x}");
    let _ = writeln!(md, "### All targets, `<unk>` included\n\n{md_i}");
    let _ = writeln!(md, "### Paired differences\n\n{cmp_md}");
    let _ = writeln!(md, "### Diagnostics of the published procedure\n");
    let _ = writeln!(md, "| seed | epoch kept | published eval top-5 (selected on, n={}) | published metric on the {} training windows | relative weight change | top-1 same as 0-step | top-1 same as untrained init | top-1 is a context token |\n|---|---|---|---|---|---|---|---|", pub_val.len(), pub_train.len());
    for d in &diag {
        let _ = writeln!(
            md,
            "| {} | {} | {:.1}% | {:.1}% | {:.4} | {:.1}% | {:.1}% | {:.1}% |",
            d["seed"],
            match d["best_epoch"].as_u64() { Some(e) => format!("{}", e + 1), None => "none (initial weights kept)".into() },
            d["published_eval_top5_selected_on"].as_f64().unwrap() * 100.0,
            d["published_eval_top5_on_training_examples"].as_f64().unwrap() * 100.0,
            d["relative_weight_change"].as_f64().unwrap(),
            d["top1_agreement_trained_vs_0_steps"].as_f64().unwrap() * 100.0,
            d["top1_agreement_trained_vs_untrained_init"].as_f64().unwrap() * 100.0,
            d["top1_prediction_is_a_context_token"].as_f64().unwrap() * 100.0,
        );
    }
    if !long_diag.is_null() {
        let _ = writeln!(md, "\nTrained longer: relative weight change {:.3}; loss curve (step, mean batch loss): {}",
            long_diag["relative_weight_change"].as_f64().unwrap_or(f64::NAN),
            long_diag["loss_curve"]);
    }
    let js = json!({
        "experiment": "lm",
        "config": {
            "train_books": a.train_books, "test_books": a.test_books, "vocab": v, "grid": a.grid,
            "steps": a.steps, "context": a.context, "max_examples": a.max_examples, "epochs": a.epochs,
            "batch": a.batch, "lr": a.lr, "seeds": seeds, "test_examples": test.len(),
            "test_unk_targets": test_unk, "train_tokens": train_tokens, "test_tokens": test_tokens,
            "train_unk_rate": unk_rate(&train_streams), "test_unk_rate": unk_rate(&test_streams),
            "long_steps": a.long_steps, "long_batch": a.long_batch, "long_lr": a.long_lr,
            "linear_lr": a.linear_lr, "bootstrap": reps, "master_seed": c.seed,
            "published_training_minutes": train_secs / 60.0,
        },
        "excluding_unk": js_x,
        "including_unk": js_i,
        "paired": cmp_js,
        "published_procedure_diagnostics": diag,
        "trained_longer": long_diag,
    });
    write_outputs(c, "lm", &md, &js);
}

/// Minibatch Adam on the NCA-LM (gradient by `example_loss_and_grad`, the same computation
/// the published loop uses), clipping each batch gradient to norm 1 as the published loop
/// does, cosine LR decay. Returns the final weights and a loss curve.
fn train_nca_minibatch(
    init: &NcaWeights,
    windows: &[(Vec<usize>, usize)],
    batch: usize,
    lr: f64,
    grid: usize,
    steps: usize,
    v: usize,
) -> (NcaWeights, Vec<(usize, f64)>) {
    let mut params = init.to_vec();
    let n = params.len();
    let (mut m, mut s2) = (vec![0.0; n], vec![0.0; n]);
    let (b1, b2, eps) = (0.9f64, 0.999f64, 1e-8);
    let total = windows.len() / batch;
    let mut curve = Vec::new();
    let mut window_loss = 0.0;
    let mut window_n = 0;
    for step in 0..total {
        let lr_t = lr * 0.5 * (1.0 + (std::f64::consts::PI * step as f64 / total as f64).cos());
        let w = NcaWeights::from_vec(&params);
        let chunk = &windows[step * batch..(step + 1) * batch];
        let res: Vec<(f64, Vec<f64>)> = chunk
            .par_iter()
            .map(|(ctx, t)| example_loss_and_grad(&w, ctx, *t, grid, steps, v))
            .collect();
        let mut g = vec![0.0; n];
        let mut loss = 0.0;
        for (l, gi) in &res {
            loss += l;
            for (o, x) in g.iter_mut().zip(gi) {
                *o += x;
            }
        }
        let inv = 1.0 / batch as f64;
        g.iter_mut().for_each(|x| *x *= inv);
        let norm = l2_norm(&g);
        if norm > 1.0 {
            g.iter_mut().for_each(|x| *x /= norm);
        }
        let t = (step + 1) as i32;
        let (bc1, bc2) = (1.0 - b1.powi(t), 1.0 - b2.powi(t));
        for i in 0..n {
            m[i] = b1 * m[i] + (1.0 - b1) * g[i];
            s2[i] = b2 * s2[i] + (1.0 - b2) * g[i] * g[i];
            params[i] -= lr_t * (m[i] / bc1) / ((s2[i] / bc2).sqrt() + eps);
        }
        window_loss += loss * inv;
        window_n += 1;
        if (step + 1) % 100 == 0 || step + 1 == total {
            let avg = window_loss / window_n as f64;
            curve.push((step + 1, (avg * 1000.0).round() / 1000.0));
            eprintln!("  long training step {}/{}: mean loss {:.4}", step + 1, total, avg);
            window_loss = 0.0;
            window_n = 0;
        }
    }
    (NcaWeights::from_vec(&params), curve)
}

// ════════════════════════════════════════════════════════════════════════════
// Experiment 2: the NCA knowledge grid
// ════════════════════════════════════════════════════════════════════════════

const FIRST: &[&str] = &[
    "Ada", "Bruno", "Carla", "Dmitri", "Elena", "Farid", "Greta", "Hugo", "Ines", "Jonas",
    "Keiko", "Lars", "Mira", "Nikolai", "Olga", "Pablo", "Quinn", "Rosa", "Stefan", "Tamara",
    "Umar", "Vera", "Walter", "Ximena", "Yusuf", "Zora", "Anton", "Beatrix", "Cyril", "Dagny",
    "Emil", "Fiona", "Gustav", "Hana", "Igor", "Jana", "Kofi", "Lena", "Marco", "Nadia",
    "Oskar", "Petra", "Rafael", "Selma", "Tobias", "Ulla", "Viktor", "Wanda", "Yara", "Zeno",
    "Amara", "Bjorn", "Celine", "Dario", "Esther", "Felix", "Gloria", "Henrik", "Ilse", "Jasper",
    "Karin", "Leon", "Maren", "Nils", "Ottilie", "Pieter", "Renate", "Sven", "Thea", "Uwe",
    "Valentina", "Wilhelm", "Xaver", "Yvonne", "Zlatan", "Agnes", "Boris", "Clara", "Dolores", "Erik",
    "Frida", "Gideon", "Helga", "Ivo", "Judith", "Kasimir", "Linnea", "Matteo", "Nora", "Orlando",
    "Paula", "Ruben", "Sabine", "Timo", "Ursula", "Vincent", "Wiebke", "Yannick", "Zita", "Albert",
];
const LAST: &[&str] = &[
    "Abernathy", "Bergstrom", "Castellano", "Dvorak", "Eriksen", "Fontaine", "Gallagher", "Hartmann",
    "Ivanova", "Jankowski", "Kowalczyk", "Lindqvist", "Moreau", "Nakamura", "Okafor", "Petrovic",
    "Quintero", "Rasmussen", "Schneider", "Takahashi", "Underwood", "Varga", "Whitfield", "Xu",
    "Yilmaz", "Zimmermann", "Albrecht", "Brennan", "Carvalho", "Delacroix", "Esposito", "Fischer",
    "Gonzaga", "Halvorsen", "Iglesias", "Jovanovic", "Kaminski", "Laurent", "Mancini", "Novak",
    "Oyelaran", "Pellegrini", "Rinaldi", "Sorensen", "Tanaka", "Ulrich", "Vasquez", "Weber",
    "Yamamoto", "Zielinski", "Andersson", "Baptiste", "Ciobanu", "Dubois", "Engel", "Ferreira",
    "Gruber", "Horvath", "Ishikawa", "Jensen", "Keller", "Lombardi", "Mazur", "Nieminen",
    "Ortega", "Popescu", "Romano", "Svoboda", "Toivonen", "Urbanski", "Vogel", "Wojcik",
    "Yoshida", "Zamora", "Aaltonen", "Bianchi", "Costa", "Dahl", "Eklund", "Falk",
    "Gallo", "Holm", "Iversen", "Jakobsen", "Kruger", "Lund", "Marchetti", "Nyberg",
    "Olsen", "Pohl", "Ricci", "Strand", "Thorsen", "Ueda", "Vidal", "Winter",
    "Yates", "Zeller", "Arnaud", "Becker",
];
const CITIES: &[&str] = &[
    "Porto", "Krakow", "Bergen", "Lyon", "Osaka", "Lagos", "Quito", "Tallinn", "Graz", "Seville",
    "Gdansk", "Turin", "Leipzig", "Aarhus", "Utrecht", "Bilbao", "Brno", "Tampere", "Cork", "Malmo",
    "Valparaiso", "Mombasa", "Hobart", "Halifax", "Tucson", "Kyoto", "Pune", "Izmir", "Tbilisi", "Riga",
];
const JOBS: &[&str] = &[
    "pharmacist", "carpenter", "surveyor", "librarian", "translator", "electrician", "veterinarian",
    "baker", "architect", "pilot", "dentist", "geologist", "plumber", "journalist", "nurse",
    "accountant", "firefighter", "beekeeper", "locksmith", "cartographer", "midwife", "welder",
    "zookeeper", "chemist", "tailor", "optician", "stonemason", "radiologist", "brewer", "sommelier",
];
const ANIMALS: &[&str] = &[
    "tortoise", "parrot", "ferret", "hedgehog", "goldfish", "rabbit", "iguana", "cockatiel",
    "hamster", "chinchilla", "greyhound", "Siamese cat", "axolotl", "canary", "gecko", "dachshund",
    "guinea pig", "corn snake", "border collie", "budgie",
];
const FOODS: &[&str] = &[
    "lasagne", "paella", "ramen", "goulash", "falafel", "risotto", "borscht", "pierogi", "moussaka",
    "jollof rice", "pad thai", "ceviche", "shakshuka", "bibimbap", "fish and chips", "tagine",
    "gnocchi", "pho", "empanadas", "dumplings",
];
const CARS: &[&str] = &[
    "red Volvo", "blue Fiat", "green Skoda", "white Toyota", "black Saab", "silver Peugeot",
    "yellow Renault", "grey Honda", "orange Citroen", "brown Subaru", "red Mazda", "blue Opel",
    "green Land Rover", "white Kia", "black Audi", "silver Dacia",
];
const INSTRUMENTS: &[&str] = &[
    "cello", "trumpet", "accordion", "harp", "clarinet", "banjo", "oboe", "viola", "saxophone",
    "bassoon", "ukulele", "mandolin", "trombone", "flute", "double bass", "sitar",
];
const STREETS: &[&str] = &[
    "Maple", "Harbour", "Chestnut", "Mill", "Orchard", "Station", "Bridge", "Willow", "Church",
    "Market", "Elm", "Quarry", "Linden", "Canal", "Rose", "Garden", "Cedar", "Fountain", "Hill",
    "Meadow", "Ash", "Birch", "Castle", "Dock",
];
const SUBJECTS: &[&str] = &[
    "astronomy", "linguistics", "economics", "marine biology", "philosophy", "civil engineering",
    "art history", "statistics", "anthropology", "organic chemistry", "music theory",
    "political science", "geography", "mathematics", "archaeology", "computer science",
    "psychology", "forestry", "nutrition", "medieval literature",
];

/// A synthetic fact and two queries for it.
struct Fact {
    text: String,
    /// A question that asks for the same fact in other words (shares only the name).
    paraphrase: String,
}

/// Facts about synthetic people, 4 relations per person, so that a name alone does not
/// identify the fact. Deterministic in `seed`; the first `n` facts of a larger set are the
/// facts of the smaller set.
fn make_facts(n_max: usize, seed: u64) -> Vec<Fact> {
    let mut rng = rng_for(seed, "grid-facts");
    let mut people: Vec<(usize, usize)> = (0..FIRST.len())
        .flat_map(|f| (0..LAST.len()).map(move |l| (f, l)))
        .collect();
    people.shuffle(&mut rng);
    let mut facts = Vec::with_capacity(n_max);
    'outer: for &(f, l) in &people {
        let p = format!("{} {}", FIRST[f], LAST[l]);
        let mut rels: Vec<usize> = (0..8).collect();
        rels.shuffle(&mut rng);
        for &r in &rels[..4] {
            if facts.len() == n_max {
                break 'outer;
            }
            let pick = |list: &[&str], rng: &mut StdRng| list[rng.gen_range(0..list.len())].to_string();
            let (text, paraphrase) = match r {
                0 => (format!("{p} was born in {}.", pick(CITIES, &mut rng)), format!("Which city is {p} originally from?")),
                1 => (format!("{p} works as a {}.", pick(JOBS, &mut rng)), format!("What does {p} do for a living?")),
                2 => (format!("{p} keeps a {} as a pet.", pick(ANIMALS, &mut rng)), format!("What kind of animal lives with {p}?")),
                3 => (format!("{p}'s favourite food is {}.", pick(FOODS, &mut rng)), format!("Which dish does {p} enjoy eating the most?")),
                4 => (format!("{p} drives a {}.", pick(CARS, &mut rng)), format!("What vehicle does {p} own?")),
                5 => (format!("{p} plays the {}.", pick(INSTRUMENTS, &mut rng)), format!("Which musical instrument does {p} know?")),
                6 => (format!("{p} lives on {} Street.", pick(STREETS, &mut rng)), format!("On which road is {p}'s home?")),
                _ => (format!("{p} studied {} at university.", pick(SUBJECTS, &mut rng)), format!("What was {p}'s college major?")),
            };
            facts.push(Fact { text, paraphrase });
        }
    }
    assert_eq!(facts.len(), n_max, "not enough synthetic people for {n_max} facts");
    facts
}

/// A replica of the encoder's Johnson–Lindenstrauss slot projection (`project_to_slots`,
/// which is crate-private): the deterministic coefficient matrix, then L2 normalisation.
/// `run_grid` checks it against what `write_knowledge` actually stores.
struct SlotProjection {
    dim: usize,
    m: Vec<f64>, // NUM_EMBED_SLOTS × dim
}

impl SlotProjection {
    fn new(dim: usize) -> Self {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let scale = 1.0 / (dim as f64).sqrt();
        let mut m = vec![0.0; NUM_EMBED_SLOTS * dim];
        for slot in 0..NUM_EMBED_SLOTS {
            for j in 0..dim {
                let mut h = DefaultHasher::new();
                (slot, j).hash(&mut h);
                let h1 = h.finish();
                let mut h = DefaultHasher::new();
                (j, slot, 0xDEADBEEFu64).hash(&mut h);
                let h2 = h.finish();
                let u1 = (h1 as f64 / u64::MAX as f64).max(1e-10);
                let u2 = h2 as f64 / u64::MAX as f64;
                let g = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
                m[slot * dim + j] = g * scale;
            }
        }
        SlotProjection { dim, m }
    }

    fn project(&self, f: &[f64]) -> Vec<f64> {
        assert_eq!(f.len(), self.dim);
        let mut s: Vec<f64> = (0..NUM_EMBED_SLOTS)
            .map(|i| self.m[i * self.dim..(i + 1) * self.dim].iter().zip(f).map(|(a, b)| a * b).sum())
            .collect();
        let mag = l2_norm(&s);
        if mag > 1e-10 {
            s.iter_mut().for_each(|x| *x /= mag);
        }
        s
    }
}

fn normalized(mut v: Vec<f64>) -> Vec<f64> {
    let n = l2_norm(&v);
    if n > 1e-12 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let d: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let n = l2_norm(a) * l2_norm(b);
    if n < 1e-12 { 0.0 } else { d / n }
}

/// Brute-force cosine: indices of the 5 most similar vectors (ties to the lower index).
fn flat_top5(q: &[f64], db: &[Vec<f64>], valid: Option<&[bool]>) -> Vec<usize> {
    let scores: Vec<f64> = db
        .iter()
        .enumerate()
        .map(|(i, v)| match valid {
            Some(ok) if !ok[i] => f64::NEG_INFINITY,
            _ => cosine(q, v),
        })
        .collect();
    top_k(&scores, 5, false)
}

/// `NCAKnowledge::encode` with a given feature vector instead of `encode_text(text)`:
/// `write_knowledge`, the text store entry, and the recency-channel update, exactly as
/// `encode` does them.
fn grid_insert(k: &mut NCAKnowledge, text: &str, fv: &FeatureVector, confidence: f64) -> (usize, usize) {
    let pos = write_knowledge(&mut k.grid, fv, confidence, 0.0, &k.config);
    k.text_store.insert(pos.0, pos.1, text.to_string());
    for row in k.grid.cells.iter_mut() {
        for cell in row.iter_mut() {
            cell[MEMORY_RECENCY] *= 0.95;
        }
    }
    k.grid.cells[pos.1][pos.0][MEMORY_RECENCY] = 1.0;
    pos
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i]
}

/// Per-query 0/1 outcomes of one system.
struct Hits {
    h1: Vec<f64>,
    h5: Vec<f64>,
}

impl Hits {
    fn from_ranked(ranked: &[Vec<usize>], gold: &[usize]) -> Self {
        Hits {
            h1: ranked.iter().zip(gold).map(|(r, g)| (r.first() == Some(g)) as u8 as f64).collect(),
            h5: ranked.iter().zip(gold).map(|(r, g)| r.contains(g) as u8 as f64).collect(),
        }
    }
}

fn run_grid(a: &GridArgs) {
    let c = &a.common;
    let sizes: Vec<usize> = parse_list(&a.sizes);
    let mut conso: Vec<usize> = parse_list(&a.conso);
    conso.sort_unstable();
    conso.dedup();
    let embedders: Vec<String> = parse_list(&a.embedders);
    let n_max = *sizes.iter().max().unwrap();
    let facts = make_facts(n_max, c.seed);
    let reps = c.bootstrap;
    let bseed = rng_for(c.seed, "grid-bootstrap").gen::<u64>();

    // Query sets: all facts for small stores, a seeded sample otherwise (same sample for
    // every embedder and system).
    let query_sets: Vec<Vec<usize>> = sizes
        .iter()
        .map(|&n| {
            let mut idx: Vec<usize> = (0..n).collect();
            if n > a.queries {
                let mut rng = rng_for(c.seed, &format!("grid-queries-{n}"));
                idx.shuffle(&mut rng);
                idx.truncate(a.queries);
                idx.sort_unstable();
            }
            idx
        })
        .collect();
    let mut para_needed: Vec<usize> = query_sets.iter().flatten().copied().collect();
    para_needed.sort_unstable();
    para_needed.dedup();

    let proj = SlotProjection::new(96);
    let mut md = String::new();
    let mut js_all = Vec::new();
    let _ = writeln!(md, "## NCA knowledge grid — recall vs flat cosine\n");
    let _ = writeln!(
        md,
        "Synthetic facts (4 per person, 8 relation templates); exact queries are the fact text, \
         paraphrase queries ask for the fact in other words and share only the person's name. \
         Queries: all facts up to {} facts, else {} sampled. Fact confidence {}. hit@k: the \
         fact's text is among the top k. 95% CIs: bootstrap over queries ({} resamples).\n",
        a.queries, a.queries, a.confidence, reps
    );

    for emb in &embedders {
        eprintln!("== embedder {emb}");
        // full: what the embedder gives; f96: the grid's 96-d feature vector (as
        // `encode_text` makes it); semantic: how the decoder should treat it.
        let (full_facts, full_para, full_para_prefixed, semantic): GridEmbeddings =
            match emb.as_str() {
                "bge" => {
                    use sage::embed::Embedder;
                    let e = sage::embed::FastEmbedder::new(sage::embed::BGE_SMALL)
                        .unwrap_or_else(|err| panic!("BGE-small not available offline in $SAGE_HOME/models/fastembed: {err}"));
                    let t = Instant::now();
                    let texts: Vec<&str> = facts.iter().map(|f| f.text.as_str()).collect();
                    let mut ff = Vec::with_capacity(texts.len());
                    for chunk in texts.chunks(512) {
                        ff.extend(e.embed_documents(chunk).expect("embed").into_iter().map(|v| v.into_iter().map(f64::from).collect::<Vec<f64>>()));
                    }
                    let ptexts: Vec<&str> = para_needed.iter().map(|&i| facts[i].paraphrase.as_str()).collect();
                    let pv = e.embed_documents(&ptexts).expect("embed");
                    let para: HashMap<usize, Vec<f64>> = para_needed.iter().copied().zip(pv.into_iter().map(|v| v.into_iter().map(f64::from).collect())).collect();
                    let mut pref = HashMap::new();
                    for &i in &para_needed {
                        let q = e.embed_query(&facts[i].paraphrase).expect("embed");
                        pref.insert(i, q.into_iter().map(f64::from).collect::<Vec<f64>>());
                    }
                    eprintln!("embedded {} facts + {} queries in {:.1}s", ff.len(), para.len(), t.elapsed().as_secs_f64());
                    (ff, para, Some(pref), true)
                }
                "hash" => {
                    let cfg = NCAKnowledge::new().offline().config.clone();
                    let ff: Vec<Vec<f64>> = facts.iter().map(|f| encode_text_hash(&f.text, &cfg).values).collect();
                    let para = para_needed.iter().map(|&i| (i, encode_text_hash(&facts[i].paraphrase, &cfg).values)).collect();
                    (ff, para, None, false)
                }
                other => panic!("unknown embedder {other}"),
            };
        let to96 = |v: &Vec<f64>| -> Vec<f64> {
            if semantic { normalized(reduce_embedding(v, 96)) } else { v.clone() }
        };
        let f96: Vec<Vec<f64>> = full_facts.iter().map(to96).collect();
        let s48: Vec<Vec<f64>> = f96.iter().map(|v| proj.project(v)).collect();
        let p96: HashMap<usize, Vec<f64>> = full_para.iter().map(|(&i, v)| (i, to96(v))).collect();
        let p48: HashMap<usize, Vec<f64>> = p96.iter().map(|(&i, v)| (i, proj.project(v))).collect();
        let full_dim = full_facts[0].len();

        let _ = writeln!(md, "### Embedder: {}\n", if semantic {
            "BGE-small-en-v1.5 (384-d) → grid features 96-d (`reduce_embedding`, as `encode_text` does) → 48 slots (JL projection)"
        } else {
            "the grid's offline hash encoder (`encode_text_hash`, 96-d) → 48 slots (JL projection)"
        });
        let _ = writeln!(md, "| N | query | system | hit@1 % [95% CI] | hit@5 % [95% CI] |\n|---|---|---|---|---|");
        let mut lat_md = String::from("| N | system | median ms/query | p95 ms/query |\n|---|---|---|---|\n");
        let mut store_md = String::from("| N | cells used | facts not at their primary cell | facts whose text was overwritten (unrecoverable) |\n|---|---|---|---|\n");

        for (si, &n) in sizes.iter().enumerate() {
            let qs = &query_sets[si];
            let gold: Vec<usize> = qs.clone();
            eprintln!("  N = {n}: building grid");
            let mut k = NCAKnowledge::new().offline();
            let mut pos = Vec::with_capacity(n);
            for i in 0..n {
                let fv = FeatureVector { values: f96[i].clone(), is_semantic: semantic };
                let was_empty = i == 0;
                let p = grid_insert(&mut k, &facts[i].text, &fv, a.confidence);
                if was_empty {
                    // The replica of the slot projection must match what the grid stores.
                    let stored = cell_embedding_vec(&k.grid, p.1, p.0);
                    let expect: Vec<f64> = s48[i].iter().map(|x| (x * 0.5).clamp(-1.0, 1.0)).collect();
                    let err = stored.iter().zip(&expect).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max);
                    assert!(err < 1e-12, "slot projection replica differs from write_knowledge (max err {err})");
                }
                pos.push(p);
            }
            let primary_miss = (0..n)
                .filter(|&i| {
                    let fv = FeatureVector { values: f96[i].clone(), is_semantic: semantic };
                    feature_to_position(&fv, k.grid.width, k.grid.height) != pos[i]
                })
                .count();
            let intact: Vec<bool> = (0..n).map(|i| k.text_store.peek(pos[i].0, pos[i].1) == Some(facts[i].text.as_str())).collect();
            let lost = intact.iter().filter(|x| !**x).count();
            let mut cells: Vec<(usize, usize)> = pos.clone();
            cells.sort_unstable();
            cells.dedup();
            let _ = writeln!(store_md, "| {n} | {} | {} | {} |", cells.len(), primary_miss, lost);
            let text_to_idx: HashMap<&str, usize> = facts[..n].iter().enumerate().map(|(i, f)| (f.text.as_str(), i)).collect();

            let mut results: Vec<(String, String, Hits)> = Vec::new();
            for qtype in ["exact", "paraphrase"] {
                let qfull = |i: usize| -> Vec<f64> { if qtype == "exact" { full_facts[i].clone() } else { full_para[&i].clone() } };
                let q96 = |i: usize| -> Vec<f64> { if qtype == "exact" { f96[i].clone() } else { p96[&i].clone() } };
                let q48 = |i: usize| -> Vec<f64> { if qtype == "exact" { s48[i].clone() } else { p48[&i].clone() } };
                let ranked_full: Vec<Vec<usize>> = qs.par_iter().map(|&i| flat_top5(&qfull(i), &full_facts[..n], None)).collect();
                results.push((qtype.into(), format!("flat cosine, full {full_dim}-d"), Hits::from_ranked(&ranked_full, &gold)));
                if qtype == "paraphrase" {
                    if let Some(pref) = &full_para_prefixed {
                        let r: Vec<Vec<usize>> = qs.par_iter().map(|&i| flat_top5(&pref[&i], &full_facts[..n], None)).collect();
                        results.push((qtype.into(), format!("flat cosine, full {full_dim}-d, BGE query prefix (v0.7 product setting)"), Hits::from_ranked(&r, &gold)));
                    }
                }
                if semantic {
                    let r: Vec<Vec<usize>> = qs.par_iter().map(|&i| flat_top5(&q96(i), &f96[..n], None)).collect();
                    results.push((qtype.into(), "flat cosine, the grid's 96-d features".into(), Hits::from_ranked(&r, &gold)));
                }
                let r48: Vec<Vec<usize>> = qs.par_iter().map(|&i| flat_top5(&q48(i), &s48[..n], None)).collect();
                results.push((qtype.into(), "flat cosine, the same 48-d slot vectors the grid stores".into(), Hits::from_ranked(&r48, &gold)));
            }

            // The grid itself, with consolidation off and on (cumulative steps on one grid).
            let mut done = 0;
            let mut lat_rows = Vec::new();
            for &cs in &conso {
                if cs > done {
                    k.grid.consolidate_knowledge(cs - done);
                    done = cs;
                }
                for qtype in ["exact", "paraphrase"] {
                    let qfv = |i: usize| FeatureVector {
                        values: if qtype == "exact" { f96[i].clone() } else { p96[&i].clone() },
                        is_semantic: semantic,
                    };
                    let ranked: Vec<Vec<usize>> = qs
                        .par_iter()
                        .map(|&i| {
                            query_knowledge_by_features_with_text(&k.grid, &qfv(i), &k.config, 5, Some(&k.text_store))
                                .into_iter()
                                .filter_map(|r| r.text.and_then(|t| text_to_idx.get(t.as_str()).copied()))
                                .collect()
                        })
                        .collect();
                    results.push((qtype.into(), format!("NCA grid query, {cs} consolidation steps"), Hits::from_ranked(&ranked, &gold)));
                    // Cosine against the vectors as stored in the cells (after any collision
                    // blending and consolidation), facts with overwritten text excluded:
                    // separates storage effects from the decoder's extra score terms.
                    let stored: Vec<Vec<f64>> = pos.iter().map(|p| cell_embedding_vec(&k.grid, p.1, p.0).to_vec()).collect();
                    let q48 = |i: usize| -> Vec<f64> { if qtype == "exact" { s48[i].clone() } else { p48[&i].clone() } };
                    let r: Vec<Vec<usize>> = qs.par_iter().map(|&i| flat_top5(&q48(i), &stored, Some(&intact))).collect();
                    results.push((qtype.into(), format!("cosine vs vectors as stored in the grid cells, {cs} consolidation steps"), Hits::from_ranked(&r, &gold)));
                }
                if cs == 0 {
                    // Latency, one query at a time.
                    let lq: Vec<usize> = qs.iter().copied().take(a.latency_queries).collect();
                    let mut tg: Vec<f64> = lq.iter().map(|&i| {
                        let fv = FeatureVector { values: p96[&i].clone(), is_semantic: semantic };
                        let t = Instant::now();
                        let r = query_knowledge_by_features_with_text(&k.grid, &fv, &k.config, 5, Some(&k.text_store));
                        std::hint::black_box(r);
                        t.elapsed().as_secs_f64() * 1000.0
                    }).collect();
                    let mut tf: Vec<f64> = lq.iter().map(|&i| {
                        let t = Instant::now();
                        std::hint::black_box(flat_top5(&full_para[&i], &full_facts[..n], None));
                        t.elapsed().as_secs_f64() * 1000.0
                    }).collect();
                    let mut t48: Vec<f64> = lq.iter().map(|&i| {
                        let t = Instant::now();
                        std::hint::black_box(flat_top5(&p48[&i], &s48[..n], None));
                        t.elapsed().as_secs_f64() * 1000.0
                    }).collect();
                    for v in [&mut tg, &mut tf, &mut t48] {
                        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    }
                    lat_rows.push(("NCA grid query".to_string(), tg));
                    lat_rows.push((format!("flat cosine, full {full_dim}-d"), tf));
                    lat_rows.push(("flat cosine, 48-d".to_string(), t48));
                }
            }
            for (name, t) in &lat_rows {
                let _ = writeln!(lat_md, "| {n} | {name} | {:.3} | {:.3} |", percentile(t, 0.5), percentile(t, 0.95));
            }
            let mut size_js = Vec::new();
            for (qtype, sys, h) in &results {
                let e1 = estimate(&h.h1, reps, bseed);
                let e5 = estimate(&h.h5, reps, bseed.wrapping_add(1));
                let _ = writeln!(md, "| {n} | {qtype} | {sys} | {} | {} |", e1.pct(), e5.pct());
                size_js.push(json!({"query": qtype, "system": sys, "hit1": e1.json(), "hit5": e5.json()}));
            }
            // Paired: grid (0 steps) − flat on the same 48-d vectors, and the effect of consolidation.
            let get = |q: &str, s: &str| results.iter().find(|(qq, ss, _)| qq == q && ss.starts_with(s)).map(|(_, _, h)| h);
            let mut paired = Vec::new();
            for q in ["exact", "paraphrase"] {
                let g0 = get(q, "NCA grid query, 0 ");
                let f48 = get(q, "flat cosine, the same 48-d");
                let ffull = get(q, "flat cosine, full");
                if let (Some(g0), Some(f48), Some(ffull)) = (g0, f48, ffull) {
                    let d_grid = estimate_diff(&g0.h1, &f48.h1, reps, bseed.wrapping_add(3));
                    let d_comp = estimate_diff(&f48.h1, &ffull.h1, reps, bseed.wrapping_add(4));
                    paired.push(json!({"query": q, "grid0_minus_flat48_hit1": d_grid.json(), "flat48_minus_full_hit1": d_comp.json()}));
                    for &cs in conso.iter().filter(|&&x| x > 0) {
                        if let Some(gc) = get(q, &format!("NCA grid query, {cs} ")) {
                            let d = estimate_diff(&gc.h1, &g0.h1, reps, bseed.wrapping_add(5));
                            paired.push(json!({"query": q, "consolidation_steps": cs, "grid_minus_grid0_hit1": d.json()}));
                        }
                    }
                }
            }
            js_all.push(json!({
                "embedder": emb, "n": n, "queries": qs.len(), "cells_used": cells.len(),
                "not_at_primary": primary_miss, "text_overwritten": lost,
                "results": size_js, "paired": paired,
                "latency_ms": lat_rows.iter().map(|(s, t)| json!({"system": s, "median": percentile(t, 0.5), "p95": percentile(t, 0.95)})).collect::<Vec<_>>(),
            }));
        }
        let _ = writeln!(md, "\nStorage:\n\n{store_md}\nLatency (one query at a time, paraphrase queries, consolidation off; the machine was shared, so treat absolute numbers as rough):\n\n{lat_md}");
    }
    // Paired summary table.
    let later: Vec<usize> = conso.iter().copied().filter(|&x| x > 0).collect();
    let mut pm = String::from("### Paired differences in hit@1 (points, 95% CI)\n\n| embedder | N | query | grid (0 steps) − flat on the same 48-d vectors | flat 48-d − flat full |");
    for cs in &later {
        let _ = write!(pm, " grid {cs} steps − grid 0 |");
    }
    pm.push_str("\n|---|---|---|---|---|");
    for _ in &later {
        pm.push_str("---|");
    }
    pm.push('\n');
    for s in &js_all {
        for p in s["paired"].as_array().unwrap().iter().filter(|p| p.get("grid0_minus_flat48_hit1").is_some()) {
            let q = p["query"].as_str().unwrap();
            let fmt = |v: &Value| format!("{:+.1} [{:+.1}, {:+.1}]", v["mean"].as_f64().unwrap() * 100.0, v["ci95"][0].as_f64().unwrap() * 100.0, v["ci95"][1].as_f64().unwrap() * 100.0);
            let cons = |cs: u64| s["paired"].as_array().unwrap().iter()
                .find(|x| x["query"] == q && x["consolidation_steps"].as_u64() == Some(cs))
                .map(|x| fmt(&x["grid_minus_grid0_hit1"])).unwrap_or_else(|| "–".into());
            let _ = write!(pm, "| {} | {} | {} | {} | {} |", s["embedder"].as_str().unwrap(), s["n"], q,
                fmt(&p["grid0_minus_flat48_hit1"]), fmt(&p["flat48_minus_full_hit1"]));
            for &cs in &later {
                let _ = write!(pm, " {} |", cons(cs as u64));
            }
            pm.push('\n');
        }
    }
    md.push_str(&pm);
    let js = json!({
        "experiment": "grid",
        "config": {"sizes": sizes, "queries": a.queries, "conso": conso, "embedders": embedders,
                    "confidence": a.confidence, "bootstrap": reps, "master_seed": c.seed},
        "results": js_all,
    });
    write_outputs(c, "grid", &md, &js);
}

// ════════════════════════════════════════════════════════════════════════════
// Experiment 3: the reservoir readout
// ════════════════════════════════════════════════════════════════════════════

/// A linear softmax readout trained as `train_reservoir_readout` trains it: Xavier-uniform
/// init (seeded here), full-batch gradient, Adam (β 0.9/0.999, ε 1e-8), L2 on the weights.
struct Readout {
    f: usize,
    w: Vec<f64>, // V × F
    b: Vec<f64>,
}

impl Readout {
    fn logits(&self, x: &[f64]) -> Vec<f64> {
        let mut s = self.b.clone();
        for (vi, o) in s.iter_mut().enumerate() {
            let row = &self.w[vi * self.f..(vi + 1) * self.f];
            *o += row.iter().zip(x).map(|(a, b)| a * b).sum::<f64>();
        }
        s
    }

    fn train(feats: &[Vec<f64>], targets: &[usize], v: usize, epochs: usize, lr: f64, l2: f64, seed: u64) -> Self {
        let f = feats[0].len();
        let mut rng = StdRng::seed_from_u64(seed);
        let s = (2.0 / (v + f) as f64).sqrt();
        let mut r = Readout { f, w: (0..v * f).map(|_| rng.gen_range(-s..s)).collect(), b: vec![0.0; v] };
        let (mut mw, mut vw) = (vec![0.0; v * f], vec![0.0; v * f]);
        let (mut mb, mut vb) = (vec![0.0; v], vec![0.0; v]);
        let (b1, b2, eps) = (0.9f64, 0.999f64, 1e-8);
        let n = feats.len();
        let chunk = n.div_ceil(rayon::current_num_threads().max(1)).max(1);
        for epoch in 0..epochs {
            let parts: Vec<(Vec<f64>, Vec<f64>)> = feats
                .par_chunks(chunk)
                .zip(targets.par_chunks(chunk))
                .map(|(fs, ts)| {
                    let mut gw = vec![0.0; v * f];
                    let mut gb = vec![0.0; v];
                    for (x, &t) in fs.iter().zip(ts) {
                        let lg = r.logits(x);
                        let max = lg.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                        let e: Vec<f64> = lg.iter().map(|z| (z - max).exp()).collect();
                        let z: f64 = e.iter().sum();
                        for vi in 0..v {
                            let d = e[vi] / z - if vi == t { 1.0 } else { 0.0 };
                            gb[vi] += d;
                            let row = &mut gw[vi * f..(vi + 1) * f];
                            for (o, &xv) in row.iter_mut().zip(x) {
                                if xv != 0.0 {
                                    *o += d * xv;
                                }
                            }
                        }
                    }
                    (gw, gb)
                })
                .collect();
            let mut gw = vec![0.0; v * f];
            let mut gb = vec![0.0; v];
            for (pw, pb) in &parts {
                for (o, x) in gw.iter_mut().zip(pw) {
                    *o += x;
                }
                for (o, x) in gb.iter_mut().zip(pb) {
                    *o += x;
                }
            }
            let inv = 1.0 / n as f64;
            let t = (epoch + 1) as i32;
            let (bc1, bc2) = (1.0 - b1.powi(t), 1.0 - b2.powi(t));
            for i in 0..v * f {
                let g = gw[i] * inv + l2 * r.w[i];
                mw[i] = b1 * mw[i] + (1.0 - b1) * g;
                vw[i] = b2 * vw[i] + (1.0 - b2) * g * g;
                r.w[i] -= lr * (mw[i] / bc1) / ((vw[i] / bc2).sqrt() + eps);
            }
            for i in 0..v {
                let g = gb[i] * inv;
                mb[i] = b1 * mb[i] + (1.0 - b1) * g;
                vb[i] = b2 * vb[i] + (1.0 - b2) * g * g;
                r.b[i] -= lr * (mb[i] / bc1) / ((vb[i] / bc2).sqrt() + eps);
            }
        }
        r
    }
}

/// Grid-state features for each context, through `NcaPredictor` (`activate_tokens`, then
/// `steps` NCA steps, then `extract_features`) — the path `train_reservoir_readout` uses.
fn reservoir_features(
    tok: &SimpleTokenizer,
    w: &NcaWeights,
    steps: usize,
    grid: usize,
    ctxs: &[&Vec<usize>],
    strategy: FeatureStrategy,
) -> Vec<Vec<f64>> {
    let parts: Vec<Vec<Vec<f64>>> = ctxs
        .par_chunks(16)
        .map(|chunk| {
            let mut p = NcaPredictor::with_grid_size(tok.clone(), w.clone(), steps, grid);
            chunk.iter().map(|ctx| extract_features(&p.run_and_get_state(ctx), strategy)).collect()
        })
        .collect();
    parts.into_iter().flatten().collect()
}

fn one_hot_context(ctx: &[usize], v: usize) -> Vec<f64> {
    let mut x = vec![0.0; ctx.len() * v];
    for (j, &t) in ctx.iter().enumerate() {
        x[j * v + t] = 1.0;
    }
    x
}

fn run_reservoir(a: &ResArgs) {
    let c = &a.common;
    check_disjoint(&a.train_books, &a.test_books);
    let dir = corpus_dir(c);
    let train_books = load_books(&dir, &a.train_books);
    let test_books = load_books(&dir, &a.test_books);
    let train_text: String = train_books.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n\n");
    let grids: Vec<usize> = parse_list(&a.grids);
    let sizes: Vec<usize> = parse_list(&a.train_sizes);
    let reps = c.bootstrap;
    let bseed = rng_for(c.seed, "res-bootstrap").gen::<u64>();

    let mut md = String::from("## Reservoir readout — held-out accuracy vs a linear readout on raw inputs\n\n");
    let _ = writeln!(
        md,
        "Train books {}, test books {}. Context {} tokens, {} NCA steps, random (untrained, seeded) \
         NCA weights, readout trained {} full-batch Adam epochs (lr {}, L2 {}) exactly as \
         `train_reservoir_readout` does. \"train\" columns score the readout on its own training \
         windows (what `train_reservoir_readout` reports); \"held-out\" columns on {} windows from the \
         test books. 95% CIs: bootstrap over windows ({} resamples).\n",
        a.train_books, a.test_books, a.context, a.steps, a.readout_epochs, a.lr, a.l2, a.test_examples, reps
    );
    let mut js_all = Vec::new();
    for &g in &grids {
        let v_target = g * g;
        let tok = det_tokenizer(&train_text, v_target);
        let v = tok.vocab_size();
        let train_streams: Vec<Vec<usize>> = train_books.iter().map(|(_, t)| tok.encode(t)).collect();
        let test_streams: Vec<Vec<usize>> = test_books.iter().map(|(_, t)| tok.encode(t)).collect();
        let mut rng = rng_for(c.seed, &format!("res-test-{g}"));
        let test = sample_windows(&test_streams, a.context, a.test_examples, &mut rng);
        let test_targets: Vec<usize> = test.iter().map(|(_, t)| *t).collect();
        let test_unk = test_targets.iter().filter(|&&t| t == 0).count();
        let weights = seeded_nca_weights(c.seed.wrapping_add(3000 + g as u64));
        let counts = Counts::fit(v, train_streams.iter().map(|s| s.as_slice()));
        let uni = counts.unigram();
        let _ = writeln!(
            md,
            "### Grid {g}×{g}, vocabulary {v} (`<unk>` is {:.1}% of held-out targets)\n",
            test_unk as f64 / test.len() as f64 * 100.0
        );
        let _ = writeln!(md, "| train windows | model | train top-1 % | held-out top-1 % [95% CI] | held-out top-5 % [95% CI] | held-out top-1, `<unk>` excluded | held-out top-5, `<unk>` excluded |\n|---|---|---|---|---|---|---|");
        let mut grid_js = Vec::new();
        let base_rows: Vec<Scored> = vec![
            score_model("unigram (3 training books)", &test_targets, false, |_| uni.clone()),
            score_model("copy-context", &test_targets, false, |i| counts.copy_context(&test[i].0)),
            score_model("bigram (3 training books)", &test_targets, false, |i| counts.bigram(&uni, *test[i].0.last().unwrap())),
        ];
        for &ntrain in &sizes {
            // Training windows: `train_reservoir_readout` takes `max_examples` windows evenly
            // spaced over the corpus; the same here, over the training books.
            let all_tokens = tok.encode(&train_text);
            let span = all_tokens.len() - a.context;
            let step = (span / ntrain).max(1);
            let train: Vec<(Vec<usize>, usize)> = (0..span)
                .step_by(step)
                .take(ntrain)
                .map(|i| (all_tokens[i..i + a.context].to_vec(), all_tokens[i + a.context]))
                .collect();
            let train_targets: Vec<usize> = train.iter().map(|(_, t)| *t).collect();
            let train_ctx: Vec<&Vec<usize>> = train.iter().map(|(c, _)| c).collect();
            let test_ctx: Vec<&Vec<usize>> = test.iter().map(|(c, _)| c).collect();
            let variants: Vec<(String, FeatureFn)> = vec![
                (format!("random NCA reservoir, {} steps, FlatState readout (the published experiment)", a.steps),
                 Box::new(|cs: &[&Vec<usize>]| reservoir_features(&tok, &weights, a.steps, g, cs, FeatureStrategy::FlatState))),
                (format!("random NCA reservoir, {} steps, SpatialStats readout", a.steps),
                 Box::new(|cs: &[&Vec<usize>]| reservoir_features(&tok, &weights, a.steps, g, cs, FeatureStrategy::SpatialStats))),
                ("linear readout on the raw input grid (FlatState, 0 NCA steps)".into(),
                 Box::new(|cs: &[&Vec<usize>]| reservoir_features(&tok, &weights, 0, g, cs, FeatureStrategy::FlatState))),
                ("linear readout on the one-hot context (position × token)".into(),
                 Box::new(|cs: &[&Vec<usize>]| cs.iter().map(|ctx| one_hot_context(ctx, v)).collect())),
            ];
            for (name, feat) in &variants {
                let t = Instant::now();
                let ftr = feat(&train_ctx);
                let fte = feat(&test_ctx);
                let ro = Readout::train(&ftr, &train_targets, v, a.readout_epochs, a.lr, a.l2, c.seed.wrapping_add(4000 + g as u64));
                let train_top1 = mean(&train.iter().enumerate().map(|(i, (_, t))| (top_k(&ro.logits(&ftr[i]), 1, false)[0] == *t) as u8 as f64).collect::<Vec<_>>());
                let sc = score_model(name, &test_targets, false, |i| ro.logits(&fte[i]));
                eprintln!("  grid {g} n={ntrain} {name}: {:.1}s", t.elapsed().as_secs_f64());
                let e1 = estimate(&sc.top1, reps, bseed);
                let e5 = estimate(&sc.top5, reps, bseed.wrapping_add(1));
                let x1 = estimate(&sc.top1_x, reps, bseed.wrapping_add(2));
                let x5 = estimate(&sc.top5_x, reps, bseed.wrapping_add(3));
                let _ = writeln!(md, "| {} | {} | {:.1} | {} | {} | {} | {} |", train.len(), name, train_top1 * 100.0, e1.pct(), e5.pct(), x1.pct(), x5.pct());
                grid_js.push(json!({"train_windows": train.len(), "model": name, "train_top1": train_top1,
                    "heldout_top1": e1.json(), "heldout_top5": e5.json(), "heldout_top1_excl_unk": x1.json(), "heldout_top5_excl_unk": x5.json(),
                    "per_example_top1_x": sc.top1_x, "per_example_top5_x": sc.top5_x}));
            }
            // Paired: published reservoir − raw-input readout (held-out, <unk> excluded).
            let find = |p: &str| grid_js.iter().rev().find(|r| r["train_windows"] == train.len() && r["model"].as_str().unwrap().contains(p)).cloned();
            if let (Some(r), Some(raw), Some(oh)) = (find("FlatState readout (the published"), find("linear readout on the raw input"), find("linear readout on the one-hot")) {
                let vec_of = |x: &Value, k: &str| x[k].as_array().unwrap().iter().map(|y| y.as_f64().unwrap()).collect::<Vec<f64>>();
                for (other, label) in [(&raw, "reservoir − raw-input readout"), (&oh, "reservoir − one-hot readout")] {
                    let d1 = estimate_diff(&vec_of(&r, "per_example_top1_x"), &vec_of(other, "per_example_top1_x"), reps, bseed.wrapping_add(9));
                    let d5 = estimate_diff(&vec_of(&r, "per_example_top5_x"), &vec_of(other, "per_example_top5_x"), reps, bseed.wrapping_add(10));
                    let _ = writeln!(md, "| {} | *{label}, held-out, `<unk>` excl.* | | | | {} pts | {} pts |", train.len(), d1.pp(), d5.pp());
                }
            }
        }
        for r in &base_rows {
            let e1 = estimate(&r.top1, reps, bseed);
            let e5 = estimate(&r.top5, reps, bseed.wrapping_add(1));
            let x1 = estimate(&r.top1_x, reps, bseed.wrapping_add(2));
            let x5 = estimate(&r.top5_x, reps, bseed.wrapping_add(3));
            let _ = writeln!(md, "| all | {} | – | {} | {} | {} | {} |", r.name, e1.pct(), e5.pct(), x1.pct(), x5.pct());
            grid_js.push(json!({"model": r.name, "heldout_top1": e1.json(), "heldout_top5": e5.json(), "heldout_top1_excl_unk": x1.json(), "heldout_top5_excl_unk": x5.json()}));
        }
        let _ = writeln!(md, "| – | uniform chance | – | {:.2} | {:.2} | {:.2} | {:.2} |\n", 100.0 / v as f64, 500.0 / v as f64, 100.0 / (v - 1) as f64, 500.0 / (v - 1) as f64);
        // Drop the per-example arrays from the saved JSON (they were only for pairing).
        for r in grid_js.iter_mut() {
            if let Some(o) = r.as_object_mut() {
                o.remove("per_example_top1_x");
                o.remove("per_example_top5_x");
            }
        }
        js_all.push(json!({"grid": g, "vocab": v, "test_windows": test.len(), "test_unk_targets": test_unk, "rows": grid_js}));
    }
    let js = json!({
        "experiment": "reservoir",
        "config": {"train_books": a.train_books, "test_books": a.test_books, "grids": grids, "steps": a.steps,
                   "context": a.context, "train_sizes": sizes, "readout_epochs": a.readout_epochs, "lr": a.lr,
                   "l2": a.l2, "test_examples": a.test_examples, "bootstrap": reps, "master_seed": c.seed},
        "results": js_all,
    });
    write_outputs(c, "reservoir", &md, &js);
}

// ════════════════════════════════════════════════════════════════════════════
// Diagnostic: are grid neighbours related?
// ════════════════════════════════════════════════════════════════════════════

/// Consolidation spreads activation and embedding values between the 8 neighbours of a cell
/// ("association formation", "semantic spreading"). That can only associate related facts if
/// related facts sit next to each other. `write_knowledge` places a fact at a hash of its
/// quantised feature vector; this measures what that means for neighbours.
fn run_neighbours(a: &NbArgs) {
    let c = &a.common;
    let reps = c.bootstrap;
    let facts = make_facts(a.n, c.seed);
    let texts: Vec<&str> = facts.iter().map(|f| f.text.as_str()).collect();
    let (full, semantic): (Vec<Vec<f64>>, bool) = match a.embedder.as_str() {
        "bge" => {
            use sage::embed::Embedder;
            let e = sage::embed::FastEmbedder::new(sage::embed::BGE_SMALL)
                .unwrap_or_else(|err| panic!("BGE-small not available offline: {err}"));
            let mut ff = Vec::with_capacity(texts.len());
            for chunk in texts.chunks(512) {
                ff.extend(e.embed_documents(chunk).expect("embed").into_iter().map(|v| v.into_iter().map(f64::from).collect::<Vec<f64>>()));
            }
            (ff, true)
        }
        "hash" => {
            let cfg = NCAKnowledge::new().offline().config.clone();
            (texts.iter().map(|t| encode_text_hash(t, &cfg).values).collect(), false)
        }
        other => panic!("unknown embedder {other}"),
    };
    let f96: Vec<Vec<f64>> = full.iter().map(|v| if semantic { normalized(reduce_embedding(v, 96)) } else { v.clone() }).collect();
    let mut k = NCAKnowledge::new().offline();
    let pos: Vec<(usize, usize)> = (0..a.n)
        .map(|i| grid_insert(&mut k, &facts[i].text, &FeatureVector { values: f96[i].clone(), is_semantic: semantic }, a.confidence))
        .collect();
    let (w, h) = (k.grid.width, k.grid.height);
    let mut at: HashMap<(usize, usize), usize> = HashMap::new();
    for (i, p) in pos.iter().enumerate() {
        if k.text_store.peek(p.0, p.1) == Some(facts[i].text.as_str()) {
            at.insert(*p, i);
        }
    }
    let person = |i: usize| i / 4; // make_facts writes 4 facts per person, in order
    // Neighbour pairs, as consolidate_knowledge sees them (8-neighbourhood, no wrap-around).
    let mut nb_cos = Vec::new();
    let mut nb_same = Vec::new();
    for (&(x, y), &i) in &at {
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || ny < 0 || nx as usize >= w || ny as usize >= h {
                    continue;
                }
                if let Some(&j) = at.get(&(nx as usize, ny as usize)) {
                    if i < j {
                        nb_cos.push(cosine(&full[i], &full[j]));
                        nb_same.push((person(i) == person(j)) as u8 as f64);
                    }
                }
            }
        }
    }
    let mut rng = rng_for(c.seed, "neighbours-random-pairs");
    let ids: Vec<usize> = at.values().copied().collect();
    let (mut rnd_cos, mut rnd_same) = (Vec::new(), Vec::new());
    for _ in 0..20000 {
        let i = ids[rng.gen_range(0..ids.len())];
        let j = ids[rng.gen_range(0..ids.len())];
        if i == j {
            continue;
        }
        rnd_cos.push(cosine(&full[i], &full[j]));
        rnd_same.push((person(i) == person(j)) as u8 as f64);
    }
    // For each fact: is its most similar other fact (full embeddings) in a neighbouring cell?
    let nn_adjacent: Vec<f64> = ids
        .par_iter()
        .map(|&i| {
            let mut best = (f64::NEG_INFINITY, usize::MAX);
            for &j in &ids {
                if j != i {
                    let s = cosine(&full[i], &full[j]);
                    if s > best.0 {
                        best = (s, j);
                    }
                }
            }
            let (a, b) = (pos[i], pos[best.1]);
            let adj = (a.0 as i64 - b.0 as i64).abs() <= 1 && (a.1 as i64 - b.1 as i64).abs() <= 1;
            adj as u8 as f64
        })
        .collect();
    let cells = at.len();
    let chance_adjacent = 8.0 / (w * h) as f64;
    let e_nb = estimate(&nb_cos, reps, 1);
    let e_rnd = estimate(&rnd_cos, reps, 2);
    let e_nbs = estimate(&nb_same, reps, 3);
    let e_rnds = estimate(&rnd_same, reps, 4);
    let e_nn = estimate(&nn_adjacent, reps, 5);
    let mut md = String::new();
    let _ = writeln!(md, "## Are grid neighbours related? ({} facts, embedder {})\n", a.n, a.embedder);
    let _ = writeln!(md, "| | facts in neighbouring cells ({} pairs) | random pairs of stored facts |\n|---|---|---|", nb_cos.len());
    let _ = writeln!(md, "| mean cosine of their full embeddings [95% CI] | {} | {} |", e_nb.num(3), e_rnd.num(3));
    let _ = writeln!(md, "| same person % [95% CI] | {} | {} |", e_nbs.pct(), e_rnds.pct());
    let _ = writeln!(md, "\nA fact's most similar other fact sits in a neighbouring cell for {} % of facts (a random cell would be a neighbour {:.3} % of the time).", e_nn.pct(), chance_adjacent * 100.0);
    let js = json!({
        "experiment": "neighbours", "n": a.n, "embedder": a.embedder, "stored": cells,
        "neighbour_pairs": nb_cos.len(),
        "neighbour_cosine": e_nb.json(), "random_cosine": e_rnd.json(),
        "neighbour_same_person": e_nbs.json(), "random_same_person": e_rnds.json(),
        "nearest_neighbour_is_adjacent": e_nn.json(), "adjacent_by_chance": chance_adjacent,
    });
    write_outputs(c, &format!("neighbours-{}", a.embedder), &md, &js);
}
