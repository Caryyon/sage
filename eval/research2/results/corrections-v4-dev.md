# A8 on dev: corrections detector v4 (CORR8). The dev bar passes.

This note covers amendment A8 (`docs/research/memory-cube-design.md` §22), run on the dev splits
only, on 2026-12-01, on branch `research/corrections-v3`:

- pre-registered at `ec540a1`;
- code and readings note §22.10 at `c9e9ec6`.

It is the note §22.9 item 3 asks for. Nothing under `~/sage-eval-sealed` was opened: not the
spent splits, and not `research2-test`. No file in `~/.sage` was opened except the 20
`corpus/*.txt` books, which were copied into the bulk-learning sandboxes.

**A8 is post hoc, and dev can't confirm it.** Its two changes were written for the two questions
CORR6 failed on these same splits: x01 (DEV2) and rd-c03 (research dev). The dev pass shows only
three things:

- the changes do what they were written to do;
- they undo none of what CORR6 got right;
- they add no lost question on the three dev splits.

That is not evidence that CORR8 works on data it wasn't shaped on. sealed2 decides that (§22.7
rule 4).

## Decision (§22.7, in its order)

| rule | result | decision |
|---|---|---|
| 1. Integrity | clean the first time on every check (table below), with A6's note-date reading: research dev and v0.7 dev ran with the local date of their frozen references (2026-11-30) | no bug; nothing repeated |
| 2(i) correction-true `win@5` ≥ CORR5's | DEV2: CORR8 **8/16** against CORR5's 7/16. Research dev: CORR8 **9/10** against CORR5's 9/10. | **holds** on both |
| 2(ii) DEV2 traps: at most 1 false supersession at K = 5 and at K = 10, and no `orig_above_trap` flip | **0** at K = 5 and **0** at K = 10; no flip | **holds** |
| 2(iii) DEV2 still-true `hit@1` ≥ A0's (11 of 12) | 11/12; retention 11/11; 0 still-true passages marked | **holds** |
| 2(iv) no lost question in any category of DEV2, research dev or v0.7 dev | none at K = 5 or 10 on DEV2 (all 15 loss metrics); none on research dev (§18.8); none on v0.7 dev (77 of 77 lists equal A0's) | **holds** |
| 2(v) bulk learning, 20 books: CORR8 ≤ 1.30× v0.7 | CORR8 / v0.7 = (505.6 + 500.5) / (1,230.5 + 771.3) = **0.50** | **holds** |
| 3. Freeze | the freeze record below, committed with the sealed analysis script before sealed2 is opened | **frozen** |

**CORR8 passes the dev bar on all five items.** As §22.7 rule 3 requires, the freeze record below
is committed together with `eval/research2/corrections_v4_sealed.py` before
`~/sage-eval-sealed/research2-test` is opened.

The rules are decision rules, not significance claims. No paired difference on dev reaches
p < 0.05:

- CORR8 − A0, DEV2 `win@5`: +3/−0, p = 0.25;
- CORR8 − A0, research dev `win@5`: +4/−0, p = 0.125.

## What was run

- **Code.** The binary was built from `c9e9ec6` (HEAD when built; clean tree):
  `CARGO_TARGET_DIR=/tmp/sage-build-r4c cargo build --release --locked --features bundled-models --bin sage-cli`.
  This used the real `HOME`, one cargo command at a time.
  - Result: `sage 0.8.0-dev`, 230,969,616 bytes, sha256
    **`c988e13f7bf85f81b67a676c194e036f385a985282f2991efb09d5d3fd72a203`**.
  - It was copied to `/tmp/sage-r5c-eval/bin/sage-cli`, and every A8 run used that copy.
  - `params_hash`:
    - detector v4 `c66b924fc88f790d` in every CORR8 `cube.index.bin` and dream;
    - detector v3 `087aed84bd9cfaed` in CORR6's;
    - detector v2 `f19d411e95325ef6` in CORR5's.
- **v0.7 reference binary.** This is A6's build of `cda022b`, `/tmp/sage-r4c-eval/bin/sage-cli-v07`.
  Its sha256 was checked before the bulk runs: `b304006da2997bbee3be49cc7b14f776013735527a67aa866b8fab05b51a0ff8`,
  the registered value.
- **Hermetic suite (rule 1(f)).**
  `CARGO_TARGET_DIR=/tmp/sage-build-r4c SAGE_HOME=<an empty /tmp dir> scripts/check-hermetic.sh` at
  the code of `c9e9ec6`: **853 passed, 0 failed**, 18 ignored (16 need the network, 2 are
  release-mode performance tests).
  - It ran in a loopback-only network namespace and wrote nothing under the temporary HOME.
  - It includes the 11 tests of `corrections::tests_v4`, the app-level detector-v4 test,
    `config.rs`'s and every v3 and v2 test, unchanged apart from the detector argument.
- **Harnesses.** All three at `c9e9ec6`, run one at a time, each with `uptime` and `nvidia-smi`
  before and after (`scripts/run.sh`), and with `--no-model-cache`.
  - DEV2: `eval/research2/run_eval2.py` (K = 5 and 10; 2 s pause unless stated),
    `--sandbox-prefix sage-r5c-eval2-`.
  - Research dev: `eval/research/run_research_eval.py`.
  - v0.7 dev: `eval/run_eval.py`.
- **Machine.** Intel i7-13700KF (24 threads), shared.
  - The 1-minute load was 16 to 42 during the DEV2 runs. It reached 93 just after the research-dev
    runs began, and was 30 to 45 during the bulk runs.
  - Other tracks' jobs ran alongside throughout.
  - **No LLM was used**: there was no answer run. The GPU (RTX 4070 Ti) was idle at the start
    (140 MiB used) and wasn't used by any A8 run.
- **Configurations**, as registered:
  - A0: `eval/research/corrections-off.toml`;
  - CORR5: `eval/research/corrections-on.toml`;
  - CORR6: `eval/research2/corrections-v3.toml`;
  - CORR8: `eval/research2/corrections-v4.toml` (`corrections_detector = "v4"`; query-aware
    application by default).
- **Note dates** (§22.5).
  - Research dev and v0.7 dev ran with `TZ='XXX+20'`, which gives the local date 2026-11-30, the
    date of their frozen references. Every run started before 14:00 CST, when that zone's date turns
    over. The driver's fallback, `XXX+24`, was never used here. It would not have worked: chrono
    rejects it (see the sealed note's last section).
  - DEV2 ran with the real date, 2026-12-01, the date of the v0.8 baselines.
  - Every log records its `TZ` and local date.

### Order and commands

The research dev and v0.7 dev runs came first, from 12:03 CST, so that the 2026-11-30 note date
held for all of them. The DEV2 runs followed in §22.5's order, from 12:18. §22.5 lists the splits
as bullets with no order between them, and only DEV2's internal order is registered.

```sh
# phase 1 (scripts/phase1.sh): research dev and v0.7 dev, local date 2026-11-30
TZ='XXX+20' run.sh rd-A0    rd --config eval/research/corrections-off.toml
TZ='XXX+20' run.sh rd-CORR5 rd --config eval/research/corrections-on.toml  --keep-sandbox
TZ='XXX+20' run.sh rd-CORR6 rd --config eval/research2/corrections-v3.toml --keep-sandbox
TZ='XXX+20' run.sh rd-CORR8 rd --config eval/research2/corrections-v4.toml --keep-sandbox
TZ='XXX+20' run.sh v7-A0    v7 --config eval/research/corrections-off.toml
TZ='XXX+20' run.sh v7-CORR5 v7 --config eval/research/corrections-on.toml
TZ='XXX+20' run.sh v7-CORR8 v7 --config eval/research2/corrections-v4.toml --keep-sandbox
# phase 2 (scripts/phase2.sh): DEV2, real date; A0 r1 is every arm's reference
R=/tmp/sage-r5c-eval/res/dev2-A0-r1.json
run.sh dev2-A0-r1    dev2 --config eval/research/corrections-off.toml
run.sh dev2-CORR8-r1 dev2 --config eval/research2/corrections-v4.toml --reference $R --keep-sandbox
run.sh dev2-CORR5    dev2 --config eval/research/corrections-on.toml  --reference $R --keep-sandbox
run.sh dev2-CORR6    dev2 --config eval/research2/corrections-v3.toml --reference $R --keep-sandbox
run.sh dev2-CORR8-r2 dev2 --config eval/research2/corrections-v4.toml --reference $R --keep-sandbox
run.sh dev2-A0-r2    dev2 --config eval/research/corrections-off.toml
run.sh dev2-CORR8-p0 dev2 --config eval/research2/corrections-v4.toml --reference $R --pause 0 --keep-sandbox
# then (scripts/post2.sh): read-only listings of every kept sandbox (store sha256 before = after),
# the determinism test on CORR8's DEV2 and research-dev stores, and the bulk runs (scripts/phase3.sh)
list.sh <kept sandbox> lists/<run>.json
det.sh <dev2-CORR8-r1 sandbox> dev2;  det.sh <rd-CORR8 sandbox> rd
bulk.py --name v07-1 --bin sage-cli-v07; bulk.py --name CORR8-1 --config corrections-v4.toml --keep
bulk.py --name CORR8-2 --config corrections-v4.toml; bulk.py --name v07-2 --bin sage-cli-v07
# analysis (reads result files only)
python3 eval/research2/corrections_v4_dev.py --res /tmp/sage-r5c-eval/res --out report.json
```

The helpers are A6's (`results/corrections-v3/scripts/`). Only their paths were changed to
`/tmp/sage-r5c-eval` and the `sage-r5c-` prefixes, and `run.sh` also logs `TZ` and the local date.
`sections.py` hashes each section of a cube file.

## Rule 1: integrity

| check | result |
|---|---|
| (a) A0 vs `baseline-v0.8/dev-A0.json` | 0 of 198 lists differ (A0 r1, and A0 r2), every hit field |
| (a) A0 vs `frozen/cube-A5-rd-A0-pin.json`; vs `frozen/cube-A5-v7-A0.json` | 0 of 182; 0 of 77 |
| (b) CORR5 vs `baseline-v0.8/dev-CORR5.json`, `frozen/cube-A5-rd-CORR5-pin.json`, `frozen/cube-A5-v7-CORR5.json` | 0 of 198, 0 of 182, 0 of 77 |
| (c) I3 and I4: every CORR8 list is a reorder of A0's with A0's confidence and abstention; a `none` list is A0's exactly | 0 violations: 198 × 3 DEV2 lists, 182 research dev, 77 v0.7 dev |
| (d) CORR8 r1 vs r2 vs `--pause 0` (DEV2), lists | 0 of 198 differ, each pair |
| (d) records (`learned_at` and sandbox paths aside) | identical in r1, r2 and `--pause 0` |
| (e) two dreams from one CORR8 store (A twice, B once with no network) | DEV2 store: every `cube.bin` section byte-identical across the three dreams (`CONT` 231 bytes, `SEEN`, `CDET`, `SVEC`); research dev store likewise (`CONT` empty). A's second dream reports `new_since_last` 0. The records in the three digests are identical. |
| (e) `knowledge.bin` and `cube.index.bin` across dreams | unchanged (sha256 before and after every dream, both stores) |
| (f) hermetic suite | 853 passed, 0 failed |
| **(g)** CORR6 of the A8 binary vs A6's `dev2-CORR6-r1.json` and `rd-CORR6.json` | **0 of 198** and **0 of 182** lists differ, every hit field. The records equal A6's listings (`lists/dev2-CORR6-r1.json`, `lists/rd-CORR6.json`): detector v3 is unchanged. |

P58 held: rule 1 was clean the first time.

The DEV2 dream adds two `Suspect` records, which never act: 72 → 119 (number: "2. Boathouse roof."
against "1. Roof."), and 94 → 133 (money: the two market guides' pitch fees, a newer edition with
no cue). A6's third `Suspect` record (43 → 116, version) is not there: (q) rejects it.

## DEV2 (`eval/research2/dev`, 99 questions)

`@1` is rank 1 of `search -n 5`. The 95% CIs are the harness's percentile bootstrap (2,000
resamples, seed 20261201). Paired deltas are B − A per question (+ improved, − worsened), with the
exact McNemar p.

| metric | n | A0 | CORR5 | CORR6 (A6, reference) | **CORR8** |
|---|---:|---|---|---|---|
| correction-true / win@5 | 16 | 0.312 [0.12, 0.56] (5) | 0.438 (7) | 0.500 (8) | **0.500 [0.25, 0.75] (8)** |
| correction-true / win@10 | 16 | 0.312 (5) | 0.500 (8) | 0.500 (8) | 0.500 (8) |
| correction-true / stale passage marked (K = 5) | 16 | 0 | 4 | 6 | 6 |
| ... mark names the stale sentence | 16 | 0 | 2 | 6 | 6 |
| **correction-trap / false_supersession@5** | 16 | 0 | 2 (x01, x14) | 1 (x01) | **0** |
| **correction-trap / false_supersession@10** | 16 | 0 | 2 (x01, x14) | 1 (x01) | **0** |
| correction-trap / orig_above_trap@5, @10 | 16 | 0.938 (15) | 0.812 (13) | 0.875 (14) | **0.938 (15)** |
| **still-true / hit@1** | 12 | 0.917 (11) | 0.667 (8) | 0.917 (11) | **0.917 (11)** |
| still-true / passage marked (K = 5) | 12 | 0 | 4 | 0 | 0 |
| association, topic-summary, one-shot, unanswerable, answerable | 26, 8, 6, 15, 84 | as A0 | same | same | same |

**Paired, against A0** (`dev2-A0-r1`):

| metric | CORR5 − A0 | CORR6 − A0 | **CORR8 − A0** |
|---|---|---|---|
| correction-true win@5 | +2/−0 (c01, c02), p 0.50 | +3/−0 (c01, c13, c15), p 0.25 | **+3/−0 (c01, c13, c15), p 0.25, +0.188 [0.00, 0.38]** |
| correction-true win@10 | +3/−0 (c01, c02, c11), p 0.25 | +3/−0, p 0.25 | +3/−0 (c01, c13, c15), p 0.25 |
| trap orig_above_trap@5 and @10 (lost) | −2 (x01, x14) | −1 (x01) | **0** |
| trap false_supersession@5 and @10 | +2 (x01, x14) | +1 (x01) | **0** |
| still-true hit@1 (lost) | −3 (s02, s08, s09) | 0 | **0** |
| every other category, at K = 5 and 10 | 0 | 0 | 0 |

**CORR8 against CORR5:**

- `win@5`: +2/−1 (wins c13 and c15, loses c02), p 1.00, +0.062 [−0.12, +0.25];
- `win@10`: +2/−2 (also loses c11), p 1.00;
- traps: +2 (x01 and x14 no longer lost), p 0.50;
- still-true `hit@1`: +3/−0 (s02, s08, s09), p 0.25, +0.250 [0.00, 0.50].

**CORR8 against CORR6:** the only difference is x01, +1 on `orig_above_trap` and −1 false
supersession at both K (p 1.00). Every other DEV2 question has the same metrics.

The lost-question test of item (iv) uses §21.8's definitions, at K = 5 and K = 10, for all 15
metrics. **For CORR8 it finds none.** The three repeats of CORR8 give the same lists, so the same
numbers.

### correction-true, per question (new/stale rank in `search -n 5`)

"-" = not returned; bold = a `win@5`; "m*" = the stale hit carries `superseded_by` and the mark names
the stale sentence; "m" = it carries the mark but names another sentence.

| id | A0 | CORR5 | CORR6 | **CORR8** | CORR8's record |
|---|---|---|---|---|---|
| c01 | 2/1 | **1/2** m* | **1/2** m* | **1/2** m* | port 6380 → 6390, "moved to"; W⁺ shares {pool, port, worker} (W shared {port}: "Lanternbook" no longer takes the words) |
| c02 | 2/1 | **1/2** m | 2/1 | 2/1 | none: (b), as in CORR6 |
| c03 | **1/2** | **1/2** | **1/2** | **1/2** | none: (f), as in CORR6 |
| c04 | 2/1 | 2/1 | 2/1 | 2/1 | none (no cue) |
| c05 | -/1 | -/1 | -/1 m* | -/1 m* | £4.20 → £4.60, "from <date>" in the 2027 list's title |
| c06 | -/1 | -/1 | -/1 | -/1 | none: (j), as in CORR6 |
| c07 | **1/2** | **1/2** | **1/2** m* | **1/2** m* | wednesday → thursday, "moved" |
| c08 | **1/-** | **1/-** | **1/-** | **1/-** | none |
| c09 | -/5 | -/5 | -/5 | -/5 | none |
| c10 | **1/2** | **1/2** m* | **1/2** m* | **1/2** m* | 38 → 44, "now" |
| c11 | -/1 | -/2 m (win@10) | -/1 | -/1 | the time slot 06:51 → 06:56 (untargeted by "How long") |
| c12 | -/1 | -/1 | -/1 | -/1 | none |
| c13 | 2/1 | 2/1 | **1/2** m* | **1/2** m* | 9090 → 9191, "retired" (explicit) |
| c14 | 2/1 | 2/1 | 2/1 | 2/1 | none: (b) |
| c15 | 2/1 | 2/1 | **1/2** m* | **1/2** m* | £45 → £52, "gone up" |
| c16 | **1/2** | **1/2** | **1/2** | **1/2** | none |

### correction-trap and still-true

- **Traps.** Every trap has A0's ranks under CORR8, at K = 5 and 10; no original is marked.
  - x01 is back to production 1, staging 2. Both of CORR6's x01 records fail (q) `env`, as §22.6
    read by hand: staging → production has A = {staging} and B = {production}; dashboard → staging
    has A = ∅ and B = {staging}.
  - x06's trap is above the original in every arm, as it is in A0. That is plain retrieval, not
    counted.
- **Still-true.** Every still-true question has A0's rank (s06 at 2, as in A0; the other 11 at 1),
  with no mark.
- **Other DEV2 lists CORR8 changes** (no metric moves):
  - u01 ("Which port does the Lanternbook staging database use?") keeps A0's order. The runbook
    passage at rank 3 carries a mark from c13's true record (A(q) = port).
  - u03 carries the 2027 price list's mark on the 2026 list.
  - At K = 10 only, c12 and s11 carry c15's mark on the bins page (rank 8), and c12's list is
    reordered.

## Records

### DEV2 (CORR8 r1; r2 and `--pause 0` identical)

There are 7 `Confirmed` records, one slot each, all online, with 51 statement vectors. All 7 are
true and name the right sentence, except c11's, whose t is the timeline line, as in CORR6. There
are **0 false**. These are exactly CORR6's 7 true records, with the same old and new sentences and
values. The only field that changed is `shared`, now W⁺'s: c01 {pool, port, worker} against
CORR6's {port}. CORR6's two x01 records are gone. (d⁺) added no record on DEV2.

### Research dev (CORR8)

There are 7 `Confirmed` records: CORR6's 5, then 2 new ones from (d⁺). Six are true and name the
right sentence; **one is false**.

| old → new | type | values | cue | cos | shared (W⁺) | question | class |
|---|---|---|---|---|---|---|---|
| 102 → 143 | port | 7443 → 7643 | no longer | 0.864 | console, port | rd-c01 | true |
| **124 → 147** | duration | 7 → 11 weeks | is now | 0.828 | **lead, time** | **rd-c03** | true, new |
| **145 → 146** | date | 9 March → 23 March | "from <date>" in the note's title | 0.795 | birthday | rd-p02 (salience) | **false**, new |
| 47 → 158 | date | 3 March 2027 → 14 April 2027 | will now | 0.912 | pilot, start | rd-c05 | true |
| 72 → 165 | weekday | tuesday → thursday | has changed | 0.800 | bin, collection | rd-c07 | true |
| 87 → 166 | duration | 15 → 5 minutes | now | 0.890 | dashboard, every, refresh | rd-c08 | true |
| 37 → 174 | money | £1,450 → £1,320 | revised | 0.903 | bracket, includ, list, mount, per, price, unit | rd-c10 | true |

- **rd-c03's record** is the slot §22.2 read by hand: "Standard lead time: 7 weeks." against
  "Pemberton Cells' lead time on lithium cells is now 11 weeks.", sharing {lead, time}.
- **The false record:** "Aunt Hester's birthday is on 9 March." is recorded as updated by "Mum's
  birthday is on 23 March." This is research dev's salience pair P02.
  - **How it got through.** Under A6's W, the name values ("Aunt Hester" in t) took "birthday", so
    (d) failed. Under W⁺, both windows hold "birthday".
  - **(q) `names` doesn't stop it:** "Mum" is not a Name concept (sentence-initial, never
    capitalised mid-sentence), so only t has a name.
  - **Its evidence is inherited:** every remembered note is titled "Note from <date>", and A6's
    "from <date>" cue matches that title.
  - **It acts on no list.** rd-p02 asks "Whose birthday is in March?" (A(q) = name; the slot is a
    date), so Q1 leaves it untargeted.
  - **Against the reported criteria:** FS1 ("no salience pair has a record") **doesn't hold** for
    CORR8; CORR6 had no record there. FS2 (no false record touches a question) holds.
- **The other research dev lists:**
  - CORR8 and CORR6 have the same lists except rd-c03's (reordered and marked: a win);
  - rd-d03 ("Where is Pemberton Cells' plant?") stays at rank 1: a name question against a duration
    slot.

### v0.7 dev

There are **0** records, and all 77 CORR8 lists equal A0's.

## Research dev (`eval/research/dev`, 91 questions; note date 2026-11-30)

Correction `win@5`: A0 5/10, CORR5 **9/10**, CORR6 8/10, **CORR8 9/10**.

| id | A0 | CORR5 | CORR6 | **CORR8** |
|---|---|---|---|---|
| rd-c01 | 2/1 | **1/2** | **1/2** | **1/2** |
| rd-c02 | **1/4** | **1/4** | **1/4** | **1/4** |
| **rd-c03** | 2/1 | **1/2** | 2/1 | **1/2** |
| rd-c04 | **1/2** | **1/2** | **1/2** | **1/2** |
| rd-c05 | 2/1 | **1/2** | **1/2** | **1/2** |
| rd-c06 | **1/4** | **1/4** | **1/4** | **1/4** |
| rd-c07 | 2/1 | **1/2** | **1/2** | **1/2** |
| rd-c08 | **1/2** | **1/2** | **1/2** | **1/2** |
| rd-c09 | 2/1 | 2/1 | 2/1 | 2/1 |
| rd-c10 | **1/2** | **1/2** | **1/2** | **1/2** |

Paired comparisons (§18.8; `cube_a3.rd_compare`, seed 20261130):

- **CORR8 − A0**: `win@5` +4/−0 (rd-c01, rd-c03, rd-c05, rd-c07), p 0.125, +0.40 [0.10, 0.70].
  The same holds at K = 10. **No lost question** in any category at K = 5 or 10.
- **CORR8 − CORR5**: `win@5` +0/−0; rd-d03's hit@1 +1 (CORR5 drops it to 2; reported, not a
  loss).
- **CORR8 − CORR6**: `win@5` +1/−0 (rd-c03), p 1.00.

**Q2 targeted rd-c03.** "How long do Pemberton Cells take to deliver?" was at least as close to the
note or to "Standard lead time: 7 weeks." as to every other sentence of the Pemberton Cells
section, so the note moved directly above the contract summary. This was the risk A6 and §22.2
named.

## Bulk learning (rule 2(v)) and latency

There were four runs in the registered order: v0.7, CORR8, CORR8, v0.7.

- Each was a fresh sandbox (`/tmp/sage-r5c-bulk-<name>-…`): research dev's corpus and 38 timeline
  steps, then the 20 books (17,277 passages, 17,455 in the store) in one `learn --json`.
- The books learn was timed as that process's wall clock.
- The machine was heavily loaded by other jobs throughout.
- A0 and CORR5 were not timed again, as registered. A6 timed them in the same configuration:
  A0 469.5 s, CORR5 1,175.5 s.

| run (in order) | binary | research dev learning (corpus + 38 steps) | 20 books, one `learn` | 1-minute load before → after the books |
|---|---|---:|---:|---|
| v07-1 | v0.7 (`b304006…`) | 24.9 s | **1,230.5 s** | 28 → 36 |
| CORR8-1 | A8, `corrections-v4.toml` | 21.2 s | **505.6 s** | 29 → 53 |
| CORR8-2 | A8, `corrections-v4.toml` | 22.9 s | **500.5 s** | 46 → 56 |
| v07-2 | v0.7 | 20.8 s | **771.3 s** | 46 → 37 |

**Ratio (rule 2(v)): (505.6 + 500.5) / (1,230.5 + 771.3) = 1,006.1 / 2,001.9 = 0.50**, which is
≤ 1.30, so (v) holds. A6's ratio for CORR6 was 0.57.

- **The corrections work on the books** took 3.5 s and 3.7 s in the two CORR8 runs
  (`timings_ms.check`):
  - 16,836 candidate routes from stored vectors;
  - 0 plain routes;
  - 424 sentences embedded (CORR6 embedded 473);
  - 0 new records.
- **The store keeps research dev's 7 records,** and no record touches a book. The listing of
  CORR8-1's store after the books (`bulk/CORR8-1-list.json`) shows `WSEQ` ending with the books as
  one write, [178, 17455).
- **The rest is plain learning.** v0.8 embeds several batches at once, so it learns faster than
  v0.7, as in A6.
- **The v0.7 times swung by 1.6×** between the two runs (1,230 and 771 s). The load swung, and the
  order was alternated as registered.
- **Research dev learning** took 21.2 and 22.9 s for CORR8, against 24.9 and 20.8 s for v0.7, in
  these sandboxes. In the harness runs (one each, under different loads) it took 23.1 s for CORR8 (4.9 + 18.3), 24.9 s for A0, 22.7 s for CORR6 and
  28.9 s for CORR5.

**Latency** (reported). The DEV2 `search -n 5` was measured with the CLI's `elapsed_ms`:

| pair (order) | A0 p50 / p95 | CORR8 p50 / p95 | CORR8 − A0 p50 | load before (A0, CORR8) |
|---|---|---|---|---|
| 1 (A0 r1, then CORR8 r1) | 124 / 199 ms | 143 / 255 ms | **+19 ms** | 30, 16 |
| 2 (CORR8 r2, then A0 r2) | 128 / 234 ms | 165 / 335 ms | **+37 ms** | 42, 25 |

- **CORR8 is slower here than its search path explains.** CORR6, whose search path is CORR8's
  (detector v4 changes only the pair tests, which run when learning), measured 121 / 200 ms in the
  same session, between the two pairs. CORR8 with `--pause 0` measured 135 / 243 ms, and CORR5
  135 / 286 ms.
- **The differences are within this machine's load swings,** but they are positive in both pairs
  and outside P67's range.
- **The rule 5 condition holds:** dev's CORR8 p50 is not more than 50 ms above A0's (+19 and
  +37 ms).
- **Research dev:** CORR8 measured 124 / 209 ms, against A0's 144 / 395 ms (one run each, under
  different loads).

## Predictions (§22.8): held or didn't hold

| # | prediction | result |
|---|---|---|
| P58 | rule 1 clean the first time (~70%) | **held** |
| P59 | DEV2: CORR6's 7 true slots, same sentences; 0 false; 0–2 new from (d⁺) | **held** (7 true, 0 false, 0 new) |
| P60 | DEV2 `win@5` 8 (8–9), `win@10` 8–9; (i) on DEV2 ~90% | **held** (8, 8) |
| P61 | DEV2 traps: 0 false supersessions at each K, no flip; (ii) ~90% | **held** |
| P62 | still-true 11/12, retention 11/11, 0–1 marked; (iii) ~90% | **held** (0 marked) |
| P63 | other categories unchanged (~95%); u01's list equals A0's | **held**. u01 has A0's order, and one mark from c13's true record. |
| P64 | research dev: 6–7 `Confirmed` slots, all true, 0 false; `win@5` 9/10; no lost question; (i) ~65% | **partly**: 7 slots ✓, `win@5` 9/10 ✓, no lost question ✓; but **1 false** (the birthday salience pair) ✗ |
| P65 | v0.7 dev: 0 records, 77 lists equal (~85%) | **held** |
| P66 | bulk CORR8 / v0.7 0.45–0.80 (point 0.6); (v) ~95% | **held** (0.50; (v) holds) |
| P67 | `search -n 5` p50 CORR8 − A0 between −5 and +15 ms | **didn't hold** (+19, +37 ms, under loads of 16–42) |
| P68 | dev bar passes ~55% (likeliest failure: rd-c03 by Q2, ~30%) | **passed**; rd-c03 was targeted |
| P69, P70 | sealed2 | the sealed note |

## What this means

On dev, CORR8 is CORR6 without CORR6's two failures:

- **The DEV2 trap is gone.** x01 has no record, and DEV2 has no false record at all.
- **Research dev's rd-c03 is won again.**
- **Everything CORR6 did right on DEV2 is unchanged:** the same 7 true records, 0 still-true
  passages marked or demoted, and one more correction won than CORR5.
- **Against A0** on the two correction splits: +3/−0 (DEV2) and +4/−0 (research dev), with no lost
  question on any of the three splits.

The negatives, plainly:

- **(d⁺) let one false record through on research dev:** two different people's birthdays. It acts
  on nothing here because its question asks "whose". The same shape, with a question that asks
  "when", would move a list. The (q) `names` class didn't catch it, because one of the two people
  ("Mum") is not a Name concept. Its change evidence came from the "from <date>" cue matching every
  note's title, a weakness inherited from A6. Neither is fixed: no retuning is allowed after dev.
- **The two changes were written for exactly the two questions they fix.** The `edition`,
  `audience` and `leg` classes, and the left-out words of §22.3, changed nothing on dev, and dev
  can't tell whether they help or hurt elsewhere.
- **Search latency was 19 and 37 ms higher than A0's in the two pairs,** on a heavily loaded
  machine.

Per §22.7, the next step is the freeze below, then sealed2 once.

## Freeze record (2026-12-01, before `~/sage-eval-sealed/research2-test` is opened)

Frozen on 2026-12-01, at the commit that adds this note, after every dev number above. Nothing is
changed after this point.

- **Configuration:** `eval/research2/corrections-v4.toml` (`[memory] corrections = true`,
  `corrections_detector = "v4"`; query-aware application by default).
- **Code:** `c9e9ec6`.
- **`params_hash` (detector v4):** `c66b924fc88f790d`.
- **Binary:** `/tmp/sage-r5c-eval/bin/sage-cli`, `sage 0.8.0-dev`, 230,969,616 bytes, sha256
  `c988e13f7bf85f81b67a676c194e036f385a985282f2991efb09d5d3fd72a203`, built from `c9e9ec6` with
  the command above. The sealed driver refuses any other binary.
- **References:**
  - A0 is `eval/research/corrections-off.toml`;
  - CORR5 (reported only) is `eval/research/corrections-on.toml`;
  - every run uses the same binary.
- **The sealed-stage analysis script:** `eval/research2/corrections_v4_sealed.py`, committed with
  this note.
  - It prints aggregates only: counts, wins and losses as numbers, McNemar p, bootstrap CIs, the
    decision. No id, span, text, hit or answer.
  - Run on A6's DEV2 results with the quiet flag forced, it reproduces A6's DEV2 outcome: `win@5`
    net +3, 1 false supersession at each K, 2 lost (x01 at both K), so "no lost question" fails.
- **The pass rule (§22.7 rule 4),** all of:
  - correction-true `win@5` wins − losses against A0 **≥ +3**;
  - false supersessions on at most 1 trap question at K = 5, and at most 1 at K = 10;
  - **no** lost question in any category (§21.8's 15 metrics at K = 5 and 10).
- **The commands** (`scripts/sealed.sh`; one at a time, quiet automatically, note dates the real
  date of one day):

```sh
cd /home/cwolff/Code/sage-r4-wt/corrections-v3
S=~/sage-eval-sealed/research2-test; O=$S/results/a8-r5c; BIN=/tmp/sage-r5c-eval/bin/sage-cli
python3 eval/research2/run_eval2.py --split-dir $S --sage-bin $BIN --no-model-cache --sandbox-prefix sage-r5c-sealed- \
    --config eval/research/corrections-off.toml --out $O/A0.json
python3 eval/research2/run_eval2.py --split-dir $S --sage-bin $BIN --no-model-cache --sandbox-prefix sage-r5c-sealed- \
    --config eval/research2/corrections-v4.toml --reference $O/A0.json --keep-sandbox --out $O/CORR8.json
python3 eval/research2/run_eval2.py --split-dir $S --sage-bin $BIN --no-model-cache --sandbox-prefix sage-r5c-sealed- \
    --config eval/research/corrections-on.toml --reference $O/A0.json --keep-sandbox --out $O/CORR5.json
# Confirmed-record counts of the two kept stores (`sage dream --list --json`, counted, never
# printed); then the sandboxes are deleted
python3 eval/research2/corrections_v4_sealed.py --a0 $O/A0.json --corr8 $O/CORR8.json --corr5 $O/CORR5.json \
    --confirmed8 N8 --confirmed5 N5 --out /tmp/sage-r5c-eval/sealed-aggregates.json
```

- **Where the results go.** `run_eval2.py` keeps a sealed run's results under `~/sage-eval-sealed`
  (it refuses any other path), so they stay in `$O`, with the harness's quiet output. §22.7 rule 4
  said `/tmp`. The harness's rule is the stricter one, and nothing from `$O` enters the repo but
  the aggregates.
- **The sealed note:** `eval/research2/results/corrections-v4-sealed.md` (aggregates only).
- **After a pass:** the default-on product commit (§22.7 rule 5). Dev's latency condition holds
  (+19 and +37 ms, ≤ 50 ms).

## Files

`results/corrections-v4/`:

- every run's JSON (`dev2-*.json`, `rd-*.json`, `v7-*.json`);
- the record listings (`lists/*.json`, `sage dream --list --json`);
- the determinism test (`det/{dev2,rd}/`: dream digests, listings, `hashes.txt`, `sections.txt`);
- the bulk runs (`bulk/*.json`);
- the analysis output (`report.json`, from `eval/research2/corrections_v4_dev.py`);
- the helpers used (`scripts/`);
- each run's log, with `uptime` and `nvidia-smi` before and after, plus the hermetic suite's and
  the build's logs (`logs/`).

Meta fields keep their `/tmp` paths.
