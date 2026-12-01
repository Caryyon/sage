# A6 on dev: corrections detector v3 (CORR6). The dev bar fails.

Amendment A6 (`docs/research/memory-cube-design.md` §21, pre-registered at `020f7be`; code and
readings note §21.13 at `7f34673`), evaluated on the dev splits only, 2026-12-01, branch
`research/corrections-v3`. This is the note §21.12 item 3 asks for. Nothing under
`~/sage-eval-sealed` was opened: not the spent splits, and not `research2-test`. No file in
`~/.sage` was opened except the 20 `corpus/*.txt` books, which were copied into the bulk-learning
sandboxes.

**A6 is post hoc, and dev can't confirm it.** A6 was written after reading CORR5's failures on
these same dev splits (§21, §21.9). A dev pass would only have shown that the rules do what they
were written to do. Dev didn't pass, and that result is final for this round.

## Decision (§21.10, in its order)

| rule | result | decision |
|---|---|---|
| 1. Integrity | clean the first time on every check (table below). One reading was needed: research dev and v0.7 dev ran with the note date of their frozen references (2026-11-30). | no bug; nothing repeated |
| 2(i) correction-true `win@5` ≥ CORR5's | DEV2: CORR6 **8/16** vs CORR5 7/16 (holds). Research dev: CORR6 **8/10** vs CORR5 **9/10** (**fails by 1**: rd-c03, which CORR6 has no record for). | **fails** |
| 2(ii) DEV2 traps: at most 1 false supersession at K = 5 and at K = 10 | 1 at K = 5 (x01), 1 at K = 10 (x01) | holds |
| 2(iii) DEV2 still-true `hit@1` ≥ A0's (11/12) | 11/12; retention 11/11; 0 still-true passages marked | holds |
| 2(iv) no lost question in any category of DEV2, research dev or v0.7 dev | DEV2: **x01** `orig_above_trap` 1 → 0 at K = 5 and at K = 10 (the trap passage moves above the original). Research dev: none. v0.7 dev: none (77 of 77 lists equal A0's). | **fails** (1 question, at both K) |
| 2(v) bulk learning, 20 books: CORR6 ≤ 1.30× v0.7 | CORR6 / v0.7 = (486.0 + 484.0) / (808.7 + 905.2) = **0.57** | holds |
| 3–4. Freeze, then sealed2 once | not reached | **not run**: no freeze record, sealed2 not opened |
| 5. Default on | not reached | **corrections stay opt-in**, as v0.8 ships them |

**CORR6 fails the dev bar on items (i) and (iv)**; (ii), (iii) and (v) hold. Under §21.10 rule 2, CORR6
stops here:

- corrections stay experimental and opt-in, as v0.8 ships them (CORR5, `[memory] corrections = true`);
- nothing is retuned;
- no amendment that changes the mechanism follows in this round;
- `~/sage-eval-sealed/research2-test` stays unopened, and the A6 track doesn't spend it.

The failures, per question:

- **(i), research dev rd-c03** ("How long do Pemberton Cells take to deliver?"). CORR5 wins it (new
  1, stale 2); CORR6 makes no record, so the stale contract stays at rank 1 (2/1, as in A0). The
  registered prediction named rd-c03 as the main risk, through Q2. It failed earlier than that: test
  (d) rejects the pair, so there is no record at all (see "Why the expected records are missing").
- **(iv), DEV2 x01** ("Which port does the production Lanternbook API listen on?"). Two `Confirmed`
  records chain:
  - the staging note "Lanternbook staging: the staging API now listens on port 9443." is recorded as
    updating "The production API listens on port 8443 behind the load balancer." (cosine 0.819);
  - the admin-dashboard note "Lanternbook: port 9090 is retired for the admin dashboard; it is
    served on port 9191 from today." is recorded as updating the staging note (0.779).

  Both slots are targeted (A(q) = port). The list goes from A0's production 1, staging 2, dashboard 3
  to dashboard 1, staging 2, production 3. The production passage carries `superseded_by` and is
  below the trap, so this is both a false supersession and a lost question, at K = 5 and at K = 10.
  CORR5 also loses x01 (production at 2, below the staging note). CORR6 puts a third, unrelated
  passage first.

The rules are decision rules, not significance claims. None of the paired differences below
reaches p < 0.05 on a 0/1 headline metric: the largest, CORR6 vs A0 `win@5` 3–0, has p = 0.25.

## What was run

- **Code.** The binary was built from `7f34673` (HEAD when built; clean tree):
  `CARGO_TARGET_DIR=/tmp/sage-build-r4c cargo build --release --locked --features bundled-models --bin sage-cli`.
  This used the real `HOME` and rustc 1.99.0, one cargo command at a time.
  - Result: `sage 0.8.0-dev`, 230,947,896 bytes, sha256
    `dbb6ab358f0a22eaa8c99d02048bfd69205b73fbabdd23389ad1cf31ab1b04a7`.
  - It was copied to `/tmp/sage-r4c-eval/bin/sage-cli`, and every A6-binary run used that copy.
  - `params_hash`: detector v3 `087aed84bd9cfaed` in every CORR6 and CORR6s `cube.index.bin` and
    dream; detector v2 `f19d411e95325ef6` in CORR5's.
- **v0.7 reference binary.** No copy with the registered sha256 was found. A filesystem search for
  large `sage` binaries listed one path under `~/.sage/bin`, which was not opened or hashed. So it
  was built from `git archive cda022b` under `/tmp/sage-r4c-v07src`, with
  the same command and `CARGO_TARGET_DIR`. `models/` was copied in from the worktree's untracked
  `models/`, which `bundled-models` needs.
  - Result: `sage 0.7.0-dev`, 229,641,424 bytes, sha256
    **`b304006da2997bbee3be49cc7b14f776013735527a67aa866b8fab05b51a0ff8`**, the registered value.
  - Copied to `/tmp/sage-r4c-eval/bin/sage-cli-v07`.
- **Hermetic suite (rule 1(f)).** `CARGO_TARGET_DIR=/tmp/sage-build-r4c SAGE_HOME=<an empty /tmp dir> scripts/check-hermetic.sh`
  at `7f34673`: **841 passed, 0 failed**, 18 ignored (16 need the network, 2 are release-mode perf tests).
  - It ran in a network namespace with only loopback up, and wrote nothing under the temporary HOME.
  - `SAGE_HOME` pointed the script's "data dir unchanged" check at an empty directory, so it didn't
    walk `~/.sage`.
  - The suite includes the v3 tests of §21.12 (`corrections::tests_v3`, `corrections::target`,
    `app::corrections::tests::detector_v3_*`) and `the_params_hashes_are_pinned`.
- **Harnesses.** All three at `7f34673`, run one at a time, with `uptime` (and `nvidia-smi`)
  recorded before and after each run (`/tmp/sage-r4c-eval/run.sh`), and `--no-model-cache` (the
  models are bundled).
  - DEV2: `eval/research2/run_eval2.py` (K = 5 and 10, 2 s pause unless stated),
    `--sandbox-prefix sage-r4c-eval2-`.
  - Research dev: `eval/research/run_research_eval.py`, in its own sandboxes
    (`/tmp/sage-r1-research-*`).
  - v0.7 dev: `eval/run_eval.py`, in its own sandboxes (`/tmp/sage-v07-eval-*`).
- **Machine.** Intel i7-13700KF (24 threads), shared: 1-minute load 12 to 25 during the harness runs
  and 33 to 51 during most of the bulk runs.
  Another track's DEV2 runs, some with qwen on the GPU, ran alongside throughout. No LLM was used
  here (the optional answer run of §21.8 was not made).
- **Configurations**, unchanged from the registration:
  - A0: `eval/research/corrections-off.toml`;
  - CORR5: `eval/research/corrections-on.toml`;
  - CORR6: `eval/research2/corrections-v3.toml` (`corrections_detector = "v3"`; query-aware
    application by default);
  - CORR6s: `eval/research2/corrections-v3-static.toml`.

### A reading needed for rule 1(a)–(b): the note date

`sage remember` titles a note "Note from <local date>", and the title is part of what is embedded
(README of `eval/research2`, "Notes carry the run date"). The frozen research-dev and v0.7-dev
references were run on 2026-11-30, and A6 ran on 2026-12-01.

Run with the real date (`rd-A0-today.json`), A0 differed from `cube-A5-rd-A0-pin.json` in **74 of
182** lists. Every difference is a note's score, or the order or confidence that follows from it.
All non-note hits have the same scores.

So all research dev and v0.7 dev arms were run with `TZ='XXX+20'` (UTC−20), which makes the local
date 2026-11-30, as in the references. With that date:

- A0 and CORR5 reproduce the frozen lists exactly: 182/182 and 77/77, every hit field;
- every A6 arm of a split shares the same date, so the paired comparisons are unaffected.

The DEV2 arms ran with the real date, 2026-12-01, which is also the date of the v0.8 baselines they
reproduce. The logs of the TZ runs show times in that zone. No parameter, rule or arm changed.

### Commands

`run.sh NAME HARNESS ARGS` adds `--split-dir`, `--sage-bin /tmp/sage-r4c-eval/bin/sage-cli`,
`--no-model-cache` and `--out /tmp/sage-r4c-eval/res/NAME.json` (and for DEV2,
`--sandbox-prefix sage-r4c-eval2-`). The runs, in this order:

```sh
# (hermetic suite, then the v0.7 build, as above)
run.sh rd-A0-today rd --config eval/research/corrections-off.toml   # first, with the real date (then renamed)
# research dev and v0.7 dev, with the frozen references' note date
TZ='XXX+20' run.sh rd-A0     rd --config eval/research/corrections-off.toml
TZ='XXX+20' run.sh rd-CORR5  rd --config eval/research/corrections-on.toml --keep-sandbox
TZ='XXX+20' run.sh rd-CORR6  rd --config eval/research2/corrections-v3.toml --keep-sandbox
TZ='XXX+20' run.sh rd-CORR6s rd --config eval/research2/corrections-v3-static.toml --keep-sandbox
TZ='XXX+20' run.sh v7-A0     v7 --config eval/research/corrections-off.toml
TZ='XXX+20' run.sh v7-CORR5  v7 --config eval/research/corrections-on.toml
TZ='XXX+20' run.sh v7-CORR6  v7 --config eval/research2/corrections-v3.toml --keep-sandbox
# DEV2 (real date); A0 r1 is the reference of every other arm; latency pairs A0→CORR6, CORR6→A0
R=/tmp/sage-r4c-eval/res/dev2-A0-r1.json
run.sh dev2-A0-r1    dev2 --config eval/research/corrections-off.toml
run.sh dev2-CORR6-r1 dev2 --config eval/research2/corrections-v3.toml        --reference $R --keep-sandbox
run.sh dev2-CORR5    dev2 --config eval/research/corrections-on.toml         --reference $R --keep-sandbox
run.sh dev2-CORR6s   dev2 --config eval/research2/corrections-v3-static.toml --reference $R --keep-sandbox
run.sh dev2-CORR6-r2 dev2 --config eval/research2/corrections-v3.toml        --reference $R --keep-sandbox
run.sh dev2-A0-r2    dev2 --config eval/research/corrections-off.toml
run.sh dev2-CORR6-p0 dev2 --config eval/research2/corrections-v3.toml        --reference $R --pause 0 --keep-sandbox
# after every CORR6/CORR6s run (and CORR5 on DEV2): the read-only listing, store sha256 before = after
list.sh <kept sandbox> lists/<run>.json        # sage dream --list --json
# rule 1(e): dreams from one CORR6 store (DEV2 CORR6 r1, research dev CORR6)
det.sh <sandbox> dev2;  det.sh <sandbox> rd
# rule 2(v): bulk learning, in this order
bulk.py --name v07-1 --bin sage-cli-v07; bulk.py --name CORR6-1 --config corrections-v3.toml
bulk.py --name CORR6-2 --config corrections-v3.toml; bulk.py --name v07-2 --bin sage-cli-v07
bulk.py --name A0 --config corrections-off.toml; bulk.py --name CORR5 --config corrections-on.toml
# analysis (reads result files only)
python3 eval/research2/corrections_v3_dev.py --res /tmp/sage-r4c-eval/res --out report.json
python3 eval/research2/compare.py --a dev2-A0-r1.json --b dev2-CORR6-r1.json     # and CORR5, CORR6s; CORR6 vs CORR5
```

- `det.sh` copies `knowledge.bin`, `cube.index.bin` and `config.toml` of a kept CORR6 store into two
  fresh sandboxes A and B. It runs `sage dream --json` twice in A and once in B under `unshare -rn`
  (no network), and hashes every file and every `cube.bin` section after each dream.
- `bulk.py` runs a fresh sandbox (`HOME = SAGE_HOME`, `.sage -> .`): research dev's 25 documents in
  one `learn`, its 38 timeline steps (with `--important` where the timeline says so), then the 20
  books copied from `~/.sage/corpus/*.txt` in one `learn --json`. The books learn is timed as that
  process's wall clock. The scripts are in `results/corrections-v3/scripts/`.

## Rule 1: integrity

| check | result |
|---|---|
| (a) A0 vs `baseline-v0.8/dev-A0.json` | 0 of 198 lists differ (A0 r1, and A0 r2), every hit field |
| (a) A0 vs `frozen/cube-A5-rd-A0-pin.json` | 0 of 182 differ (note date pinned; 74 of 182 with the real date, all note scores) |
| (a) A0 vs `frozen/cube-A5-v7-A0.json` | 0 of 77 differ |
| (b) CORR5 vs `baseline-v0.8/dev-CORR5.json`, `frozen/cube-A5-rd-CORR5-pin.json`, `frozen/cube-A5-v7-CORR5.json` | 0 of 198, 0 of 182, 0 of 77 differ |
| (c) I3: every CORR6 and CORR6s list holds A0's hits (as a multiset, every field) with A0's confidence and abstention | 0 violations in 198 × 3 DEV2 CORR6 lists, 198 CORR6s, 182 + 182 research dev, 77 v0.7 dev |
| (c) I4: a list with confidence `none` is A0's list exactly, with no mark | 0 violations, every run |
| (d) CORR6 r1 vs r2 vs `--pause 0` (DEV2), lists | 0 of 198 differ, each pair |
| (d) records (listing, `learned_at` and sandbox paths aside) | identical in r1, r2 and `--pause 0`; CORR6s has the same records as CORR6 on DEV2 and on research dev |
| (e) two dreams from one CORR6 store (A twice, B once with no network) | DEV2 store: every `cube.bin` section (`CONT` 325 bytes, `SEEN`, `CDET`, `SVEC`) byte-identical across the three dreams; research dev store likewise (`CONT` empty). The file headers differ only in the dream count and the time fields. A's second dream reports `new_since_last` 0 and changes no section. Records in the three digests are identical. |
| (e) `knowledge.bin` and `cube.index.bin` across dreams | unchanged (sha256 before and after every dream, both stores) |
| (f) hermetic suite | 841 passed, 0 failed |

P43 held: rule 1 was clean the first time, given the note-date reading.

The DEV2 dream adds three `Suspect` records (D9): 43 → 116 version, 72 → 119 number and 94 → 133
money. These are a newer status page, minutes and an edition, none with a cue. `Suspect` records
never act.

## DEV2 (`eval/research2/dev`, 99 questions)

`@1` is rank 1 of `search -n 5`. The 95% CIs are the harness's percentile bootstrap (2,000
resamples, seed 20261201). Paired deltas are B − A per question: +improved/−worsened, with the
exact McNemar p.

| metric | n | A0 | CORR5 | **CORR6** | CORR6s (diagnostic) |
|---|---:|---|---|---|---|
| correction-true / win@5 | 16 | 0.312 [0.12, 0.56] (5) | 0.438 [0.19, 0.69] (7) | **0.500 [0.25, 0.75] (8)** | 0.500 (8) |
| correction-true / win@10 | 16 | 0.312 (5) | 0.500 (8) | 0.500 (8) | 0.562 (9) |
| correction-true / hit@1 | 16 | 0.312 | 0.438 | 0.500 | 0.500 |
| correction-true / stale passage marked (K = 5) | 16 | 0 | 4 | 6 | 7 |
| ... mark names the stale sentence | 16 | 0 | 2 | 6 | 6 |
| **correction-trap / false_supersession@5** | 16 | 0 | 2 (x01, x14) | **1 (x01)** | 1 (x01) |
| **correction-trap / false_supersession@10** | 16 | 0 | 2 (x01, x14) | **1 (x01)** | 1 (x01) |
| correction-trap / orig_above_trap@5, @10 | 16 | 0.938 (15) | 0.812 (13) | 0.875 (14) | 0.875 (14) |
| **still-true / hit@1** | 12 | 0.917 [0.75, 1.00] (11) | 0.667 (8) | **0.917 (11)** | 0.583 (7) |
| still-true / hit@1 retention vs A0 | 11 | (1) | 0.727 (8) | 1.000 (11) | 0.636 (7) |
| still-true / passage marked (K = 5) | 12 | 0 | 4 | 0 | 6 |
| association / all_hops@5, @10 | 26 | 0.269, 0.538 | same | same | same |
| topic-summary / fact_coverage@5, @10 | 8 | 0.708, 0.881 | same | same | same |
| one-shot / hit@5, @10 | 6 | 1.000, 1.000 | same | same | same |
| unanswerable / abstain (n = 5, 10) | 15 | 0.400, 0.400 | same | same | same |
| answerable / false_abstention (n = 5, 10) | 84 | 0.083, 0.083 | same | same | same |

**Paired, against A0** (the arms' A0 is `dev2-A0-r1`):

| metric | CORR5 − A0 | **CORR6 − A0** | CORR6s − A0 |
|---|---|---|---|
| correction-true win@5 | +2/−0 (c01, c02), p 0.50, +0.125 [0.00, 0.31] | **+3/−0 (c01, c13, c15), p 0.25, +0.188 [0.00, 0.38]** | +3/−0 (c01, c13, c15), p 0.25 |
| correction-true win@10 | +3/−0 (c01, c02, c11), p 0.25 | +3/−0 (c01, c13, c15), p 0.25, +0.188 [0.00, 0.38] | +4/−0 (+c11), p 0.125 |
| trap orig_above_trap@5 and @10 (lost) | −2 (x01, x14), p 0.50 | **−1 (x01)**, p 1.00, −0.062 [−0.19, 0.00] | −1 (x01) |
| trap false_supersession@5 and @10 | +2 (x01, x14) | +1 (x01), +0.062 [0.00, 0.19] | +1 (x01) |
| still-true hit@1 (lost) | −3 (s02, s08, s09), p 0.25 | **0** | −4 (s08, s09, s10, s12), p 0.125, −0.333 [−0.58, −0.08] |
| every other category, at K = 5 and 10 | 0 | 0 | 0 |

**CORR6 against CORR5:**

- correction-true `win@5`: +2/−1 (wins c13, c15; loses c02), p 1.00, +0.062 [−0.12, +0.25];
- `win@10`: +2/−2 (also loses c11), p 1.00;
- traps: x14 is no longer lost;
- still-true `hit@1`: +3/−0 (s02, s08, s09), p 0.25, +0.250 [0.00, 0.50].

The lost-question test of item (iv) uses §21.8's definitions, at K = 5 and K = 10, for every
category. For CORR6 it finds **only x01** (`orig_above_trap`, at both K). The three repeats of CORR6
(r1, r2, `--pause 0`) give the same lists, so the same numbers.

### correction-true, per question

Each cell gives the new and stale ranks in `search -n 5` ("-" = not returned). Bold = a `win@5`.
"m" = the stale hit carries `superseded_by`; "m*" = the mark also names the stale sentence.
"(win@10)" = a win at K = 10 only.

| id | value | wording | A0 | CORR5 | **CORR6** | CORR6s | CORR6 record, and why (§21.9's hand reading in brackets) |
|---|---|---|---|---|---|---|---|
| c01 | port | cue | 2/1 | **1/2** m* | **1/2** m* | **1/2** m* | true, "moved to", shared {port} [win: held] |
| c02 | time | cue | 2/1 | **1/2** m | 2/1 | 2/1 | **none**: (b) fails [win, right sentence: didn't hold] |
| c03 | person | cue | **1/2** | **1/2** | **1/2** | **1/2** | none: (f) fails [record expected: didn't hold; A0 win anyway] |
| c04 | version | no cue | 2/1 | 2/1 | 2/1 | 2/1 | none online; D9 `Suspect` 43 → 116 [no record: held] |
| c05 | price in list | edition | -/1 | -/1 | -/1 m* | -/1 m* | true: "from <date>" in the 2027 list's title; the new passage isn't returned [no win: held; the record wasn't expected] |
| c06 | price in list | cue | -/1 | -/1 | -/1 | -/1 | none: (a)–(i) pass, (j) cosine 0.730 < 0.75 [record expected: didn't hold] |
| c07 | weekday | cue | **1/2** | **1/2** | **1/2** m* | **1/2** m* | true, "moved" [held] |
| c08 | date | implied | **1/-** | **1/-** | **1/-** | **1/-** | none [held] |
| c09 | place | cue | -/5 | -/5 | -/5 | -/5 | none [held] |
| c10 | count | cue | **1/2** | **1/2** m* | **1/2** m* | **1/2** m* | true, "now" [held] |
| c11 | duration | cue | -/1 | -/2 (win@10) m | -/1 | -/1 (win@10) m | a *time* slot (06:51 → 06:56, "Correction:"); "How long" asks for a duration, so Q1 leaves it untargeted. The duration pair passes (a)–(i) but (j) is 0.689 [duration record, K = 10 win possible: didn't hold] |
| c12 | price | edition | -/1 | -/1 | -/1 | -/1 | none [held] |
| c13 | port | retired | 2/1 | 2/1 | **1/2** m* | **1/2** m* | true, explicit "9090 is retired", shared {admin, dashboard, port, serv} [win: held] |
| c14 | time | cue | 2/1 | 2/1 | 2/1 | 2/1 | none: (b) fails, and (j) would (0.740) [likely missed: held] |
| c15 | price | cue | 2/1 | 2/1 | **1/2** m* | **1/2** m* | true, "gone up" [win: held] |
| c16 | date | cue | **1/2** | **1/2** | **1/2** | **1/2** | none: (a) fails [no record: held, though §21.9 expected (d)] |

### correction-trap, per question (every false supersession)

Each cell gives the original and trap ranks at K = 5, with K = 10 in brackets where shown (where it
isn't, it equals K = 5). "m" = the original carries `superseded_by`. **FS** = a false supersession (a mark on the original, or a rank flip against A0).

| id | trap type | A0 | CORR5 | **CORR6** | CORR6s |
|---|---|---|---|---|---|
| **x01** | staging vs production | 1/2 (1/2) | 2/1 m **FS@5, FS@10** | **3/2 m FS@5, FS@10** (the dashboard note at 1) | 3/2 m FS@5, FS@10 |
| x02 | conditional day | 1/3 (1/3) | 1/3 (1/4) | 1/3 (1/3) | 1/3 (1/3) |
| x03 | another room | 1/2 | 1/2 | 1/2 | 1/2 |
| x04 | another crew | 1/- | 1/- | 1/- | 1/- |
| x05 | rule vs duration | 1/3 | 1/3 | 1/3 | 1/3 |
| x06 | conditional day | 2/1 | 2/1 | 2/1 | 2/1 |
| x07 | historical price | 1/2 | 1/2 | 1/2 | 1/2 |
| x08 | plan | 1/4 | 1/4 | 1/4 | 1/4 |
| x09 | another event | 1/3 | 1/3 | 1/3 | 1/3 |
| x10 | this Saturday only | 1/2 | 1/2 | 1/2 | 1/2 |
| x11 | rejected proposal | 1/5 | 1/5 | 1/5 | 1/5 |
| x12 | another product | 1/3 | 1/3 | 1/3 | 1/3 |
| x13 | return vs outward | 1/2 | 1/2 | 1/2 | 1/2 |
| x14 | cut-off vs start | 1/3 | 2/1 m **FS@5, FS@10** | 1/3 | 1/3 |
| x15 | another event | 1/- | 1/- | 1/- | 1/- |
| x16 | another route | 1/5 | 1/2 | 1/5 | 1/5 |

The only CORR6 false supersession is x01. A0, CORR5, CORR6 and CORR6s rank x06's trap (Flourish's
new Sunday hours) above the original alike. That is plain retrieval, and it isn't counted (no flip
against A0, no mark).

The x01 record passes every test of §21.2, including (g), which §21.9 expected to stop it:

- the shared window is {listen, port};
- the word before "listens" is "now" in s (a cue span) and "API" in t, and before "port" it is "on"
  on both sides;
- so "staging" and "production", which modify "API", are never compared.

The second record (staging note → dashboard note, 9443 → 9191) shares only {port}. It passes (f)
because "Lanternbook" anchors both notes, and (b) because each sentence holds one port.

### still-true, per question

The rank of the fact's passage in `search -n 5`. "m" = marked.

| id | corrected by | A0 | CORR5 | **CORR6** | CORR6s |
|---|---|---|---|---|---|
| s01 | c01 | 1 | 1 m | 1 | 1 m |
| s02 | c02 | 1 | **2** m | 1 | 1 |
| s03 | c03 | 1 | 1 | 1 | 1 |
| s04 | c04 | 1 | 1 | 1 | 1 |
| s05 | c06 | 1 | 1 | 1 | 1 |
| s06 | c07 | 2 | 2 | 2 | 2 m |
| s07 | c09 | 1 | 1 | 1 | 1 |
| s08 | c10 | 1 | **2** m | 1 | **2** m |
| s09 | c11 | 1 | **2** m | 1 | **2** m |
| s10 | c15 | 1 | 1 | 1 | **2** m |
| s11 | c16 | 1 | 1 | 1 | 1 |
| s12 | c13 | 1 | 1 | 1 | **2** m |

The query-aware application removed every still-true mark of the static one (6 → 0 at K = 5) and
kept every correction-true win at K = 5. CORR6s, with the same records, loses s08, s09, s10 and s12.
At K = 10 the query-aware application gives up one win the static one has: c11. There the untargeted
time slot (06:51 → 06:56), applied statically, lifts the correction file above the stale review.

Other lists CORR6 changes on DEV2 (no metric moves):

- u01 (unanswerable, "Which port does the Lanternbook staging database use?") is reordered by the
  same two false records, dashboard note first; abstention is unchanged.
- u03 carries a mark (the 2026 price list, superseded by the 2027 list).
- At K = 10 only, o03, s11 and s12 carry a mark on a passage other than their gold one.

## Records

### DEV2 (CORR6 r1; r2, `--pause 0` and CORR6s identical)

There are 9 `Confirmed` records, one slot each, all online, with 55 statement vectors (`SVEC`). Two
records are false and seven true; six of the true ones name the right sentence.

| old → new chunk | type | old → new value | cue (position) | cos | shared | class |
|---|---|---|---|---|---|---|
| 34 household notes → 102 note (c07) | weekday | wednesday → thursday | moved (sentence) | 0.776 | lesson, piano | true, right sentence |
| 36 API guide → 104 note (x01's trap) | port | 8443 → 9443 | now (sentence) | 0.819 | listen, port | **false** |
| 30 price list 2026 → 109 price list 2027 (c05) | money | £4.20 → £4.60 | from <date> (title) | 0.977 | loaf, sourdough | true, right sentence |
| 42 architecture → 115 note (c01) | port | 6380 → 6390 | moved to (sentence) | 0.849 | port | true, right sentence |
| 47 ops runbook → 120 note (c13) | port | 9090 → 9191 | retired (sentence, explicit old value) | 0.844 | admin, dashboard, port, serv | true, right sentence |
| 104 note (staging) → 120 note (dashboard) | port | 9443 → 9191 | retired (sentence) | 0.779 | port | **false** |
| 57 incident review → 123 correction (c11) | time | 06:51 → 06:56 | correction (sentence) | 0.794 | back, normal, traffic | true (both chunks gold), **not the stale sentence** ("- 06:51 Traffic back to normal.") |
| 23 choir welcome → 130 note (c10) | number | 38 → 44 | now (sentence) | 0.772 | choir | true, right sentence |
| 14 bins and recycling → 139 garden waste 2027 (c15) | money | £45 → £52 | gone up (sentence) | 0.955 | garden, permit, waste | true, right sentence |

c10's old sentence also holds s08's still-true fact ("subs are £60 a term"). Q1 leaves it untargeted
for s08 ("How much …": money, against a number slot), so s08 keeps rank 1. That is the case the
query-aware application was built for.

### Research dev (CORR6; CORR6s identical)

There are 5 `Confirmed` records, all true and naming the right sentence, and 0 false. FS1 holds (no
salience pair has a record), and so does FS2 (no false record touches any question).

| old → new | type | values | cue | cos | shared | question |
|---|---|---|---|---|---|---|
| 102 → 143 | port | 7443 → 7643 | no longer (sentence) | 0.864 | port | rd-c01 |
| 47 → 158 | date | 3 March 2027 → 14 April 2027 | will now | 0.912 | start | rd-c05 |
| 72 → 165 | weekday | tuesday → thursday | has changed | 0.800 | bin, collection | rd-c07 |
| 87 → 166 | duration | 15 → 5 minutes | now | 0.890 | dashboard, every, refresh | rd-c08 |
| 37 → 174 | money | £1,450 → £1,320 | revised | 0.903 | bracket, includ, mount, per, unit | rd-c10 |

CORR5's records for rd-c02 (offsite dates) and **rd-c03** (Pemberton lead time) are missing, and so
is its false 106 → 143 (the "4.x" / "CN-41" pair). The `WSEQ` section shows the 25 documents as one
write ([0, 140)) and each of the 38 steps as its own.

### v0.7 dev

There are **0** records of any kind, and all 77 CORR6 lists equal A0's. P50 held.

### Why the expected records are missing (diagnostic, post hoc)

These pairs were run through `v3::testing::pair_by_text` and the bundled embedder. This used an
`#[ignore]`d test appended to a scratch copy of `7f34673` (`/tmp/sage-r4c-diagsrc`), on copies of
the stores. The snippet and the pair lists are kept in `results/corrections-v3/scripts/` as text; they
are not part of this branch's build. The cosines it prints for the recorded pairs equal the
records' (x01 0.8186, c11 0.7937), which checks that it computes what the check does.

It explains outcomes and changes nothing: no rule or parameter was looked at with a view to changing
it.

| pair | first test that fails | cos (passages of (j)) |
|---|---|---|
| research dev **rd-c03**: "Pemberton Cells' lead time on lithium cells is now 11 weeks." vs "Standard lead time: 7 weeks." | **(d)**: no shared attribute word in W(11 weeks) and W(7 weeks) | 0.828 |
| research dev rd-c02: "… the winter offsite is now 16 to 18 February 2027." vs "… at Glenrannoch Lodge from 9 to 11 February." | (d) | 0.880 |
| DEV2 c02: "… nightly backups of Lanternbook begin at 02:15 instead …" vs "Nightly backups start at 01:30 and are copied to the Ardley data centre." | (b) | 0.860 |
| DEV2 c02 against the 04:00 sentence (CORR5's record) | (d) | 0.824 |
| DEV2 c03 (Delphine Achebe vs Rufus Penhallow) | (f) | 0.806 |
| DEV2 c06 (£105 vs £90, aligned by {junior, membership, year}) | passes (a)–(i) with "is now"; **(j)** | 0.730 |
| DEV2 c11, the duration (52 vs 47 minutes) | passes (a)–(i) with "Correction" in the title; **(j)** | 0.689 |
| DEV2 c14 (10:05 vs 09:40) | (b) | 0.740 |
| DEV2 c16 (18 March vs 11 March) | (a) | 0.932 |
| DEV2 x01, and staging → dashboard | pass every test | 0.819, 0.779 |

Which values and window words decided each (b) and (d) wasn't printed. For rd-c03 one explanation
fits §21.13 reading 3 (windows are partitioned among the pair's value tokens, name values included):
"lead time" is nearer to the name value "Pemberton Cells" than to "11 weeks", so it falls in the
name's window. It is not established.

For c02 and c14, a name on each side ("Lanternbook" against "Ardley", "Pellucid" against "Loft",
say) would be a second aligned pair under (b)'s one-each rule. That is not established either.

## Research dev (`eval/research/dev`, 91 questions; note date 2026-11-30)

Correction `win@5`: A0 5/10, CORR5 **9/10**, CORR6 **8/10**, CORR6s 8/10.

| id | A0 | CORR5 | CORR6 | CORR6s |
|---|---|---|---|---|
| rd-c01 | 2/1 | **1/2** | **1/2** | **1/2** |
| rd-c02 | **1/4** | **1/4** | **1/4** | **1/4** |
| **rd-c03** | 2/1 | **1/2** | 2/1 | 2/1 |
| rd-c04 | **1/2** | **1/2** | **1/2** | **1/2** |
| rd-c05 | 2/1 | **1/2** | **1/2** | **1/2** |
| rd-c06 | **1/4** | **1/4** | **1/4** | **1/4** |
| rd-c07 | 2/1 | **1/2** | **1/2** | **1/2** |
| rd-c08 | **1/2** | **1/2** | **1/2** | **1/2** |
| rd-c09 | 2/1 | 2/1 | 2/1 | 2/1 |
| rd-c10 | **1/2** | **1/2** | **1/2** | **1/2** |

Paired comparisons (§18.8; `cube_a3.rd_compare`, seed 20261130):

- **CORR6 − A0**: `win@5` +3/−0 (rd-c01, rd-c05, rd-c07), p 0.25, +0.30 [0.00, 0.60]; the same at
  K = 10. There is **no lost question** in any category at K = 5 or 10. rd-d03's hit@1 stays at 1
  (CORR5 drops it to 2; reported, not a loss).
- **CORR6 − CORR5**: `win@5` +0/−1 (**rd-c03**), p 1.00, −0.10 [−0.30, 0.00]; rd-d03 hit@1 +1.
- CORR5 − A0 reproduces A5: +4/−0 (rd-c01, rd-c03, rd-c05, rd-c07).
- CORR6s − A0: as CORR6 for every loss-counting metric.

## v0.7 dev (`eval/dev`, 77 questions)

Against A0: CORR5 changes nothing and neither does CORR6. All 77 lists are identical, with 0 lost
questions and no hit@1 change.

## Bulk learning (rule 2(v)) and latency

Four runs in the registered order (v0.7, CORR6, CORR6, v0.7), then A0 and CORR5 once each. Each is
a fresh sandbox: research dev's corpus and 38 timeline steps, then the 20 books (17,277 passages,
17,455 in the store) in one `learn --json`, timed as that process's wall clock. The machine was
heavily loaded throughout by other jobs: the 1-minute load was 14 at the start of the first books
learn and 33 to 51 for the rest.

| run (in order) | binary | research dev learning (corpus + 38 steps) | 20 books, one `learn` | load before → after the books |
|---|---|---:|---:|---|
| v07-1 | v0.7 (`b304006…`) | 20.9 s | **808.7 s** | 14 → 40 |
| CORR6-1 | A6, `corrections-v3.toml` | 20.2 s | **486.0 s** | 39 → 51 |
| CORR6-2 | A6, `corrections-v3.toml` | 23.2 s | **484.0 s** | 47 → 48 |
| v07-2 | v0.7 | 21.5 s | **905.2 s** | 40 → 40 |
| A0 | A6, `corrections-off.toml` | 19.8 s | 469.5 s | 33 → 41 |
| CORR5 | A6, `corrections-on.toml` | 24.7 s | 1,175.5 s | 34 → 48 |

**Ratio (rule 2(v)): (486.0 + 484.0) / (808.7 + 905.2) = 970.0 / 1,713.9 = 0.57**, which is
≤ 1.30, so (v) holds.

- **CORR6's corrections work on the books** took 4.5 s and 4.1 s (`timings_ms.check`):
  - 16,836 candidate routes from stored vectors;
  - 0 plain routes (no query embedding);
  - 473 sentences embedded;
  - 0 new records. The store keeps research dev's 5.
- **CORR5's** took 691 s (of its 1,175 s):
  - 16,802 plain routes;
  - 49,284 sentences embedded;
  - 79 new records, 1 of them `Confirmed`.

  That is the F6 cost A6 removes.
- **The rest of the difference with v0.7 is plain learning.** A0, with the same binary and
  corrections off, took 469.5 s against v0.7's 809 and 905 s. That matches the README's note that
  v0.8 embeds several batches at once when learning.

The load swung by a factor of 3 between runs, so the absolute times are only indicative. The order
was alternated as registered.

The listing of CORR6-1's store after the books (`bulk/CORR6-1-list.json`) has the same 5 `Confirmed`
records as research dev, and no record touches a book. `WSEQ` ends with the books as one write,
[178, 17455).

Research dev learning in these sandboxes: CORR6 20.2 and 23.2 s against A0's 19.8 s, so **1.09×** on
the mean (1.02× and 1.17×); v0.7 20.9 and 21.5 s; CORR5 24.7 s. In the harness runs, one each
under different loads, it was CORR6 22.3 s against A0 15.6 s (1.43×), with CORR5 26.6 s and CORR6s
18.1 s.

**Latency** (reported; rule 5 isn't reached). This is DEV2's `search -n 5`, the CLI's `elapsed_ms`,
for A0 and CORR6 back to back:

| pair (order) | A0 p50 / p95 | CORR6 p50 / p95 | CORR6 − A0 p50 | wall p50 (A0 / CORR6) |
|---|---|---|---|---|
| 1 (A0 r1, then CORR6 r1) | 119 / 170 ms | 116 / 171 ms | −3 ms | 675 / 681 ms |
| 2 (CORR6 r2, then A0 r2) | 121 / 188 ms | 118 / 187 ms | −3 ms | 708 / 685 ms |

CORR5 was 118 / 188 ms, and CORR6 with `--pause 0` 119 / 175 ms. On research dev, CORR6 was
131 / 217 ms against A0's 124 / 184 ms: one run each, at a 1-minute load of 25 against 16.

## Predictions (§21.11): held or didn't hold

| # | prediction | result |
|---|---|---|
| P43 | rule 1 clean the first time (~65%) | **held** (with the note-date reading for the frozen references) |
| P44 | DEV2: 6–10 true slots, every true one right-sentence, 0–2 false (likeliest x04's) | **partly**: 7 true ✓; c11's true slot names the timeline line, not the stale sentence ✗; 2 false ✓ in number, but x01's two notes, not x04 ✗ |
| P45 | DEV2 `win@5` 8–10 (point 9); `win@10` 9–12 (point 11); (i) on DEV2 ~85% | `win@5` 8 ✓ (below the point); `win@10` **8 ✗**; (i) on DEV2 held |
| P46 | DEV2 traps: 0–1 false supersessions at each K (point 0); (ii) ~80% | 1 at each K ✓ (not the point); (ii) held |
| P47 | still-true `hit@1` 11/12, retention 11/11, 0–2 marked; (iii) ~75% | **held**: 11/12, 11/11, 0 marked |
| P48 | association, topic, one-shot, abstention: no question changes (~95%) | **held** (u01's list is reordered and u03 marked, with no metric change) |
| P49 | research dev `win@5` 9/10; 6–8 true slots, 0 false; d03 back to rank 1; no lost question; (i) ~65% (risk: Q2 on c03) | **didn't hold**: 8/10 (rd-c03 gets no record: (d), not Q2); 5 true ✗, 0 false ✓; d03 rank 1 ✓; no lost question ✓ |
| P50 | v0.7 dev: 0 `Confirmed`, 77 lists equal A0's (~90%) | **held** |
| P51 | bulk CORR6 / v0.7 0.75–1.05 (point 0.85), (v) ~90%; research dev learning CORR6 within 1.15× A0 | ratio **0.57**: outside the range, on the fast side ✗; (v) held ✓; research dev learning 1.09× A0 on the mean of the bulk runs ✓ (1.43× in the two harness runs, one each) |
| P52 | `search -n 5` p50 CORR6 − A0 between −5 and +15 ms | **held** (−3, −3 ms) |
| P53 | CORR6s: same records as CORR6; 2–6 still-true lose rank 1; 0–2 traps false | **held** (same records; 4 lost: s08, s09, s10, s12; 1 trap) |
| P54 | dev bar passes ~45%; likeliest failures research dev c03 (Q2), then a still-true or trap question | **failed**: rd-c03 (by (d), not Q2) and a trap (x01) |
| P55, P56 | sealed2 | not run (no dev pass) |
| P57 | optional answer run | not run |

## What this means

CORR6 was built for precision first, and on DEV2 it improves on CORR5 where it was meant to:

- no still-true passage is marked or demoted (CORR5: 4 marked, 3 demoted);
- one trap instead of two;
- every true record names the changed sentence except c11's;
- one more correction won.

It fails the bar on two counts:

- **It finds fewer true corrections on research dev than v0.8 does.** The new shared-attribute test
  (d) rejects two of CORR5's true records (rd-c02, rd-c03), and rd-c03 was a win.
- **It still lets a trap supersede the original (x01).**
  - The staging note supersedes the production statement: "staging" and "production" qualify a word
    outside the shared window, so (g) never compares them.
  - A second record then chains the admin-dashboard note on top. The passage ranked first answers a
    different question.

Per §21.10 rule 2, nothing is retuned and no amendment follows in this round. Corrections stay
experimental and opt-in. The sealed split `~/sage-eval-sealed/research2-test` was not opened and is
not spent by this track.

## Files

`results/corrections-v3/`:

- every run's JSON: `dev2-*.json`, `rd-*.json` (`rd-A0-today.json`: the real-date control),
  `v7-*.json`;
- the record listings (`lists/*.json`, `sage dream --list --json`);
- the determinism test (`det/{dev2,rd}/`: dream digests, `hashes.txt`);
- the bulk runs (`bulk/*.json`);
- the analysis output (`report.json`, from `eval/research2/corrections_v3_dev.py`);
- the diagnostic's output (`diag.txt`);
- the shell and Python helpers used (`scripts/`);
- each run's log, with `uptime` and `nvidia-smi` before and after, plus the hermetic suite's and the
  v0.7 build's logs (`logs/*.txt`).

Meta fields keep their `/tmp` paths.
