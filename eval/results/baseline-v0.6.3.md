# Baseline: SAGE v0.6.3 on the audited eval set

The "before" numbers for v0.7 (see `docs/v0.7-learning-design.md`, `eval/README.md`).
Measured 2026-11-29 on the audited questions (`eval/AUDIT.md`) with the harness as it stands
after the audit. No harness changes were needed for these runs.

- Binary: the installed `~/.sage/bin/sage` (`sage --version` → `sage 0.6.3`, built 2026-07-28,
  tag `v0.6.3` / df379e3). It was run only inside the harness sandbox:
  `/tmp/sage-v07-eval-XXXX` with `HOME` = `SAGE_HOME` = the sandbox, a `.sage -> .` symlink,
  `XDG_*`/`HF_HOME` inside it, and the shared model cache `/tmp/sage-v07-model-cache`
  (MiniLM already cached, no downloads). The store landed in the sandbox
  (`<sandbox>/.sage/hdc_store.bin`), and every sandbox was deleted after its run.
- Retrieval only, k = 5. v0.6 has no `ask --json`, so answer accuracy doesn't apply.
- v0.6 learns with `--fastembed` (candle BERT all-MiniLM-L6-v2) but embeds queries with
  fastembed ONNX all-MiniLM-L6-v2: two different stacks, as the design doc notes.

Commands (from `~/Code/sage`):

```bash
# (1) dev
python3 eval/run_eval.py --split-dir eval/dev --cli v06 --sage-bin ~/.sage/bin/sage
# (2) dev, scaled (20 Gutenberg books as distractors)
python3 eval/run_eval.py --split-dir eval/dev --cli v06 --sage-bin ~/.sage/bin/sage \
    --scaled --distractors ~/.sage/corpus
# (3) test (sealed; quiet mode is automatic, results stay in ~/sage-eval-sealed/results)
python3 eval/run_eval.py --split-dir ~/sage-eval-sealed/test --cli v06 --sage-bin ~/.sage/bin/sage
# (4) test, scaled
python3 eval/run_eval.py --split-dir ~/sage-eval-sealed/test --cli v06 --sage-bin ~/.sage/bin/sage \
    --scaled --distractors ~/.sage/corpus
```

Columns: `hit@1`, `hit@5`, `MRR`: rank of the first returned hit whose text contains a gold
evidence span. `foc@5`: the same, counting only hits of at most 600 words. `len@5`: lenient
(60% of a span as one contiguous run; diagnostic only). `wds/hit`: mean words per returned
hit. `falseAbst`: answerable questions with zero hits. `abstAcc`: unanswerable questions with
zero hits (v0.6 has no confidence, so zero hits is its only abstention signal). `relearn`: v2
evidence in the top 5 and no stale v1 value in the top hit. `errors`: failed searches (never
counted as abstentions).

## Machine load and latency

The first dev runs (10:43 to 10:57) ran while other jobs held the load average at 160 to 320
on 24 cores. Their latencies were p50 275 ms / p95 1804 ms (dev) and p50 297 ms / p95 4023 ms
(dev scaled), with 633 s to learn the books. Both dev runs were repeated at 11:01 to 11:05 at
load average below 10. The retrieval results were identical question by question
(`summary` and every question's first rank and abstention flag match). Only timings
changed. The tables below use the repeated runs. The test runs ran as the load dropped
(about 270 at the start of run 3, about 190 at its end, about 10 by the end of run 4). Their search latencies
(p50 250 ms, p95 about 270 ms) are in line with the repeated dev runs.

| run | learn docs | learn v2 | learn books | store | search p50 | search p95 |
|---|---:|---:|---:|---:|---:|---:|
| (1) dev | 2.6 s | 0.2 s | - | 86,623 B | 230 ms | 250 ms |
| (2) dev scaled | 2.7 s | 0.2 s | 161.5 s | 18,735,318 B | 256 ms | 277 ms |
| (3) test | 2.7 s | 0.2 s | - | 77,520 B | 250 ms | 270 ms |
| (4) test scaled | 2.7 s | 0.2 s | 156.4 s | 18,726,215 B | 250 ms | 265 ms |
| (1) dev, under load | 4.6 s | 0.2 s | - | 86,623 B | 275 ms | 1804 ms |
| (2) dev scaled, under load | 6.8 s | 1.7 s | 632.7 s | 18,735,318 B | 297 ms | 4023 ms |

Latency is wall-clock per `sage search` process, including start-up and model load (v0.6
reports no `elapsed_ms`). There is no no-op re-learn timing for v0.6 (the harness measures
that only for v0.7).

## (1) dev

- version: `sage 0.6.3`, k=5, scaled=False, quiet=False, questions=77, started 2026-11-29T11:01:35-0600, finished 2026-11-29T11:01:56-0600
- learn: docs 16 files in 2.6 s (2 failed), v2 re-learn 0.2 s (0 failed); store {'hdc_store.bin': 86623}
- search latency (wall, incl. process start-up): p50 230 ms, p95 250 ms
- CLI rank mismatches: 0; failed learn commands total: 2

| category | n | hit@1 | hit@5 | MRR | foc@5 | len@5 | wds/hit | falseAbst | abstAcc | relearn | errors |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| ANSWERABLE | 62 | 0.468 | 0.726 | 0.575 | 0.145 | 0.758 | 703 | 0.016 | - | 0.000 | 0 |
| UNANSWERABLE | 15 | - | - | - | - | - | - | - | 0.333 | - | 0 |
| lookup | 20 | 0.400 | 0.800 | 0.575 | 0.150 | 0.800 | 688 | 0.000 | - | - | 0 |
| heading | 10 | 0.600 | 0.800 | 0.683 | 0.000 | 0.800 | 726 | 0.000 | - | - | 0 |
| paraphrase | 10 | 0.800 | 0.800 | 0.800 | 0.400 | 0.800 | 678 | 0.000 | - | - | 0 |
| exact-term | 10 | 0.500 | 0.700 | 0.583 | 0.100 | 0.700 | 740 | 0.000 | - | - | 0 |
| disambiguation | 8 | 0.250 | 0.750 | 0.438 | 0.125 | 0.750 | 751 | 0.125 | - | - | 0 |
| relearn | 4 | 0.000 | 0.000 | 0.000 | 0.000 | 0.500 | 619 | 0.000 | - | 0.000 | 0 |
| near-miss | 10 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| out-of-domain | 5 | - | - | - | - | - | - | - | 1.000 | - | 0 |
| OVERALL | 77 | 0.468 | 0.726 | 0.575 | 0.145 | 0.758 | 703 | 0.016 | 0.333 | 0.000 | 0 |

## (2) dev, scaled (`--scaled --distractors ~/.sage/corpus`, 20 books)

- version: `sage 0.6.3`, k=5, scaled=True, quiet=False, questions=82, started 2026-11-29T11:01:56-0600, finished 2026-11-29T11:05:02-0600
- learn: docs 16 files in 2.7 s (2 failed), v2 re-learn 0.2 s (0 failed), distractors 20 books in 161.5 s (0 failed); store {'hdc_store.bin': 18735318}
- search latency (wall, incl. process start-up): p50 256 ms, p95 277 ms
- CLI rank mismatches: 0; failed learn commands total: 2

| category | n | hit@1 | hit@5 | MRR | foc@5 | len@5 | wds/hit | falseAbst | abstAcc | relearn | errors |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| ANSWERABLE | 67 | 0.358 | 0.567 | 0.440 | 0.104 | 0.597 | 1052 | 0.000 | - | 0.000 | 0 |
| UNANSWERABLE | 15 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| lookup | 20 | 0.350 | 0.650 | 0.483 | 0.150 | 0.650 | 1064 | 0.000 | - | - | 0 |
| heading | 10 | 0.500 | 0.700 | 0.583 | 0.000 | 0.700 | 1044 | 0.000 | - | - | 0 |
| paraphrase | 10 | 0.700 | 0.800 | 0.725 | 0.400 | 0.800 | 1089 | 0.000 | - | - | 0 |
| exact-term | 10 | 0.300 | 0.600 | 0.387 | 0.000 | 0.600 | 918 | 0.000 | - | - | 0 |
| disambiguation | 8 | 0.250 | 0.500 | 0.354 | 0.000 | 0.500 | 1088 | 0.000 | - | - | 0 |
| relearn | 4 | 0.000 | 0.000 | 0.000 | 0.000 | 0.500 | 1056 | 0.000 | - | 0.000 | 0 |
| near-miss | 10 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| out-of-domain | 5 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| book-detail | 5 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 1137 | 0.000 | - | - | 0 |
| OVERALL | 82 | 0.358 | 0.567 | 0.440 | 0.104 | 0.597 | 1052 | 0.000 | 0.000 | 0.000 | 0 |

## (3) test (sealed, aggregates only)

- version: `sage 0.6.3`, k=5, scaled=False, quiet=True, questions=77, started 2026-11-29T10:57:42-0600, finished 2026-11-29T10:58:04-0600
- learn: docs 16 files in 2.7 s (2 failed), v2 re-learn 0.2 s (0 failed); store {'hdc_store.bin': 77520}
- search latency (wall, incl. process start-up): p50 250 ms, p95 270 ms
- CLI rank mismatches: 0; failed learn commands total: 2

| category | n | hit@1 | hit@5 | MRR | foc@5 | len@5 | wds/hit | falseAbst | abstAcc | relearn | errors |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| ANSWERABLE | 62 | 0.516 | 0.677 | 0.587 | 0.258 | 0.694 | 602 | 0.048 | - | 0.000 | 0 |
| UNANSWERABLE | 15 | - | - | - | - | - | - | - | 0.133 | - | 0 |
| lookup | 20 | 0.550 | 0.650 | 0.600 | 0.200 | 0.650 | 593 | 0.000 | - | - | 0 |
| heading | 10 | 0.700 | 0.800 | 0.725 | 0.100 | 0.800 | 606 | 0.100 | - | - | 0 |
| paraphrase | 10 | 0.400 | 0.500 | 0.450 | 0.300 | 0.500 | 612 | 0.200 | - | - | 0 |
| exact-term | 10 | 0.600 | 0.900 | 0.733 | 0.400 | 0.900 | 622 | 0.000 | - | - | 0 |
| disambiguation | 8 | 0.500 | 0.875 | 0.667 | 0.500 | 0.875 | 608 | 0.000 | - | - | 0 |
| relearn | 4 | 0.000 | 0.000 | 0.000 | 0.000 | 0.250 | 576 | 0.000 | - | 0.000 | 0 |
| near-miss | 10 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| out-of-domain | 5 | - | - | - | - | - | - | - | 0.400 | - | 0 |
| OVERALL | 77 | 0.516 | 0.677 | 0.587 | 0.258 | 0.694 | 602 | 0.048 | 0.133 | 0.000 | 0 |

## (4) test, scaled (sealed, aggregates only)

- version: `sage 0.6.3`, k=5, scaled=True, quiet=True, questions=82, started 2026-11-29T10:58:04-0600, finished 2026-11-29T11:01:04-0600
- learn: docs 16 files in 2.7 s (2 failed), v2 re-learn 0.2 s (0 failed), distractors 20 books in 156.4 s (0 failed); store {'hdc_store.bin': 18726215}
- search latency (wall, incl. process start-up): p50 250 ms, p95 265 ms
- CLI rank mismatches: 0; failed learn commands total: 2

| category | n | hit@1 | hit@5 | MRR | foc@5 | len@5 | wds/hit | falseAbst | abstAcc | relearn | errors |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| ANSWERABLE | 67 | 0.433 | 0.522 | 0.471 | 0.194 | 0.537 | 1036 | 0.000 | - | 0.000 | 0 |
| UNANSWERABLE | 15 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| lookup | 20 | 0.500 | 0.600 | 0.550 | 0.200 | 0.600 | 1045 | 0.000 | - | - | 0 |
| heading | 10 | 0.700 | 0.700 | 0.700 | 0.100 | 0.700 | 1015 | 0.000 | - | - | 0 |
| paraphrase | 10 | 0.400 | 0.500 | 0.433 | 0.300 | 0.500 | 1058 | 0.000 | - | - | 0 |
| exact-term | 10 | 0.400 | 0.600 | 0.470 | 0.200 | 0.600 | 1067 | 0.000 | - | - | 0 |
| disambiguation | 8 | 0.500 | 0.625 | 0.562 | 0.375 | 0.625 | 944 | 0.000 | - | - | 0 |
| relearn | 4 | 0.000 | 0.000 | 0.000 | 0.000 | 0.250 | 806 | 0.000 | - | 0.000 | 0 |
| near-miss | 10 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| out-of-domain | 5 | - | - | - | - | - | - | - | 0.000 | - | 0 |
| book-detail | 5 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 1274 | 0.000 | - | - | 0 |
| OVERALL | 82 | 0.433 | 0.522 | 0.471 | 0.194 | 0.537 | 1036 | 0.000 | 0.000 | 0.000 | 0 |

## What the numbers say about v0.6.3

These points hold on both splits. Test is described in aggregate only.

- **PDFs:** both PDFs in each split fail to load ("stream did not contain valid UTF-8").
  That accounts for 2 failed learn commands per run, and their questions can never be hit.
- **Whole-document hits:** v0.6 keeps roughly one entry per document, so a hit averages
  about 600 to 700 words, or about 1,050 with the books loaded. `hit@5` therefore mostly
  measures document retrieval. `foc@5`, which counts only hits of at most 600 words, is
  0.145 on dev and 0.258 on test.
- **Re-learn:** the v2 document is skipped as a near-duplicate of v1 (dev: similarity 0.983
  to the existing entry; on test the same "1 skipped as duplicates" outcome). Every relearn
  question is answered from stale content: `relearn` = 0.000 in all four runs.
- **Abstention:** v0.6 abstains only by returning zero hits. Non-scaled, that happens for
  all 5 out-of-domain questions on dev, 2 of 5 on test, and none of the 20 near-misses. Once
  the 20 books are loaded, some passage always passes the cutoff, so `abstAcc` = 0.000 on
  both splits. Non-scaled false abstentions: dev 1 of 62, test 3 of 62.
- **Scale hurts:** with the books loaded, answerable hit@5 drops from 0.726 to 0.567 on dev
  and from 0.677 to 0.522 on test. Hit@1 drops from 0.468 to 0.358 (dev) and from 0.516 to
  0.433 (test). Book-detail hit@5 is 0.000 on both splits.
- **Determinism:** the dev numbers match the post-audit baseline in `eval/README.md`
  exactly, and the repeated dev runs match the first ones question by question.

## Files

Raw JSON for the dev runs (per-question ranks, flags and hits) is in `eval/results/`:

- `dev-v06-20261129-110156.json`: (1) dev, the run in the tables
- `dev-v06-scaled-20261129-110502.json`: (2) dev scaled, the run in the tables
- `dev-v06-20261129-104410.json`: (1) dev, the same results under machine load
- `dev-v06-scaled-20261129-105741.json`: (2) dev scaled, the same results under machine load
- `dev-v06-20261129-103622.json` and `dev-v06-scaled-20261129-104027.json` are from the
  earlier audit re-run, not from this baseline task

The test results stay sealed in `~/sage-eval-sealed/results/`
(`test-v06-20261129-105804.json` and `test-v06-scaled-20261129-110104.json`, mode 600, quiet
mode, so they hold no question, hit or answer text). Nothing from them is copied here except
the aggregates above.

Note: `eval/.gitignore` ignores `results/`, including this file. Committing it needs
`git add -f` or a gitignore exception.
