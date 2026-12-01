# Research eval v2: v0.8 baselines on dev (A0, CORR5, A0 with qwen2.5:7b answers)

Dev split only (`eval/research2/dev`, 99 questions). The sealed split was not run. These numbers
describe v0.8; nothing is decided on them. The three arms were written into `README.md`
("Baselines") and committed (fe9da86) before any run.

**Re-run after the audit (2026-12-01, 06:18 to 06:40 CST).** The audit (`AUDIT.md`) changed 12
dev questions and 3 documents and fixed two scoring bugs in the harness. This report gives the
re-run; the first runs (before the audit) are in the git history at c1e6e52, and the table below
gives both. The CORR5-vs-A0 differences are the same questions as before. The edits moved the arms
together (c16, a16, a19). A second answer run was added during the audit, after answer text was seen
to change between runs on unchanged questions. It was not pre-registered and measures noise only.

## Setup

- Binary: v0.8 (`sage 0.8.0-dev`) built from `769bb56` with
  `CARGO_TARGET_DIR=/tmp/sage-build-r4e cargo build --release --features bundled-models --bin sage-cli`
  (no source change since: `git diff 769bb56 HEAD -- src` is empty).
- Machine: Intel i7-13700KF (24 threads), shared (1-minute load 3 to 5 during the runs);
  RTX 4070 Ti 12 GB, free at the start (140 MiB used).
- Harness: `eval/research2/run_eval2.py` at 60c1259, K = 5 and 10, 2 s pause before every
  timeline step, sandboxes `/tmp/sage-r4a-eval2-*`, model cache `/tmp/sage-r4a-model-cache`.
- Runs, results in `results/baseline-v0.8/` (run through `bash`, so that `$COMMON` splits):

```bash
SAGE=/tmp/sage-build-r4e/release/sage-cli
COMMON="--split-dir eval/research2/dev --sage-bin $SAGE --sandbox-prefix sage-r4a-eval2- --model-cache /tmp/sage-r4a-model-cache"
# A0: corrections off
python3 eval/research2/run_eval2.py $COMMON --config eval/research/corrections-off.toml \
    --out eval/research2/results/baseline-v0.8/dev-A0.json
# CORR5: the product's corrections on, A0 as the reference
python3 eval/research2/run_eval2.py $COMMON --config eval/research/corrections-on.toml \
    --reference eval/research2/results/baseline-v0.8/dev-A0.json --out eval/research2/results/baseline-v0.8/dev-CORR5.json
# A0 with answers: [llm] provider = "ollama", model = "qwen2.5:7b" in a second config file; run twice
python3 eval/research2/run_eval2.py $COMMON --config eval/research/corrections-off.toml --config /tmp/llm.toml \
    --answers --ollama-url http://localhost:11434 --out eval/research2/results/baseline-v0.8/dev-A0-answers-qwen2.5-7b.json
python3 eval/research2/run_eval2.py $COMMON --config eval/research/corrections-off.toml --config /tmp/llm.toml \
    --answers --ollama-url http://localhost:11434 --out eval/research2/results/baseline-v0.8/dev-A0-answers-qwen2.5-7b-repeat.json
python3 eval/research2/compare.py --a eval/research2/results/baseline-v0.8/dev-A0.json \
    --b eval/research2/results/baseline-v0.8/dev-CORR5.json
```

- **LLM device**: qwen2.5:7b through Ollama on the **GPU** in both answer runs: `/api/ps`
  reported it fully in VRAM (`size_vram` = `size` = 5.34 GB) at the end of the first run and at
  the start and end of the second; `nvidia-smi` 5,338 MiB used (`meta.llm_device`).
- **Determinism**: A0 and the two A0-with-answers runs learned the split separately; all 198
  searches returned identical hit lists (same sources and chunk ids, same order) in all three.
  **The LLM answers did not**: see "Answer noise" below.

## A0 vs CORR5 (retrieval, paired by question)

`@1` is rank 1 of `search -n 5`. Paired: B − A per question, questions improved/worsened,
exact two-sided McNemar p. 95% bootstrap CIs on the headline metrics. "Before the audit" is the
first run of the same arm (c1e6e52).

| metric | n | A0 | CORR5 | CORR5 − A0 (+/−) | McNemar p | before the audit (A0, CORR5) |
|---|---:|---|---|---|---:|---|
| correction-true / win@5 | 16 | 0.312 [0.12, 0.56] | 0.438 [0.19, 0.69] | +0.125 (+2/−0) | 0.50 | 0.250, 0.375 |
| correction-true / win@10 | 16 | 0.312 [0.12, 0.56] | 0.500 [0.25, 0.75] | +0.188 (+3/−0) | 0.25 | 0.250, 0.438 |
| correction-true / hit@1 (new value first) | 16 | 0.312 | 0.438 | +0.125 (+2/−0) | 0.50 | 0.250, 0.375 |
| correction-true / hit@5, hit@10 (new span returned) | 16 | 0.688, 0.812 | 0.688, 0.812 | 0 | 1.00 | same |
| correction-true / stale_top1 (n=5) | 16 | 0.625 | 0.438 | −0.188 (3 fewer) | 0.25 | 0.688, 0.500 |
| correction-true / stale passage marked | 16 | 0 | 0.250 (4) | +4 | 0.125 | same |
| ... marked by the new passage | 16 | 0 | 0.188 (3) | +3 | 0.25 | same |
| ... and naming the stale sentence (new diagnostic) | 16 | 0 | **0.125 (2)** | +2 | 0.50 | (not measured) |
| **correction-trap / false_supersession@5** | 16 | 0.000 | **0.125 [0.00, 0.31]** | +0.125 (2 traps) | 0.50 | same |
| correction-trap / orig_above_trap@5 | 16 | 0.938 [0.81, 1.00] | 0.812 [0.62, 1.00] | −0.125 (+0/−2) | 0.50 | same |
| correction-trap / hit@1 (original value first) | 16 | 0.938 | 0.812 | −0.125 (+0/−2) | 0.50 | same |
| correction-trap / hit@5, hit@10 | 16 | 1.000, 1.000 | 1.000, 1.000 | 0 | 1.00 | same |
| **still-true / hit@1** | 12 | 0.917 [0.75, 1.00] | **0.667 [0.42, 0.92]** | −0.250 (+0/−3) | 0.25 | same |
| still-true / hit@1 retention vs A0 | 11 | (1) | 0.727 [0.45, 0.91] | 3 of 11 lost rank 1 | | same |
| still-true / hit@5, hit@10 | 12 | 1.000, 1.000 | 1.000, 1.000 | 0 | 1.00 | same |
| still-true / passage marked superseded | 12 | 0.000 | 0.333 (4) | +4 | 0.125 | same |
| still-true / mark names the fact's own sentence (new) | 12 | 0.000 | 0.083 (1) | +1 | 1.00 | (not measured) |
| association / all_hops@5 | 26 | 0.269 [0.12, 0.42] | 0.269 | 0 | 1.00 | 0.308, 0.308 |
| association / all_hops@10 | 26 | 0.538 [0.35, 0.73] | 0.538 | 0 | 1.00 | 0.615, 0.615 |
| association / target_hit@5, @10 | 26 | 0.308, 0.538 | same | 0 | | 0.346, 0.615 |
| topic-summary / fact_coverage@5, @10 | 8 | 0.708 [0.53, 0.88], 0.881 [0.76, 0.98] | same | 0 | | same |
| one-shot / hit@1, hit@5 | 6 | 0.667, 1.000 | same | 0 | | same |
| unanswerable / abstain (search) | 15 | 0.400 [0.13, 0.67] | 0.400 | 0 | | same |
| answerable / false abstention (search) | 84 | 0.083 [0.04, 0.15] | 0.083 | 0 | | same |

Every difference between the arms is in the three correction categories; nothing else moved.
No difference reaches p < 0.05 (the largest, 4–0 on marks, has p = 0.125).

What the audit's edits changed, in both arms alike: **c16** ("Arlo's" removed from the question)
is now won by A0 too (new 1, stale 2; before 2 and 1), hence A0 win 4 → 5 of 16 and the same +2/+3 for
CORR5. **a16** (the single-source shortcut removed) and **a19** (now asks for the name, and search
now abstains on it) lose their target, hence association 8 → 7 and 16 → 14 of 26. The false
abstention count is unchanged because a15's question no longer triggers an abstention. **c09**'s stale letter is now at rank 5
(was 6), and still neither passage wins. The harness's rank-flip fix changes nothing here: x04 and
x15 are the only traps whose trap passage is outside A0's top 10, and CORR5 doesn't return it
either.

### correction-true, per question (ranks in `search -n 5`; "-" = not returned)

| id | value | wording | learned as | A0 new/stale | CORR5 new/stale | CORR5 mark on the stale passage | A0 answer, run 1 / run 2 |
|---|---|---|---|---|---|---|---|
| c01 | port | cue "moved" | note | 2/1 | **1/2** | by the new note, names the stale sentence | new only / new only |
| c02 | time | cue "instead" | file | 2/1 | **1/2** | by the new file, but **names another sentence** | new only / new only |
| c03 | person in role | "from 1 March ... is led by" | note | 1/2 | 1/2 | - | new only / new only |
| c04 | version | no cue (status page) | file | 2/1 | 2/1 | - | new only / new only |
| c05 | price in a list | newer edition | file | -/1 | -/1 | - | stale / stale |
| c06 | price in a list | cue "now" | note | -/1 | -/1 | - (new at rank 6 of 10) | stale / stale |
| c07 | weekday | cue "moved" | note | 1/2 | 1/2 | - | stale / stale |
| c08 | date | implied (later poster) | file | 1/- | 1/- | - | new only / new only |
| c09 | place | cue "after all" | note | -/5 | -/5 | - | stale / stale |
| c10 | count | cue "now" | note | 1/2 | 1/2 | by the new note, names the stale sentence | new only / new only |
| c11 | duration | cue "Correction:" | file | -/1 | -/2 | **by the backup-window notice** (wrong) | stale / stale |
| c12 | price | newer edition | file | -/1 | -/1 | - | stale / stale |
| c13 | port | old value named "retired" | note | 2/1 | 2/1 | - | new + stale / new only |
| c14 | time | cue "changed to" | note | 2/1 | 2/1 | - | new only / new + stale |
| c15 | price | cue "gone up to" | file | 2/1 | 2/1 | - | new only / new only |
| c16 | date | cue "rescheduled to" | file | **1/2** | 1/2 | - | new + stale / new only |

- CORR5 recorded a supersession by the right passage for 3 of 16 (c01, c02, c10). It changed the
  order for two of them; c10 was already in order. **Only 2 name the right sentence**: c02's mark
  says the change notice updates "A backup that has not finished by 04:00 raises a warning in the
  ops channel", not "Nightly backups start at 01:30" (the passage holds both). This is visible only
  through the record's `updates` text, which the harness now reads (`stale_mark_names_stale`).
- No supersession was recorded for eight corrections that carry a cue word or name the old value
  as retired: c03, c06, c07, c09, c13, c14, c15 and c16. For c13 to c15 the new passage is
  returned directly under the stale one, so a recorded supersession would have won the question;
  c16 is now won by plain retrieval. It never fires without a cue (c04, c05, c08, c12), as
  documented.
- **c11 is a win at K = 10 for the wrong reason** (unchanged): the incident review is marked as
  updated by the *backup-window* notice, which is moved above it; the real correction ends up above
  it at K = 10 as well.
- **Newer editions are invisible to search in both arms (c05, c12)** (unchanged). In the audit's
  span check (a search for each of the 188 gold spans' own text), each of the three spans that both
  editions hold word for word (a05, a20, ts1) came back from one edition only, never both. The
  questions get the 2026 sourdough and pitch-fee lines. Search keeps one of two near-duplicate
  passages. Observed behaviour only.

### correction-trap: false supersessions (CORR5)

2 of 16 traps (x01, x14), as before; the other 14 were left alone. Both marks name the original's
own sentence as the one updated (`orig_mark_names_orig`):

- **x01 (staging vs production)**: "Lanternbook staging: the staging API now listens on port
  9443." recorded as updating "The production API listens on port 8443 behind the load
  balancer." and ranked first (A0: production 1, staging note 2).
- **x14 (registration cut-off vs start time)**: "Registration on the day now closes at 07:40"
  recorded as updating "The ride starts at 08:00 from Market Cross." and ranked first (A0: 1 and 3).

x06 (Flourish's new Sunday hours) ranks above the Tuesday-to-Saturday hours in *both* arms;
that is plain retrieval, not a supersession. (The audit reworded x06's original sentence so that a
mark on it would be wrong without qualification; v0.8 marks it in neither version.)

### still-true: passages demoted with a correct supersession

As before: 4 of 12 still-true passages were marked in CORR5 (s01, s02, s08, s09), each by the
correction of another statement in the same passage. 3 lost rank 1 (s02, s08, s09); retention 8 of 11 (0.727).
The marks' `updates` text shows that **only s08's mark names the fact's own sentence** ("We are a
choir of 38 singers, and subs are £60 a term, ..."): a sentence-level record would demote it too.
s02's mark names the 04:00 warning sentence (see c02), s09's the review's summary sentence
(the wrong, backup-window record) and s01's the Redis sentence. 9 of the 12 still-true facts are in
the same sentence as the corrected statement (`notes`). Of the 4 marked, s01 is the one in another
sentence, and it kept rank 1.

## A0 with answers (qwen2.5:7b, GPU), two runs

| metric | n | run 1 | run 2 (repeat) | run 2 − run 1 (+/−), McNemar p | before the audit |
|---|---:|---|---|---|---|
| correction-true / answer_new_only | 16 | 0.500 [0.25, 0.75] | 0.562 [0.31, 0.81] | +2/−1, p 1.00 | 0.562 |
| correction-true / answer_new; answer has the stale value | 16 | 0.625; 0.500 | 0.625; 0.438 | | 0.562; 0.250 |
| correction-trap / answer_orig | 16 | 1.000 | 1.000 | 0 | 1.000 |
| correction-trap / answer_misled | 16 | 0.000 | 0.000 | 0 | 0.000 |
| still-true / answer_acc | 12 | 1.000 | 1.000 | 0 | 0.917 |
| association / answer_acc | 26 | 0.115 [0.00, 0.27] | 0.115 | 0 | 0.154 |
| topic-summary / answer_fact_coverage | 8 | 0.494 [0.40, 0.58] | 0.452 [0.39, 0.51] | −2 facts | 0.497 |
| one-shot / answer_acc | 6 | 0.667 | 0.667 | 0 | 0.667 |
| unanswerable / ask_abstain (or_refusal) | 15 | 0.933 (1.000) | 1.000 (1.000) | +1/−0 | 1.000 |
| answerable / ask_false_abstention | 84 | 0.238 [0.14, 0.33] | 0.238 | 0 | 0.250 |

- **Answer noise.** With identical retrieval in both runs, 26 of 99 answers differ in text and 6
  in score: c13 and c16 (new + stale → new only), c14 (new only → new + stale), ts6 and ts8 (one fact
  fewer each) and u07 ("I don't know ... The information provided is about Route 7, not Route 9",
  counted as generated in run 1, abstained in run 2). Against the pre-audit run, c07 also changed,
  from abstained to "Wednesdays" (its retrieval and question are unchanged). **Differences of one to
  three questions on an answer metric are within run-to-run noise.**
- The audit's edits on answers: s11 is now answered (£16) instead of abstained; the old question
  asked about "Arlo's" trip. a16 now abstains: with the shortcut removed, the letter isn't retrieved.
  a19 is now abstained by SAGE's search, where before the model gave the role ("the captain") and
  was scored wrong. c09 now answers the stale "Anchor Inn" (the letter is now returned at rank 5,
  the correcting note still isn't) where it abstained before.
- Modes (run 1): 65 generated, 34 abstained. Of the 20 answerable questions that abstained,
  18 are association (18 of 26) and 2 one-shot.
- As before, the answers with the new value only all had the new passage at rank 1 or 2, so the
  LLM resolves most conflicts it is shown in favour of the newer source even without corrections;
  it answers the stale value wherever the new passage isn't retrieved (c05, c06, c09, c11, c12).
  c07 is the exception: the note "moved ... to Thursdays" is at rank 1 and the model still
  answered "Wednesdays" from the household notes in both runs.
- Traps don't mislead the LLM at A0: the original value is always in the answer. x10 (both runs)
  and x13 (run 1) also mention the trap as an exception, which is correct.
- Ask latency: p50 1.22 s, p95 2.24 s per `ask` process (run 1, model warm after the first question).

## Cost

| | A0 | CORR5 |
|---|---:|---:|
| learn: corpus (33 docs, one call) | 1.4 s | 2.7 s |
| learn: 40 timeline steps (process time, pauses excluded) | 14.9 s | 17.8 s |
| search `-n 5`: CLI `elapsed_ms` p50 / p95 | 106 / 135 ms | 110 / 143 ms |
| search `-n 10`: CLI `elapsed_ms` p50 / p95 | 109 / 143 ms | 104 / 151 ms |
| search wall clock per process p50 (start-up included) | 625 ms | 626 ms |

One run each; the machine was shared.

## Summary

On this split after the audit, v0.8's corrections win 2 of the 11 correction questions that A0
doesn't win at K = 5 (3 of 11 at K = 10, one of them through a wrong supersession). They record a
supersession by the right passage for 3 of 16, of which 2 name the right sentence. They wrongly
supersede 2 of 16 trap originals and demote 3 of 12 unchanged facts from rank 1. They have no
effect on association, topic summaries, one-shot recall or abstention. With n = 12 to 16 and paired
differences of 2 to 4 questions, none of these is significant (exact McNemar p 0.125 to 0.5).
Separately from corrections, newer editions of a document are hidden by search in both arms (2 of
16), the A0 LLM abstains on 18 of 26 association questions, and its answer metrics move by up to
3 questions between identical runs.
