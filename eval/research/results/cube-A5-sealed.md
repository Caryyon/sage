# Memory Cube A5, the sealed test: corrections detector v2 (CORR5)

The sealed stage of amendment A5 (`docs/research/memory-cube-design.md` §20.5 rule 7), run once on
2026-11-30, branch `research/memory-cube`. It tests the configuration frozen in
`eval/research/results/cube-A5.md` ("Freeze record"): **CORR5 alone** (`--variant a5-corr`), against
A0, on the research test split (`~/sage-eval-sealed/research-test`) and on the v0.7 test split
(`~/sage-eval-sealed/test`). The bridge track stopped on dev, so no bridge arm was run.

Test numbers appear here only as aggregates: no question id, question, span, hit, source or answer
from either sealed split.

**Why this run matters.** A5 is post hoc: detector v2 was written after reading why R3's corrections
failed on the dev pairs, so its dev pass (4–0) showed only that it does what it was built to do on
the data that motivated it. The research test split is a different fictional world, written to the
same plan as dev, and nothing in A5 was chosen with it in view. It is the only test that can confirm
A5. Because both worlds follow one plan, a method shaped on dev can transfer to it more easily than
to real data (`eval/research/README.md`, "Known limitations").

## Decision (§20.5 rule 7, corrections)

| test | result | needed |
|---|---|---|
| correction `win@5`, research test | 6/10 → **9/10**: **3 wins, 0 losses, net +3**; McNemar p = 0.25; delta +0.30 [+0.00, +0.60] | net ≥ +1 |
| lost questions, research test (K = 5) | **0** in every category | 0 |
| lost questions, v0.7 test (`--cube`) | **0** in every category (77 of 77 lists identical to A0's) | 0 |

**The corrections claim is made: CORR5 passes the sealed test.** Under §18.3 corrections graduate.
That makes them eligible for the default-path decision of §15 ("Corrections without `--cube`"). It
does not put them on the default path.

The rule is a pre-registered decision rule, not a significance claim. A 3–0 result has an exact
McNemar p of 0.25, and the bootstrap CI of the delta reaches 0. The comparisons at K = 10 (reported,
not part of the rule) give the same result: 3 wins, 0 losses, 0 lost questions.

Not decided here, and unchanged from `cube-A5.md`: the bridge track stopped on dev (rules 3–4), the
dreaming claim is not shown, and no further amendment follows in this round.

## What was run

- **Freeze before opening.** The freeze record (configuration, `params_hash` `f19d411e95325ef6`,
  binary sha256 `2e4bc476…224a`) was committed in `cube-A5.md` (3fcdad7, 17:24; wording corrected in
  157f3e9, 17:47). This stage's analysis script `eval/research/cube_a5_sealed.py` was committed
  (54b3314, 17:54:52) **before** the sealed directory was first opened at 17:55:08. Its docstring
  fixes how the rule is read:
  - a lost question is §12.2's and §18.8's definition at K = 5, and one lost question in any
    category blocks the claim;
  - false supersessions are §20.3's definitions, reported in aggregate.

  Nothing was changed after the results were seen.
- **Binary.** The registered command, once:
  `CARGO_TARGET_DIR=/tmp/sage-build-a5 cargo build --release --locked --features
  cube,bundled-models --bin sage-cli` (real `HOME`, no other cargo running, load 1.3).
  - The checkout's source tree is the frozen commit's: `git diff 5775796 HEAD` touches only
    `eval/research/cube_a5.py` and `cube-A5.md`.
  - The build was already fresh (0.2 s). Its output has sha256
    `2e4bc476ca71ae05ca2f764a776fe917b8482a3a9fcac065e81fe9a24875224a`, equal to the freeze
    record's.
  - Copied to `/tmp/sage-a5-sealed/bin/sage-cli` and used from there.
- **`params_hash`.** A `--cube --cube-arm corr` search on a copy of each sealed CORR5 store reports
  `f19d411e95325ef6` with detector 2, on both splits. That matches the freeze. The quiet harnesses
  drop each search's `cube` object, so it was read this way.
- **Runs.** Four harness runs, one at a time, every one quiet (the harnesses go quiet automatically
  under `~/sage-eval-sealed`). `uptime` was recorded before and after each run. The 1-minute load
  was 2.9 to 22, from other projects' jobs on the shared machine. No run failed: every learn and
  timeline step exited 0, and there were 0 search errors.
- **Records.** `sage cube review --json` was run after each CORR5 run, in its kept sandbox.
  - Gold chunks for the research test's correction and salience spans come from
    `cube_a5_sealed.py gold`. It searches each span in a copy of the CORR5 store and keeps the
    returned chunks whose text contains the span under the harness's normalisation.
  - On dev this method reproduces R3's gold ids for all 20 correction and salience questions.
  - On the research test every role found exactly one gold chunk.
- **Not run:** answers (no rule uses them), the LLM arm, and any bridge arm.
- **Nothing was written** under `~/sage-eval-sealed`: no file there is newer than the moment it was
  opened. `~/.sage` was not touched.

```sh
# from ~/Code/sage; run.sh NAME rt|v7 ARGS wraps the harness, with uptime before and after:
#   rt: python3 eval/research/run_research_eval.py --split-dir ~/sage-eval-sealed/research-test \
#         --sage-bin /tmp/sage-a5-sealed/bin/sage-cli --no-model-cache \
#         --variant-map eval/research/cube-variants-a5.json --out /tmp/sage-a5-sealed/res/NAME.json ARGS
#   v7: python3 eval/run_eval.py --split-dir ~/sage-eval-sealed/test \
#         --sage-bin /tmp/sage-a5-sealed/bin/sage-cli --no-model-cache --out /tmp/sage-a5-sealed/res/NAME.json ARGS
run.sh rt-A0 rt
run.sh rt-CORR5 rt --variant a5-corr --keep-sandbox
run.sh v7t-A0 v7
run.sh v7t-CORR5 v7 --learn-arg=--cube --learn-arg=--cube-corr --learn-arg=a5 \
    --search-arg=--cube --search-arg=--cube-arm --search-arg=corr --keep-sandbox
in.sh <CORR5 sandbox> sage-cli cube review --json > reviews/<run>.json          # both CORR5 runs
python3 eval/research/cube_a5_sealed.py gold --sandbox <copy of rt-CORR5's sandbox> \
    --bin /tmp/sage-a5-sealed/bin/sage-cli --questions ~/sage-eval-sealed/research-test/questions.jsonl \
    --out /tmp/sage-a5-sealed/gold-rt.json
python3 eval/research/cube_a5_sealed.py report --rt-a0 res/rt-A0.json --rt-corr res/rt-CORR5.json \
    --v7-a0 res/v7t-A0.json --v7-corr res/v7t-CORR5.json --rt-review reviews/rt-CORR5.json \
    --v7-review reviews/v7t-CORR5.json --rt-gold gold-rt.json \
    --rt-questions ~/sage-eval-sealed/research-test/questions.jsonl --out-json /tmp/sage-a5-sealed/report.json
```

## Research test split (91 questions, K = 5)

Paired per question against A0 of the same binary. Each delta and arm value has its harness
percentile bootstrap CI (2,000 resamples, seed 20261130). McNemar tests are exact and two-sided.

| metric | n | A0 | CORR5 [95% CI] | delta [95% CI] | wins | losses | McNemar p |
|---|---|---|---|---|---|---|---|
| **correction `win`** | 10 | 0.600 | **0.900** [0.700, 1.000] | **+0.300** [+0.000, +0.600] | **3** | **0** | 0.250 |
| association `all_hops_hit` | 26 | 0.038 | 0.038 | 0 | 0 | 0 | 1 |
| association `target_hit` / `anchor_hit` | 26 | 0.038 / 0.808 | = | 0 | 0 | 0 | 1 |
| topic-summary key facts found (mean) | 12 | 5.083 | 5.083 | 0 | 0 | 0 | 1 |
| salience `important_first` | 10 | 0.700 | 0.700 | 0 | 0 | 0 | 1 |
| one-shot `hit` (hit@1) | 8 | 1.000 (0.750) | 1.000 (0.750) | 0 | 0 | 0 | 1 |
| direct `hit` (hit@1) | 10 | 1.000 (1.000) | 1.000 (**0.900**) | 0 (hit@1 −0.100 [−0.300, 0.000]) | 0 | 0 (hit@1: 1) | 1 |
| unanswerable `abstain` | 15 | 0.467 | 0.467 | 0 | 0 | 0 | 1 |
| answerable `false_abstention` | 76 | 0.092 | 0.092 | 0 | 0 | 0 | 1 |

At K = 10: correction `win@10` 0.600 → 0.900 (3 wins, 0 losses). Association `all_hops_hit@10` is
0.231 in both arms, and topic-summary has 5.917 facts in both. No other metric changes, and no
question is lost.

- **The 10 corrections, in counts.** All 4 that A0 doesn't win have the stale chunk at rank 1 and the
  new chunk at rank 2.
  - A true `Confirmed` record turns 3 of them into wins.
  - The fourth has no record, `Confirmed` or `Suspect`, between its new and stale chunks, and stays
    stale-first.
  - Of A0's 6 wins, 4 have a true record and 2 have no record between their two chunks; all 6 stay
    wins.
  - So 7 of the 10 corrections have a true record (dev: 7 of 10), and 3 have none (dev: 3).
- **Order only, as registered (I3).** CORR5's lists are reorders of A0's: 18 of 182 lists differ in
  order (5 at K = 5, 13 at K = 10), and 0 differ in their set of hits or in confidence.
  - True records reorder 14 lists (9 questions); false records reorder 4 lists (4 questions).
  - Every outcome change comes from a true record: the 3 correction wins, one topic-summary
    question's key-fact ranks (the number found is unchanged), and **one direct question whose
    hit@1 drops from 1 to 0** (MRR −0.05 over the 10).
  - The hit@1 drop is not a loss under §18.8. It repeats what dev showed with d03: a record
    supersedes a whole chunk, and this chunk also holds a fact that is still true.

## v0.7 test split (77 questions, K = 5, `--cube`)

| category | n | A0 hit@5 | A0 hit@1 | CORR5 |
|---|---|---|---|---|
| lookup | 20 | 1.000 | 0.950 | = |
| heading | 10 | 1.000 | 0.900 | = |
| paraphrase | 10 | 1.000 | 0.500 | = |
| exact-term | 10 | 1.000 | 0.900 | = |
| disambiguation | 8 | 0.875 | 0.750 | = |
| relearn (`relearn_correct`) | 4 | 1.000 (1.000) | 1.000 | = |
| near-miss (abstain) | 10 | 0.000 | – | = |
| out-of-domain (abstain) | 5 | 0.800 | – | = |
| answerable `false_abstention` | 62 | 0.065 | – | = |

"=" means no question changed outcome in any metric: no win, no loss, McNemar p = 1, delta CIs
[0, 0]. All 77 CORR5 lists are identical to A0's. The store holds 0 `Confirmed` records and 1
`Suspect`.

## False supersessions (§20.3; reported in aggregate, they decide nothing on the sealed splits)

| | research test | v0.7 test |
|---|---|---|
| `Confirmed` records (all online, cue in the sentence) | **11: 7 true, 4 false** | **0** |
| `Suspect` records | 4 | 1 |
| salience pairs with a `Confirmed` record (dev's FS1) | **0** of 10 | – |
| salience pairs with a `Suspect` record (reported) | 2 of 10 | – |
| questions whose returned lists (any K) a false record annotates | **15 of 91** | 0 of 77 |
| of these, questions whose lists a false record reorders | 4 | 0 |
| outcome changes caused by a false record | **none** | none |
| cosine of the `Confirmed` records | true 0.809–0.953; false 0.756–0.789 | – |
| `Confirmed` records' value types | true: duration 2, date 2, number 1, weekday 1, money 1; false: duration 2, date 1, name 1 | – |

**Read plainly:** false supersessions are more frequent on the sealed split than on dev.

- Dev had 1 false `Confirmed` record touching 3 of 91 questions. The research test has 4, and they
  annotate 15 of 91 questions.
- That is far over dev's FS2 limit of 4. FS2 was part of CORR5's dev test only, and §20.5 rule 7
  makes false supersessions on the sealed splits report-only. So it does not change the decision,
  but it is the main caveat for any default-path decision.
- All four false records follow the pattern of dev's single false record:
  - each record's new chunk is a correction's new-evidence chunk, and its source pair is a true
    record's;
  - its old chunk is *another* chunk of the stale document, and the matched old sentence doesn't
    hold the stale value.
- Two correcting chunks each supersede two chunks they shouldn't, beside the one they should.
- Their cosines (0.756–0.789) sit just above τ = 0.75, below every true record's (≥ 0.809).
- None of them reorders a list in a way that changes any outcome. Their visible effect is an
  `superseded_by` annotation on still-true chunks in 15 questions' lists, and 4 reordered lists.

## Latency and learning (reported; no rule applies them to corrections)

| | research test A0 | research test CORR5 | v0.7 test A0 | v0.7 test CORR5 |
|---|---|---|---|---|
| `search -n 5` reported p50 / p95 (ms) | 109 / 142 | 111 / 150 | 111 / 173 | 111 / 181 |
| per-process wall p50 (ms) | 631 | 635 | 639 | 642 |
| learning (s): corpus + timeline (research), docs + v2 (v0.7) | 15.7 | 62.4 | 2.5 | 42.2 |
| 1-minute load at start | 2.9 | 12.4 | 12.8 | 16.1 |

## Predictions

| # | prediction | held? |
|---|---|---|
| P42 | sealed, given a dev pass: bridges clear +3 with no lost category with about 35%; corrections clear net ≥ +1 with no lost category with about 70% | **Corrections: held** (net +3, no lost question on either test split). Bridges: not tested (no dev pass) |

Other registered expectations on the sealed split:

- §20.3 said whether τ = 0.75 suits a short note against one sentence of a long document is
  something "only the sealed test can settle". On this split τ admitted 7 true records for 10
  corrections, the same as on dev. It also admitted the 4 false records, all within 0.04 above τ.
- P38's dev ranges are not sealed predictions. For the record, the sealed false `Confirmed` count
  (4) and the questions they touch (15) are above P38's dev ranges (0–2 records, 0–2 questions).

## What stands

- **Corrections (detector v2, CORR5) pass the sealed test, once, with frozen parameters.** On the
  independent research test split, correction `win@5` rises 6/10 → 9/10 (3–0). No question of either
  test split is lost, and the v0.7 test split is untouched.
  - This confirms A5's corrections half as §20 required.
  - It is a pre-registered decision rule: 3–0 is not statistically significant (p = 0.25).
- **The caveat that comes with it.** A `Confirmed` record supersedes whole chunks, and a correcting
  sentence can supersede more than one chunk of the old document.
  - On the sealed split 4 of 11 `Confirmed` records were false. They annotated still-true chunks as
    superseded in 15 of 91 questions' lists.
  - One true record cost a direct question its rank 1, because its chunk also holds an unchanged
    fact.
  - Neither counts as a loss under the registered definitions. Whoever makes the §15 decision
    ("Corrections without `--cube`") should weigh both.
- **Not claimed:** the association bar and the bridge track (stopped on dev), and the dreaming
  claim.

## Files

Per-question data stays outside the repo, in `/tmp/sage-a5-sealed/` (mode 700; git-ignored by
location):

- `res/{rt-A0,rt-CORR5,v7t-A0,v7t-CORR5}.json`: the quiet harness results;
- `reviews/`, `gold-rt.json`, `report.json` (per question), `agg.json` (the aggregates above);
- `uptime.log`, `logs/`, `build.log`, `run.sh`, and `devcheck/` (the dev check of the script).

The two kept CORR5 sandboxes hold copies of the sealed documents. They are mode 700 and can be
deleted once this note is verified: `/tmp/sage-r1-research-c9p_o2uf` (research test) and
`/tmp/sage-v07-eval-fesixfj3` (v0.7 test). The analysis script is `eval/research/cube_a5_sealed.py`
(54b3314).
