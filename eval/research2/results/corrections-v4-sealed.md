# A8 on sealed2: corrections detector v4 (CORR8) passes. Corrections go on by default.

Amendment A8 (`docs/research/memory-cube-design.md` §22), rule 4, run once on 2026-12-01 on the
fresh sealed split `~/sage-eval-sealed/research2-test` (**sealed2**).

- **Order of work:** pre-registered at `ec540a1`; code at `c9e9ec6`; dev pass and freeze at
  `028d6e0`, committed before sealed2 was opened.
- **This note holds aggregates only.** No question, id, span, text, hit or answer of sealed2 is in
  it or anywhere in the repo. The run results stay under `~/sage-eval-sealed` (mode 700).
- **Sealed2 is now spent for corrections.**

**A8 is post hoc.** It was shaped on CORR6's two dev failures. This run is the single test of
whether those two changes, (d) on W⁺ and the qualifier test (q), hold on questions they weren't
shaped on. sealed2 is a different town built from DEV2's plan (`eval/research2/README.md`, "Known
limitations"), so this is evidence about held-out data of the same design, not about real notes.

## Decision (§22.7 rule 4)

| item | CORR8 | bar | |
|---|---|---|---|
| correction-true `win@5`, wins − losses against A0 | **+4** (4 won, 0 lost; 2/16 → 6/16) | ≥ +3 | **holds** |
| false supersessions, trap questions, K = 5 | **0** | ≤ 1 | **holds** |
| false supersessions, trap questions, K = 10 | **0** | ≤ 1 | **holds** |
| lost questions, all 15 metrics of §21.8 at K = 5 and 10 | **0** | 0 | **holds** |

**CORR8 passes.** Under §22.7 rule 5, corrections become **on by default** with detector v4 and
the query-aware application, in the product commit that follows this note. Dev's latency condition
holds: CORR8's dev `search -n 5` p50 was 19 and 37 ms above A0's, within the 50 ms allowed.

The bar is a decision rule, not a significance claim. The `win@5` difference is +4/−0, exact
McNemar p = 0.125, with a bootstrap 95% CI of the mean difference of [+0.06, +0.50]. With 16
correction questions, sealed2 can't show an effect at p < 0.05 unless it is 6–0 or larger.

## What was run

- **Binary:** the frozen one, `/tmp/sage-r5c-eval/bin/sage-cli`, sha256
  `c988e13f7bf85f81b67a676c194e036f385a985282f2991efb09d5d3fd72a203` (checked by the driver before
  the first run), `sage 0.8.0-dev`. Detector v4's `params_hash` is `c66b924fc88f790d`.
- **Commands:** the freeze record's (`results/corrections-v4/scripts/sealed.sh`):
  `eval/research2/run_eval2.py` on sealed2, `--no-model-cache`, `--sandbox-prefix sage-r5c-sealed-`,
  K = 5 and 10, the default 2 s pause, quiet (automatic under `~/sage-eval-sealed`). They ran one at
  a time:

| run | config | reference | start → end (CST) | 1-minute load before |
|---|---|---|---|---|
| A0 | `eval/research/corrections-off.toml` | – | 13:40:08 → 13:43:58 | 16.4 |
| CORR8 | `eval/research2/corrections-v4.toml` | A0 | 13:43:58 → 13:47:46 | 11.8 |
| CORR5 (reported only) | `eval/research/corrections-on.toml` | A0 | 13:47:46 → 13:51:37 | 10.9 |

- **Note dates:** the real date, 2026-12-01, for all three.
- **LLM:** none was used. Another track was using the GPU (about 10 GB, 70–97%); no A8 run used it.
- **Records:** after the runs, the CORR8 and CORR5 sandboxes were listed read-only
  (`sage dream --list --json`) and only counted. Then they were deleted.
- **Analysis:** `eval/research2/corrections_v4_sealed.py` (committed at the freeze), which writes
  aggregates only (`results/corrections-v4/sealed-aggregates.json`).

## Results (counts; sealed2 has 99 questions: 16 correction-true, 16 trap, 12 still-true, 26 association, 8 topic-summary, 6 one-shot, 15 unanswerable)

| metric | A0 | **CORR8** | CORR5 (reported) |
|---|---|---|---|
| correction-true `win@5` (of 16) | 2 | **6** | 7 |
| correction-true `win@10` (of 16) | 2 | **6** | 7 |
| correction-true, stale passage marked (K = 5) | 0 | 5 | 6 |
| trap `orig_above_trap@5` and `@10` (of 16) | 15 | **15** | 12 |
| trap false supersessions, K = 5 / K = 10 | 0 / 0 | **0 / 0** | 4 / 4 |
| still-true `hit@1` (of 12) | 11 | **11** | 7 |
| still-true passages marked (K = 5) | 0 | **0** | 5 |
| `Confirmed` records in the store | – | 7 (8 slots) | 13 (of 35 records) |
| search errors | 0 | 0 | 0 |
| `search -n 5` p50 / p95 (CLI `elapsed_ms`) | 117 / 169 ms | 119 / 153 ms | 117 / 150 ms |

### Paired, against A0

`net` is wins − losses. The p is the exact McNemar p; the CI is the bootstrap 95% CI of the mean
per-question difference (2,000 resamples, seed 20261201).

| metric | **CORR8 − A0** | CORR5 − A0 (reported) |
|---|---|---|
| correction-true `win@5` | **+4/−0** (net +4), p 0.125, +0.250 [+0.06, +0.50] | +5/−0, p 0.0625, +0.312 [+0.12, +0.56] |
| correction-true `win@10` | +4/−0, p 0.125 | +5/−0, p 0.0625 |
| trap `orig_above_trap@5` and `@10` (lost) | **0** | −3, p 0.25 |
| still-true `hit@1` (lost) | **0** | −4, p 0.125, −0.333 [−0.58, −0.08] |
| every other category, K = 5 and 10 (lost) | **0** | 0 |
| total lost (15 metrics) | **0** | 10 |

CORR8 against CORR5:

- `win@5`: 2 wins, 3 losses (net −1, p 1.00);
- traps: +3 (p 0.25);
- still-true `hit@1`: +4 (p 0.125).

**CORR5 would fail the same bar.** Its `win@5` net of +5 holds, but it has false supersessions on
4 trap questions at each K and 10 lost questions.

## Predictions (§22.8): held or didn't hold

| # | prediction | result |
|---|---|---|
| P69 | given a dev pass: `win@5` net ≥ +3 (~45%); ≤ 1 false supersession at each K (~75%); no lost question (~65%); all three ~30% | **all three held**: +4, 0 and 0, 0 lost |
| P70 | CORR5: `win@5` net +1 to +3; false supersessions on 1–3 traps; 1–4 still-true questions losing rank 1 | **partly**: `win@5` +5 (above the range) ✗; 4 false supersessions (above) ✗; 4 still-true lost ✓ |

## What this means

On held-out questions built from the same plan, the two A8 changes did what they were written to
do:

- **No false supersessions** on 16 traps.
- **No still-true fact lost rank 1** on 12.
- **Not one lost question** in any category.
- **Four corrections won** that plain search loses. That is one fewer than CORR5, which pays for its
  wins with 4 false supersessions and 4 demoted still-true facts.

The limits, plainly:

- It is one run, with 16 correction questions. +4/−0 has p = 0.125.
- The bar was set at +3, and CORR8 cleared it by one question.
- sealed2 shares DEV2's plan. The qualifier classes and the left-out words were chosen with DEV2's
  shapes in view, so they may transfer more easily to sealed2 than to real notes.
- **A false record shape is still possible.** On research dev, CORR8 made one false record: two
  people's birthdays, through (d⁺), with the "from <date>" cue that every note's title carries. It
  acted on no question there. Nothing in sealed2's aggregates shows such a record acting: there
  were no false supersessions and no lost questions. But a question asking *when* about that kind
  of pair would be moved.

**Decision, per §22.7 rule 5:** corrections go on by default with CORR8 (detector v4, query-aware
application). That is the product commit after this note. The eval configurations keep their
meaning, and the frozen check on the dev splits must still reproduce A0 and CORR5. sealed2 is spent
for corrections, and nothing is retuned.
