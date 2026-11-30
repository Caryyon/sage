# v0.7 retrieval and answer tuning (dev split only)

Branch `v07/tune`, base `081f7be`. Every number below is on the **dev** split
(`eval/dev`, 62 answerable + 15 unanswerable questions; 82 with the 5 book-detail questions in
scaled runs). The sealed test split was not opened or run. One dev question is 1.6 points of
answerable hit@1 and 10 points of near-miss abstention, so differences of one or two questions
are noise; that is why every adopted change below comes with a 5-fold cross-validation (CV)
estimate next to its in-sample number.

## Method

- **Features.** A throwaway tool (not committed) learned the dev docs exactly as the harness
  does (a kept harness sandbox), then dumped `Retriever::retrieve_with_features` for every dev
  question: all fused candidates (≤ 100) with dense cosine and rank, BM25 and rank, IDF coverage,
  fused score and rank, near-duplicate links, the query terms with document frequencies, the
  query's cosine distribution over the whole store (mean, std, p50/p90/p99: the "background"),
  and, for reranker experiments, cross-encoder scores for the head of the list. Fusion,
  reranking and abstention rules were then simulated on these dumps. Changes that touch
  answering were measured by running the real `answer::answer` over a grid of parameters on the
  production retrieval.
- **CV.** 5 folds, stratified (answerable / near-miss / out-of-domain, or by category for
  ranking), repeated with 5 seeds; a parameter is chosen on 4 folds and scored on the fifth.
  The CV estimate is the pooled held-out result.
- **Rules.** Nothing keyed to dev document names, words or question phrasings. Fitted
  parameters are kept to one per decision where possible (fusion weight, abstention threshold);
  anything else is fixed by meaning (logit 0 = probability 0.5) or left at its default.
- **Runs.** `sage-cli` release builds, default features, default embedder
  (`fastembed:bge-small-en-v1.5`), k = 5, sandboxed harness runs with the shared model cache.
  The machine was heavily loaded by unrelated jobs during this work (load average 20–140 on 24
  threads), so **all latencies are inflated and noisy**; compare them only within one table.

## Baseline (081f7be, untuned)

`python3 eval/run_eval.py --split-dir eval/dev --sage-bin <base>/sage-cli --answers --ask-arg=--no-llm`
and the same with `--scaled --distractors ~/.sage/corpus` (search only). Reproduces the numbers
quoted for the task exactly.

| | hit@1 | hit@5 | MRR | para hit@1/@5 | false abst | abst unans. | near-miss | OOD | ans acc (no LLM) | ask abst |
|---|---|---|---|---|---|---|---|---|---|---|
| plain | 0.710 | 0.919 | 0.790 | 0.200 / 0.600 | 0.032 | 0.333 | 0.000 | 1.000 | 0.565 | 0.733 (near-miss 0.6) |
| scaled | 0.716 | 0.955 | 0.805 | 0.200 / 0.800 | 0.015 | 0.133 | 0.000 | 0.400 | – | – |

Search confidence, plain: answerable none 2 / low 1 / medium 8 / high 51; near-miss
medium 1 / high 9; out-of-domain none 5.

## Experiment log

### 1. Fusion (simulated on the dumped candidates; plain dev, answerable)

| config | hit@1 | hit@5 | MRR | paraphrase hit@1/@5 |
|---|---|---|---|---|
| RRF k=60 (baseline) | 0.710 | 0.919 | 0.790 | 0.2 / 0.6 |
| RRF k=10 / 30 / 100 | 0.710 | 0.952 / 0.919 / 0.919 | 0.799 / 0.790 / 0.790 | 0.2 |
| weighted RRF, dense ×1.5 / ×2 / ×3 | 0.694 / 0.694 / 0.726 | 0.968 / 0.968 / 0.984 | 0.785 / 0.788 / 0.816 | 0.2 / 0.2 / 0.4 |
| dense only | 0.758 | 0.984 | 0.835 | 0.5 / 0.9 |
| BM25 only | 0.726 | 0.871 | 0.777 | 0.2 / 0.4 |
| linear, min-max, w = 0.3 / 0.5 / **0.7** / 0.8 / 0.9 | 0.742 / 0.774 / **0.790** / 0.774 / 0.774 | 0.935 / 0.968 / **1.000** / 1.000 / 1.000 | 0.819 / 0.848 / **0.863** / 0.856 / 0.855 | 0.2 / 0.3 / **0.4** / 0.4 / 0.4 |
| linear, divide by max, w = 0.7 / 0.9 | 0.774 / 0.774 | 0.952 / 1.000 | 0.846 / 0.856 | 0.3 / 0.4 |
| linear, z-score over candidates, w = 0.7 | 0.790 | 1.000 | 0.864 | 0.4 |

RRF throws the scores away: several gold passages were the clear dense #1 but ranked 6–14 by
BM25 and fell out of the top 5. A convex combination of min-max-normalised scores keeps the
margin (Bruch et al. 2023 found the same and that its one weight is sample-efficient to tune).

CV (weight chosen by train-fold MRR from 0.00…1.00 in steps of 0.05): **min-max linear: CV MRR
0.844, hit@1 0.768** (in sample, best w = 0.75: 0.864 / 0.790; chosen weights 0.5–0.85);
z-score linear: 0.836 / 0.745; weighted RRF: 0.793 / 0.687. **Adopted: `Fusion::Linear`,
w = 0.7** (`RetrieveOptions::{fusion, dense_weight}`; RRF stays available as `Fusion::Rrf`).
Scaled (same dumps on the 20-book store): RRF 0.716 / 0.955 / 0.805 → linear 0.806 / 0.985 /
0.871.

### 2. Cross-encoder rerankers (fastembed `TextRerank`)

Reranking the head of the fused list by the cross-encoder's score (passage = context header +
text, as embedded). Plain dev, answerable:

| reranker | on | top-N | hit@1 | hit@5 | MRR | paraphrase hit@1/@5 |
|---|---|---|---|---|---|---|
| – | RRF | – | 0.710 | 0.919 | 0.790 | 0.2 / 0.6 |
| – | linear | – | 0.790 | 1.000 | 0.863 | 0.4 / 1.0 |
| jina-reranker-v1-turbo-en fp32 | RRF | 5 / 10 / 20 | 0.839 / 0.871 / 0.887 | 0.919 / 0.984 / 1.000 | 0.874 / 0.917 / 0.931 | 0.4 / 0.5 / 0.6 |
| jina-reranker-v1-turbo-en fp32 | linear | 5 / 10 / 20 | 0.887 | 1.000 | 0.938 / 0.933 / 0.931 | 0.6 / 1.0 |
| jina-reranker-v1-turbo-en **int8** | linear | 5 / 10 / 20 | 0.887 | 1.000 | 0.938 / 0.930 / 0.929 | 0.6 / 1.0 |
| bge-reranker-base fp32 | RRF | 5 / 10 / 20 | 0.887 / 0.919 / 0.935 | 0.919 / 0.984 / 1.000 | 0.901 / 0.945 / 0.961 | 0.6 / 0.7 / 0.8 |
| bge-reranker-base fp32 | linear | 5 / 10 / 20 | 0.935 | 1.000 | 0.965 / 0.961 / 0.960 | 0.8 / 1.0 |
| jina fp32 + γ·fusion (γ = 0.5 / 1 / 2) | linear | 20 | 0.855 / 0.823 / 0.806 | 1.000 | 0.912 / 0.893 / 0.880 | 0.6 / 0.5 / 0.4 |

The reranker order has no fitted parameter (top-N 5, 10 and 20 give the same hit@1 on linear
fusion), so the CV estimate equals the in-sample number. Mixing the fusion score back in only
hurt.

Abstention signal (best reranked hit's score; plain dev):

| | out-of-domain | answerable (lowest) | near-miss |
|---|---|---|---|
| jina fp32 | −4.3 … −2.1 | −1.17, −1.08, −1.01, −0.99, −0.62 … | −1.11 … +2.02 |
| jina int8, per-pair runs (production) | −3.0 … −2.3 (scaled: −1.9 … −1.3) | −1.45, −1.13, −1.11, −0.96, −0.64 … | −1.42 … +1.90 |
| bge-reranker-base | −7.6 … −4.6 | −6.68, −5.39, −4.15, −3.33, −2.75 … | −2.10 … +8.30 |

Jina separates out-of-domain questions from every answerable one; BGE-base does not (it gives
paraphrased answerable questions very low scores). Neither separates near-miss questions.

Cost: jina-v1-turbo fp32 ONNX 151 MB, int8 38 MB (37.8M parameters); bge-reranker-base ONNX
1.11 GB (278M). Rerank time per query during the heaviest load (load average 60–140): jina
fp32 30 passages 2.4 s median, 20 passages 3.4 s; jina int8 20 passages 2.8 s; bge-base 30
passages 6.8 s. Back to back at load average 10–25, in process, 10 passages per query (77 dev
queries): int8 one batch 194 ms median (p95 512), fp32 one batch 231 ms (669), int8 one run
per pair in sequence 372 ms (543), **int8 one run per pair, runs in parallel 232 ms (359)**,
which is what SAGE does (scores bit-identical to the sequential runs over all 2,310 pairs);
retrieval without the reranker 1.2 ms. End to end, `sage search` (process start, model loads,
search) p50 344 ms without the reranker, 624 ms with it (final runs below).

**Adopted: jina-reranker-v1-turbo-en, int8 (`onnx/model_quantized.onnx`), top 10.** It clears
the bar (+0.20 paraphrase hit@1 over linear fusion, +0.40 over the baseline, no fitted
parameter; false abstention down, see 3) and loads like the embedder. bge-reranker-base ranks
better still (+0.40 paraphrase over linear) but is 30× larger and several times slower; it
can't be bundled reasonably. The int8 model ranks exactly like fp32 here at a quarter of the
size. Its activations are quantized per run, so a passage's score would depend on the others
in its batch; SAGE scores each (query, passage) pair in its own run, so scores depend only on
the pair (checked in an ignored model test).

### 3. Confidence and abstention

Logistic models on few per-query features (balanced classes, threshold set so training-fold
false abstention ≤ 4 %), linear fusion, 5 × 5-fold CV. Features: top cosine; cosine z-score
against the store's background distribution (`(cos − mean) / std`, and its gap to the p99);
best coverage in the top 5 and of the top hit; IDF mass of query terms absent from the store;
dense/lexical agreement; top-1/top-2 cosine margin; best BM25 per unit of query IDF; best
rerank score. All 1- and 2-feature models plus a few 3–4-feature ones:

| features | CV false abst | CV near-miss | CV OOD | in-sample (fa / nm / OOD) |
|---|---|---|---|---|
| top cosine | 0.042 | 0.04 | 0.80 | 0.032 / 0.10 / 1.00 |
| cosine z-score | 0.058 | 0.00 | 0.40 | 0.032 / 0.00 / 0.40 |
| coverage | 0.045 | 0.00 | 0.80 | 0.032 / 0.00 / 0.80 |
| unknown-term mass | 0.042 | 0.00 | 0.60 | 0.032 / 0.00 / 0.60 |
| margin | 0.052 | 0.10 | 0.56 | 0.032 / 0.10 / 0.60 |
| jina rerank score | 0.048 | 0.12 | 1.00 | 0.032 / 0.10 / 1.00 |
| z-score + jina rerank | 0.052 | 0.26 | 0.96 | 0.032 / 0.30 / 1.00 |
| top cosine + jina rerank | 0.058 | 0.08 | 1.00 | 0.032 / 0.00 / 1.00 |
| bge rerank score | 0.048 | 0.00 | 0.88 | 0.032 / 0.00 / 1.00 |
| z + coverage + jina rerank | 0.058 | 0.16 | 0.96 | 0.032 / 0.20 / 1.00 |

The only model that reaches near-miss questions (z-score + rerank, 0.26 CV) does it with a
negative weight on the z-score ("more similar than usual means unanswerable"), which reflects
how the near-miss questions were written (they name a real entity) rather than a property to
rely on, and it already exceeds 0.05 false abstention in CV. Not adopted. Near-miss questions
are lexically and semantically as close to their passages as paraphrased answerable questions
are to theirs; telling them apart needs reading the answer, which is the answerer's job.

**Adopted: a reranked hit's relevance comes from the reranker's logit alone**
(`Calibration::rerank`, thresholds per reranker id): `high` ≥ 2 (p ≈ 0.88) and `medium` ≥ 0
(p = 0.5) by meaning; `low` ≥ −1.6, else none (abstain). The one fitted number was chosen to
maximise abstained unanswerable questions minus 3 × false abstentions over the plain and the
scaled dev dumps together (in-sample optimum −1.628, the middle of the widest optimal gap).
CV (thresholds chosen on 4 folds, both settings): **false abstention 0.016 plain / 0.015
scaled, out-of-domain abstention 1.00 / 0.72, near-miss 0.00 / 0.00**; in sample 0.000 /
0.000, 1.00 / 0.60. Dense and lexical thresholds (used without a reranker, and for hits
outside the reranked head) are unchanged: with linear fusion they give 1 false abstention in
62 and all out-of-domain questions abstained on plain dev.

Search confidence with the reranker, plain: answerable low 13 / medium 31 / high 18 (none 0);
near-miss low 7 / medium 3 (high 0, was 9); out-of-domain none 5.

### 4. Extractive answers (`ask --no-llm`)

Production retrieval (linear fusion + reranker), `answer::answer` with a grid of
`ExtractiveParams`. Objective = correct answerable answers + λ × abstained unanswerable
questions (near-miss abstention first, then accuracy), parameters chosen by CV.

| change | answer acc | near-miss ask abst | OOD |
|---|---|---|---|
| defaults, baseline retrieval (RRF) | 0.565 | 0.60 | 1.00 |
| defaults, new retrieval | 0.581 | 0.70 | 1.00 |
| grid 1 (720 settings: floor, absent-term weight, heading credit, rank decay, relevance weights, attribute factor), λ = 2 | CV 0.639 (in 0.677) | CV 0.48 (in 0.70) | 1.00 |
| grid 1, λ = 4 | CV 0.613 (in 0.613) | CV 0.70 (in 0.80) | 1.00 |
| grid 2 (480 settings, steeper relevance weights), λ = 3 / 4 / 6 | CV 0.594 / 0.565 / 0.561 | CV 0.58 / 0.68 / 0.78 | 1.00 |
| type-noun credit, all answer types | 0.629 | 0.60 | 1.00 |
| type-noun credit, all types, also exempt from the absent-term weight | 0.629 | 0.60 | 1.00 |
| **type-noun credit, time and quantity only, noun right after the wh-word** | **0.629** | **0.70** | 1.00 |
| … plus grid 1 (λ = 4) | CV 0.616 (in-sample best = defaults) | CV 0.56 | 1.00 |

The grids don't generalise: which setting wins changes with the grid and λ, and the CV
estimates move accuracy and near-miss abstention in opposite directions by about the same
amount. **Numeric parameters stay at their defaults.**

**Adopted: type-noun credit.** In "What time does X start?", "In what year …", "Which port …",
"At what oven temperature …" the noun after the wh-word names the kind of answer, and the
answer sentence ("It starts at 02:15") rarely repeats it; it now counts as covered by a
sentence that has an answer of that type. No fitted parameter. Restricted to times and
quantities (precise cues: dates, clock times, numbers) after the first variant also credited
"address" in "email address" (a place noun) and answered a near-miss question; nouns found
later in the question ("phone number") are left out because they head a compound attribute.
This restriction was chosen after looking at that dev failure, so it is a dev-informed choice.
Dev: +3 answerable (0.581 → 0.629), near-miss abstention unchanged.

### 5. Chunk size (`chunk::TARGET_FRACTION`), full pipeline, plain dev

| fraction | hit@1 | MRR | words/hit | answer acc |
|---|---|---|---|---|
| 0.4 | 0.871 | 0.923 | 70 | 0.629 |
| **0.6** (unchanged) | **0.887** | **0.931** | 73 | 0.629 |
| 0.8 | 0.871 | 0.921 | 78 | 0.613 |

Dev documents have short sections, so the fraction rarely binds; differences are one question.
Unchanged.

## Final runs (release `sage-cli`, final code)

Shared model cache with BGE-small and the int8 reranker (so the reranker is active), except
where noted. The scaled and the LLM run used the build just before the last change (reranker
pairs run in parallel instead of in sequence), which scores bit-identically.

### Dev, plain and `--answers --ask-arg=--no-llm`

`python3 eval/run_eval.py --split-dir eval/dev --sage-bin <final>/sage-cli --answers --ask-arg=--no-llm`
(a run without `--answers` gives the same retrieval numbers). Search p50 624 ms, p95 714 ms
(wall, incl. process start and model loads; in-process search p50 111 ms, p95 206 ms); ask
p50 0.63 s.

```
category                 n     hit@1     hit@5       mrr     foc@5     len@5   wds/hit     doc@5 falseAbst   abstAcc   relearn    errors    ansAcc  ansCited   askAbst    askErr
--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------
ANSWERABLE              62     0.887     1.000     0.931     1.000     1.000        73     1.000     0.000       -       1.000         0     0.629     0.629       -           0
UNANSWERABLE            15       -         -         -         -         -         -         -         -       0.333       -           0       -         -       0.800         0
lookup                  20     0.900     1.000     0.942     1.000     1.000        78     1.000     0.000       -         -           0     0.700     0.700       -           0
heading                 10     1.000     1.000     1.000     1.000     1.000        53     1.000     0.000       -         -           0     0.800     0.800       -           0
paraphrase              10     0.600     1.000     0.758     1.000     1.000        66     1.000     0.000       -         -           0     0.100     0.100       -           0
exact-term              10     0.900     1.000     0.933     1.000     1.000        96     1.000     0.000       -         -           0     0.800     0.800       -           0
disambiguation           8     1.000     1.000     1.000     1.000     1.000        78     1.000     0.000       -         -           0     0.500     0.500       -           0
relearn                  4     1.000     1.000     1.000     1.000     1.000        51     1.000     0.000       -       1.000         0     1.000     1.000       -           0
near-miss               10       -         -         -         -         -         -         -         -       0.000       -           0       -         -       0.700         0
out-of-domain            5       -         -         -         -         -         -         -         -       1.000       -           0       -         -       1.000         0
OVERALL                 77     0.887     1.000     0.931     1.000     1.000        73     1.000     0.000     0.333     1.000         0     0.629     0.629     0.800         0
```

### Dev, scaled

`python3 eval/run_eval.py --split-dir eval/dev --sage-bin <final>/sage-cli --scaled --distractors ~/.sage/corpus`.
Books learned in 2,124 s, store 44.9 MB; search p50 1,181 ms, p95 1,768 ms (in process p50
439 ms; this run shared the machine with the LLM run below and used sequential pair runs).

```
category                 n     hit@1     hit@5       mrr     foc@5     len@5   wds/hit     doc@5 falseAbst   abstAcc   relearn    errors
----------------------------------------------------------------------------------------------------------------------------------------
ANSWERABLE              67     0.896     1.000     0.937     1.000     1.000        92     1.000     0.000       -       1.000         0
UNANSWERABLE            15       -         -         -         -         -         -         -         -       0.200       -           0
lookup                  20     0.900     1.000     0.942     1.000     1.000        87     1.000     0.000       -         -           0
heading                 10     1.000     1.000     1.000     1.000     1.000        54     1.000     0.000       -         -           0
paraphrase              10     0.600     1.000     0.758     1.000     1.000        78     1.000     0.000       -         -           0
exact-term              10     0.900     1.000     0.933     1.000     1.000       106     1.000     0.000       -         -           0
disambiguation           8     1.000     1.000     1.000     1.000     1.000       114     1.000     0.000       -         -           0
relearn                  4     1.000     1.000     1.000     1.000     1.000        51     1.000     0.000       -       1.000         0
near-miss               10       -         -         -         -         -         -         -         -       0.000       -           0
out-of-domain            5       -         -         -         -         -         -         -         -       0.600       -           0
book-detail              5     1.000     1.000     1.000     1.000     1.000       182     1.000     0.000       -         -           0
OVERALL                 82     0.896     1.000     0.937     1.000     1.000        92     1.000     0.000     0.200     1.000         0
```

### Dev, `--answers` with a real LLM: qwen3.5:4b through the local Ollama, on CPU

`python3 eval/run_eval.py --split-dir eval/dev --sage-bin <final>/sage-cli --answers --config llm.toml`
with `llm.toml` = `[llm] provider = "ollama"`, `model = "qwen3.5:4b"`, `timeout_secs = 300`
(the new `--config` option copies it into the sandbox). Ollama ran the model with nothing on
the GPU (`size_vram` 0; the GPU was full). Ask p50 29.6 s, p95 60.8 s; 41 min for 77 questions.

| | value |
|---|---|
| answer accuracy (answerable) | **1.000** (62 / 62) |
| cited-correct (correct and citing the gold document or an evidence passage) | **1.000** |
| ask false abstention (answerable) | **0.000** |
| ask abstention, unanswerable | **0.933** (near-miss 0.9, out-of-domain 1.0) |
| ask abstention or refusal, unanswerable | 1.000 (the one near-miss answer says the figure isn't given) |

```
category                 n     hit@1     hit@5       mrr     foc@5     len@5   wds/hit     doc@5 falseAbst   abstAcc   relearn    errors    ansAcc  ansCited   askAbst    askErr
--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------
ANSWERABLE              62     0.887     1.000     0.931     1.000     1.000        73     1.000     0.000       -       1.000         0     1.000     1.000       -           0
UNANSWERABLE            15       -         -         -         -         -         -         -         -       0.333       -           0       -         -       0.933         0
lookup                  20     0.900     1.000     0.942     1.000     1.000        78     1.000     0.000       -         -           0     1.000     1.000       -           0
heading                 10     1.000     1.000     1.000     1.000     1.000        53     1.000     0.000       -         -           0     1.000     1.000       -           0
paraphrase              10     0.600     1.000     0.758     1.000     1.000        66     1.000     0.000       -         -           0     1.000     1.000       -           0
exact-term              10     0.900     1.000     0.933     1.000     1.000        96     1.000     0.000       -         -           0     1.000     1.000       -           0
disambiguation           8     1.000     1.000     1.000     1.000     1.000        78     1.000     0.000       -         -           0     1.000     1.000       -           0
relearn                  4     1.000     1.000     1.000     1.000     1.000        51     1.000     0.000       -       1.000         0     1.000     1.000       -           0
near-miss               10       -         -         -         -         -         -         -         -       0.000       -           0       -         -       0.900         0
out-of-domain            5       -         -         -         -         -         -         -         -       1.000       -           0       -         -       1.000         0
OVERALL                 77     0.887     1.000     0.931     1.000     1.000        73     1.000     0.000     0.333     1.000         0     1.000     1.000     0.933         0
```

Answers read correct by hand as well (for example "Juniors under 18 pay nothing to join the
Fernside Amateur Radio Club [1]"), not just by substring. No untuned LLM run was made, so this
shows what the tuned retrieval gives an LLM, not how much tuning added for it.

### Without the reranker model (a dev build that hasn't downloaded it)

Same as the first run with `--model-cache` pointing at a cache holding only BGE-small:
`status` reports the reranker as not available, and search ranks by linear fusion alone.
Search p50 344 ms, p95 366 ms.

```
category                 n     hit@1     hit@5       mrr     foc@5     len@5   wds/hit     doc@5 falseAbst   abstAcc   relearn    errors    ansAcc  ansCited   askAbst    askErr
--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------
ANSWERABLE              62     0.790     1.000     0.863     1.000     1.000        74     1.000     0.016       -       1.000         0     0.629     0.629       -           0
UNANSWERABLE            15       -         -         -         -         -         -         -         -       0.333       -           0       -         -       0.733         0
lookup                  20     0.800     1.000     0.879     1.000     1.000        76     1.000     0.000       -         -           0     0.750     0.750       -           0
heading                 10     0.900     1.000     0.950     1.000     1.000        62     1.000     0.000       -         -           0     0.800     0.800       -           0
paraphrase              10     0.400     1.000     0.582     1.000     1.000        72     1.000     0.100       -         -           0     0.100     0.100       -           0
exact-term              10     0.900     1.000     0.933     1.000     1.000        98     1.000     0.000       -         -           0     0.800     0.800       -           0
disambiguation           8     0.875     1.000     0.906     1.000     1.000        74     1.000     0.000       -         -           0     0.500     0.500       -           0
relearn                  4     1.000     1.000     1.000     1.000     1.000        42     1.000     0.000       -       1.000         0     0.750     0.750       -           0
near-miss               10       -         -         -         -         -         -         -         -       0.000       -           0       -         -       0.600         0
out-of-domain            5       -         -         -         -         -         -         -         -       1.000       -           0       -         -       1.000         0
OVERALL                 77     0.790     1.000     0.863     1.000     1.000        74     1.000     0.016     0.333     1.000         0     0.629     0.629     0.733         0
```

## Summary against the goals

| goal | before | after (reranker active) | without reranker |
|---|---|---|---|
| 1. near-miss abstention: search | 0.000 | 0.000 (confidence low 7 / medium 3, was high 9 / medium 1) | 0.000 |
| 1. near-miss abstention: ask, no LLM | 0.6 | 0.7 | 0.6 |
| 1. near-miss abstention: ask, qwen3.5:4b | – | 0.9 | – |
| false abstention (search) | 0.032 | 0.000 (CV 0.016) | 0.016 |
| 2. paraphrase hit@1 / hit@5 | 0.200 / 0.600 | 0.600 / 1.000 | 0.400 / 1.000 |
| answerable hit@1 / hit@5 / MRR | 0.710 / 0.919 / 0.790 | 0.887 / 1.000 / 0.931 | 0.790 / 1.000 / 0.863 |
| 3. extractive answer accuracy | 0.565 | 0.629 | 0.629 |
| scaled hit@1 / hit@5 / abstention | 0.716 / 0.955 / 0.133 | 0.896 / 1.000 / 0.200 (OOD 0.4 → 0.6) | – |
| 4. any category worse? | | no (plain, scaled, answers) | no |

Goal 1 at the search level was not met: no retrieval signal tried (including two
cross-encoders) separates near-miss questions from paraphrased answerable ones on dev without
false abstentions, and every attempt that seemed to was not supported by CV. Search now marks
near-miss questions `low`/`medium` instead of `high`, and the answerer abstains on 7 of 10
without an LLM, 9 of 10 with qwen3.5:4b.

## Reproducing

The feature-dump and grid tools were throwaway and are not committed; their logic is
described under Method. Everything else uses `eval/run_eval.py` as shown.

