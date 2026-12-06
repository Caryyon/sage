# NCA baselines: re-measuring SAGE's 2026 NCA claims

Status: research note, branch `research/memory-cube`, 2026-11-30.
Harness: `src/bin/sage_research_nca_eval.rs` (`sage-research-nca-eval`, research build only).

In 2026 SAGE made three claims about neural cellular automata (NCA):

1. the NCA language model (`src/inference/nca_lm*.rs`) learns to predict text;
2. the NCA knowledge grid (`src/grid.rs`, `src/distributed_knowledge/`) is a working memory
   whose local dynamics ("consolidation") strengthen and associate knowledge;
3. a random NCA used as a reservoir, read out by a trained linear layer
   (`src/inference/reservoir.rs`), turns text into useful representations.

This note re-measures all three with held-out data, fixed seeds, baselines that a claim of
learning has to beat, and 95% confidence intervals. The short answer is in the verdict table;
everything after it is how we got there.

## Verdicts

| # | 2026 claim | verdict | evidence (held-out, 95% CI) |
|---|---|---|---|
| 1a | The NCA language model learns to predict text ("4% top-5 (20x over random)"; "the NCA is clearly learning statistical structure from text"; "signal ratios of 30–240× random are not noise") | **Not supported** | On four unseen books, `<unk>` targets excluded: top-5 **4.6% [3.5, 5.8]**, below copying the context (14.0 [12.2, 15.8]), a constant unigram guess (21.8 [19.5, 24.0]) and a bigram (36.3 [33.8, 38.8]). Log-loss 5.67 nats/token vs 4.34 for unigram. |
| 1b | Training the NCA weights is what makes it work | **Not supported** | Trained − its own untrained init: **+0.0 [+0.0, +0.0]** top-5 points; trained − the same weights with the NCA switched off (0 steps): −0.1 [−0.2, +0.0]. Top-1 predictions are identical to the 0-step model on 99.7–99.8% of windows. Training far longer (1,500 minibatch Adam steps on 24,000 fresh windows, against the published 10 steps on 450 windows) moved the weights by 56% of their norm and held-out accuracy by nothing. The same holds for the full-size model (32×32, 5 steps, 4,096 words). |
| 2a | The NCA grid is a knowledge store whose structure adds to retrieval | **Not supported** (it is a lossy vector store, nothing more) | Grid recall is at best equal to brute-force cosine over the 48-d vectors it stores (paraphrase hit@1 at 10,000 facts: grid − flat on the same vectors **−1.7 [−3.0, −0.3]** points; never significantly positive at any size, significantly negative at 1,000 and 10,000 BGE facts). The 384 → 96 → 48 compression costs 44 points (95.3 → 51.7). Exact-text queries work (≈100%), as they do for any store that keeps the vector. A query takes seconds (7.2 s median at 10,000 facts, vs 27 ms for brute force on the full vectors, on a heavily loaded machine; 2.4 s vs 6 ms in a rerun at lower load), mostly through an implementation inefficiency. |
| 2b | Consolidation (decay, Hebbian strengthening, spreading activation, embedding diffusion) strengthens knowledge and forms associations | **Not supported — it degrades recall** | Never helps at any size. After 300 steps, paraphrase hit@1 at 10,000 facts falls **50.0 → 17.7**, and cosine on the stored vectors finds only 40% of exact queries. Facts in neighbouring cells are no more related than random pairs (mean cosine 0.461 vs 0.459–0.460 over two runs), because a fact's cell is a hash of its vector. |
| 3 | A random NCA reservoir plus a trained linear readout turns text into useful features ("100% top-1"; "122× improvement over baseline") | **Not supported** | On held-out text the readout on reservoir features scores the same as the same readout on the reservoir's raw input (differences −0.3 to +1.2 points across 8 comparisons; only one interval is clearly above 0), about the same as a constant unigram guess, and 12–27 top-5 points below a bigram. The 2026 numbers were training-set accuracy: 85% on its 100 training windows vs 36% held out (16×16 grid). |

The prior investigation's three suspicions are confirmed: the published numbers came from
training data, compared top-5 accuracy with a top-1 chance rate, and used tiny evaluation sets
with best-of-N selection; the trained NCA-LM is the untrained / zero-step model and loses to a
constant unigram guess on held-out text; and the knowledge grid ranks no better than brute-force
cosine over its compressed vectors. None of the three NCA mechanisms earns a place in SAGE.

## How the 2026 numbers were produced

The prior investigation's findings were checked against the code before anything was re-run.
All of them hold.

| finding | where | checked |
|---|---|---|
| Accuracy was scored on the training data | `docs/TRAINING_RESULTS.md` line 39: *"Accuracy" = top-5 next-token prediction accuracy on training examples*. The ES trainer's fitness is top-5 on its 30 training examples (`nca_predictor.rs`, `evaluate_fitness`, line 1306); the backprop trainer reports its best top-5 on its training examples (`backprop_trainer.rs`, lines 576–696); `train_reservoir_readout` returns accuracy on the windows it was trained on (`reservoir.rs` line 453). | yes |
| Top-5 accuracy was compared with a top-1 random baseline | every "random baseline" is `1 / vocab` (`nca_lm_trainer.rs` lines 949, 1221; `reservoir.rs` line 507; `TRAINING_RESULTS.md` table). Chance for top-5 is `5 / vocab`, so every "× random" signal ratio for a top-5 number is inflated five-fold before anything else. | yes |
| Tiny evaluation sets | `TRAINING_RESULTS.md`: 30 examples per run (all reported accuracies are multiples of 1/30: 50.00% = 15/30, 36.67% = 11/30, 6.67% = 2/30); the reservoir's "100% top-1" is on 20 training examples. The commit that introduced text training (8ba77ab) reports "4% top-5 (20x over random)" — 2 of 50 eval examples. The grid benchmark (`docs/benchmark_results.json`) scores retrieval on 20 queries (15/20), and "trained" vs default consolidation parameters on the same 20 (13/20 vs 14/20). | yes |
| Best-of-N selection on the evaluation set | `train_on_text` / `train_nca_lm` keep the weights of the epoch with the best eval top-5 and report that maximum as "Final accuracy" (`nca_lm_trainer.rs`, `if accuracy > best_accuracy`); ES keeps the best fitness on the training set. | yes |

Three further problems turned up while reading the code:

- `train_on_text` takes **one Adam step per epoch** (the batch gradients are averaged over the
  whole epoch before the update). The default run, 10 epochs, is ten optimizer steps.
- The trainer's own metric, `evaluate_top5`, encodes the context differently from training
  and generation (it leaves the position and recency channels at zero) and ranks only token
  ids below `grid²`: with the default 1,024-word vocabulary on a 16×16 grid, three quarters of
  the vocabulary can never count as a hit.
- `SimpleTokenizer::from_corpus` orders equal-frequency words by `HashMap` iteration order,
  which changes from run to run, and `NcaWeights::random()` draws from `thread_rng`, so no 2026
  NCA run can be reproduced exactly.

## Method

All three experiments run from one binary with fixed seeds (master seed 20261130; every
random choice draws from a stream derived from it) and report 95% percentile-bootstrap
confidence intervals (2,000 resamples over test items; paired differences resample the
shared items). The corpus is the 20 Project Gutenberg books that
`sage-learn --download-gutenberg` puts in `~/.sage/corpus` for NCA training, read only (the
download already strips the Gutenberg licence text; the harness would strip it too).

**Held-out split.** Models train on three books — *Alice in Wonderland* (pg11), *The Count
of Monte Cristo* (pg1184) and *The Prince* (pg1232), which are what `sage-nca-train-text`
trains on by default (its first three files) — and are tested on four different books:
*Pride and Prejudice* (pg1342), *Frankenstein* (pg84), *The Adventures of Sherlock Holmes*
(pg1661) and *Dracula* (pg345). Test windows are drawn uniformly from all positions of the
test books; no window crosses a book boundary.

**Tokenizer.** The NCA-LM's own `SimpleTokenizer` (lowercased words with trailing
punctuation attached; id 0 = `<unk>`; ids by descending training frequency), built on the
training books only, with alphabetical tie-breaking instead of `HashMap` order so the
vocabulary is reproducible. Every model, baseline included, sees the same token ids.

### Setup 1: NCA language model

Configuration: `sage-nca-train-text`'s defaults — 16×16 grid, 3 NCA steps, vocabulary 1,024,
context 32 tokens, 500 evenly spaced training windows split 450/50, 10 epochs, batch 8,
Adam lr 0.001 with cosine decay, gradient clipping 1.0 — i.e. `train_on_text` exactly. The
training loop was moved out of `train_on_text` into `train_weights_on_examples` (same code;
`train_on_text` now calls it) so it can start from seeded weights; gradients inside a batch
are computed in parallel and summed in the original order, so results are bit-identical to
the old sequential loop. Weights are drawn like `NcaWeights::random()` (uniform ±√(2/fan-in),
zero biases) from a seeded RNG. Three seeds.

Models are scored the way generation uses them: `next_token_activations` (new, research-only)
encodes the context with `nca_lm::encode_tokens`, runs the NCA steps with `nca_lm::nca_step`,
and reads the activation channel at every token's cell; tokens are ranked by that score with
ties going to the lower id, as `read_activations`' stable sort does.

| model | what it is |
|---|---|
| NCA-LM trained, published procedure | the weights `train_on_text` keeps (best epoch on its own 50-window eval set) |
| same weights, 0 NCA steps | the context written into the grid and read straight back out: no dynamics at all |
| its random init, untrained | the same seed's initial weights, 3 steps |
| NCA-LM trained longer | 1,500 minibatch Adam steps × 16 fresh training windows (24,000 windows; lr 0.001 cosine, per-batch clipping 1.0), gradients from the same `example_loss_and_grad` code the published loop uses — to rule out "it was just under-trained" |
| uniform chance | k / V |
| unigram | the k most frequent training tokens, always |
| copy-context | the context's own tokens, most frequent first (ties to the most recent), then unigram order |
| bigram | P(next \| previous token), counts from the training books, interpolated 0.8/0.2 with unigram |
| unigram / bigram on the 450 published windows only | the same, fitted only on the text the published NCA saw — so data size cannot explain a difference |
| linear softmax on one-hot context | a plain softmax regression on the NCA's own input information — one-hot of the last token plus the context as a recency-weighted bag of tokens (the NCA's encoding, without the grid) — trained with minibatch Adam (lr 0.01) on (a) the same 24,000 windows the long NCA run used, (b) 192,000 windows |

Metrics: top-1 and top-5 next-token accuracy and log-loss (nats per token, for models that
give probabilities; the NCA's activations are its logits, as in training). Two tables: one
excluding windows whose target is `<unk>` — with `<unk>` removed from every model's candidate
list, so nobody wastes a slot on it — and one including them.

### Setup 2: NCA knowledge grid

**Facts.** 10,000 synthetic facts about 2,500 synthetic people, four facts per person drawn
from eight relation templates ("Ada Moreau was born in Porto.", "Ada Moreau plays the
cello.", …), so a name alone does not identify a fact. Stores of N = 10, 100, 1,000 and
10,000 facts are prefixes of the same list. Two query types: **exact** (the fact's own text)
and **paraphrase** (a question in other words that shares only the person's name: "Which
city is Ada Moreau originally from?", "Which musical instrument does Ada Moreau know?").
All facts are queried for N ≤ 300, otherwise a seeded sample of 300.

**Embedders.** (a) BGE-small-en-v1.5 (384-d; SAGE's v0.7 embedder, loaded offline from a
sandbox models directory). The grid's own pipeline then reduces it to 96-d with
`reduce_embedding` and normalises it — exactly the fastembed branch of `encode_text` — and
`write_knowledge` projects that to 48 slots with its Johnson–Lindenstrauss projection.
(b) The grid's offline hash encoder `encode_text_hash` (96-d, lexical), which is what the grid
uses without Ollama, fastembed or a learned `embedding_projection.bin`. In 2026 the grid's
semantic encoder was Ollama's nomic-embed-text or fastembed's all-MiniLM-L6-v2; neither was
available offline here, and the point of the experiment — what the grid does to *whatever* vectors it is given — does
not depend on which embedder produced them.

**Systems.** Facts are written with `write_knowledge` plus the text-store entry and recency
update that `NCAKnowledge::encode` performs (the only difference: the feature vector is
supplied instead of recomputed). The grid is queried with
`decoder::query_knowledge_by_features_with_text`, the function behind
`NCAKnowledge::query` (it scans every active cell and scores 0.55·cosine + 0.15·position
match + 0.1·activation + 0.1·confidence + 0.1·recency for semantic vectors; 0.45/0.25/… for
hash vectors). It is compared with brute-force cosine over (i) the full embeddings,
(ii) the grid's 96-d features (BGE only), (iii) **the same 48-d slot vectors the grid stores**,
and (iv) the vectors as they actually sit in the grid cells after any collision blending and
consolidation. (iii) vs full isolates the cost of compression; the grid vs (iii) isolates
what the grid adds on top of a plain vector store holding the same vectors. Consolidation
(`Grid::consolidate_knowledge`, default parameters — the "dream cycle" since v0.5.0) is run
for 0, 3, 30 and 300 cumulative steps. Before any query the harness checks that its replica
of the slot projection matches what `write_knowledge` stores to 1e-12.

Metrics: hit@1 and hit@5 (the gold fact's text is among the top k results), query latency
(one query at a time).

### Setup 3: reservoir readout

Exactly `train_standalone_readout`'s setup — random (seeded) NCA weights, the
`NcaPredictor` path (`activate_tokens`, 3 NCA steps, `extract_features`), vocabulary = grid²,
context 5 tokens, a linear softmax readout trained for 200 full-batch Adam epochs (lr 0.001,
L2 1e-4, Xavier-uniform init) — on the 8×8 grid (`sage-reservoir`'s default, vocabulary 64)
and a 16×16 grid (vocabulary 256), with 100 training windows (`sage-reservoir`'s default) or
2,000. The readout is scored on its own training windows (what `train_reservoir_readout`
reports) and on 2,000 held-out windows from the test books. Comparisons: the same readout
trained on (a) **the raw input grid** — the identical `FlatState` features with 0 NCA steps,
i.e. the input the reservoir receives — and (b) a one-hot encoding of the 5 context tokens;
plus unigram, bigram and copy-context.

### Deviations from the 2026 code, and why

- Seeded RNGs replace `thread_rng`, and the tokenizer breaks frequency ties alphabetically:
  needed for reproducibility; neither changes what is computed.
- Held-out test books instead of the tail of the training text, CIs instead of point values,
  and top-k compared with top-k chance: the point of the exercise.
- NCA-LM accuracy is measured through the generation path, not `evaluate_top5` (which encodes
  the context differently and cannot score three quarters of the vocabulary). The published
  metric is still reported in the diagnostics.
- The grid gets its feature vectors from BGE-small or the hash encoder instead of
  Ollama/MiniLM (see above).

## Results

### 1. NCA language model

#### 1a. `sage-nca-train-text`'s configuration: 16×16 grid, 3 steps, 1,024 words, context 32

2,000 held-out windows from the four test books; 618 of them (30.9%) have `<unk>` as the
target, and `<unk>` is 29.5% of test tokens. 1,382 windows remain when `<unk>` targets are
excluded. Three seeds for the published procedure.

**`<unk>` targets excluded (and `<unk>` removed from every model's candidates)**

| model | top-1 % [95% CI] | top-5 % [95% CI] |
|---|---|---|
| uniform chance (k / (V−1)) | 0.10 | 0.49 |
| NCA-LM trained, published procedure (seed 20262130) | 0.1 [0.0, 0.2] | 4.6 [3.5, 5.8] |
|   same weights, 0 NCA steps (seed 20262130) | 0.1 [0.0, 0.2] | 4.7 [3.6, 5.9] |
|   its random init, 3 steps, untrained (seed 20262130) | 0.1 [0.0, 0.2] | 4.6 [3.5, 5.8] |
| NCA-LM trained, published procedure (seed 20262131) | 0.1 [0.0, 0.2] | 4.5 [3.4, 5.6] |
|   same weights, 0 NCA steps (seed 20262131) | 0.1 [0.0, 0.2] | 4.7 [3.6, 5.9] |
|   its random init, 3 steps, untrained (seed 20262131) | 0.1 [0.0, 0.2] | 4.6 [3.5, 5.7] |
| NCA-LM trained, published procedure (seed 20262132) | 0.1 [0.0, 0.2] | 4.6 [3.5, 5.7] |
|   same weights, 0 NCA steps (seed 20262132) | 0.1 [0.0, 0.2] | 4.7 [3.6, 5.9] |
|   its random init, 3 steps, untrained (seed 20262132) | 0.1 [0.0, 0.2] | 4.6 [3.5, 5.6] |
| NCA-LM trained longer (1500 Adam steps × 16 windows) | 0.1 [0.0, 0.2] | 4.5 [3.4, 5.6] |
|   same weights, 0 NCA steps | 0.1 [0.0, 0.2] | 4.7 [3.6, 5.9] |
| unigram (3 training books) | 7.0 [5.7, 8.5] | 21.8 [19.5, 24.0] |
| unigram (only the 450 published training windows) | 7.0 [5.7, 8.5] | 21.8 [19.5, 24.0] |
| copy-context (most frequent context tokens) | 4.9 [3.8, 6.1] | 14.0 [12.2, 15.8] |
| bigram (3 training books) | 15.3 [13.4, 17.2] | 36.3 [33.8, 38.8] |
| bigram (only the 450 published training windows) | 12.4 [10.6, 14.2] | 30.7 [28.2, 33.1] |
| linear softmax on one-hot context (same 24000 windows as NCA trained longer) | 6.2 [4.9, 7.5] | 19.9 [17.8, 21.9] |
| linear softmax on one-hot context (192000 windows) | 11.6 [9.9, 13.2] | 26.4 [24.2, 28.7] |

**All targets, `<unk>` included**

| model | top-1 % [95% CI] | top-5 % [95% CI] | log-loss (nats/token) |
|---|---|---|---|
| uniform chance (k / V) | 0.10 | 0.49 | – |
| NCA-LM trained, published procedure (seed 20262130) | 30.9 [28.9, 33.0] | 34.1 [32.0, 36.1] | 5.665 [5.574, 5.760] |
|   same weights, 0 NCA steps (seed 20262130) | 30.9 [28.9, 33.0] | 34.0 [31.9, 36.1] | 5.666 [5.573, 5.762] |
|   its random init, 3 steps, untrained (seed 20262130) | 30.9 [28.8, 33.0] | 34.1 [32.0, 36.1] | 5.667 [5.575, 5.762] |
| NCA-LM trained, published procedure (seed 20262131) | 30.9 [28.8, 33.0] | 34.0 [31.9, 36.0] | 5.664 [5.573, 5.759] |
|   same weights, 0 NCA steps (seed 20262131) | 30.9 [28.9, 33.0] | 34.0 [31.9, 36.1] | 5.666 [5.573, 5.762] |
|   its random init, 3 steps, untrained (seed 20262131) | 30.9 [28.8, 33.0] | 34.1 [32.0, 36.2] | 5.666 [5.574, 5.761] |
| NCA-LM trained, published procedure (seed 20262132) | 30.9 [28.8, 33.0] | 34.1 [32.0, 36.1] | 5.662 [5.570, 5.757] |
|   same weights, 0 NCA steps (seed 20262132) | 30.9 [28.9, 33.0] | 34.0 [31.9, 36.1] | 5.666 [5.573, 5.762] |
|   its random init, 3 steps, untrained (seed 20262132) | 30.9 [28.8, 33.0] | 34.0 [32.0, 36.1] | 5.666 [5.574, 5.761] |
| NCA-LM trained longer (1500 Adam steps × 16 windows) | 30.9 [28.9, 33.0] | 34.0 [31.9, 36.0] | 5.611 [5.517, 5.709] |
|   same weights, 0 NCA steps | 30.9 [28.9, 33.0] | 34.0 [31.9, 36.1] | 5.666 [5.573, 5.762] |
| unigram (3 training books) | 30.9 [28.8, 33.0] | 44.4 [42.1, 46.5] | 4.344 [4.236, 4.460] |
| unigram (only the 450 published training windows) | 30.9 [28.8, 33.0] | 44.4 [42.1, 46.5] | 4.392 [4.286, 4.506] |
| copy-context (most frequent context tokens) | 30.9 [28.8, 33.0] | 39.6 [37.5, 41.8] | – |
| bigram (3 training books) | 31.9 [29.8, 34.0] | 53.8 [51.8, 56.0] | 3.688 [3.583, 3.797] |
| bigram (only the 450 published training windows) | 30.3 [28.3, 32.5] | 49.9 [47.8, 52.1] | 4.254 [4.127, 4.391] |
| linear softmax on one-hot context (same 24000 windows as NCA trained longer) | 23.6 [21.8, 25.5] | 41.3 [39.2, 43.5] | 5.191 [5.022, 5.369] |
| linear softmax on one-hot context (192000 windows) | 28.5 [26.6, 30.6] | 46.9 [44.8, 49.1] | 4.512 [4.368, 4.671] |

**Paired differences** (first seed for the published procedure)

| comparison (top-5, `<unk>` targets excluded) | difference, points [95% CI] |
|---|---|
| trained − same weights at 0 steps | -0.1 [-0.2, +0.0] |
| trained − its untrained init | +0.0 [+0.0, +0.0] |
| trained − unigram | -17.1 [-19.4, -14.9] |
| trained − copy-context | -9.3 [-10.9, -7.9] |
| trained − bigram | -31.7 [-34.2, -29.1] |
| trained longer − unigram | -17.3 [-19.5, -15.1] |
| trained longer − copy-context | -9.5 [-11.1, -8.0] |
| trained longer − bigram | -31.8 [-34.3, -29.2] |
| trained longer − linear softmax (same windows) | -15.4 [-17.4, -13.3] |

**Diagnostics of the published procedure.** The eval-set top-5 that `train_on_text` selects
on and prints was 32.0% for every seed after every epoch (one seed: 30% for two epochs, then
32%), against a printed "random" of 0.0977% — a "327×" claim if anyone had published it. The
same metric on its 450 training windows is 37.1%. The best-epoch selection kept epoch 1, 1 and
3; ten epochs are ten Adam steps, and the training loss moved from 5.764 to 5.751 nats.

| seed | epoch kept | published eval top-5 (n = 50) | same metric on the 450 training windows | relative weight change | top-1 same as 0-step model | top-1 same as untrained init | top-1 is a context token |
|---|---|---|---|---|---|---|---|
| 20262130 | 1 | 32.0% | 37.1% | 0.017 | 99.8% | 99.9% | 100% |
| 20262131 | 1 | 32.0% | 37.1% | 0.017 | 99.8% | 100.0% | 100% |
| 20262132 | 3 | 32.0% | 37.1% | 0.043 | 99.7% | 99.8% | 100% |

That 32% (16 of 50 windows) is mostly `<unk>`: 12 of the 50 eval windows (24%) have `<unk>`
as the target, and the NCA ranks `<unk>` first almost everywhere (on held-out text its top-1
with `<unk>` included is 30.9%, exactly the `<unk>` share there and the same as the constant
unigram guess); with `<unk>` excluded its held-out top-5 is 4.6%.

**Trained longer.** 1,500 minibatch Adam steps (24,000 windows) moved the weights by 56% of
their norm; the training loss went from 5.88 (mean of the first 100 steps) to 100-step means
between 5.69 and 5.87 for the rest of the run, with no clear trend. Held-out top-5 did not
move (4.5 [3.4, 5.6]); log-loss improved from 5.666 to 5.611, against 4.344 for unigram,
3.688 for bigram and ln 1024 = 6.931 for uniform chance.

**Why the NCA-LM cannot learn language, whatever the training.** The model's score for a
token is the activation channel of the grid cell its id hashes to (`token_to_coord`). Two
properties of the architecture decide the outcome before any training:

- *Hash collisions.* 1,024 tokens share 256 cells, four per cell on average (two to six;
  4,096 share 1,024 cells at the full size, one to seven per cell). Tokens in one cell always
  get identical scores, and ties go to the lower id, so three quarters of the vocabulary can
  never be the top-1 prediction. `<unk>` (id 0), about 30% of every context, shares its cell
  with ids 289, 426 and 563, which inherit its high score; that is consistent with the model's near-zero top-1 (0.1%) once `<unk>` is
  removed from the candidates, and it is why the NCA does worse than plain copy-the-context
  although its top-1 predictions are context tokens 100% of the time.
- *No place to store token statistics.* The update rule is one MLP shared by every cell of a
  torus, reading a 3×3 neighbourhood; after s steps a cell's score is the same function of
  the (2s+1)×(2s+1) patch around it, for every cell. Which tokens lie near a cell is decided by
  a hash of their ids, and nothing in the state says which token a cell stands for. So the
  model cannot represent "after *of* comes *the*", or even "*the* is common": all it can do is
  re-weight the context tokens written into the grid. The 0-step model already does that,
  which is why trained, untrained and 0-step models are indistinguishable.

#### 1b. The full-size model: `NcaLmConfig::default()` (32×32 grid, 5 steps, 4,096 words, context 64)

This is the configuration behind `NcaLmEngine`, the 107K-parameter NCA-LM that v0.6's chat
used as its default generator. One seed, the published procedure (450/50 windows, 10 epochs;
31 minutes of training), 1,000 held-out windows (199 with an `<unk>` target; with the larger
vocabulary `<unk>` is 19.3% of test tokens). The long-training and linear-softmax runs were
skipped to bound the cost.

| model | top-1, `<unk>` excl. | top-5, `<unk>` excl. | top-1, all | top-5, all | log-loss (nats/token) |
|---|---|---|---|---|---|
| uniform chance | 0.02 | 0.12 | 0.02 | 0.12 | 8.318 |
| NCA-LM trained, published procedure | 1.1 [0.5, 1.9] | 1.1 [0.5, 1.9] | 19.6 [17.1, 22.2] | 20.6 [18.1, 23.0] | 7.105 [6.977, 7.218] |
| same weights, 0 NCA steps | 1.0 [0.4, 1.7] | 1.0 [0.4, 1.7] | 19.6 [17.1, 22.2] | 20.5 [18.0, 22.9] | 7.112 [6.985, 7.226] |
| its random init, 5 steps, untrained | 1.0 [0.4, 1.7] | 1.0 [0.4, 1.7] | 19.5 [17.0, 22.0] | 20.5 [18.0, 22.9] | 7.118 [6.992, 7.231] |
| copy-context | 3.9 [2.5, 5.2] | 13.7 [11.5, 16.2] | 19.4 [16.9, 21.9] | 29.5 [26.8, 32.2] | – |
| unigram (3 training books) | 6.0 [4.4, 7.6] | 19.6 [16.9, 22.5] | 19.9 [17.4, 22.5] | 33.4 [30.5, 36.2] | 5.349 [5.183, 5.511] |
| bigram (only the 450 published training windows) | 13.2 [11.1, 15.6] | 28.8 [25.7, 32.0] | 22.4 [19.8, 25.0] | 40.6 [37.5, 43.6] | 5.189 [4.990, 5.378] |
| bigram (3 training books) | 15.1 [12.9, 17.7] | 34.6 [31.2, 38.0] | 24.5 [21.8, 27.3] | 45.2 [42.2, 48.1] | 4.543 [4.368, 4.708] |

Paired top-5 differences (`<unk>` excluded): trained − 0 steps +0.1 [+0.0, +0.4]; trained −
untrained init +0.1 [+0.0, +0.4]; trained − unigram −18.5 [−21.3, −16.0]; trained −
copy-context −12.6 [−15.0, −10.4]; trained − bigram −33.5 [−37.0, −30.1]. The selection kept
epoch 1; the printed eval top-5 was 24.0% against a printed "random" of 0.0244% (a "983×"
headline), 21.1% on the training windows; the weights moved by 1.7%; the top-1 prediction is
identical to the 0-step model's on 100% of windows and to the untrained init's on 95.2%.
Reproduce with `$B lm --out results-full --grid 32 --steps 5 --vocab 4096 --context 64
--seeds 1 --long-steps 0 --linear-big-steps 0 --test-examples 1000` (38 minutes here).

### 2. NCA knowledge grid

**BGE-small, paraphrase queries, hit@1 % [95% CI]**

| system | N = 10 | N = 100 | N = 1,000 | N = 10,000 |
|---|---|---|---|---|
| flat cosine, full 384-d | 90.0 [70.0, 100.0] | 95.0 [90.0, 99.0] | 94.0 [91.0, 96.7] | 95.3 [93.0, 97.7] |
| flat cosine, grid's 96-d features | 70.0 [40.0, 100.0] | 81.0 [73.0, 89.0] | 83.0 [78.7, 87.0] | 82.0 [77.7, 86.0] |
| flat cosine, the 48-d slot vectors the grid stores | 80.0 [50.0, 100.0] | 80.0 [72.0, 87.0] | 69.3 [64.0, 74.7] | 51.7 [45.7, 57.3] |
| **NCA grid**, no consolidation | 80.0 [50.0, 100.0] | 79.0 [71.0, 87.0] | 64.3 [58.7, 69.7] | 50.0 [44.0, 55.7] |
| **NCA grid**, 300 consolidation steps | 80.0 [50.0, 100.0] | 76.0 [67.0, 84.0] | 59.0 [53.7, 64.7] | 17.7 [13.3, 22.0] |

**BGE-small, paraphrase queries, hit@5 % [95% CI]**

| system | N = 10 | N = 100 | N = 1,000 | N = 10,000 |
|---|---|---|---|---|
| flat cosine, full 384-d | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 99.3 [98.3, 100.0] |
| flat cosine, grid's 96-d features | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 99.7 [98.7, 100.0] | 98.3 [96.7, 99.7] |
| flat cosine, the 48-d slot vectors the grid stores | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 92.3 [89.3, 95.3] | 72.7 [67.7, 77.3] |
| **NCA grid**, no consolidation | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 91.3 [88.0, 94.3] | 73.0 [68.3, 77.7] |
| **NCA grid**, 300 consolidation steps | 100.0 [100.0, 100.0] | 99.0 [97.0, 100.0] | 86.3 [82.3, 90.0] | 29.3 [24.3, 34.3] |

**grid hash encoder, paraphrase queries, hit@1 % [95% CI]**

| system | N = 10 | N = 100 | N = 1,000 | N = 10,000 |
|---|---|---|---|---|
| flat cosine, full 96-d hash features | 30.0 [0.0, 60.0] | 26.0 [18.0, 35.0] | 21.0 [16.3, 25.7] | 8.7 [5.7, 12.0] |
| flat cosine, the 48-d slot vectors the grid stores | 30.0 [0.0, 60.0] | 19.0 [12.0, 27.0] | 6.3 [3.7, 9.3] | 3.7 [1.7, 6.0] |
| **NCA grid**, no consolidation | 30.0 [0.0, 60.0] | 14.0 [7.0, 21.0] | 6.7 [4.0, 9.7] | 3.3 [1.3, 5.3] |
| **NCA grid**, 300 consolidation steps | 30.0 [0.0, 60.0] | 14.0 [7.0, 21.0] | 6.3 [3.7, 9.3] | 0.7 [0.0, 1.7] |

**grid hash encoder, paraphrase queries, hit@5 % [95% CI]**

| system | N = 10 | N = 100 | N = 1,000 | N = 10,000 |
|---|---|---|---|---|
| flat cosine, full 96-d hash features | 80.0 [50.0, 100.0] | 69.0 [60.0, 78.0] | 39.3 [34.0, 45.0] | 23.7 [19.0, 28.3] |
| flat cosine, the 48-d slot vectors the grid stores | 80.0 [50.0, 100.0] | 41.0 [32.0, 51.0] | 19.0 [14.7, 23.3] | 8.0 [5.0, 11.0] |
| **NCA grid**, no consolidation | 80.0 [50.0, 100.0] | 39.0 [30.0, 49.0] | 18.7 [14.3, 23.3] | 7.7 [4.7, 10.7] |
| **NCA grid**, 300 consolidation steps | 80.0 [50.0, 100.0] | 39.0 [30.0, 49.0] | 17.7 [13.3, 22.0] | 2.0 [0.7, 3.7] |

**Consolidation, N = 10,000, hit@1 % [95% CI]**

| embedder | query | 0 steps | 3 steps | 30 steps | 300 steps |
|---|---|---|---|---|---|
| bge | exact | 99.7 [99.0, 100.0] | 99.7 [99.0, 100.0] | 99.7 [99.0, 100.0] | 92.7 [89.7, 95.7] |
| bge | paraphrase | 50.0 [44.0, 55.7] | 47.7 [42.0, 53.3] | 41.3 [35.3, 47.0] | 17.7 [13.3, 22.0] |
| hash | exact | 98.3 [96.7, 99.7] | 98.0 [96.3, 99.3] | 97.7 [96.0, 99.3] | 92.0 [88.7, 95.0] |
| hash | paraphrase | 3.3 [1.3, 5.3] | 3.7 [1.7, 6.0] | 3.0 [1.3, 5.0] | 0.7 [0.0, 1.7] |

**Cosine against the vectors as they sit in the grid cells, N = 10,000, hit@1 % [95% CI]**

| embedder | query | 0 steps | 3 steps | 30 steps | 300 steps |
|---|---|---|---|---|---|
| bge | exact | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 40.0 [34.3, 45.7] |
| bge | paraphrase | 51.7 [45.7, 57.3] | 50.7 [44.7, 56.3] | 46.3 [40.7, 51.7] | 21.0 [16.7, 25.7] |
| hash | exact | 99.7 [99.0, 100.0] | 99.7 [99.0, 100.0] | 99.7 [99.0, 100.0] | 37.0 [31.7, 42.7] |
| hash | paraphrase | 3.7 [1.7, 6.0] | 3.7 [1.7, 6.0] | 3.3 [1.3, 5.3] | 1.3 [0.3, 2.7] |

**Exact-text queries, N = 10,000, hit@1 % [95% CI]**

| embedder | flat cosine, full | flat cosine, same 48-d vectors | NCA grid, no consolidation |
|---|---|---|---|
| bge | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 99.7 [99.0, 100.0] |
| hash | 100.0 [100.0, 100.0] | 100.0 [100.0, 100.0] | 98.3 [96.7, 99.7] |

**Paired differences in hit@1, points [95% CI], paraphrase queries**

| embedder | N | compression: flat 48-d − flat full | grid (no consolidation) − flat on the same 48-d vectors | 300 consolidation steps − none |
|---|---|---|---|---|
| bge | 10 | -10.0 [-30.0, +0.0] | +0.0 [+0.0, +0.0] | +0.0 [+0.0, +0.0] |
| bge | 100 | -15.0 [-23.0, -7.0] | -1.0 [-5.0, +3.0] | -3.0 [-7.0, +0.0] |
| bge | 1,000 | -24.7 [-30.0, -19.3] | -5.0 [-7.7, -2.7] | -5.3 [-8.3, -2.3] |
| bge | 10,000 | -43.7 [-49.7, -37.7] | -1.7 [-3.0, -0.3] | -32.3 [-38.3, -26.7] |
| hash | 10 | +0.0 [-30.0, +30.0] | +0.0 [+0.0, +0.0] | +0.0 [+0.0, +0.0] |
| hash | 100 | -7.0 [-16.0, +2.0] | -5.0 [-11.0, +0.0] | +0.0 [+0.0, +0.0] |
| hash | 1,000 | -14.7 [-19.3, -10.0] | +0.3 [-1.3, +2.0] | -0.3 [-1.0, +0.0] |
| hash | 10,000 | -5.0 [-8.3, -2.0] | -0.3 [-1.0, +0.0] | -2.7 [-4.7, -1.0] |

**Storage and latency**

| embedder | N | cells used | facts moved off their hash cell | facts overwritten (text lost) | grid query, median ms (p95) | flat cosine full-dim, median ms (p95) | flat cosine 48-d, median ms (p95) |
|---|---|---|---|---|---|---|---|
| bge | 10 | 10 | 0 | 0 | 4.3 (9.2) | 0.010 (0.026) | 0.001 (0.005) |
| bge | 100 | 100 | 0 | 0 | 87.8 (208.1) | 0.061 (0.082) | 0.007 (0.007) |
| bge | 1,000 | 1,000 | 8 | 0 | 1286.3 (3398.8) | 0.809 (9.884) | 0.068 (0.077) |
| bge | 10,000 | 9,990 | 728 | 10 | 7176.0 (12964.6) | 26.6 (46.3) | 0.646 (1.804) |
| hash | 10 | 10 | 0 | 0 | 14.4 (22.5) | 0.002 (0.008) | 0.001 (0.003) |
| hash | 100 | 100 | 0 | 0 | 119.8 (331.9) | 0.016 (0.016) | 0.007 (0.007) |
| hash | 1,000 | 1,000 | 5 | 0 | 1032.2 (3272.4) | 0.126 (0.188) | 0.058 (0.067) |
| hash | 10,000 | 9,990 | 725 | 10 | 11876.0 (16919.0) | 11.5 (23.0) | 0.871 (27.702) |

Latencies were measured one query at a time on a shared machine (load average 60–100), so
treat the absolute numbers as rough: a rerun of BGE at 10,000 facts at load ≈ 35 gave a
2,449 ms median grid query against 6.0 ms for flat full-dimensional cosine (0.44 ms at 48-d).
The ratio, hundreds of times, held in both runs.

**Are neighbouring facts related?** (`neighbours`, 10,000 facts, all pairs of facts in
adjacent cells as `consolidate_knowledge` sees them, vs 20,000 random pairs of stored facts.)

| embedder | pairs of neighbours | mean cosine of neighbours' full embeddings | mean cosine of random pairs | most similar fact sits in an adjacent cell |
|---|---|---|---|---|
| BGE-small | 6,125 | 0.461 [0.459, 0.463] | 0.459 [0.458, 0.461] | 0.0% (chance 0.012%) |
| hash encoder | 6,128 | 0.247 [0.244, 0.250] | 0.247 [0.245, 0.248] | 0.0% (chance 0.012%) |

The random-pair column is not bit-reproducible: `neighbours` collects the stored facts from a
`HashMap`, so the 20,000 random pairs (and the order in which the neighbour pairs are
bootstrapped) change from run to run. A rerun gave 0.460 [0.459, 0.461] for BGE and
0.247 [0.245, 0.248] for the hash encoder; the neighbour means did not change.

What the numbers say:

- **Compression is where recall goes.** Exact-text queries are unaffected (a vector is always
  closest to itself), but for paraphrases the 384 → 96 step (`reduce_embedding` averages
  blocks of four adjacent dimensions) costs 13 points of hit@1 at 10,000 facts (95.3 → 82.0)
  and the 96 → 48 Johnson–Lindenstrauss step another 30 (→ 51.7). The loss grows with N, as
  it must when 48 numbers have to separate more and more near neighbours.
- **The grid adds nothing on top of the vectors it stores.** Its paraphrase hit@1 is between
  −5 and +0.3 points of brute-force cosine over the same 48-d vectors at every size and for
  both embedders, never significantly above it (BGE at 10,000 facts: −1.7 [−3.0, −0.3]). The small losses come from the decoder's extra score terms (activation,
  confidence, recency, position match) and from collisions: at 10,000 facts 728 facts were
  moved off their hash cell and 10 were overwritten, their text lost for good.
- **Exact recall rests on a hash table.** The decoder adds 0.15 (0.25 for hash vectors) when
  the query hashes to the same cell as a stored fact. That is what keeps exact recall at 92.7% after 300
  consolidation steps, when cosine on the stored vectors finds only 40%: a fingerprint of the
  query, not the stored knowledge, does the work. A `HashMap` from text to fact does the same.
- **Consolidation degrades memory.** 3 steps (what `sage-learn` and `brain_activity` run per
  pass) change nothing measurable; 30 steps cost 8.7 [4.7, 13.0] points of paraphrase hit@1 at
  10,000 facts and 300 steps cost 32.3 [26.7, 38.3]. 300 is not extreme: from June 2026 until
  v0.7, `sage chat` ran `brain_activity` in the background, 3 steps every 6 seconds (300 steps
  in ten minutes of chat), and the worker ran 2 more after each result it encoded. (The
  knowledge loop's own 2-step `step_knowledge` was never called once it gained consolidation.)
  Decay never fires for a fresh fact (its activation, 0.9, is above the 0.25 threshold).
  Strengthening fires wherever an active cell happens to have at least two active neighbours —
  roughly a third of occupied cells at 10,000 facts (binomial estimate at 15% occupancy),
  chosen by the hash, not by relevance — and spreading adds activation to every occupied
  neighbour of an active cell; both raise the activation term the decoder adds to its score
  (strengthening also the confidence term). Embedding diffusion replaces every occupied cell's
  vector with 95% of itself plus 5% of its neighbourhood average on every step, and that
  neighbourhood is empty cells and unrelated facts (table above): a fact with no occupied
  neighbour (about a quarter of them at 10,000 facts) only shrinks, which cosine ignores, but
  every other stored vector drifts toward its neighbours' unrelated content. "Association
  formation" needs related facts to be neighbours; in this grid they never are.
- **Latency.** The decoder recomputes the query's 96 → 48 projection (4,608 hashed Gaussian
  coefficients) for every active cell, so a query costs seconds at 10,000 facts. That is an
  implementation defect, not a property of grids: fixed, a grid query would cost about what
  the flat 48-d scan costs (under a millisecond here) plus a pass over the 65,536 cells,
  because that is what it computes. Either way there is no speed advantage to set against the
  recall loss.

### 3. Reservoir readout

"train" = the readout scored on its own training windows, which is what
`train_reservoir_readout` returns and what 2026 reported. Everything else is held out.

#### Grid 8×8, vocabulary 64 (`<unk>` is 55.3% of held-out targets)

| train windows | model | train top-1 % | held-out top-1 % [95% CI] | held-out top-5 % [95% CI] | held-out top-1, `<unk>` excluded | held-out top-5, `<unk>` excluded |
|---|---|---|---|---|---|---|
| 100 | random NCA reservoir, 3 steps, FlatState readout (the published experiment) | 64.0 | 53.4 [51.2, 55.5] | 66.9 [64.8, 68.9] | 7.7 [6.0, 9.5] | 30.5 [27.6, 33.7] |
| 100 | random NCA reservoir, 3 steps, SpatialStats readout | 55.0 | 55.3 [53.1, 57.5] | 68.5 [66.3, 70.5] | 7.8 [6.2, 9.6] | 33.8 [30.8, 36.9] |
| 100 | linear readout on the raw input grid (FlatState, 0 NCA steps) | 65.0 | 52.6 [50.4, 54.9] | 66.8 [64.8, 68.8] | 6.5 [4.9, 8.2] | 30.2 [27.3, 33.3] |
| 100 | linear readout on the one-hot context (position × token) | 76.0 | 51.6 [49.4, 53.8] | 67.2 [65.0, 69.1] | 7.9 [6.3, 9.7] | 31.4 [28.4, 34.7] |
| 100 | *reservoir − raw-input readout, held-out, `<unk>` excl.* | | | | +1.2 [+0.3, +2.1] pts | +0.3 [-0.7, +1.3] pts |
| 100 | *reservoir − one-hot readout, held-out, `<unk>` excl.* | | | | -0.2 [-2.2, +1.8] pts | -0.9 [-3.2, +1.5] pts |
| 2000 | random NCA reservoir, 3 steps, FlatState readout (the published experiment) | 57.4 | 55.3 [53.1, 57.5] | 69.4 [67.3, 71.4] | 9.5 [7.7, 11.5] | 35.0 [32.1, 38.1] |
| 2000 | random NCA reservoir, 3 steps, SpatialStats readout | 57.4 | 55.3 [53.1, 57.5] | 68.2 [66.1, 70.2] | 7.8 [6.2, 9.6] | 31.0 [28.0, 34.0] |
| 2000 | linear readout on the raw input grid (FlatState, 0 NCA steps) | 57.4 | 55.3 [53.1, 57.5] | 69.7 [67.5, 71.7] | 9.1 [7.3, 11.1] | 35.3 [32.2, 38.5] |
| 2000 | linear readout on the one-hot context (position × token) | 57.4 | 55.3 [53.1, 57.5] | 69.2 [67.0, 71.2] | 10.6 [8.7, 12.6] | 34.9 [31.9, 38.0] |
| 2000 | *reservoir − raw-input readout, held-out, `<unk>` excl.* | | | | +0.4 [-0.2, +1.1] pts | -0.3 [-1.0, +0.3] pts |
| 2000 | *reservoir − one-hot readout, held-out, `<unk>` excl.* | | | | -1.1 [-2.8, +0.7] pts | +0.1 [-1.9, +2.1] pts |
| all | unigram (3 training books) | – | 55.3 [53.1, 57.5] | 68.2 [66.1, 70.2] | 7.8 [6.2, 9.6] | 33.8 [30.8, 36.9] |
| all | copy-context | – | 48.0 [45.9, 50.3] | 64.8 [62.6, 66.8] | 2.3 [1.5, 3.4] | 30.1 [27.2, 33.1] |
| all | bigram (3 training books) | – | 55.4 [53.2, 57.5] | 74.5 [72.5, 76.3] | 11.2 [9.3, 13.4] | 47.1 [43.8, 50.3] |
| – | uniform chance | – | 1.56 | 7.81 | 1.59 | 7.94 |

#### Grid 16×16, vocabulary 256 (`<unk>` is 40.9% of held-out targets)

| train windows | model | train top-1 % | held-out top-1 % [95% CI] | held-out top-5 % [95% CI] | held-out top-1, `<unk>` excluded | held-out top-5, `<unk>` excluded |
|---|---|---|---|---|---|---|
| 100 | random NCA reservoir, 3 steps, FlatState readout (the published experiment) | 85.0 | 36.4 [34.4, 38.6] | 47.6 [45.5, 49.9] | 4.0 [3.0, 5.1] | 14.2 [12.2, 16.2] |
| 100 | random NCA reservoir, 3 steps, SpatialStats readout | 4.0 | 3.5 [2.8, 4.3] | 12.4 [11.1, 13.9] | 5.9 [4.6, 7.2] | 21.1 [18.9, 23.4] |
| 100 | linear readout on the raw input grid (FlatState, 0 NCA steps) | 83.0 | 32.1 [30.1, 34.2] | 44.7 [42.5, 46.9] | 3.8 [2.8, 4.9] | 13.1 [11.2, 15.0] |
| 100 | linear readout on the one-hot context (position × token) | 95.0 | 24.5 [22.7, 26.4] | 43.1 [40.9, 45.1] | 2.8 [1.9, 3.7] | 14.8 [12.9, 16.8] |
| 100 | *reservoir − raw-input readout, held-out, `<unk>` excl.* | | | | +0.2 [-0.6, +1.0] pts | +1.1 [-0.2, +2.4] pts |
| 100 | *reservoir − one-hot readout, held-out, `<unk>` excl.* | | | | +1.2 [-0.2, +2.5] pts | -0.6 [-2.6, +1.4] pts |
| 2000 | random NCA reservoir, 3 steps, FlatState readout (the published experiment) | 44.1 | 40.9 [38.8, 43.0] | 54.2 [52.0, 56.5] | 8.3 [6.7, 9.9] | 26.0 [23.5, 28.5] |
| 2000 | random NCA reservoir, 3 steps, SpatialStats readout | 5.3 | 3.9 [3.1, 4.7] | 54.0 [51.8, 56.1] | 6.5 [5.1, 7.9] | 23.4 [21.0, 25.7] |
| 2000 | linear readout on the raw input grid (FlatState, 0 NCA steps) | 45.3 | 40.6 [38.5, 42.8] | 53.9 [51.6, 56.1] | 8.3 [6.8, 10.0] | 25.2 [22.8, 27.7] |
| 2000 | linear readout on the one-hot context (position × token) | 52.3 | 35.9 [33.9, 37.9] | 54.9 [52.7, 57.1] | 8.3 [6.8, 9.8] | 27.7 [25.2, 30.3] |
| 2000 | *reservoir − raw-input readout, held-out, `<unk>` excl.* | | | | +0.0 [-0.7, +0.7] pts | +0.8 [+0.0, +1.5] pts |
| 2000 | *reservoir − one-hot readout, held-out, `<unk>` excl.* | | | | +0.0 [-1.5, +1.5] pts | -1.8 [-3.6, +0.2] pts |
| all | unigram (3 training books) | – | 40.9 [38.8, 43.0] | 54.0 [51.8, 56.1] | 6.5 [5.1, 7.9] | 24.9 [22.5, 27.4] |
| all | copy-context | – | 27.4 [25.4, 29.3] | 46.7 [44.5, 48.9] | 1.4 [0.8, 2.1] | 18.5 [16.4, 20.6] |
| all | bigram (3 training books) | – | 40.9 [38.8, 43.1] | 62.7 [60.6, 64.8] | 14.7 [12.7, 16.7] | 41.3 [38.7, 44.1] |
| – | uniform chance | – | 0.39 | 1.95 | 0.39 | 1.96 |

What the numbers say:

- **The reservoir adds nothing to its input.** The same readout trained on the raw input grid
  (identical features, NCA switched off) scores the same: reservoir − raw input is between
  −0.3 and +1.2 points in all eight comparisons (2 grid sizes × 2 training sizes × top-1/top-5,
  `<unk>` excluded). Only one interval lies clearly above zero (+1.2 [+0.3, +2.1] top-1 at 8×8
  with 100 windows; one more touches it, +0.8 [+0.0, +1.5]); both are about a point and do not
  recur in the other settings. A one-hot encoding of the five context tokens does as well.
- **None of the readouts learns much more than word frequency.** Held out, with `<unk>`
  excluded, every readout lands near the constant unigram guess (with 2,000 windows, within
  3 points of it, −2.8 to +2.9, top-1 and top-5; with the published 100 windows, from 0.1
  above it to 11.8 below), and the reservoir readouts are 12–27 top-5 points below a bigram
  count model.
- **The 2026 numbers were memorisation.** With 100 training windows the 16×16 readout scores
  85% top-1 on its training windows and 36% held out (the unigram guess gets 41%). With 4,096
  features (16×16 FlatState) or 1,024 (8×8) and 20–100 examples, a linear readout can fit
  almost any labelling of its training set, so "100% top-1 on 20 training examples" carries no
  information about the reservoir.
- The 8×8 vocabulary has 64 words, so `<unk>` is 55% of the held-out targets; that is why
  every model's top-1 with `<unk>` included sits near 55%.

## Reproduce

```bash
# Build (research feature; any target dir).
cargo build --release --features research --bin sage-research-nca-eval
B=$PWD/target/release/sage-research-nca-eval

# A sandbox data dir, so nothing touches ~/.sage. The books are the Project Gutenberg texts
# SAGE uses for NCA training (in ~/.sage/corpus; read only). The grid experiment needs
# BGE-small's files in the fastembed cache layout: run scripts/fetch-models.sh, then link them.
S=/tmp/sage-nca-eval; mkdir -p $S/corpus; ln -sfn . $S/.sage
cp ~/.sage/corpus/pg{11,1184,1232,1342,84,1661,345}.txt $S/corpus/
SNAP=$S/models/fastembed/models--Xenova--bge-small-en-v1.5/snapshots/ea104dacec62c0de699686887e3f920caeb4f3e3
mkdir -p $SNAP/onnx && ln -sf $PWD/models/bge-small-en-v1.5/model.onnx $SNAP/onnx/model.onnx
for f in tokenizer.json config.json special_tokens_map.json tokenizer_config.json; do
  ln -sf $PWD/models/bge-small-en-v1.5/$f $SNAP/$f; done

cd $S && export HOME=$S SAGE_HOME=$S
$B lm --out results                      # NCA language model (16×16, the 1a tables)
$B lm --out results-full --grid 32 --steps 5 --vocab 4096 --context 64 \
   --seeds 1 --long-steps 0 --linear-big-steps 0 --test-examples 1000   # 1b
$B grid --out results                    # knowledge grid, both embedders
$B neighbours --out results --embedder bge
$B neighbours --out results --embedder hash
$B reservoir --out results               # reservoir readout
```

Each command writes `results/<experiment>.md` (the tables in Results) and `results/<experiment>.json`
(every estimate with its interval, the configuration and the seeds). All defaults are the
configuration reported here; `--help` on each subcommand lists them. Wall-clock times on a
24-thread machine that was shared with other jobs (load average 60–100): `lm` 92 min,
`grid` ≈ 75 min, `reservoir` 11 min, `neighbours` a few minutes each.

**Reproducibility, checked.** An independent rerun of the committed binary in a fresh sandbox
reproduced bit for bit every estimate and interval of `lm` with its defaults (all three
seeds, the long run, the linear baselines and the diagnostics), of `reservoir`, and of `grid`
for both embedders up to 1,000 facts and for BGE at 10,000 facts (not rerun: the hash
encoder at 10,000 facts and the full-size `lm` run of 1b); only latencies and wall-clock
times differed. `neighbours` is the exception (see under its table). The reservoir readout sums its gradient over chunks sized by the
number of rayon threads, so on a machine with a different thread count its numbers can differ
in the last bits.

Book checksums (sha256, first 16 hex digits): pg11 `082ce13f21b0bb09`, pg1184
`31e9f5a3772a7227`, pg1232 `7223b420f28c36d0`, pg1342 `c823032da38963b1`, pg84
`c62d0c01ba088fc0`, pg1661 `e505f81befe8850c`, pg345 `74085df3655e8f9d`. The files already
have the Gutenberg licence text removed (the harness strips it when present).

## What is worth keeping

**Nothing NCA-specific belongs in the product.** The v0.7 quarantine was the right call; this
note removes the remaining reason to hope otherwise. The NCA-LM cannot represent token
statistics; the reservoir is a slower way to feed a linear model its own input; the grid is a
compressed vector store with hash placement whose dynamics only erode what it holds. The
research code can stay behind `--features research` as history, but its 2026 numbers should
not be quoted: `docs/TRAINING_RESULTS.md`, `docs/NCA_INFERENCE.md` and the grid analyses in
`docs/BENCHMARKS.md` deserve a "superseded by docs/research/nca-baselines.md" note (not
done here; out of this change's scope).

**Worth keeping:**

1. **The measurement discipline, as code.** `sage-research-nca-eval` is reusable: a held-out
   split by document, chance at the same k, trivial baselines a claim must beat (unigram,
   copy-the-context and bigram for text; brute-force cosine over the *same* vectors for a
   memory), the "dynamics off" (0 steps) and "untrained" ablations, seeded runs and paired
   bootstrap intervals. Every 2026 claim would have died on contact with these.
2. **`encode_text_hash`** as an explicit, dependency-free lexical fallback — it behaves like
   what it is (useless for paraphrases, fine for exact text). SAGE v0.7 already has `hash:v1`
   for that role.
3. **Evidence for the Memory Cube's design choices.** The synthesised design
   (`docs/research/memory-cube-design.md`) already takes the lessons these numbers teach; the
   measurements here are independent support for them:
   - *Position must be earned.* The 2026 grid placed facts by a hash of their vector, so its
     neighbourhoods were random (measured: neighbour similarity equals random-pair
     similarity). The design measures its map against random and v0.6-style hash placement
     (§8.6 controls; the SOM must keep ≥ 10× random placement's kNN@10) and keeps the map off
     the recall path except as ablation arms. Keep both.
   - *Never rank on compressed copies.* 384 → 48 dimensions cost 44 points of paraphrase recall
     at 10,000 facts. The design ranks on the original vectors and gives cells pointers and
     prototypes (§8.1: every recall feature uses the original `e_i`). Keep it that way.
   - *Dynamics must not write into memory content.* Embedding diffusion cost 32 points after
     300 steps. The design's consolidation writes topic sheets with pointers (§7.6) and never
     blends stored vectors; any future "spreading" or "halo" mechanism should be held to the
     same rule and tested over hundreds of cycles, not one.
   - *Beat the obvious association baseline.* Spreading over a map can at best approximate
     nearest neighbours in the full space; the design already runs a kNN graph over the full
     vectors as a rival baseline (§2.1). Its own pilot (7% of bridge partners among the 10 nearest)
     and these results point the same way: association must come from verified links, not
     from geometry alone.
   - *Ablate every extra score term.* The grid's exact recall survived consolidation only
     through a hash-of-the-query bonus that had nothing to do with stored knowledge. Affect,
     strength and recency priors in the cube deserve the same separate ablation.
