# v0.7 baseline on the research eval

What the Memory Cube has to beat. Measured 2026-11-30 with the harness and splits in this
directory (`eval/research/README.md`). Dev numbers in full; sealed-test numbers as
aggregates only.

## What was run

- **Code:** branch `research/memory-cube`, commit `cda022b` (v0.7, PR #65). Other agents had
  uncommitted changes in the same working tree during the build (`src/inference/nca_lm.rs`,
  `src/inference/nca_lm_trainer.rs`, a new research-only binary in `Cargo.toml`). Cargo's
  dep-info for the build (`deps/sage-*.d`) shows that neither `nca_lm` file was compiled
  into `sage-cli` (both are behind `--features research`), and the new binary isn't part of
  it, so the binary under test is v0.7 as committed.
- **Binary:** `CARGO_TARGET_DIR=/tmp/sage-build-r1-eval cargo build --release --locked
  --features bundled-models --bin sage-cli` (rustc 1.99.0), `sage 0.7.0-dev`, 229,641,424
  bytes, sha256 `b304006da2997bbee3be49cc7b14f776013735527a67aa866b8fab05b51a0ff8`.
  `--features bundled-models` is added to the build command in the task brief because that
  is the release configuration and the one `eval/results/v0.7-final.md` measured: the
  bge-small embedder and the jina reranker are embedded, so nothing is downloaded and the
  reranker is always active (the default build reranks only if the reranker files happen to
  be in a model cache). Its size is identical to the v0.7-final binary's.
- **Harness:** `eval/research/run_research_eval.py` as committed with this file, K = 5 and
  10 (one `search -n K` process per K), 2,000 bootstrap resamples, seed 20261130. Every run
  used a fresh `/tmp/sage-r1-research-XXXX` sandbox (`HOME` = `SAGE_HOME` = sandbox,
  `.sage -> .`), deleted afterwards. `--no-model-cache` (the bundled build needs none).
- **Machine:** Intel Core i7-13700KF (24 threads), 46 GB RAM, Linux 6.14. Another project
  held about 35 GB of RAM and kept the CPU busy: the 1-minute load average was not logged
  during D1, was 75 to 95 during D2 and D3, and about 35 to 45 during D4, D5 and T1.
  **Latency and learning times are therefore far above what a quiet machine gives and vary
  between runs** (learning the books took 4,555 s here against about 520 s in
  `eval/results/v0.7-final.md`). Retrieval results are deterministic (D1 and D2 returned the
  same hits, in the same order, for every question at both K; the null-dream control below
  gives zero deltas), so load doesn't affect them.

### Commands

From `~/Code/sage`, with `SAGE=/tmp/sage-build-r1-eval/release/sage-cli`:

```bash
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --no-model-cache   # (D1)
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --no-model-cache \
    --answers --ask-arg=--no-llm                                                                            # (D2)
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --no-model-cache \
    --scaled --distractors ~/.sage/corpus                                                                   # (D3)
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --no-model-cache \
    --dream-null                                                                                            # (D4)
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --no-model-cache \
    --dream --only direct --limit 2                                                                         # (D5)
# sealed test, once
python3 eval/research/run_research_eval.py --split-dir ~/sage-eval-sealed/research-test --sage-bin $SAGE \
    --no-model-cache --answers --ask-arg=--no-llm                                                           # (T1)
```

Not run: answers through an LLM (`--config` with an `[llm]` section). With the machine this
loaded, a local model on the CPU (up to 58 s per answer in v0.7-final, at a much lower
load) would have taken hours per split. Answer numbers below are extractive (`--no-llm`),
which can quote a sentence but can't combine two facts or summarise. A scaled run of the
test split was also skipped for time (D3 took over an hour to learn the books).

## Headline: what the cube must beat (dev, D1/D2)

| | K=5 | K=10 |
|---|---|---|
| **association, all hops in top K** (multi-hop recall) | **0.115** [0.00, 0.23] (3/26) | 0.192 [0.04, 0.35] (5/26) |
| association, target hop in top K | 0.115 [0.00, 0.23] | 0.231 [0.08, 0.38] |
| association, anchor hop in top K | 0.885 | 0.962 |
| topic-summary, key-fact coverage | 0.806 [0.67, 0.93] | 0.946 [0.90, 0.99] |
| correction, new outranks stale | 0.500 [0.20, 0.80] | 0.500 [0.20, 0.80] |
| salience, important ranks first | 0.300 [0.00, 0.60] | 0.300 [0.00, 0.60] |
| one-shot hit | 1.000 | 1.000 |
| direct (control) hit | 1.000 | 1.000 |
| unanswerable, abstains (search) | 0.533 [0.27, 0.80] | 0.533 [0.27, 0.80] |
| answerable, false abstention (search) | 0.118 [0.05, 0.20] | 0.118 [0.05, 0.20] |

The design doc's bar (+10 points on multi-hop recall@5) means **all-hops@5 >= 0.215 on dev,
i.e. at least 3 more of the 26 association questions** with both hops in the top 5, then
confirmed on the sealed split, with no category losing a question net.

### Sealed test split (T1, aggregates only)

Run once, quiet mode (no question, hit or answer text printed or stored).

| metric | n | K=5 | K=10 |
|---|---|---|---|
| association/all_hops_hit@k | 26 | 0.038 [0.00, 0.12] | 0.231 [0.08, 0.38] |
| association/target_hit@k | 26 | 0.038 [0.00, 0.12] | 0.231 [0.08, 0.38] |
| association/anchor_hit@k | 26 | 0.808 | 0.923 |
| topic-summary/fact_coverage@k | 12 | 0.779 [0.62, 0.93] | 0.916 [0.84, 0.98] |
| topic-summary/doc_coverage@k | 12 | 0.729 | 0.868 |
| topic-summary/full_coverage@k | 12 | 0.500 | 0.667 |
| correction/win@k | 10 | 0.600 [0.30, 0.90] | 0.600 [0.30, 0.90] |
| correction/new_hit@k | 10 | 1.000 | 1.000 |
| correction/stale_hit@k | 10 | 1.000 | 1.000 |
| correction/stale_top1 | 10 | 0.400 | 0.400 |
| salience/important_first@k | 10 | 0.700 [0.40, 0.90] | 0.700 [0.40, 0.90] |
| salience/both_hit@k | 10 | 0.800 | 1.000 |
| one-shot/hit@k | 8 | 1.000 [1.00, 1.00] | 1.000 [1.00, 1.00] |
| one-shot/hit@1 | 8 | 0.750 | 0.750 |
| one-shot/mrr@k | 8 | 0.875 | 0.875 |
| direct/hit@k | 10 | 1.000 [1.00, 1.00] | 1.000 [1.00, 1.00] |
| direct/hit@1 | 10 | 1.000 | 1.000 |
| direct/mrr@k | 10 | 1.000 | 1.000 |
| unanswerable/abstain_acc | 15 | 0.467 [0.20, 0.73] | 0.467 [0.20, 0.73] |
| answerable/false_abstention | 76 | 0.092 [0.03, 0.16] | 0.092 [0.03, 0.16] |
| association/answer_acc | 26 | 0.000 [0.00, 0.00] (ask) |  |
| topic-summary/answer_fact_coverage | 12 | 0.146 [0.10, 0.19] (ask) |  |
| correction/answer_new | 10 | 0.500 (ask) |  |
| correction/answer_new_only | 10 | 0.500 [0.20, 0.80] (ask) |  |
| salience/answer_important_only | 10 | 0.500 (ask) |  |
| one-shot/answer_acc | 8 | 0.000 [0.00, 0.00] (ask) |  |
| direct/answer_acc | 10 | 0.700 [0.40, 1.00] (ask) |  |
| unanswerable/ask_abstain_acc | 15 | 0.800 [0.60, 1.00] (ask) |  |
| unanswerable/ask_abstain_or_refusal | 15 | 0.800 (ask) |  |
| answerable/ask_false_abstention | 76 | 0.500 [0.38, 0.62] (ask) |  |

Test subgroups (all-hops hit at K=5 / K=10): same-name bridges 0.000 / 0.278 (n=18),
alias 0.000 / 0.000 (n=4), partial 0.333 / 0.333 (n=3), role 0.000 / 0.000 (n=1); reverse
direction 0.000 / 0.000 (n=2). Salience important-first by order: 0.6 (important learned
first, n=5), 0.8 (plain first, n=5). Abstention: near-miss 0.2 (n=10), out-of-domain 1.0
(n=5).

## Dev in full

### Retrieval and extractive answers (D2; D1's retrieval numbers are identical)

| metric | n | K=5 | K=10 |
|---|---|---|---|
| association/all_hops_hit@k | 26 | 0.115 [0.00, 0.23] | 0.192 [0.04, 0.35] |
| association/target_hit@k | 26 | 0.115 [0.00, 0.23] | 0.231 [0.08, 0.38] |
| association/anchor_hit@k | 26 | 0.885 | 0.962 |
| topic-summary/fact_coverage@k | 12 | 0.806 [0.67, 0.93] | 0.946 [0.90, 0.99] |
| topic-summary/doc_coverage@k | 12 | 0.812 | 0.903 |
| topic-summary/full_coverage@k | 12 | 0.500 | 0.667 |
| correction/win@k | 10 | 0.500 [0.20, 0.80] | 0.500 [0.20, 0.80] |
| correction/new_hit@k | 10 | 1.000 | 1.000 |
| correction/stale_hit@k | 10 | 1.000 | 1.000 |
| correction/stale_top1 | 10 | 0.500 | 0.500 |
| salience/important_first@k | 10 | 0.300 [0.00, 0.60] | 0.300 [0.00, 0.60] |
| salience/both_hit@k | 10 | 1.000 | 1.000 |
| one-shot/hit@k | 8 | 1.000 [1.00, 1.00] | 1.000 [1.00, 1.00] |
| one-shot/hit@1 | 8 | 0.875 | 0.875 |
| one-shot/mrr@k | 8 | 0.938 | 0.938 |
| direct/hit@k | 10 | 1.000 [1.00, 1.00] | 1.000 [1.00, 1.00] |
| direct/hit@1 | 10 | 1.000 | 1.000 |
| direct/mrr@k | 10 | 1.000 | 1.000 |
| unanswerable/abstain_acc | 15 | 0.533 [0.27, 0.80] | 0.533 [0.27, 0.80] |
| answerable/false_abstention | 76 | 0.118 [0.05, 0.20] | 0.118 [0.05, 0.20] |
| association/answer_acc | 26 | 0.000 [0.00, 0.00] (ask) |  |
| topic-summary/answer_fact_coverage | 12 | 0.130 [0.08, 0.18] (ask) |  |
| correction/answer_new | 10 | 0.500 (ask) |  |
| correction/answer_new_only | 10 | 0.500 [0.20, 0.80] (ask) |  |
| salience/answer_important_only | 10 | 0.300 (ask) |  |
| one-shot/answer_acc | 8 | 0.000 [0.00, 0.00] (ask) |  |
| direct/answer_acc | 10 | 0.700 [0.40, 1.00] (ask) |  |
| unanswerable/ask_abstain_acc | 15 | 0.867 [0.67, 1.00] (ask) |  |
| unanswerable/ask_abstain_or_refusal | 15 | 0.867 (ask) |  |
| answerable/ask_false_abstention | 76 | 0.500 [0.38, 0.61] (ask) |  |

### Subgroups (no CIs; small n)

| subgroup | n | K=5 | K=10 |
|---|---|---|---|
| association[bridge_type=alias]/all_hops_hit@k | 3 | 0.000 | 0.000 |
| association[bridge_type=alias]/target_hit@k | 3 | 0.000 | 0.000 |
| association[bridge_type=partial]/all_hops_hit@k | 4 | 0.250 | 0.250 |
| association[bridge_type=partial]/target_hit@k | 4 | 0.250 | 0.250 |
| association[bridge_type=role]/all_hops_hit@k | 1 | 0.000 | 0.000 |
| association[bridge_type=role]/target_hit@k | 1 | 0.000 | 0.000 |
| association[bridge_type=same-name]/all_hops_hit@k | 18 | 0.111 | 0.222 |
| association[bridge_type=same-name]/target_hit@k | 18 | 0.111 | 0.278 |
| association[direction=forward]/all_hops_hit@k | 24 | 0.125 | 0.208 |
| association[direction=forward]/target_hit@k | 24 | 0.125 | 0.250 |
| association[direction=reverse]/all_hops_hit@k | 2 | 0.000 | 0.000 |
| association[direction=reverse]/target_hit@k | 2 | 0.000 | 0.000 |
| salience[order=important-first]/important_first@k | 5 | 0.400 | 0.400 |
| salience[order=plain-first]/important_first@k | 5 | 0.200 | 0.200 |
| unanswerable[subtype=near-miss]/abstain_acc | 10 | 0.400 | 0.400 |
| unanswerable[subtype=out-of-domain]/abstain_acc | 5 | 0.800 | 0.800 |
| association/false_abstention | 26 | 0.308 | 0.308 |
| topic-summary/false_abstention | 12 | 0.000 | 0.000 |
| correction/false_abstention | 10 | 0.000 | 0.000 |
| salience/false_abstention | 10 | 0.000 | 0.000 |
| one-shot/false_abstention | 8 | 0.125 | 0.125 |
| direct/false_abstention | 10 | 0.000 | 0.000 |

### Scaled: 20 Gutenberg books learned after the corpus (D3)

Books learned after the corpus and before the timeline: 17,455 chunks from 83 sources,
`knowledge.bin` 46.0 MB.

| metric | n | K=5 | K=10 |
|---|---|---|---|
| association/all_hops_hit@k | 26 | 0.077 [0.00, 0.19] | 0.192 [0.04, 0.35] |
| association/target_hit@k | 26 | 0.077 [0.00, 0.19] | 0.192 [0.04, 0.35] |
| association/anchor_hit@k | 26 | 0.885 | 0.962 |
| topic-summary/fact_coverage@k | 12 | 0.744 [0.61, 0.87] | 0.881 [0.77, 0.97] |
| topic-summary/doc_coverage@k | 12 | 0.743 | 0.840 |
| topic-summary/full_coverage@k | 12 | 0.333 | 0.583 |
| correction/win@k | 10 | 0.500 [0.20, 0.80] | 0.500 [0.20, 0.80] |
| correction/new_hit@k | 10 | 1.000 | 1.000 |
| correction/stale_hit@k | 10 | 1.000 | 1.000 |
| correction/stale_top1 | 10 | 0.500 | 0.500 |
| salience/important_first@k | 10 | 0.300 [0.00, 0.60] | 0.300 [0.00, 0.60] |
| salience/both_hit@k | 10 | 1.000 | 1.000 |
| one-shot/hit@k | 8 | 0.750 [0.38, 1.00] | 0.750 [0.38, 1.00] |
| one-shot/hit@1 | 8 | 0.500 | 0.500 |
| one-shot/mrr@k | 8 | 0.625 | 0.625 |
| direct/hit@k | 10 | 1.000 [1.00, 1.00] | 1.000 [1.00, 1.00] |
| direct/hit@1 | 10 | 1.000 | 1.000 |
| direct/mrr@k | 10 | 1.000 | 1.000 |
| unanswerable/abstain_acc | 15 | 0.467 [0.20, 0.73] | 0.467 [0.20, 0.73] |
| answerable/false_abstention | 76 | 0.118 [0.05, 0.20] | 0.118 [0.05, 0.20] |

Against the unscaled run: association all-hops@5 0.115 -> 0.077 (one question lost),
topic-summary coverage@5 0.806 -> 0.744, one-shot hit@5 1.000 -> 0.750 (two remembered
notes pushed out of the top 5 by book passages), near-miss abstention 0.4 -> 0.3. Correction,
salience, direct and false abstention are unchanged.

### Null-dream control (D4) and v0.7's own `dream` (D5)

- **D4, `--dream-null`:** the dev split evaluated twice in the same sandbox with nothing in
  between. All 40 paired deltas are exactly 0 (no question changed in either direction on
  any metric, at either K). For v0.7, two evaluation passes agree exactly: retrieval is
  deterministic and searching (and `ask --no-record`) doesn't change what the next search
  sees. A research build should show the same zero deltas under `--dream-null` before its
  `--dream` deltas are credited to the dream.
- **D5, `--dream` against v0.7:** v0.7's `sage dream` is the v0.6 NCA command and rejects
  `--json` (exit code 2, "unexpected argument '--json'"). The harness recorded the failure
  and skipped the after phase, as designed. There is no v0.7 dream baseline; the "before"
  numbers of a research build's `--dream` run are its own baseline.

## What the baseline says

1. **Association is the gap, as the design doc predicts.** v0.7 puts both hops in the top 5
   for 3 of 26 dev questions (1 of 26 on test), and in the top 10 for 5 (dev) and 6 (test).
   The anchor hop is found almost always (dev 0.885 at K=5), and the ten target passages
   that have a `direct` control are all found at rank 1 when asked for by the bridge's own
   name (both splits), so the missing piece is the association itself. The few target hops v0.7 does find (dev a15,
   a17, a24 at K=5; a05, a07, a22 only at K=10) share no distinctive term with the question,
   so the dense retriever reaches them by meaning. No alias or role bridge is found on
   either split.
2. **v0.7 mostly knows it can't connect the dots.** Search confidence is "none" on 8 of 26
   dev association questions (false abstention 0.308), and the extractive `ask` abstains on
   23 of 26 and answers none correctly. That is honest, but it means a cube that "helps"
   only by lowering confidence thresholds would show up as worse abstention: watch
   `unanswerable/abstain_acc`, in particular the four broken-chain near-misses per split,
   which look exactly like association questions (v0.7 search abstains on 3 of the 4 on dev).
3. **Topic summaries are mostly a retrieval-ceiling problem for v0.7.** Key-fact coverage is
   0.806 / 0.946 on dev at K=5 / K=10 (test 0.779 / 0.916): most facts sit in documents that
   name the topic. Of the 78 dev key facts, 4 are missed at K=10: two in documents that
   never name the topic (the outage review for Obsidian, the journal's Hallgarth entry) and
   two in documents that do, where other chunks win. Extractive answers cover 13 to 15% of key
   facts, because they quote one sentence. Gains from consolidation will show at K=5 and,
   above all, in `answer_fact_coverage` with an LLM, which this baseline doesn't have.
4. **Corrections don't win yet.** Both the new and the stale passage are always retrieved
   (new_hit = stale_hit = 1.000), and the new one ranks above the stale one in 5 of 10 dev
   and 6 of 10 test questions: a coin flip. The stale passage is the top hit for 5 of 10
   (dev). v0.7's re-learning handles a changed *file* (the v0.7 eval's `relearn` category);
   a contradiction arriving in a *different* document or note, as here, is not reconciled.
   The extractive answers carry the new value in 5 of 10 on both splits.
5. **`--important` has no measurable effect on ranking.** The flag is accepted for every
   step (no rejection), both memories of each pair are in the top 10 (and in the top 5 for
   all dev pairs and 8 of 10 test pairs), and the important one ranks first in 3 of 10
   (dev) and 7 of 10 (test): 10 of 20 overall, exactly chance.
6. **One-shot recall works in search but not in extractive answers.** Every remembered note
   is in the top 5 on both splits (hit@1 0.875 dev, 0.750 test), yet the extractive `ask`
   abstains on all 8 paraphrased questions on both splits (answer accuracy 0.000): the
   extractive answerer needs word overlap with the question. With the books loaded, two of
   the eight notes drop out of the top 5 (D3).
7. **Abstention is weak on near-misses.** Search abstains on 4 of 10 dev near-misses (2 of 10
   on test) but on 4 of 5 (dev) and 5 of 5 (test) out-of-domain questions. The extractive
   `ask` abstains far more (0.867 dev, 0.800 test), at the price of abstaining on half of the
   answerable questions (0.500 on both splits).
8. **Dev and test broadly agree.** The largest differences are all-hops@5 (0.115 vs 0.038,
   i.e. 3 vs 1 questions; each value lies inside the other split's CI) and salience (0.3 vs
   0.7; both CIs include 0.5, the chance level). Both splits leave plenty of headroom for
   the cube on association and corrections.

## Latency and learning (dev, under heavy load)

Wall clock per `sage` process (start-up, loading the store and both models, the query) and
the CLI's own `elapsed_ms`, p50 / p95 in ms. The load average differed between runs (see
"Machine"), which explains most of the spread; compare variants only on runs made back to
back.

| run | load avg | learn corpus | learn books | timeline (38 steps) | search -n 5 wall | search -n 5 elapsed_ms | search -n 10 elapsed_ms | ask wall |
|---|---|---|---|---|---|---|---|---|
| D1 dev | high, not logged | 22.8 s | - | 34.2 s | 1724 / 2402 | 356 / 567 | 339 / 614 | - |
| D2 dev, answers | 75-95 | 18.3 s | - | 34.1 s | 1576 / 2188 | 329 / 561 | 326 / 494 | 1602 / 2294 |
| D3 dev, scaled | 75-95 | 26.5 s | 4,555 s | 55.2 s | 1083 / 2540 | 231 / 462 | 224 / 560 | - |
| D4 dev, before | 35-45 | 3.7 s | - | 17.1 s | 898 / 1136 | 173 / 289 | 180 / 303 | - |
| D4 dev, after | 35-45 | | | | 740 / 1320 | 156 / 325 | 163 / 292 | - |
| T1 test, answers | 35-45 | 16.3 s | - | 27.7 s | 1232 / 1587 | 227 / 417 | 225 / 418 | 1239 / 1676 |

Store: 178 chunks from 63 sources (dev; test 176), `knowledge.bin` 354 KB (test 344 KB);
scaled 17,455 chunks, 46.0 MB. `sage status` in every sandbox: embedder
`fastembed:bge-small-en-v1.5`, reranker `fastembed:jina-reranker-v1-turbo-en` bundled and
active ("reranks the best 10 hybrid search candidates").

## Results files

Dev (git-ignored JSON in this directory): `dev-20261130-065844.json` (D1),
`dev-answers-20261130-070847.json` (D2), `dev-scaled-20261130-082953.json` (D3),
`dev-dream-null-20261130-083528.json` (D4). Test: `~/sage-eval-sealed/research-test/results/`
(mode 700, quiet).
