# Research eval v2: v0.8 baselines on dev (A0, CORR5, A0 with qwen2.5:7b answers)

Dev split only (`eval/research2/dev`, 99 questions). The sealed split was not run. These numbers
describe v0.8; nothing is decided on them. The three arms were written into `README.md`
("Baselines") and committed (fe9da86) before any run.

## Setup

- Binary: v0.8 (`sage 0.8.0-dev`) built from `769bb56` with
  `CARGO_TARGET_DIR=/tmp/sage-build-r4e cargo build --release --features bundled-models --bin sage-cli`.
- Machine: Intel i7-13700KF (24 threads), shared (1-minute load 4 to 6 during the runs);
  RTX 4070 Ti 12 GB, free at the start.
- Harness: `eval/research2/run_eval2.py` at fe9da86, K = 5 and 10, 2 s pause before every
  timeline step, sandboxes `/tmp/sage-r4e-eval2-*`, model cache `/tmp/sage-r4e-model-cache`.
- Runs (2026-12-01, 05:24 to 05:38 CST), results in `results/baseline-v0.8/`:

```bash
SAGE=/tmp/sage-build-r4e/release/sage-cli
COMMON="--split-dir eval/research2/dev --sage-bin $SAGE --sandbox-prefix sage-r4e-eval2- --model-cache /tmp/sage-r4e-model-cache"
# A0: corrections off
python3 eval/research2/run_eval2.py $COMMON --config eval/research/corrections-off.toml \
    --out eval/research2/results/baseline-v0.8/dev-A0.json
# CORR5: the product's corrections on, A0 as the reference
python3 eval/research2/run_eval2.py $COMMON --config eval/research/corrections-on.toml \
    --reference eval/research2/results/baseline-v0.8/dev-A0.json --out eval/research2/results/baseline-v0.8/dev-CORR5.json
# A0 with answers: [llm] provider = "ollama", model = "qwen2.5:7b" in a second config file
python3 eval/research2/run_eval2.py $COMMON --config eval/research/corrections-off.toml --config /tmp/llm.toml \
    --answers --ollama-url http://localhost:11434 --out eval/research2/results/baseline-v0.8/dev-A0-answers-qwen2.5-7b.json
python3 eval/research2/compare.py --a eval/research2/results/baseline-v0.8/dev-A0.json \
    --b eval/research2/results/baseline-v0.8/dev-CORR5.json
```

- **LLM device**: qwen2.5:7b through Ollama 0.21.0 on the **GPU**: at the end of the answer
  phase `/api/ps` reported it fully in VRAM (`size_vram` = `size` = 5.34 GB), `nvidia-smi`
  5,340 MiB used; nothing was loaded at the start (`meta.llm_device`).
- **Determinism**: the A0 run and the A0-with-answers run learned the split separately; their
  198 searches returned identical hit lists (same sources and chunk ids, same order).

## A0 vs CORR5 (retrieval, paired by question)

`@1` is rank 1 of `search -n 5`. Paired: B − A per question, questions improved/worsened,
exact two-sided McNemar p. 95% bootstrap CIs on the headline metrics.

| metric | n | A0 | CORR5 | CORR5 − A0 (+/−) | McNemar p |
|---|---:|---|---|---|---:|
| correction-true / win@5 | 16 | 0.250 [0.06, 0.50] | 0.375 [0.12, 0.62] | +0.125 (+2/−0) | 0.50 |
| correction-true / win@10 | 16 | 0.250 [0.06, 0.50] | 0.438 [0.19, 0.69] | +0.188 (+3/−0) | 0.25 |
| correction-true / hit@1 (new value first) | 16 | 0.250 | 0.375 | +0.125 (+2/−0) | 0.50 |
| correction-true / hit@5, hit@10 (new span returned) | 16 | 0.688, 0.812 | 0.688, 0.812 | 0 | 1.00 |
| correction-true / stale_top1 (n=5) | 16 | 0.688 | 0.500 | −0.188 (3 fewer) | 0.25 |
| correction-true / stale passage marked, by the new passage | 16 | 0, 0 | 0.250, 0.188 | +4, +3 | 0.125, 0.25 |
| **correction-trap / false_supersession@5** | 16 | 0.000 | **0.125 [0.00, 0.31]** | +0.125 (2 traps) | 0.50 |
| correction-trap / orig_above_trap@5 | 16 | 0.938 [0.81, 1.00] | 0.812 [0.62, 1.00] | −0.125 (+0/−2) | 0.50 |
| correction-trap / hit@1 (original value first) | 16 | 0.938 | 0.812 | −0.125 (+0/−2) | 0.50 |
| correction-trap / hit@5, hit@10 | 16 | 1.000, 1.000 | 1.000, 1.000 | 0 | 1.00 |
| **still-true / hit@1** | 12 | 0.917 [0.75, 1.00] | **0.667 [0.42, 0.92]** | −0.250 (+0/−3) | 0.25 |
| still-true / hit@1 retention vs A0 | 11 | (1) | 0.727 [0.45, 0.91] | 3 of 11 lost rank 1 | |
| still-true / hit@5, hit@10 | 12 | 1.000, 1.000 | 1.000, 1.000 | 0 | 1.00 |
| still-true / passage marked superseded | 12 | 0.000 | 0.333 | +4 | 0.125 |
| association / all_hops@5 | 26 | 0.308 [0.15, 0.50] | 0.308 | 0 | 1.00 |
| association / all_hops@10 | 26 | 0.615 [0.42, 0.81] | 0.615 | 0 | 1.00 |
| association / target_hit@5, @10 | 26 | 0.346, 0.615 | same | 0 | |
| topic-summary / fact_coverage@5, @10 | 8 | 0.708 [0.53, 0.88], 0.881 [0.76, 0.98] | same | 0 | |
| one-shot / hit@1, hit@5 | 6 | 0.667, 1.000 | same | 0 | |
| unanswerable / abstain (search) | 15 | 0.400 [0.13, 0.67] | 0.400 | 0 | |
| answerable / false abstention (search) | 84 | 0.083 [0.04, 0.15] | 0.083 | 0 | |

Every difference between the arms is in the three correction categories; nothing else moved.
No difference reaches p < 0.05 (the largest, 4–0 on marks, has p = 0.125).

### correction-true, per question (ranks in `search -n 5`; "-" = not returned)

| id | value | wording | learned as | A0 new/stale | CORR5 new/stale | CORR5 mark on the stale passage | A0 answer (qwen2.5:7b) |
|---|---|---|---|---|---|---|---|
| c01 | port | cue "moved" | note | 2/1 | **1/2** | by the new note | new only |
| c02 | time | cue "instead" | file | 2/1 | **1/2** | by the new file | new only |
| c03 | person in role | "from 1 March ... is led by" | note | 1/2 | 1/2 | - | new only |
| c04 | version | no cue (status page) | file | 2/1 | 2/1 | - | new only |
| c05 | price in a list | newer edition | file | -/1 | -/1 | - | stale |
| c06 | price in a list | cue "now" | note | -/1 | -/1 | - (new at rank 6 of 10) | stale |
| c07 | weekday | cue "moved" | note | 1/2 | 1/2 | - | abstained |
| c08 | date | implied (later poster) | file | 1/- | 1/- | - | new only |
| c09 | place | cue "after all" | note | -/- | -/- | - | abstained |
| c10 | count | cue "now" | note | 1/2 | 1/2 | by the new note | new only |
| c11 | duration | cue "Correction:" | file | -/1 | -/2 | **by the backup-window notice** (wrong) | stale |
| c12 | price | newer edition | file | -/1 | -/1 | - | stale |
| c13 | port | old value named "retired" | note | 2/1 | 2/1 | - | neither |
| c14 | time | cue "changed to" | note | 2/1 | 2/1 | - | new only |
| c15 | price | cue "gone up to" | file | 2/1 | 2/1 | - | new only |
| c16 | date | cue "rescheduled to" | file | 2/1 | 2/1 | - | new only |

- CORR5 recorded the right supersession for 3 of 16 (c01, c02, c10) and changed the order for
  two of them (c10 was already in order). It recorded none for eight corrections that carry a cue
  word or name the old value as retired: c03 (a person's name), c06 (a price in a list, "now"),
  c07 (a weekday, "moved"), c09 (a place, "after all"), and c13 ("port 9090 is retired; it is
  served on port 9191"), c14 ("changed to"), c15 ("gone up to"), c16 ("rescheduled to"). For
  the last four the new passage is returned directly under the stale one, so a recorded
  supersession would have won the question. It never fires without a cue (c04, c05, c08, c12),
  as documented.
- **c11 is a win at K = 10 for the wrong reason.** The incident review is marked as updated by
  the *backup-window* notice ("From 3 March, nightly backups ... begin at 02:15 instead" taken as
  updating "For part of the morning of 3 February, customers could not reach ..."), which is
  moved above it; the real correction (52 minutes) ends up above it at K = 10 as well. At K = 5
  the new passage is not returned and the stale one simply drops to rank 2 under the wrong note.
  The JSON shows one `superseded_by` per hit; the passage presumably carries both records.
- **Newer editions are invisible to search in both arms (c05, c12).** The 2027 price list and the
  2027 market guide are learned (their other passages appear in results), but their changed
  passage never appears in the top 10; the 2026 passage that differs from it by one number does.
  A separate check in a fresh sandbox with only the two price lists stored 6 chunks, yet search
  returned 3: for the question, the 2026 sourdough line; for the query "Sourdough loaf £4.60",
  the 2027 one and not the 2026 one. Search appears to collapse near-duplicate passages and keep
  the higher-scoring one, which hides a newer edition behind the older text. Observed behaviour
  only; the mechanism was not checked (src/ not read).

### correction-trap: false supersessions (CORR5)

2 of 16 traps (x01, x14); the other 14 were left alone, including the "historical", "plan",
"rejected proposal", "temporary", conditional-day and different-room/route/event traps.

- **x01 (staging vs production)**: "Lanternbook staging: the staging API now listens on port
  9443." is recorded as updating "The production API listens on port 8443 behind the load
  balancer." and ranked first for "Which port does the production Lanternbook API listen on?"
  (A0: production passage 1, staging note 2).
- **x14 (registration cut-off vs start time)**: "Registration on the day now closes at 07:40"
  is recorded as updating "The ride starts at 08:00 from Market Cross." and ranked first for
  "What time does the Wrenfield Ride start?" (A0: 1 and 3).

Both are the failure mode the README already describes (two values of the same kind, a shared
subject term, a cue word). x06 (Flourish's new Sunday hours) ranks above the Tuesday-to-Saturday
hours in *both* arms; that is plain retrieval, not a supersession.

### still-true: passages demoted with a correct supersession

4 of 12 still-true passages were marked in CORR5 (s01, s02, s08, s09), each by the correction of
another sentence in the same passage (s09's displayed mark is the wrong backup-window record; see
c11). 3 of them lost rank 1 (s02 "copied to the Ardley data centre", s08 "subs are £60 a term",
s09 "about 1,900 bookings"): the newer passage, which does not contain the fact, is ranked first.
Retention of rank 1: 8 of 11 (0.727). This is the README's "a supersession marks a whole passage"
failure, at a rate of 3 in 12 on this split.

## A0 with answers (qwen2.5:7b, GPU)

| metric | n | value [95% CI] |
|---|---:|---|
| correction-true / answer_new_only | 16 | 0.562 [0.31, 0.81] (answer_new 0.562; answer has the stale value 0.250) |
| correction-trap / answer_orig | 16 | 1.000 (answer_misled 0; 2 answers also mention the trap value, correctly as an exception) |
| still-true / answer_acc | 12 | 0.917 [0.75, 1.00] |
| association / answer_acc | 26 | 0.154 [0.04, 0.31] |
| topic-summary / answer_fact_coverage | 8 | 0.497 [0.38, 0.63] |
| one-shot / answer_acc | 6 | 0.667 [0.33, 1.00] |
| unanswerable / ask_abstain | 15 | 1.000 [1.00, 1.00] |
| answerable / ask_false_abstention | 84 | 0.250 [0.16, 0.35] |

- Modes: 63 generated, 23 abstained by the LLM ("I don't know based on what I've learned"),
  13 abstained by SAGE before the LLM was called. Of the 21 answerable questions that abstained,
  16 are association questions (16 of 26), 2 corrections (c07, c09), 2 one-shot, 1 still-true.
- The 9 answers with the new value only (c01-c04, c08, c10, c14-c16) all had the new passage at
  rank 1 or 2, so the LLM resolves most conflicts it is shown in favour of the newer source even
  without corrections. Of the other new-passage-in-top-5 questions, c07 abstained and c13 said
  it didn't know ("the relevant information was retired"). It answers the stale value wherever
  the new passage isn't retrieved (c05, c06, c11, c12).
- Traps don't mislead the LLM at A0: the original value is always in the answer. x10 and x13
  also mention the trap ("there is an exception this Saturday...", "her return train ... now
  leaves at 16:40"), which is correct.
- Ask latency: p50 1.25 s, p95 2.34 s per `ask` process (model warm after the first question).

## Cost

| | A0 | CORR5 |
|---|---:|---:|
| learn: corpus (33 docs, one call) | 1.4 s | 2.4 s |
| learn: 40 timeline steps (process time, pauses excluded) | 14.9 s | 17.8 s |
| search `-n 5`: CLI `elapsed_ms` p50 / p95 | 109 / 135 ms | 107 / 134 ms |
| search `-n 10`: CLI `elapsed_ms` p50 / p95 | 106 / 137 ms | 111 / 140 ms |
| search wall clock per process p50 (start-up included) | 628 ms | 627 ms |

One run each; the machine was shared.

## Summary

On this split, v0.8's corrections win 2 of the 12 correction questions that A0 doesn't win
(3 of 12 at K = 10, one of them through a wrong supersession), wrongly supersede 2 of
16 trap originals, and demote 3 of 12 unchanged facts from rank 1, with no effect on association,
topic summaries, one-shot recall or abstention. With n = 12 to 16 and paired differences of 2 to
4 questions, none of these is significant (exact McNemar p 0.125 to 0.5). Separately from
corrections, newer editions of a document are hidden by search in both arms (2 of 16), and the
A0 LLM answers abstain on 16 of 26 association questions.
