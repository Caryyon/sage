# Amendment A9 on dev: LLM dreaming v2, the frozen configuration on DEV2

**Post hoc, said first, and it applies to every DEV2 number below.** A9 was registered after A7 had
failed on DEV2 (`0c1b937`). Its frozen configuration was chosen in development on research dev and
v0.7 dev, after A7's DEV2 outcome and DEV2's reach were public. Only SEALED2 would be free of that,
and SEALED2 was not opened.

Dev only: DEV2 (`eval/research2/dev`, 99 questions), research dev (`eval/research/dev`, 91) and v0.7
dev (`eval/dev`, 77). `~/sage-eval-sealed/research2-test` was not opened, and neither spent sealed
split was read. `~/.sage` was not opened. The registration is
[`docs/research/amendment-A9-llm-dream-v2.md`](../../../docs/research/amendment-A9-llm-dream-v2.md),
the development log is [`a9-dev-log.md`](a9-dev-log.md), and the freeze is [`a9-freeze.md`](a9-freeze.md)
(`51574df`). §A9.12 calls this note `a9-llm-dream-v2-dev.md`; it is filed under the name this
stage was given. Every decision below follows §A9.8 literally, as computed by the analysis script
committed with the freeze (`a9_dev2.py`).

## Result

**LLMQ2 stops at rule 4.** On DEV2 the frozen LLMQ2 (prompt set `a9-p2`, qwen3:14b with thinking off,
gate `a5-tight`) changed no metric:

- association `all_hops@5`: 0 wins and 0 losses, **net 0 of 26**, against a bar of +4;
- every paired DEV2 metric, in every category, at K = 5 and 10: 0 wins, 0 losses, bootstrap CI
  [0, 0].

Rules 1 and 3 hold:

- no bug was found;
- 0 false inserts on the 15 DEV2 unanswerables, 0 of 15 on research dev and 0 of 77 on v0.7 dev.

On research dev the frozen run reproduced I3 exactly: net +4 (a18, a19, a20, a26) and no lost
question. On DEV2 none of that carried over. The model wrote a follow-up search for 31 of the 78
searches past the gates (K = 5). For 8 association questions that search found the gold target,
and the frozen gate's floor (0.0) stopped every one of them (r2 from −0.10 to −1.65).

**DREAM2 was not run.** No full iteration met the development gate, so DREAM2 stopped in
development (freeze, §A9.2). By rule it is never run on DEV2 or SEALED2. NULL2, the NULL2 control,
the dream determinism test and the DREAM2-7b control go with it.

**SEALED2 is not opened.** Neither A9 mechanism passes dev. Under rule 5 there is no further
development, no second freeze and no second DEV2 run. DEV2 has now been used twice for LLM
dreaming (A7, A9), so it is no longer a clean decision split for this question.

| §A9.8 rule | LLMQ2 (decision arm) | LLMQ2-7b (control, no rule) | DREAM2 |
|---|---|---|---|
| 1. K14-A9 (bugs) | **holds**. The plain path reproduces all three references: DEV2 198/198 lists, research dev 182/182, v0.7 dev 77/77. Every LLMQ record carries the frozen set's sha256, model `qwen3:14b` and search `params_hash` `890d96b4b1ddfa02`. There was no `llm_error`, so no reply had thinking content. `think: false` and the frozen schema as `format` are in the request bytes: a captured request's sha256 equals the decisive run's | holds (same checks; no `think` field, as registered for qwen2.5) | not run: stopped in development |
| 2. precision ≥ 0.90 | does not apply (DREAM2's rule) | – | not run: no DEV2 statement exists to audit |
| 3. false inserts ≤ 1/15, ≤ 1/15, ≤ 3/77 | 0/15 (DEV2), 0/15 (research dev), 0/77 (v0.7 dev): **holds** | 0, 0, 0 | – |
| 4. DEV2 assoc. `all_hops@5` net ≥ +4, and no lost question on DEV2, research dev and v0.7 dev | net **0** (+0/−0, McNemar p 1.0); no lost question anywhere: **fails** | net 0; no lost question | – |
| decision | **stops** (rule 5) | reported only | **stopped in development** (§A9.2) |

## What this stage was asked to run, and what A9 allows

This stage's brief asked for DEV2 runs of "A0, DREAM-LLM with before/after, LLMQ, BOTH, NULL" and an
audit of every kept DEV2 inference statement. That is A7's list of arms. A9 registered a different
set, so the frozen runs follow A9:

- **BOTH:** A9 registers no BOTH arm (§A9.5: "A third arm would be a third chance at the bar without
  a new question").
- **DREAM2 before/after, NULL2, the NULL2 control:** DREAM2 stopped in development. "An arm for which
  no full iteration meets the gate stops in development: it is not run on DEV2 or SEALED2" (§A9.2).
  The freeze froze nothing for it (`a9-freeze.md`). The run wrapper refuses a DEV2 run of an arm
  without a frozen file. Running it anyway would have spent DEV2 on a configuration the registration
  rules out.
- **The inference audit:** with no DREAM2 dream on DEV2, there is no kept DEV2 inference statement.
  There was nothing to audit and no `a9-dev2-inference-audit.jsonl` was written. LLMQ2 writes no
  statements: it writes a search, and what that search inserts is scored by rule 3 (false inserts)
  and listed below.
- **What ran** is the freeze's list: A0, LLMQ2 and the control LLMQ2-7b, on research dev, v0.7 dev
  and DEV2. There were no answers (§A9.6).

## What was run

- **Code and binary.** The binary is `sage-cli` 0.8.0-dev, built from `9062517`'s sources, sha256
  `ffed9dbcdead86eacbcea77694507bedfae9ec5cd0126b35b20e505d3e9f05e4` (checked before and after the
  runs), at `/tmp/sage-r5d-eval/bin/sage-cli`. No Rust source changed after the freeze. This commit
  adds only this note and `eval/research2/a9_capture_proxy.py` (the request-bytes check below).
- **Prompt set:** `eval/research2/a9-prompts/frozen-llmq2.json`, sha256
  `c96605c0a6314c46ae938a83080dc0aafb1de497b808f6e75fe6753c64417b58` (checked before and after).
- **Model and server.**
  - Ollama 0.21.0 at `http://localhost:11434`.
  - qwen3:14b, digest `bdbd181c33f2ed1b31c972991882db3cf4d192569092138a7d29e973cd9debe8`.
  - The control qwen2.5:7b, digest `845dbda0ea48ed749caafd9e6037047aa19acfcfd82e704d7ca97d631a0b697e`.
  - Both digests were read from `/api/tags` before and after the runs and are unchanged.
  - Options: temperature 0, seed 20261201, `num_ctx` 8192, LLMQ `num_predict` 64, `format` set to the
    set's LLMQ schema, timeout 120 s, one call at a time.
  - `[llm]` files: `/tmp/sage-r5d-llm-qwen3-14b.toml` and `/tmp/sage-r5d-llm-qwen2.5-7b.toml`, as the
    freeze lists them.
- **Gate:** `a5-tight` (floor 0.0, δ 1.5).
- **Device: the GPU (RTX 4070 Ti, 12 GB) in every record of every run.** `a9_harness.py` recorded
  `/api/ps` and `nvidia-smi` before and after each run.
  - Every record that shows the arm's model shows it fully in VRAM: qwen3:14b 10.80 GB, qwen2.5:7b
    5.34 GB.
  - No record shows the CPU or a split, and `valid_device` is true for all 9 runs.
  - Each LLM run was preceded by a prompt-free load of its model (`/api/generate` with `keep_alive`
    60m, as P4r in development), logged in `/tmp/sage-r5d-eval/logs/F-*.preload.json`. Every load
    shows the model on the GPU.
  - The load uses Ollama's default context, so each run's first call reloaded the model at
    `num_ctx` 8192 (10.14 → 10.80 GB). That happened within the timeout: no `llm_error`.
- **Date pin:** `a7_shift_clock.c`. `SHIFT_SECONDS` is 0 (the runs were on 2026-12-01). No run
  crossed midnight.
- **Machine:** shared. The 1-minute load was 3 to 21 during the runs.
- **Sandboxes:** `/tmp/sage-r5d-{rd,v7,eval2}-*`, with `HOME = SAGE_HOME` and `.sage -> .`. The A0
  sandboxes were kept: research dev `/tmp/sage-r5d-rd-kmq96o8j`, v0.7 dev `/tmp/sage-r5d-v7-y1eoy3q0`,
  DEV2 `/tmp/sage-r5d-eval2-97_w3pd6`.
- **References (rule 1):**
  - DEV2: `eval/research2/results/baseline-v0.8/dev-A0.json`, sha256 `9e756cab…fdeb`;
  - research dev: A7's `rd-A0.json`, sha256 `488d4aba…aa1a`;
  - v0.7 dev: A5's `dev-v07-20261129-204505.json`, sha256 `451132a0…3e25`;
  - all read from `/tmp/sage-r5d-eval/refs/` or the worktree.
- **Gold chunks.**
  - DEV2: `a7_chunks.py gold` over the chunk dump of the DEV2 A0 sandbox: 146 chunks, 73 sources,
    every question's spans found. All 1,485 hit texts are prefixes of the dumped chunk. The dump's
    146 texts, titles and heading paths equal A7's DEV2 dump; only the sandbox paths and learn times
    differ. The gold file is byte-identical to A7's.
  - Research dev and v0.7 dev: R3's files.

### Commands

From the worktree. `run.sh SPLIT ARM NAME ARGS` wraps one `a9_harness.py` run with `uptime` before
and after (`/tmp/sage-r5d-eval/run.sh`); `pre` is the logged model load.

```sh
F="--prompts eval/research2/a9-prompts/frozen-llmq2.json --gate a5-tight"
Q3=/tmp/sage-r5d-llm-qwen3-14b.toml; Q7=/tmp/sage-r5d-llm-qwen2.5-7b.toml; REF="--reference /tmp/sage-r5d-eval/res/F-dev2-A0.json"
# step 1 (§A9.6): research dev and v0.7 dev
run.sh rd A0 F-rd-A0 --config $Q3 --keep-sandbox
pre qwen3:14b;  run.sh rd LLMQ2 F-rd-LLMQ2 $F --config $Q3
pre qwen2.5:7b; run.sh rd LLMQ2 F-rd-LLMQ2-7b $F --config $Q7
run.sh v7 A0 F-v7-A0 --config $Q3 --keep-sandbox
pre qwen3:14b;  run.sh v7 LLMQ2 F-v7-LLMQ2 $F --config $Q3
pre qwen2.5:7b; run.sh v7 LLMQ2 F-v7-LLMQ2-7b $F --config $Q7
# checked here: LLMQ2 has no false insert and no lost question on research dev and v0.7 dev, so it goes on to DEV2
python3 eval/research2/a9_dev.py report --manifest manifest-stage1-LLMQ2.json --out-json report-stage1-LLMQ2.json
# rule-1 request-bytes check (one research-dev search per model, through a9_capture_proxy.py; below)
# step 2: DEV2, once
run.sh dev2 A0 F-dev2-A0 --config $Q3 --keep-sandbox
pre qwen3:14b;  run.sh dev2 LLMQ2 F-dev2-LLMQ2 $F --config $Q3 $REF
pre qwen2.5:7b; run.sh dev2 LLMQ2 F-dev2-LLMQ2-7b $F --config $Q7 $REF
# analysis
python3 eval/research2/a7_chunks.py dump --store /tmp/sage-r5d-eval2-97_w3pd6/knowledge.bin --out dev2/chunks.jsonl
python3 eval/research2/a7_chunks.py gold --chunks dev2/chunks.jsonl --questions eval/research2/dev/questions.jsonl --out dev2/gold.json
python3 eval/research2/a9_dev2.py report --manifest manifest-dev2.json --out-json report-dev2.json   # the freeze's manifest
python3 eval/research2/compare.py --a F-dev2-A0.json --b F-dev2-LLMQ2.json      # and LLMQ2-7b
```

The manifests, reports and comparisons are in `/tmp/sage-r5d-eval/frozen/`, and the results in
`/tmp/sage-r5d-eval/res/F-*.json`. `a9_dev2.py report` printed:

```
LLMQ2: stops (§A9.8 rule 5)
  rule 1 (K14-A9): holds = True; frozen failures []
  rule 3 (false inserts): DEV2 0/15 [], research dev 0/15 [], v0.7 dev 0/77 [] -> holds = True
  rule 4: DEV2 association all_hops@5 +0 [] / -0 [] = net 0 (McNemar p 1.0); lost {} -> holds = False
  pass = False

LLMQ2-7b: control: reported, no rule
  rule 1 (K14-A9): holds = True; frozen failures []
  rule 3 (false inserts): DEV2 0/15 [], research dev 0/15 [], v0.7 dev 0/77 [] -> holds = True
  rule 4: DEV2 association all_hops@5 +0 [] / -0 [] = net 0 (McNemar p 1.0); lost {} -> holds = False
  pass = False
```

**Runs** (2026-12-01, CST, one at a time; every exit status 0; no run repeated):

| run | start–end | min | load (1 min) | model in `/api/ps` before → after |
|---|---|---:|---|---|
| F-rd-A0 | 16:14:57–16:17:15 | 2.3 | 3.1 → 11.3 | none → none (no LLM call) |
| F-rd-LLMQ2 | 16:18:38–16:22:33 | 3.9 | 20.8 → 9.7 | qwen3:14b GPU 10.14 → 10.80 GB |
| F-rd-LLMQ2-7b | 16:23:17–16:27:09 | 3.9 | 5.4 → 7.3 | qwen2.5:7b GPU 4.92 → 5.34 GB |
| F-v7-A0 | 16:27:09–16:28:01 | 0.9 | 7.3 → 17.4 | (qwen2.5:7b loaded, unused) |
| F-v7-LLMQ2 | 16:28:04–16:29:57 | 1.9 | 17.4 → 9.0 | qwen3:14b GPU 10.14 → 10.80 GB |
| F-v7-LLMQ2-7b | 16:29:59–16:31:52 | 1.9 | 9.0 → 9.8 | qwen2.5:7b GPU 4.92 → 5.34 GB |
| request-bytes check (2 searches) | 16:32:4x | – | – | qwen3:14b, then qwen2.5:7b, GPU |
| F-dev2-A0 | 16:32:58–16:36:38 | 3.7 | 4.1 → 21.3 | (qwen2.5:7b loaded, unused) |
| F-dev2-LLMQ2 | 16:36:40–16:42:14 | 5.6 | 20.2 → 10.0 | qwen3:14b GPU 10.14 → 10.80 GB |
| F-dev2-LLMQ2-7b | 16:42:16–16:47:55 | 5.6 | 9.2 → 12.5 | qwen2.5:7b GPU 4.92 → 5.34 GB |

## Rule 1: K14-A9

- **The plain path** reproduces every reference:
  - DEV2 A0 against the published `dev-A0.json`: 0 of 198 lists differ (source, chunk id), and 0 of
    46 metrics differ;
  - research dev A0 against A7's: 0 of 182 (source, text), and 0 of 182 against development's shared
    A0 in sources, chunk ids, scores, relevance and text;
  - v0.7 dev A0 against A5's: 0 of 77 (source, text, score).
- **The frozen values** are in every record of LLMQ2, on all three splits (`a9_dev2.py`'s
  `frozen_checks`, all true):
  - every search's `params_hash` is `890d96b4b1ddfa02`;
  - every search and every LLMQ call carries the frozen set's id and sha256;
  - every call's model is `qwen3:14b`;
  - `llm_error` count: 0 (DEV2 0, research dev 0, v0.7 dev 0).
- **Thinking content:** a reply with non-empty thinking is an `llm_error` in SAGE (the readings
  note's item 11). There were none, so no reply carried thinking content.
- **`think: false` and the schema in the request bytes** (A9's addition to rule 1). The bytes of a
  decisive call are not stored, only their sha256, so they were checked against a captured call.
  - Between step 1 and DEV2, one research-dev search (rd-a18, K = 5, the frozen set and gate) was run
    per model, in a copy of the kept research-dev A0 sandbox. The copy's `config.toml` pointed at
    `a9_capture_proxy.py`, a pass-through proxy to the same Ollama that records each request body.
  - **qwen3:14b:**
    - SAGE sent `GET /api/tags`, `POST /api/show`, then one `POST /api/chat`.
    - Its keys were `model, messages, stream, options, think, format`, with `"think": false`.
    - `format` was the frozen schema, byte for byte.
    - Options: `{temperature 0.0, num_predict 64, num_ctx 8192, seed 20261201}`.
    - Its sha256 (`76987568…`) **equals F-rd-LLMQ2's recorded `request_sha256` for rd-a18 at K = 5**.
      So the decisive call sent exactly these bytes.
    - The reply was the decisive run's reply, without thinking.
  - **qwen2.5:7b:** no `think` field, as registered, and the same `format`. The sha256 (`0fa7f8ed…`)
    equals F-rd-LLMQ2-7b's for rd-a18.
  - Every LLMQ request is built by the same client, with `think` set once from the model's
    capabilities. The check is a sample of one call per model; the hermetic tests check the same on
    every build.
- **Recorded, not a bug: different replies to identical request bytes.**
  - Within F-dev2-LLMQ2, the K = 5 and K = 10 searches of a question send the same bytes (78 of 78
    pairs). 2 of the 78 got different replies:
    - s02: empty, then "Ardley data centre backups";
    - a16: empty, then "Felix Halloran pet".
  - LLMQ2-7b: 3 of 78 (c01, x03, a22).
  - Against I3, with identical request bytes, research dev differs in 4 of 124 replies (rd-p06 twice,
    rd-o01 twice) and v0.7 dev in 4 of 72 (dev-014, dev-016, dev-035, dev-040).
  - So the replies are not deterministic across the server's history, as A7 found for answers. The
    decisions use the runs as they are.

## Rule 3: false inserts

| split | LLMQ2 insertions, K = 5 | false inserts (no named chunk gold), all questions | of them unanswerable | rule 3 limit | LLMQ2-7b: insertions @5; false; unanswerable |
|---|---|---|---|---|---|
| DEV2 | 1 (a03) | 1 (a03) | **0 of 15** | ≤ 1 | 1 (c10); 1; 0 |
| research dev | 4 (a18, a19, a20, a26) | 0 | **0 of 15** | ≤ 1 | 2 (a12, c08); 2; 0 |
| v0.7 dev | 0 | **0 of 77** | – | ≤ 3 | 0; 0; – |

- The stricter definition ("no *added* chunk is gold") gives the same lists. No inference arm ran, so
  there are no notes on unanswerables.
- At K = 10, LLMQ2 inserted on DEV2 x12, a03 and a22, all non-gold and none unanswerable.
  LLMQ2-7b inserted on c10 and a09.
- **What was inserted on DEV2.** Every insertion put a non-gold chunk in place of a non-gold rank-5
  (or rank-10) hit, so no metric moved:
  - a03 ("Who runs the place where Flourish's flour is stone-ground?"): q2 "Brindle Farm owner"
    inserted the farm shop's opening-hours chunk [1], replacing a Flourish opening-hours chunk [27].
    a03 already held both hops at A0.
  - a22 at K = 10: q2 "Nell Coverdale name" inserted [0], "Brindle Farm is run by Tom and Nell
    Coverdale…", which is not the marshals' briefing.
  - x12 at K = 10: a meeting note naming Maren Vardakis.
  - In the 7b control, c10 inserted a concert notice for "Estuary Singers number of singers".

## Rule 4: retrieval against A0 (paired, per question)

| split, arm | association `all_hops@5`: wins / losses (net), McNemar p | `all_hops@10` | Δ `all_hops@5` (95% bootstrap CI) | lost questions (K = 5 and 10) | hit lists ≠ A0 |
|---|---|---|---|---|---:|
| **DEV2 LLMQ2** | **+0 / −0 (0)**, p 1.0 | +0 / −0 (0) | 0.000 [0.000, 0.000] | 0 | 4 of 198 |
| DEV2 LLMQ2-7b | +0 / −0 (0), p 1.0 | +0 / −0 (0) | 0.000 [0.000, 0.000] | 0 | 3 of 198 |
| research dev LLMQ2 | +4 / −0 (+4): a18, a19, a20, a26; p 0.125 | +3 / −0 (+3): a18, a19, a26; p 0.25 | +0.154 [0.038, 0.308] | 0 | 8 of 182 |
| research dev LLMQ2-7b | +0 / −0 (0) | +0 / −0 (0) | 0.000 [0.000, 0.000] | 0 | 4 of 182 |
| v0.7 dev LLMQ2 | – | – | – | 0 | 0 of 77 |
| v0.7 dev LLMQ2-7b | – | – | – | 0 | 0 of 77 |

- **DEV2, every metric.** `compare.py` (2,000 resamples, seed 20261201) covers 46 paired metrics in
  every category (correction-true, correction-trap, still-true, association, topic-summary, one-shot,
  unanswerable, answerable false abstention) at K = 5 and 10. Every one has 0 wins and 0 losses,
  Δ 0.000, CI [0, 0] and, for 0/1 metrics, McNemar p 1.0. This holds for LLMQ2 and for LLMQ2-7b.
  The 4 (and 3) changed hit lists changed only non-gold chunks.
- **DEV2 A0** for reference: association `all_hops@5` 7 of 26 (0.269, CI [0.115, 0.423]; a02, a03,
  a06, a14, a18, a22, a24), `@10` 14 of 26.
- **Research dev and v0.7 dev** (`cube_a3` comparisons, research harness bootstrap seed 20261130):
  apart from the association rows above, every metric has 0 wins and 0 losses for both arms.
- **The bar:** "+4–0 has McNemar p = 0.125" (§A9.10). The bar is a decision rule, not a significance
  claim. On DEV2 there was nothing to test.

## LLMQ2 on DEV2: where it stopped

| split, arm (K = 5) | searches past the gates (called) | gated | `none` | follow-up written | `q2_none` | `no_new_hits` | `below_floor` | `below_margin` | `no_slot` | inserted | `llm_error` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| DEV2 LLMQ2 | 78 | 21 | 47 | **31** | 1 | 2 | 24 | 0 | 3 | 1 | 0 |
| DEV2 LLMQ2-7b | 78 | 21 | 41 | 37 | 0 | 2 | 31 | 0 | 3 | 1 | 0 |
| research dev LLMQ2 | 62 | 29 | 36 | 26 | 1 | 0 | 21 | 0 | 0 | 4 | 0 |
| research dev LLMQ2-7b | 62 | 29 | 29 | 33 | 5 | 2 | 23 | 0 | 1 | 2 | 0 |
| v0.7 dev LLMQ2 | 72 | 5 | 50 | 22 | 2 | 6 | 12 | 2 | 0 | 0 | 0 |
| v0.7 dev LLMQ2-7b | 72 | 5 | 39 | 33 | 4 | 10 | 14 | 5 | 0 | 0 | 0 |

The 21 DEV2 questions stopped at the gates are the 13 with plain confidence `none` (a01, a11, a19,
a21, a23, a24, o05, u06, u08, u12, u13, u14, u15) and the 8 topic questions. That is A7's set.

LLMQ2 (K = 5) wrote 31 follow-ups on DEV2. By category: association 16, correction-true 4,
correction-trap 3, one-shot 5, still-true 1, unanswerable 2 (u10 "Maren street", u11 "Hamish Tregear
phone number"; neither inserted). In 5 of the 31 the `entity` field is empty.

**The association funnel on DEV2** (K = 5; "target in q2's candidates" gives q2's rank and the
target's reranker logit r2 against q2; the frozen floor is 0.0):

| q | bridge | A0 conf., hop ranks (anchor, target) | A0 `all_hops@5` | LLMQ2: entity → q2 | decision | target in q2's candidates (rank, r2) | after | LLMQ2-7b: q2 → decision |
|---|---|---|---|---|---|---|---|---|
| a01 | same-name | none, (–, –) | no | gated | gated | – | no | gated |
| a02 | same-name | medium, (1, 3) | **yes** | (none) | none | – | yes | none |
| a03 | same-name | medium, (1, 4) | **yes** | Brindle Farm → "Brindle Farm owner" | inserted [1], not gold | – | yes | "Brindle Farm manager" → below_floor |
| a04 | same-name | medium, (1, –) | no | (none) | none | – | no | none |
| a05 | same-name | medium, (1, –) | no | Corn Exchange → "Corn Exchange food market weekday" | below_floor | **(1, −0.28)** | no | none |
| a06 | same-name | low, (1, 3) | **yes** | Marisol Quarterman → "… location on Mondays" | below_floor | – | yes | same q2 → below_floor |
| a07 | same-name | medium, (1, –) | no | Clemency Mabey → "Clemency Mabey christen coxed four" | below_floor | – | no | none |
| a08 | same-name | low, (1, –) | no | Lorcan Price → "Lorcan Price instrument" | below_floor | **(1, −0.35)** | no | "Lorcan Price teaches" → below_floor |
| a09 | first-full | low, (1, –) | no | software company in the old rope works → "… name" | below_floor | – | no | "Wrenfield Otters swimming club company" → no_slot |
| a10 | first-full | low, (2, –) | no | Mrs Quarrie → "Mrs Quarrie item for choir practice" | below_floor | **(2, −1.65)** | no | same q2 → below_floor |
| a11 | first-full | none, (1, –) | no | gated | gated | – | no | gated |
| a12 | first-full | low, (1, –) | no | Maren Vardakis → "Maren Vardakis job" | below_floor | **(2, −0.10)** | no | same q2 → below_floor |
| a13 | first-full | medium, (1, –) | no | Yusra → "Yusra role" | below_floor | **(2, −1.04)** | no | "Yusra role in booking the venue" → below_floor |
| a14 | alias | low, (1, 5) | **yes** | Kipling Oduya → "… remote work days" | below_floor | – | yes | "Kip remote work days" → below_floor |
| a15 | alias | low, (1, –) | no | (none) | none | – | no | none |
| a16 | alias | low, (1, –) | no | (none; at K = 10 "Felix Halloran pet": below_floor, target (3, −1.69)) | none | – | no | "Aunt Ros pet" → below_floor |
| a17 | alias | medium, (1, –) | no | Mags Ashcombe → "Mags Ashcombe category" | below_floor | **(2, −1.65)** | no | none |
| a18 | alias | low, (1, 5) | **yes** | Agnieszka Wolanska → "… business opening year" | below_floor | – | yes | similar → below_floor |
| a19 | role | none, (1, –) | no | gated | gated | – | no | gated |
| a20 | role | medium, (1, –) | no | town centre manager → "town centre manager name" | below_floor | **(1, −0.20)** | no | same q2 → below_floor |
| a21 | role | none, (–, 1) | no | gated | gated | – | no | gated |
| a22 | role | medium, (1, 5) | **yes** | Nell Coverdale → "Nell Coverdale name" | no_slot | – | yes | "Nell Coverdale briefs marshals" → below_floor |
| a23 | description | none, (1, –) | no | gated | gated | – | no | gated |
| a24 | description | none, (5, 4) | **yes** | gated | gated | – | yes | gated |
| a25 | description | low, (1, –) | no | Pellucid Ltd → "Pellucid Ltd sponsored group at Wrenfield Rowing Club" | below_floor | **(4, −0.13)** | no | "business at 4 Tanner's Yard sponsorship" → below_floor |
| a26 | description | low, (2, –) | no | Corn Exchange → "Corn Exchange structure" | below_floor | – | no | "St Cuthbert's Hall opening times" → below_floor |

How the 26 association questions break down:

- 7 hold both hops at A0.
- 5 of the other 19 are gated at confidence `none` (a01, a11, a19, a21, a23), as §A9.1 said.
- Of the 14 that remain:
  - LLMQ2 wrote a follow-up for 11 and answered empty for 3 (a04, a15, a16).
  - **Its search found the gold target for 8** (a05, a08, a10, a12, a13, a17, a20, a25), with r2
    from −0.10 to −1.65.
  - At the frozen floor of 0.0, every one of the 8 stopped at `below_floor`.
  - For 3 (a07, a09, a26) the target was not among q2's candidates.

On research dev, in the same run configuration, the four wins had r2 from 0.42 to 1.08 (I3, the
frozen rd run).

## Reproduction of the selected iteration (P9.5)

- **Research dev:** F-rd-LLMQ2's 182 lists equal I3's in sources, chunk ids, scores, relevance,
  `via` and text. The 4 changed replies (rd-p06, rd-o01) didn't change a decision that inserts.
  **Reproduced.**
- **v0.7 dev:** 1 of 77 lists differs from I3's (dev-035).
  - I3's reply there was "Saltmarsh Traders game ending", a false insert.
  - With identical request bytes, the frozen run's reply was empty, so no insertion: 0 false inserts
    where I3 had 1.
  - **Not reproduced exactly**, in the direction that helps rule 3.
- **DEV2 A0** reproduced A7's DEV2 A0 and the published baseline exactly (rule 1).

## The control, LLMQ2-7b (the frozen prompts with qwen2.5:7b)

With A7's prompts, qwen2.5:7b wrote no follow-up on DEV2 (0 of 78; A7). With A9's frozen prompts
it wrote one for 37 of the 78 searches past the gates (K = 5): 33 of 62 on research dev and 33 of 72
on v0.7 dev.

It inserted on DEV2 c10 (K = 5 and 10) and a09 (K = 10), all non-gold, and on research dev a12, c08
and d08, all non-gold. Its association net is 0 on DEV2 and on research dev. It has no lost
question anywhere and no false insert on an unanswerable.

So the prompts alone took the 7B model from never searching to searching about as often as the
14B model. The 7B searches still won nothing. On research dev's four qwen3:14b wins, the 7B model
wrote no search for a19, a20 or a26. For a18 its "Vale of Tarrow Water Board agreement renewal"
found the target at q2 rank 2, with r2 −0.20, below the floor; qwen3:14b's query, with "date",
found it at rank 1 with r2 0.42.

## Costs and latency

Frozen stage, every LLM call on the GPU:

| run | LLMQ calls | prompt / generated tokens | LLM min | LLMQ call ms p50 / p95 (K = 5) | per call: prompt / generated tokens |
|---|---:|---|---:|---|---|
| F-rd-LLMQ2 | 124 | 144,772 / 1,424 | 1.09 | 543 / 898 | 1,168 / 11.5 |
| F-rd-LLMQ2-7b | 124 | 143,700 / 1,579 | 1.11 | 539 / 893 | 1,159 / 12.7 |
| F-v7-LLMQ2 | 72 | 92,524 / 723 | 0.75 | 531 / 927 | 1,285 / 10.0 |
| F-v7-LLMQ2-7b | 72 | 91,948 / 890 | 0.72 | 440 / 975 | 1,277 / 12.4 |
| F-dev2-LLMQ2 | 156 | 169,938 / 1,794 | 1.33 | 514 / 884 | 1,089 / 11.5 |
| F-dev2-LLMQ2-7b | 156 | 168,690 / 1,964 | 1.36 | 429 / 927 | 1,081 / 12.6 |
| total | **704** | **811,572 / 8,374** | **6.4** | | |

- **Overheads:** 2 calls for the request-bytes check, and 6 model loads without generation. The wall
  time was 16:14:57–16:47:55 (33 min).
- **Latency per process** (`search -n 5`, p50 / p95, wall clock including process start):
  - DEV2: A0 617 / 668 ms, LLMQ2 1,267 / 1,766 ms (+650 ms at p50), LLMQ2-7b 1,199 / 1,782 ms;
  - research dev: A0 659 / 716, LLMQ2 1,290 / 1,841 (+631);
  - v0.7 dev: A0 636 / 711, LLMQ2 1,350 / 1,897 (+714).
  - The LLMQ call itself takes about 0.5 s at p50 (DEV2 514 ms). The second retrieval and the
    reranking of its candidates take the rest.
- **A9 in total:**
  - development (log): about 8,080 calls, 8.8 M prompt and 0.20 M generated tokens, 147 min of LLM
    time;
  - this stage: 706 calls, 0.81 M prompt tokens, 6.4 min;
  - together about 8,790 LLM calls, 9.6 M prompt tokens and 153 min of LLM time, all on the GPU.
- **The 2 × 2 of prompts and model size, as far as measured.**
  - Dream, research dev, statements kept of 573 pairs:
    - A7's prompts: 0 (qwen2.5:7b, A7), 219 (qwen2.5:14b, D0-1), 330 (qwen3:14b, D0-2);
    - `a9-p1`: 181 (qwen2.5:14b, I1), 244 (qwen3:14b, I2);
    - A9's prompts with the 7B model weren't measured for the dream, because DREAM2-7b went with
      DREAM2.
  - LLMQ, follow-ups written on DEV2 (K = 5):
    - A7's prompts: 0 of 78 with qwen2.5:7b (A7); not measured with a 14B model;
    - A9's frozen prompts: 37 of 78 with qwen2.5:7b and 31 of 78 with qwen3:14b.

## Predictions (§A9.11): held or not

| # | prediction (short) | outcome | held? |
|---|---|---|---|
| P9.1 | D0: both 14B models still `NONE` on ≥ 80% of pairs; neither writes statements for more than half the gold pairs | `NONE` on 54% (qwen2.5:14b) and 37% (qwen3:14b); gold pairs kept 10 of 14 and 15 of 15 | **no** |
| P9.2 | I1/I2: `same = "yes"` on 15–50% of pairs; kept 5–25% (30–140); commonest drop C3 or the verification | `yes` on 41% (I1) and 55% (I2); kept 181 and 244 (32%, 43%); commonest drop the verification (rejected 18 and 20) | partly: I1's `yes` rate and the drop held; I2's `yes` rate and both kept counts did not |
| P9.3 | frozen DREAM2 model qwen2.5:14b; both arms on one model | DREAM2 was not frozen; only LLMQ2 froze (qwen3:14b) | **no** (no DREAM2 freeze) |
| P9.4 | 4–6 full iterations, 8–20 probes; DREAM2 meets the gate ~45%, LLMQ2 ~40%, both stop ~35% | 3 iterations, 4 probe configurations; DREAM2 stopped, LLMQ2 met the gate | **no** (the counts were below both ranges) |
| P9.5 | frozen research-dev and v0.7-dev runs reproduce the selected iteration's hit lists exactly | research dev exactly; v0.7 dev differs on 1 of 77 (dev-035) | **no** |
| P9.6 | DEV2's candidate list equals A7's 444 pairs | no DEV2 dream ran. The store's 146 chunk texts equal A7's | not tested |
| P9.7 | DREAM2 DEV2 precision 0.80–0.97 | DREAM2 not run | not tested |
| P9.8 | DREAM2 DEV2 net 0 to +5 | DREAM2 not run | not tested |
| P9.9 | DEV2 false inserts: LLMQ2 0–4 of 15; rule 3 stops LLMQ2 ~40% | LLMQ2 0 of 15; rule 3 didn't fire | **yes** for LLMQ2's range; DREAM2 not tested |
| P9.10 | LLMQ2 follow-ups for 30–80% past the gates; DEV2 assoc. net 0 to +5, point +2; loses 0–3 outside association | 31/78 = 40% (DEV2), 42% (research dev), 31% (v0.7 dev); net **0**; 0 lost | **yes** (net at the bottom of its range, not the point) |
| P9.11 | pass the dev bar: DREAM2 ~10%, LLMQ2 ~10%; "likeliest single outcome: neither arm passes" | neither passes: DREAM2 stopped in development, LLMQ2 at rule 4 | **yes** (the likeliest single outcome) |
| P9.12 | controls: statements on 5–30% of pairs; DEV2 net 0 to +2; LLMQ2-7b follow-ups for 10–60% past the gates | DREAM2-7b not run; LLMQ2-7b net 0, follow-ups 37/78 = 47% | **yes** for LLMQ2-7b; statements not tested |
| P9.13 | 14B dream 10–45 min per dev split, 450–1,000 calls, 0.4–1.5 M prompt tokens; LLMQ2 adds +0.8 to +3 s to `search -n 5` p50; development 5–15 GPU hours | research-dev dreams 16.6–22.7 min, 772–837 calls, 0.97–1.11 M tokens; v0.7 dreams 8.4–10.8 min, 437–497 calls, 0.59–0.66 M; LLMQ2 adds +0.63 to +0.71 s; development about 2.5 h of LLM time (3.8 h wall) | partly: research-dev dreams held; v0.7 dreams at or below the low end; LLMQ2's latency and development's GPU hours **no** (both lower) |
| P9.14 | SEALED2 given a dev pass | no dev pass, no SEALED2 run | not tested |

## What this does and doesn't show

- **A9's frozen LLMQ2 gives no DEV2 gain.** At the frozen configuration it changed no DEV2 metric,
  and the post hoc caveat makes even that weaker evidence than a pre-registered run would be. Its
  research-dev +4 was a development result on the split it was chosen on. On DEV2 it was 0.
- **The model's search was often right on DEV2; the gate stopped it.** For 8 of the 14 reachable
  failing association questions, the follow-up search named the right entity and the gold target
  came back among q2's candidates. Every time, the reranker scored the target against q2 below the
  frozen floor of 0.0. On research dev the wins cleared it (r2 0.42 to 1.08).
- **No a5 result can be read from this.** Whether `a5`'s floor (−1.6) would have let some of the 8
  through is not known: six of the eight r2 values are above −1.6, but the margin over ℓ_ref and the
  trial order also decide. The question can't be asked of DEV2 either:
  - the gate was chosen in development, where `a5` gave LLMQ2 2–3 false inserts on the 15
    research-dev unanswerables and 8–10 on v0.7 dev;
  - §A9.8 allows no second gate and no second DEV2 run.
- **The prompts changed what the models do. The mechanisms still didn't pass.** A7's 7B model never
  searched. A9's prompts made both models search on 31–47% of the questions past the gates, and
  D0 showed the 14B models write dream statements even with A7's prompts. Neither mechanism reached
  its dev bar: DREAM2 never met the development gate (its false inserts and its wins have the same
  logits), and LLMQ2's research-dev wins didn't carry over to DEV2.
- **What doesn't follow:**
  - Nothing here says LLM follow-up queries or LLM dreaming can't help association recall in SAGE.
  - DEV2 is no longer a clean decision split for this question: A7 and A9 have both been decided on
    it.
  - A new attempt would need a fresh registration and a decision split that neither A7 nor A9 has
    touched. SEALED2 is still unopened.

## Files

- In this commit:
  - this note;
  - `eval/research2/a9_capture_proxy.py`, the request-bytes check.
- Already committed: the registration, the development log, the freeze note, `a9_dev2.py` (the rules,
  unchanged since the freeze) and `a9_harness.py`.
- Not committed (git-ignored, `/tmp`):
  - results and device records: `/tmp/sage-r5d-eval/res/F-*.json`, `F-*.device.json`;
  - logs: `/tmp/sage-r5d-eval/logs/F-*` (harness output, `uptime`, the model loads);
  - the frozen stage's scripts, manifests, reports, `compare.py` output, the DEV2 chunk dump and gold,
    and the request-bytes captures (`thinkcheck/`): `/tmp/sage-r5d-eval/frozen/`;
  - the kept A0 sandboxes listed above.
