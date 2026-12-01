# Amendment A7 on dev: LLM dreaming (DREAM-LLM) and one LLM follow-up query (LLMQ)

Dev only: research eval v2's dev split (DEV2, `eval/research2/dev`, 99 questions), research dev
(`eval/research/dev`, 91) and v0.7 dev (`eval/dev`, 77). The new sealed split
`~/sage-eval-sealed/research2-test` was **not** opened; the spent sealed splits were not read. The
registration is [`docs/research/amendment-A7-llm-dream.md`](../../../docs/research/amendment-A7-llm-dream.md)
(§A7.1–§A7.13 at `4fb6ba7`, the readings note §A7.14 with the code at `05bf424`). This note is the
dev part of the note §A7.12 calls `a7-llm-dream.md`. Every decision below follows §A7.9's rules
literally.

## Result

**Neither mechanism changed a single hit list.** qwen2.5:7b (temperature 0, seed 20261201, on the
GPU) answered `NONE` to almost every registered prompt it was given:

- **DREAM-LLM:** each dream read every candidate pair; the 800-call budget never bound.
  - **DEV2:** 444 pairs. 443 replies were `NONE` and 1 was a sentence without the `STATEMENT:`
    prefix (`unparsed`), so **0 statements were kept**. The 444 pairs include the gold pair of 15
    of the 26 association questions, 9 of them among the 14 reachable ones.
  - **Research dev:** 573 of 573 replies `NONE`, 0 kept.
  - **v0.7 dev:** 372 of 373 replies `NONE`. One statement was kept (from a dense pair). It acted
    only as a *note* on 3 questions, whose two chunks were already returned, and inserted nothing.
- **LLMQ:** the model answered `NONE` to every follow-up prompt, so no follow-up query was ever
  issued and nothing was inserted:
  - DEV2: 78 of 78 questions that pass the gates (GI0, GI1), in all 234 calls of the run (`search
    -n 5`, `search -n 10` and `ask`);
  - research dev: 62 of 62, 124 calls;
  - v0.7 dev: 72 of 72, 72 calls.
- **BOTH:** its dreams equal DREAM-LLM's, and its LLMQ calls equal LLMQ's. On every split its hit
  lists equal LLMQ's and A0's.

Every hit list of every arm equals A0's, in every phase, on all three splits. So association
`all_hops@5` is net **0** of 26 for every arm on DEV2, against a bar of +4. No arm passes dev,
nothing is frozen, and SEALED2 is not opened.

| rule (§A7.9) | DREAM-LLM | LLMQ | BOTH |
|---|---|---|---|
| 1. K14-A7 (bugs) | no bug found. The plain path reproduces all three reference sets (research dev once the run's date matches the reference's; see rule 1). NULL, the drift control and every "before" phase equal A0. `knowledge.bin` is untouched. A second dream makes 0 calls and writes the same bytes. Two dreams send identical request bytes and get identical replies | same | same |
| 2. precision ≥ 0.90 (DEV2) | **not defined**: 0 kept statements, precision 0/0. The audit file is empty, committed before the results were read (`81b4998`) | – | BOTH's dream kept the same empty set (same `set_hash`) |
| 3. false inserts (≥ 2/15, ≥ 2/15, ≥ 4/77) | 0, 0, 0: does not fire | 0, 0, 0: does not fire | 0, 0, 0: does not fire |
| 4. DEV2 association net ≥ +4 and no lost question | net **0** (+0/−0), 0 lost questions: **fails** | net **0**, 0 lost questions: **fails** | net **0**, 0 lost questions: **fails** |
| decision | **stops** (rule 4) | **stops** (rule 4) | **stops** (rule 4) |

Rule 2 cannot be met or missed when there is nothing to audit: no statement exists, so there is no
precision to compare with 0.90. DREAM-LLM stops on rule 4 whatever rule 2 would have said. Rule 3
never had an insertion to count, so the single tightening (`a5-tight`) was not run. Rule 5 (the
freeze) and rule 6 (SEALED2) apply only to arms that pass dev, and there are none. Under rule 7 no
further amendment follows in this round.

**Answers** (DEV2 is the only split with answers). No answer prompt carried an inference note,
because DEV2 has no memory. The answer metrics still moved by 1 or 2 questions in some runs, while
retrieval and prompts were the same as A0's. That is Ollama nondeterminism, documented under
"Answers" below, and not an effect of either mechanism.

## What was run

- **Code.** The pre-registration is `4fb6ba7` and the code is `05bf424` (with the §A7.14 readings
  note). Two further commits come before the first A7 number:
  - `0fa915e`, a harness change that stores the research build's `cube` object for search and ask
    in non-quiet records. It changes no scoring. Without it, decisions that leave no hit behind
    (`noted`, LLMQ's `none`, `llm_error`) would be invisible on DEV2.
  - `81b4998`, the DEV2 audit.

  This commit adds the analysis scripts (`a7_dev.py`, `a7_chunks.py`, `a7_det.py`,
  `a7_harness.py`, `a7_rebuild_requests.py`, `a7_shift_clock.c`), the v0.7 sample audit and this
  note.
- **Binary.** Built with `CARGO_TARGET_DIR=/tmp/sage-build-r4d cargo build --release --locked
  --features cube,bundled-models --bin sage-cli`, real `HOME`, rustc 1.99.0, one cargo command at a
  time. The code stage built it from `05bf424`'s tree; this stage's identical command was a no-op
  at 07:45 (no source changed since).
  - `sage 0.8.0-dev`, 231,380,288 bytes, sha256
    `2c63fb5bc0492e8101c69db4c6da573372a31d29880c89b475f092226d3a9adf`.
  - Copied to `/tmp/sage-r4d-eval/bin/sage-cli` and run from there.
  - `sage-cube-oracle` was built the same way but not used, because it refuses non-`/tmp/sage-r2-*`
    sandboxes. Chunk dumps come from `a7_chunks.py`, which reads `knowledge.bin` directly. Its
    output was checked against every stored hit: 1,485 of 1,485 DEV2 hit texts are prefixes of the
    dumped chunk with that id.
- **LLM.**
  - Ollama 0.21.0 at `http://localhost:11434`.
  - `qwen2.5:7b`, digest `845dbda0ea48ed749caafd9e6037047aa19acfcfd82e704d7ca97d631a0b697e`, Q4_K_M.
  - `/tmp/sage-r4d-llm.toml` exactly as in §A7.2: temperature 0.0, seed 20261201, timeout 120 s,
    `[memory] corrections = false`.
  - Options sent: `{temperature 0.0, num_ctx 8192, seed 20261201}`, `think` unset. `num_predict` was
    120 for generation, 48 for LLMQ and 400 for answers.
  - Prompts sha256 (dream) `b6b2005ad5006a92c692ff786c00e3be06e9db89fd86d067a37850fbfae3fb7c`.
- **Device: the GPU (RTX 4070 Ti, 12 GB) in every record of every run.** The records are
  `meta.llm_device` per DEV2 phase, `a7_device.py` before and after every run, and the dream
  digests' first and last call. Each shows `qwen2.5:7b` either fully in VRAM (`size_vram` = `size`
  = 5.34 GB) or not loaded (before a run's first call, or after Ollama's idle unload). No record
  shows the CPU or a split. No run changed device, so no run is invalid on that ground.
  - Another project used the same Ollama server during the runs: its `nomic-embed-text` was loaded
    next to qwen2.5:7b at some snapshots.
  - qwen2.5:7b itself was unloaded and reloaded at times by Ollama's idle timeout, for example
    between two dreams of the determinism test.
- **Machine.** i7-13700KF (24 threads), 46 GB, shared. The 1-minute load was about 5 to 55 during the
  runs, from other projects' jobs (cargo builds among them). Runs went one at a time, with `uptime`
  recorded before and after each (`/tmp/sage-r4d-eval/logs/*.uptime`).
- **Sandboxes.**
  - DEV2: `/tmp/sage-r4d-eval2-*` (`--sandbox-prefix`).
  - Research dev and v0.7 dev: `/tmp/sage-r4d-rd-*` and `/tmp/sage-r4d-v7-*`. Those two harnesses
    take no prefix, so `a7_harness.py` gives them A7's (§A7.12); nothing else changes.
  - The determinism test: `/tmp/sage-r4d-det-dev2-{a,b}`.
  - Every sandbox has `HOME = SAGE_HOME` and `.sage -> .`. `~/.sage` was never opened.
- **References for rule 1** were copied read-only from the main checkout (git-ignored there) to
  `/tmp/sage-r4d-eval/refs/`:
  - `dev-answers-20261130-091823.json`, sha256 `d1b75d1f…`;
  - `dev-v07-20261129-204505.json`, sha256 `451132a0…`;
  - R3's gold chunk ids `cube-R3-gold-{rd,v7}.json`.
- **Gold chunks.**
  - DEV2: `a7_chunks.py gold` over the chunk dump of the A0 r1 sandbox (146 chunks, 73 sources; every
    question's spans found).
  - Research dev and v0.7 dev: R3's files. Chunk ids are checked below.

### Commands

From the worktree. `run.sh KIND NAME ARGS` wraps one harness run in `a7_device.py` (device
snapshots) with `uptime` before and after:

- `dev2`: `python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin $SAGE --config
  /tmp/sage-r4d-llm.toml --answers --ollama-url http://localhost:11434 --sandbox-prefix sage-r4d-eval2-
  --no-model-cache --dream-timeout 28800 --out …`
- `rd`: `python3 eval/research2/a7_harness.py rd sage-r4d-rd- --split-dir eval/research/dev --sage-bin
  $SAGE --config /tmp/sage-r4d-llm.toml --no-model-cache --variant-map eval/research2/a7-variants.json
  --dream-timeout 28800 --out …`
- `v7`: `python3 eval/research2/a7_harness.py v7 sage-r4d-v7- --split-dir eval/dev --sage-bin $SAGE
  --config /tmp/sage-r4d-llm.toml --no-model-cache --dream-timeout 28800 --out …`

```sh
V="--variant-map eval/research2/a7-variants.json"; REF="--reference dev2-A0-r1.json"
run.sh dev2 dev2-A0-r1 --keep-sandbox
run.sh dev2 dev2-A0-r2
run.sh dev2 dev2-DREAM-LLM $V --variant a7-dream-llm --dream $REF --keep-sandbox
python3 eval/research2/a7_det.py --src <dev2-A0-r1 sandbox> --name dev2 --questions eval/research2/dev/questions.jsonl \
    --sage-bin $SAGE --config /tmp/sage-r4d-llm.toml --a0 dev2-A0-r1.json --out det-dev2.json
run.sh dev2 dev2-LLMQ $V --variant a7-llmq $REF
run.sh dev2 dev2-BOTH $V --variant a7-both --dream $REF --keep-sandbox
run.sh dev2 dev2-NULL $V --variant a7-null --dream $REF --keep-sandbox
run.sh dev2 dev2-NULL-ctl $V --variant a7-dream-llm --dream-null $REF
run.sh rd rd-A0 --keep-sandbox
run.sh rd rd-DREAM-LLM --variant a7-dream-llm --dream --keep-sandbox
run.sh rd rd-LLMQ --variant a7-llmq
run.sh rd rd-BOTH --variant a7-both --dream --keep-sandbox
run.sh rd rd-NULL --variant a7-null --dream --keep-sandbox
run.sh rd rd-NULL-ctl --variant a7-dream-llm --dream-null
C="--search-arg=--cube --search-arg=--cube-arm"; G="--search-arg=--cube-gate --search-arg=a5"
D="--dream --dream-arg=--no-bridges --dream-arg=--llm --dream-arg=--infer"
run.sh v7 v7-A0 --keep-sandbox
run.sh v7 v7-DREAM-LLM $D $C --search-arg=infer $G --keep-sandbox
run.sh v7 v7-LLMQ $C --search-arg=llmq $G
run.sh v7 v7-BOTH $D $C --search-arg=infer-llmq $G --keep-sandbox
run.sh v7 v7-NULL $D --dream-arg=--infer-no-store $C --search-arg=infer $G --keep-sandbox
# rule-1 diagnostic: research dev A0 with the wall clock one day back (notes dated as in A5's reference)
gcc -shared -fPIC -O2 -o shift_clock.so eval/research2/a7_shift_clock.c -ldl
LD_PRELOAD=$PWD/shift_clock.so SHIFT_SECONDS=86400 run.sh rd rd-A0-date20261130 --keep-sandbox
# analysis
python3 eval/research2/a7_rebuild_requests.py --chunks chunks.jsonl --calls <dream sandbox>/cube.infer.jsonl
python3 eval/research2/a7_chunks.py dump --store <sandbox>/knowledge.bin --out chunks.jsonl     # per split
python3 eval/research2/a7_chunks.py gold --chunks chunks.jsonl --questions <split>/questions.jsonl --out gold.json
python3 eval/research2/a7_dev.py report --manifest manifest.json --out-json report.json
python3 eval/research2/a7_dev.py tables --report report.json
```

The DEV2 audit order (§A7.8) was kept:

1. The DEV2 DREAM-LLM run wrote its stdout and results to files.
2. Its kept sandbox gave `sage cube inferences --json --text` (empty), the dream digest
   (`cube.dreams.jsonl`) and the side file (`cube.infer.jsonl`).
3. The audit was committed (`81b4998`), and only then were the run's stdout and results opened.

BOTH's dream digest was checked the same way before BOTH's results were read. Its memory set is the
same (empty, `set_hash d8ce428f63c0605a`), so no second audit was needed.

**Runs** (2026-12-01, one at a time, every exit status 0; 1-minute load at start → end):

| run | start–end (CST) | load | | run | start–end | load |
|---|---|---|---|---|---|---|
| dev2 A0 r1 | 07:49–07:55 | 15 → 46 | | rd A0 | 09:33–09:40 | 37 → 41 |
| dev2 A0 r2 | 07:55–08:02 | 46 → 25 | | rd DREAM-LLM | 09:40–10:03 | 41 → 47 |
| dev2 DREAM-LLM | 08:02–08:14 | 25 → 17 | | rd LLMQ | 10:03–10:13 | 47 → 17 |
| determinism test (dev2) | 08:14–08:23 | 13 → 19 | | rd BOTH | 10:13–10:22 | 17 → 15 |
| dev2 LLMQ | 08:23–08:31 | 19 → 25 | | rd NULL | 10:22–10:29 | 15 → 24 |
| dev2 BOTH | 08:31–08:47 | 25 → 25 | | rd NULL control | 10:29–10:35 | 24 → 32 |
| dev2 NULL | 08:47–09:03 | 25 → 45 | | v7 A0, DREAM-LLM, LLMQ, BOTH, NULL | 10:35–10:45 | 32 → 10 |
| dev2 NULL control | 09:03–09:33 | 45 → 37 | | rd A0, clock shifted to 2026-11-30 (rule 1 diagnostic) | 10:45–10:47 | 10 → 14 |

No run failed, timed out, or recorded an `llm_error`, and no run changed device, so no run was
repeated. Rule 3 never fired, so no `a5-tight` run was needed.

## Rule 1: K14-A7

| check (§A7.9 rule 1) | DEV2 | research dev | v0.7 dev |
|---|---|---|---|
| plain path against the published or A5 reference lists | A0 r1 and A0 r2 against `baseline-v0.8/dev-A0.json`: 198 of 198 lists identical (sources, chunk ids, order, and scores and relevance too) | against A5's `dev-answers-20261130-091823.json`: every list without a note is identical (1,206 of 1,206 non-note hits keep their score). The 74 lists that hold a note differ in the notes' scores, 29 of them also in order or membership. With the clock shifted to the reference's date, **182 of 182 lists are identical, with all 1,365 scores**. See below | against A5's `dev-v07-20261129-204505.json`: 77 of 77 identical (sources, text, scores) |
| DREAM-LLM "before" against A0 | 198 of 198 lists, 46 metrics: equal | 182 of 182, 24 metrics: equal | (the v0.7 harness has no "before" phase) |
| NULL after against before, and before against A0 | equal: every list (source, chunk id, score, relevance, `via`) and every metric | equal | NULL after its dream against A0: 77 of 77 equal, with scores |
| NULL control (`--dream-null`): after against before, and before against A0 | equal | equal | – |
| BOTH "before" against LLMQ (LLM noise if different) | equal | equal | – |
| plain search after a dream | 198 of 198 = A0 (determinism test) | – | – |
| `knowledge.bin` after a dream | the same sha256 through three dreams | – | – |
| a second dream: 0 calls, the same `INFR`/`IFEM`/`IFLX`/`IPRS`, the same `--cube` searches | yes: 444 pairs from the cache, 0 calls, 0.9 s | – | – |
| two dreams of one state in two sandboxes: request bytes, replies | 444 of 444 identical, 444 of 444 identical | – | – |
| the three harness dreams (DREAM-LLM, BOTH, NULL) | identical requests and replies (444) | identical (573) | identical (373 + 1 verification) |

**Research dev's reference and the run date.** v0.8 titles a note "Note from <local date>"
(`src/app.rs`), and the title is part of the text a chunk is embedded with. A5's reference was
learned on 2026-11-30 and this stage's runs on 2026-12-01. So every research-dev note (25 of 178
chunks) has a slightly different embedding, and only lists holding a note can differ.

To check that this explains the whole difference, A0 was re-run once on research dev under an
`LD_PRELOAD` shim that moves the wall clock back exactly one day (`a7_shift_clock.c`); its notes
were dated 2026-11-30. That run
reproduces the reference exactly: 182 of 182 lists, with sources, text, order and all 1,365 scores.

So the plain path is reproduced, and there is no bug. The arms on research dev were all learned on
2026-12-01 and are compared with this stage's own A0 from the same day. DEV2's published A0 was made
on 2026-12-01 too, and v0.7 dev has no notes.

**Determinism of the dream (DEV2).** `a7_det.py` copied A0 r1's `knowledge.bin` into two sandboxes
A and B, dreamt twice in A and once in B, and searched every DEV2 question after each dream in A:

- `knowledge.bin` keeps its sha256 through all three dreams.
- The second dream in A read all 444 pairs from the pair cache. It made **0 LLM calls** and wrote
  the same `INFR`, `IFEM`, `IFLX` and `IPRS` bytes.
- The `--cube --cube-arm infer` searches after the second dream equal those after the first: the
  same hit lists. The `cube` object is the same except for its dream counter `dreams` (1 → 2) and
  its timings. `a7_det.py`'s first version also compared those two fields, which made all 99
  searches "differ". The comparison now leaves them out, and the checks were recomputed from the
  saved searches (`--recheck`) without running anything again.
- The 198 plain searches after a dream equal A0 r1's lists.
- A's and B's dreams sent **identical request bytes for all 444 pairs**, and the replies were
  **identical for all 444**, with B's dream starting from an unloaded model.
- The three DEV2 harness dreams (DREAM-LLM, BOTH, NULL) are identical as well: the same 444
  requests, the same replies, the same outcome counts and the same `set_hash`.

So on this GPU and model digest the dream is deterministic at the reply level.

**Request bytes against the registration.** Every generation request of the three DREAM-LLM
dreams (444 + 573 + 373) was rebuilt independently, outside SAGE (`a7_rebuild_requests.py`), from
the split's chunk dump and the generation prompt as §A7.3 registers it. All **1,390 of 1,390**
match the recorded `request_sha256` byte for byte. The model saw the registered system message,
the registered user message, both rendered passages and the registered options, and it answered
`NONE`.

**LLMQ determinism.** Each DEV2 run with LLMQ made 234 LLMQ calls: 78 questions past the gates × (`search
-n 5`, `search -n 10`, `ask`). The LLMQ run and BOTH's before and after phases sent the same 234
request bytes and got the same 234 replies (all `NONE`). `ask`'s LLMQ request equals `search -n
10`'s for each question.

## DREAM-LLM: the dreams

| dream | candidate pairs (concept + dense) | budget bound | calls (generate + verify) | NONE | other outcomes | kept | stored | memory set_hash | tokens prompt / generated | LLM time (process) | device (first/last call) |
|---|---|---|---|---:|---|---:|---|---|---|---|---|
| dev2 DREAM-LLM | 444 (240 + 204; 68 groups; q90 0.652) | no | 444 + 0 | 443 | unparsed 1 | 0 | yes | d8ce428f63c0605a | 218,882 / 902 | 95 s (96 s) | GPU |
| dev2 BOTH | 444 (240 + 204; 68 groups; q90 0.652) | no | 444 + 0 | 443 | unparsed 1 | 0 | yes | d8ce428f63c0605a | 218,882 / 902 | 96 s (98 s) | GPU |
| dev2 NULL | 444 (240 + 204; 68 groups; q90 0.652) | no | 444 + 0 | 443 | unparsed 1 | 0 | no | d8ce428f63c0605a | 218,882 / 902 | 96 s (97 s) | GPU |
| rd DREAM-LLM | 573 (275 + 298; 60 groups; q90 0.607) | no | 573 + 0 | 573 | – | 0 | yes | d8ce428f63c0605a | 317,216 / 1,146 | 257 s (261 s) | GPU |
| rd BOTH | 573 (275 + 298; 60 groups; q90 0.607) | no | 573 + 0 | 573 | – | 0 | yes | d8ce428f63c0605a | 317,216 / 1,146 | 132 s (133 s) | GPU |
| rd NULL | 573 (275 + 298; 60 groups; q90 0.607) | no | 573 + 0 | 573 | – | 0 | no | d8ce428f63c0605a | 317,216 / 1,146 | 138 s (140 s) | GPU |
| v7 DREAM-LLM | 373 (80 + 293; 37 groups; q90 0.600) | no | 373 + 1 | 372 | kept 1 | 1 | yes | d6d4eca4ff01f1df | 217,163 / 776 | 92 s (93 s) | GPU |
| v7 BOTH | 373 (80 + 293; 37 groups; q90 0.600) | no | 373 + 1 | 372 | kept 1 | 1 | yes | d6d4eca4ff01f1df | 217,163 / 776 | 87 s (88 s) | GPU |
| v7 NULL | 373 (80 + 293; 37 groups; q90 0.600) | no | 373 + 1 | 372 | kept 1 | 1 | no | d8ce428f63c0605a | 217,163 / 776 | 87 s (88 s) | GPU |

Notes on the table:

- "LLM time" is the summed call time in the digest; the process time is in brackets.
- NULL's dream stores nothing (`--infer-no-store`), so its `set_hash` is the empty set's.
- The research-dev DREAM-LLM dream took twice as long as BOTH's and NULL's (257 s against 132–138
  s) for the same 573 calls. The 1-minute load was 41–47 during it and 15–24 during the other two.
- Every dream made 1 call per pair plus at most 1 verification. The time per pair is set by a
  prompt of about 490–560 tokens and a one-token reply.

The registered dream cost on the GPU was 6–30 min. The real cost was 1.5–4.5 min, because almost
every reply ended at `NONE`.

**Funnel (DEV2 association, diagnostic).** "Gold pair": a chunk holding the anchor span and a
chunk holding the target span. "R": §A7.1's 14 reachable questions.

| q | bridge | in R | A0: confidence, hop ranks @5 (anchor, target) | gold pair read: chunks, route, group | reply | kept | LLMQ q2 (K = 5) | all_hops@5 after |
|---|---|---|---|---|---|---|---|---|
| a01 | same-name |  | none, (–, –) | [72, 92] concept "Gideon Fairbrass" | NONE | 0 | gated | no |
| a02 | same-name |  | medium, (1, 3) | not a candidate | – | 0 | none | yes |
| a03 | same-name |  | medium, (1, 4) | [0, 28] concept "Brindle Farm" | NONE | 0 | none | yes |
| a04 | same-name | yes | medium, (1, –) | [5, 97] concept "Market Cross" | NONE | 0 | none | no |
| a05 | same-name | yes | medium, (1, –) | [19, 93] and [19, 132] concept "Corn Exchange" | NONE, NONE | 0 | none | no |
| a06 | same-name |  | low, (1, 3) | [49, 67] concept "Marisol Quarterman" | NONE | 0 | none | yes |
| a07 | same-name | yes | medium, (1, –) | [77, 126] concept "Kittiwake" | NONE | 0 | none | no |
| a08 | same-name | yes | low, (1, –) | [19, 34] concept "Lorcan Price" | NONE | 0 | none | no |
| a09 | first-full | yes | low, (1, –) | [67, 86] concept "Mondays" | NONE | 0 | none | no |
| a10 | first-full | yes | low, (2, –) | [18, 34] concept "Leonor Quarrie" | NONE | 0 | none | no |
| a11 | first-full |  | none, (1, –) | [9, 34] concept "Ruaridh Tennant" | NONE | 0 | gated | no |
| a12 | first-full | yes | low, (1, –) | [39, 62] concept "Maren Vardakis" | NONE | 0 | none | no |
| a13 | first-full | yes | medium, (1, –) | [58, 69] concept "Yusra Danjuma" | NONE | 0 | none | no |
| a14 | alias |  | low, (1, 5) | not a candidate | – | 0 | none | yes |
| a15 | alias | yes | low, (1, –) | not a candidate | – | 0 | none | no |
| a16 | alias | yes | low, (1, –) | [33, 52] concept "Arlo" | NONE | 0 | none | no |
| a17 | alias | yes | medium, (1, –) | not a candidate | – | 0 | none | no |
| a18 | alias |  | low, (1, 5) | not a candidate | – | 0 | none | yes |
| a19 | role |  | none, (1, –) | not a candidate | – | 0 | gated | no |
| a20 | role | yes | medium, (1, –) | not a candidate (2 gold pairs) | – | 0 | none | no |
| a21 | role |  | none, (–, 1) | [71, 77] concept "Wrenfield Academy" | NONE | 0 | gated | no |
| a22 | role |  | medium, (1, 5) | not a candidate | – | 0 | none | yes |
| a23 | description |  | none, (1, –) | not a candidate | – | 0 | gated | no |
| a24 | description |  | none, (5, 4) | [54, 70] dense | NONE | 0 | gated | yes |
| a25 | description | yes | low, (1, –) | not a candidate | – | 0 | none | no |
| a26 | description | yes | low, (2, –) | not a candidate | – | 0 | none | no |

The budget didn't bind, so every candidate pair was read: "not a candidate" means that neither
route proposed the gold pair. The routes found the gold pair for 15 of 26 questions: 9 of the 14 in
R, which are a04, a05, a07, a08, a09, a10, a12, a13 and a16. The concept route missed a17 (§A7.1's
"possibly": the shared surname "Ashcombe" gave no candidate pair). Of the alias, role and description
questions in R it reached only a16, where "Arlo" occurs in both passages. The dense route found one
gold pair, a24's, which is outside R. A pair can sit under another group than its bridge name,
because a pair reached through several groups is kept under the group with the higher IDF: a09's
"Samir" pair is filed under "Mondays".

Every gold pair the routes found was read, and every one came back `NONE`. That includes the
amendment's own motivating shape: a09's pair [67] "Samir Belkacem joined Pellucid in 2024 as a
backend developer …" with [86] "Both squads are coached by Samir …". It also includes same-name
pairs such as a07 ("Kittiwake" in both passages) and a08 ("Lorcan Price" in both). The only
non-`NONE` reply in the DEV2 dream (pair [3, 28], Brindle Farm) was a well-formed sentence
without the `STATEMENT:` prefix: "Brindle Farm supplies Flourish bakery and coffee with its
stone-ground flour." C1 registers that as `unparsed`, so it was not verified or kept. It would only
have needed passage B (flag `T`).

**Precision (rule 2).** DEV2 kept 0 statements, so `a7-dev2-inference-audit.jsonl` is empty and
precision is 0/0, undefined. The registered samples of min(40, kept) statements (no rule):

- research dev kept 0, so there is no sample;
- v0.7 dev kept 1, and it was audited (`a7-v7-inference-audit.jsonl`). The statement: "Aunt Ilona
  makes six walnut rolls (bejgli) every December, four with walnuts and two with poppy seed." It
  comes from pair [106, 172]: the letter titled `letter-from-aunt-ilona`, and the recipe note "Ilona
  makes six rolls every December, four with walnut and two with poppy seed".
  - Label **S** with flag **T**: every fact is in B, and A adds only "Aunt".
  - The link holds: the store has one Ilona, Ilona Varga, whose niece Zsofia typed the recipes; the
    letter is to "Zsofi".
  - Precision on this sample is 1/1. It was labelled after the v0.7 dev results had been read; no
    rule uses it.

## LLMQ

| split, arm | searches with an LLMQ call (K = 5 / 10) | stopped at the gate | replies `NONE` | `QUERY:` | unparsed | llm_error | inserted | LLMQ call ms p50 / p95 (K = 5) | prompt tokens per call |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|
| dev2 LLMQ | 78/78 | 21 | 78 | 0 | 0 | 0 | 0 | 238 / 343 | 541 |
| dev2 BOTH | 78/78 | 21 | 78 | 0 | 0 | 0 | 0 | 235 / 293 | 541 |
| rd LLMQ | 62/62 | 29 | 62 | 0 | 0 | 0 | 0 | 260 / 807 | 619 |
| rd BOTH | 62/62 | 29 | 62 | 0 | 0 | 0 | 0 | 260 / 351 | 619 |
| v7 LLMQ | 72 | 5 | 72 | 0 | 0 | 0 | 0 | 249 / 350 | 737 |
| v7 BOTH | 69 | 5 | 69 | 0 | 0 | 0 | 0 | 249 / 375 | 727 |

On research dev and v0.7 dev there are no answers, so LLMQ runs only in the searches: two per
question on research dev (K = 5 and 10) and one on v0.7 dev (K = 5). On v0.7 dev BOTH made 3 fewer
calls than LLMQ: its single memory acted as a note on dev-015, dev-033 and dev-069, so LLMQ was
`skipped` there (§A7.6). All LLMQ runs sent identical request bytes and got identical replies across
arms and phases: DEV2 234 of 234 (LLMQ against BOTH before and after), research dev 124 of 124, and
v0.7 dev 69 of 69 in common.

On DEV2, 21 questions are stopped at the gate, so no LLM call is made for them:

- 13 have plain confidence `none` (GI0): the 6 unanswerables search abstains on (u06, u08, u12, u13,
  u14, u15) and 7 answerable questions (a01, a11, a19, a21, a23, a24, o05);
- 8 are topic questions (GI1: ts1–ts8).

Each of the other 78 questions made one call per search and one per `ask`, and every reply was
`NONE`. Example (a09, "Which company employs the person who coaches
the J14 and J16 squads?"): the five sources were [86] (the junior squads "coached by Samir"),
[76], [77], [4] and [54]. The passages don't name Samir's employer, which is exactly the case the
prompt asks for a `QUERY:` line on, and the model replied `NONE`.

## Retrieval against A0 (paired, per question)

| split, arm (phase) | association all_hops@5: wins / losses (net) | all_hops@10 | lost questions (K = 5 and 10) | insertions @5 | false inserts @5 (unanswerable) | notes | hit lists ≠ A0 |
|---|---|---|---|---:|---|---:|---:|
| dev2 DREAM-LLM (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| dev2 LLMQ (main) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| dev2 BOTH (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| dev2 NULL (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| dev2 NULL-ctl (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| rd DREAM-LLM (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| rd LLMQ (main) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| rd BOTH (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| rd NULL (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| rd NULL-ctl (after) | +0 / −0 (+0) | +0 / −0 (+0) | 0 | 0 | 0 (0) | 0 | 0 |
| v7 DREAM-LLM (v7) | – | – | 0 | 0 | 0 (0) | 3 | 0 |
| v7 LLMQ (v7) | – | – | 0 | 0 | 0 (0) | 0 | 0 |
| v7 BOTH (v7) | – | – | 0 | 0 | 0 (0) | 3 | 0 |
| v7 NULL (v7) | – | – | 0 | 0 | 0 (0) | 0 | 0 |

- The per-question comparisons were computed per split by the analysis: `a7_dev.py report`, with
  `run_eval2.paired` on DEV2 and `cube_a3.rd_compare` / `v7_compare` on the other two.
- **Every paired retrieval metric of every arm**, on every split and at K = 5 and 10, has 0 wins
  and 0 losses, a bootstrap CI on the delta of [0, 0] (2,000 resamples; seed 20261201 on DEV2,
  20261130 on research dev), and for 0/1 metrics an exact McNemar p of 1.0. Retrieval differs in no
  list, so the per-question win and loss lists are all empty: no question was won or lost anywhere.
  Answer metrics are under "Answers".
- **The DREAM-LLM and BOTH before/after comparisons** (the "dreaming makes SAGE smarter" design, run
  here on dev) show 0 questions improved and 0 worsened in any retrieval metric on DEV2 and research
  dev. The same holds for NULL and the NULL control.
- **v0.7 dev notes.** The single v0.7 memory (Aunt Ilona's bejgli, pair [106, 172]) was judged on
  dev-015, dev-033 and dev-069. Both its chunks were already returned there, so it acted as a *note*
  (r = −1.27, −1.29 and −1.21, above the −1.6 floor). A note changes no hit, and v0.7 dev has no
  answers, so it reached no prompt.
  - dev-069 is a near-miss unanswerable ("What is the population of Szentmarot …?"): **one note on
    an unanswerable** on v0.7 dev, counted and reported as §A7.8 asks. It is not a false insert,
    because no chunk was added.
  - On 2 more questions the memory was judged below the floor.
- **False inserts:** 0 under either definition, on every split, for every arm. There was no
  insertion to count.

## Answers (DEV2, qwen2.5:7b, temperature 0)

Every arm's answer retrieval equals A0's. No note was ever added: `cube.inference.note` is
`no_memory` for all 99 asks of every inference arm. LLMQ's `ask` made one more LLM call per question past
the gate, and every reply was `NONE`. So, by construction (the readings note's item 13, tested), each
arm sent A0's answer prompts. Answer counts per run (association `answer_acc` first in §A7.8; it is
3 of 26 everywhere):

| metric (n) | A0 r1 | A0 r2 | DREAM-LLM before | DREAM-LLM after | LLMQ | BOTH before | BOTH after | NULL before | NULL after | NULL ctl before | NULL ctl after |
|---|---|---|---|---|---|---|---|---|---|---|---|
| association answer_acc (26) | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| correction-true answer_new_only (16) | 9 | 9 | 9 | 9 | 9 | 9 | 9 | 8 | 9 | 9 | 9 |
| correction-trap answer_orig (16) | 16 | 16 | 16 | 16 | 15 | 15 | 15 | 16 | 16 | 16 | 16 |
| still-true answer_acc (12) | 12 | 12 | 12 | 12 | 12 | 12 | 12 | 12 | 12 | 12 | 12 |
| topic-summary answer_fact_coverage (8) | 0.494 | 0.494 | 0.494 | 0.438 | 0.479 | 0.479 | 0.479 | 0.479 | 0.438 | 0.438 | 0.438 |
| one-shot answer_acc (6) | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 |
| unanswerable ask_abstain (15) | 15 | 15 | 15 | 14 | 14 | 14 | 14 | 14 | 14 | 14 | 14 |
| answerable ask_false_abstention (84; lower is better) | 20 | 20 | 20 | 19 | 21 | 21 | 21 | 20 | 19 | 19 | 19 |

**Answer text falls into four groups of identical runs.** Within a group, all 99 answers are
identical; between groups they differ:

1. A0 r1, A0 r2 and DREAM-LLM before (07:51–08:08).
2. DREAM-LLM after, NULL after, NULL control before and NULL control after (08:09–08:14 and
   08:55–09:33). The NULL control had no dream and made no other LLM call between its asks, so a
   dream is not what moves a run into this group.
3. LLMQ, BOTH before and BOTH after: the asks are interleaved with LLMQ calls.
4. NULL before (08:48–08:53), alone.

Groups 2 and 3 differ from group 1 on 22 answer texts each, and group 4 on 14. Each group lines
up with what the Ollama server did just before:

- group 1 runs from a freshly loaded model, with nothing but asks;
- group 2 starts after a 444-call dream (DREAM-LLM after, NULL after) and carries on into the NULL
  control, which ran right after NULL;
- group 3 has LLMQ calls between its asks;
- group 4 ran right after BOTH's LLMQ run.

The groups don't follow the arm's retrieval, which is the same everywhere. So at temperature 0 with
a fixed seed, identical answer prompts gave different text depending on the server's earlier
requests. The mechanism inside Ollama was not isolated: prompt-cache or slot reuse is plausible, and
so is a model reload while another project's `nomic-embed-text` was loaded on the same GPU. The
dream replies (one token, `NONE`) and the LLMQ replies were stable throughout (rule 1).

Scored answer changes against A0 r1, all inside this noise:

- **Group 2** (DREAM-LLM after, NULL after, NULL control):
  - c13 now gives the new value only; c10 now also gives the stale value;
  - ts4 and ts6 each lose a key fact;
  - u07 is no longer counted as abstained: it says "I don't know … The information provided is
    about Route 7, not Route 9 [4][5]";
  - a18 is no longer abstained, so false abstentions go 20 → 19.
- **Group 3** (LLMQ, BOTH):
  - c13 and c10 change as in group 2;
  - x12 abstains, so `answer_orig` goes 16 → 15 and false abstentions 20 → 21;
  - ts1 gains a key fact and ts4 loses one;
  - u07 changes as in group 2.
- **Group 4** (NULL before): c10 now also gives the stale value; ts1 gains a key fact and ts4 loses
  one; u07 changes as in group 2.

No association answer changed in any run. The dream arms' before/after answer deltas are therefore
LLM noise (rule 1's note; §A7.10), and no rule uses them on dev. The DREAM-LLM and NULL "after"
phases have identical answer text for all 99 questions.

## Costs and latency

**Dreams** (GPU, every first and last call):

| split | pairs read | LLM calls | prompt / generated tokens | LLM time per dream |
|---|---:|---:|---|---|
| DEV2 | 444 | 444 (0 verifications) | 218,882 / 902 | 95–96 s |
| research dev | 573 | 573 (0 verifications) | 317,216 / 1,146 | 132–257 s (load) |
| v0.7 dev | 373 | 374 (1 verification) | 217,163 / 776 | 87–92 s |

The determinism test's second DEV2 dream read every pair from the cache: 0 calls, 0.9 s.

**LLMQ, per search past the gate** (GPU):

| split | calls per run | call ms p50 / p95 (K = 5) | call ms p50 (K = 10) | prompt tokens per call | generated tokens per call |
|---|---|---|---|---:|---:|
| DEV2 | 78 per K, + 78 in `ask` | 238 / 343 | 150 | 541 | 2 (`NONE`) |
| research dev | 62 per K | 260 / 807 | 154 | 619 | 2 |
| v0.7 dev | 72 | 249 / 350 | – | 737 | 2 |

**Latency**, per process: the wall clock of the harness and the CLI's own `elapsed_ms`. The machine
was shared, and the 1-minute load was about 5 to 55 during the runs (table above). So only
neighbouring runs at similar load are compared. No A7 rule uses latency.

| run | load | `search -n 5` wall p50 / p95 | CLI p50 / p95 | `search -n 10` wall p50 | `ask` wall p50 / p95 |
|---|---|---|---|---|---|
| DEV2 A0 r1 | 15 → 46 | 632 / 777 ms | 112 / 171 ms | 621 ms | 1,248 / 2,423 ms |
| DEV2 DREAM-LLM after | 25 → 17 | 699 / 886 | 113 / 216 | 688 | 1,327 / 2,352 |
| DEV2 LLMQ | 19 → 25 | 1,151 / 1,350 | 554 / 729 | 1,089 | 1,770 / 2,596 |
| DEV2 BOTH after | 25 → 25 | 1,129 / 1,309 | 537 / 676 | 1,057 | 1,728 / 2,530 |
| v0.7 A0 | 32 → 26 | 779 / 909 | 146 / 258 | – | – |
| v0.7 DREAM-LLM (1 memory) | 26 → 16 | 638 / 715 | 109 / 170 | – | – |
| v0.7 LLMQ | 16 → 12 | 1,075 / 1,409 | 550 / 867 | – | – |
| v0.7 BOTH | 12 → 7 | 1,081 / 1,343 | 547 / 826 | – | – |

- **LLMQ adds about 0.3–0.5 s per search past the gate, on the GPU.** On DEV2, `search -n 5` gains +0.52 s
  wall and +0.44 s CLI at p50, and `ask` +0.52 s; on v0.7 dev the gain is +0.30 s wall and +0.40 s
  CLI. The LLMQ call itself takes 0.15–0.26 s at p50. The rest, about 0.2 s, is setting up the LLM
  client and the call around it, and was not broken down further.
- **DREAM-LLM's recall step** costs nothing measurable with no memory (CLI 113 against 112 ms on
  DEV2). It also costs nothing measurable with one memory (v0.7 dev, where the load difference
  dominates).
- Research-dev latencies are left out. A0 there ran at load 37–41 and LLMQ at 47 → 17, so the
  difference is the machine's, not the arm's: A0 `search -n 5` was 1,918 ms wall and LLMQ 1,124 ms.
- The CPU was never used, so no CPU cost was measured.

## Predictions (§A7.11): held or not

| # | prediction (abridged) | outcome | held? |
|---|---|---|---|
| P7.1 | K14 holds: NULL, the NULL control and DREAM-LLM's "before" equal A0; the plain path reproduces the baselines; `knowledge.bin` unchanged; a second dream makes 0 calls. Identical replies from two independent dreams, about 75% | all equalities hold; the plain path reproduces DEV2's published A0 and A5's v0.7 dev lists exactly, and A5's research-dev lists exactly once the run's date matches the reference's (notes carry their date; see rule 1); two dreams (and every harness dream of a split) got identical replies for every pair | held |
| P7.2 | DEV2 dream: 300–900 pairs (concept 150–450, dense 100–450); the budget binds about 25% (research dev 40%, v0.7 dev 10%); 400–1,400 calls; 6–30 min on the GPU; 40–200 kept, 10–35% of the pairs; `none` commonest on dense pairs | 444 pairs (240 + 204); budget never bound (research dev 573 pairs, v0.7 dev 373); 444 calls; **1.6 min**; **0 kept**; `none` the commonest outcome on every route | counts held; time and kept didn't hold |
| P7.3 | precision 0.80–0.95 (point 0.88), P(≥ 0.90) about 40%; `U-link` and `U-fact` the likeliest errors; 2–10 `X` flags | nothing to audit (0 kept) | didn't hold (no precision exists) |
| P7.4 | DREAM-LLM DEV2 net +1 to +5 (point +3), P(≥ +4) about 25%; no association loss; `all_hops@10` net +1 to +5 | net 0 at @5 and @10; no loss | didn't hold (the "no loss" part held) |
| P7.5 | DREAM-LLM false inserts 0–3, 0–3, 0–6 at `a5`; rule 3 fires about 45% | 0, 0, 0; rule 3 didn't fire | held (lowest value) |
| P7.6 | DREAM-LLM loses 0–2 questions outside association (none, about 60%) | 0 | held |
| P7.7 | P(DREAM-LLM passes dev) about 10% | didn't pass | consistent |
| P7.8 | LLMQ proposes a follow-up for 50–90% of the questions past the gate; DEV2 net +1 to +6 (P(≥ +4) about 30%); false inserts 1–4 of 15; rule 3 fires about 55%; loses 0–3; P(pass) about 10% | **0%** follow-ups (every reply `NONE`); net 0; 0 false inserts; rule 3 didn't fire; 0 lost; didn't pass | didn't hold (losses and pass held) |
| P7.9 | GPU latency: LLMQ adds +0.5 to +2.5 s to the p50 of `search -n 5` and `ask`; DREAM-LLM adds +10 to +60 ms to `search` and 0 to +0.3 s to `ask` | DEV2 LLMQ: +0.52 s on `search -n 5` (wall p50 1,151 vs 632 ms; CLI elapsed 554 vs 112 ms) and +0.52 s on `ask` (1,770 vs 1,248 ms); v0.7 dev +0.30 s (wall 1,075 vs 779 ms; CLI 550 vs 146 ms); DREAM-LLM: CLI elapsed +1 ms on `search -n 5` (113 vs 112 ms) with no memories to scan, `ask` +0.08 s (1,327 vs 1,248 ms); v0.7 dev, one memory: CLI elapsed 109 vs 146 ms (machine load) | LLMQ held (at the bottom of the range); DREAM-LLM: the search part didn't hold (no memories to scan) |
| P7.10 | BOTH within [max(DREAM-LLM, LLMQ) − 1, DREAM-LLM + LLMQ]; false inserts ≥ DREAM-LLM's; P(pass) about 10% | 0, within [−1, 0]; 0 ≥ 0; didn't pass | held |
| P7.11 | A0 association `answer_acc` 2–5 of 26; the two A0 answer runs differ on 0–3; DREAM-LLM +1 to +6 association answers; LLMQ +1 to +5; unanswerable `ask_abstain` loses 0–2 per arm | 3; 0 (identical text); DREAM-LLM 0; LLMQ 0; each arm loses 1 (u07, noise) | A0 parts and the abstain part held; the arm gains didn't |
| P7.12 | DREAM-LLM vs LLMQ on DEV2 association: \|net\| ≤ 2, about 60% | 0 | held |
| P7.13 | research dev association `all_hops@5`: DREAM-LLM net 0 to +4, LLMQ 0 to +4 | 0 and 0 | held (lowest value) |
| P7.14 | sealed, given a dev pass | no arm passed dev; not run | not applicable |

The likeliest single outcome was registered as "neither arm passes dev", with DREAM-LLM stopping at
precision or at +4, and LLMQ at false inserts or at a lost question. Neither arm passed, which
matches that outcome. The reason matches none of the predicted ones: both arms stop at +4 because
the model never produced a statement or a follow-up query.

## What this does and doesn't show

- It shows that **with qwen2.5:7b, these registered prompts, temperature 0 and the registered
  seed**, both mechanisms are inert on all three dev splits. The model took the `NONE` branch:
  - in 1,388 of the 1,390 dream generation calls (444 + 573 + 373). The two exceptions are one
    DEV2 sentence without the `STATEMENT:` prefix and the one kept v0.7 statement;
  - in all 430 LLMQ calls of the LLMQ arm (234 + 124 + 72), and in all 427 of BOTH's.

  The model can write a combined statement, as those two show. Under these prompts it almost never
  does.
- It doesn't show that LLM dreaming or query-time reasoning can't help association recall. Another
  model, or a prompt that doesn't offer a one-word way out, might behave differently. That would be
  a new pre-registration in a later round; rule 7 rules out amending A7 now, and nothing was tried
  here.
- The decision doesn't depend on the device, on run-to-run noise, or on any choice made after a
  number was seen.
  - Retrieval is bit-identical across runs.
  - The dream and LLMQ replies reproduced exactly across sandboxes and runs.
  - The answer noise (above) doesn't enter any dev rule.
- Nothing goes on the default path, nothing was retuned, and `a5-tight` was not run, because rule
  3 never fired.

## Files

- Committed:
  - this note;
  - `eval/research2/results/a7-dev2-inference-audit.jsonl` (empty: 0 kept statements);
  - `eval/research2/results/a7-v7-inference-audit.jsonl` (v0.7 dev's one statement; no rule);
  - in `eval/research2/`: `a7_dev.py` (analysis), `a7_chunks.py` (chunk dump and gold chunks),
    `a7_det.py` (determinism test), `a7_harness.py` (A7's sandbox prefix for the two older
    harnesses), `a7_rebuild_requests.py` (request bytes against the registered prompt) and
    `a7_shift_clock.c` (the clock shim of the rule-1 diagnostic);
  - the harness change `0fa915e`.
- Not committed (git-ignored or under `/tmp`):
  - results JSON `/tmp/sage-r4d-eval/res/*.json`, with device records `*.device.json`;
  - the determinism test `det-dev2.json` and `det-dev2.files/`;
  - logs and `uptime` records `/tmp/sage-r4d-eval/logs/`;
  - the report `/tmp/sage-r4d-eval/report.json`;
  - chunk dumps and gold `/tmp/sage-r4d-eval/dev/`;
  - the DEV2 dream's `cube.infer.jsonl`, `cube.bin` and `sage cube inferences` output in
    `/tmp/sage-r4d-eval/audit/`;
  - the kept sandboxes `/tmp/sage-r4d-*`.
