# Amendment A9 (2026-12-01, post hoc, before any code or number for its mechanisms): LLM dreaming v2

**Post hoc, said first.** A9 is written *after* A7's dev results
([`eval/research2/results/llm-dream-dev.md`](../../eval/research2/results/llm-dream-dev.md), `11a6f2f`).
With qwen2.5:7b and A7's registered prompts both mechanisms were inert: the model answered `NONE`
to 1,388 of the 1,390 dream generation prompts and to all 430 follow-up prompts of the LLMQ arm,
every hit list equalled A0's, and DREAM-LLM, LLMQ and BOTH all stopped at A7's rule 4 (net 0 of
+4). A9's changes (a larger model, rewritten prompts with structured output) were chosen *because*
of that result. So A9 is not a pre-registration in the sense A3–A7 were: what it changes was picked
after a decision split had been seen. What A9 does fix in advance, before any A9 code, prompt text
or A9 number exists, is where the prompts and the model may be developed, how much development is
allowed, how the configuration is chosen and frozen, and the rules that decide on DEV2 and on
SEALED2.

**Relation to A7.** A9 doesn't reopen or amend A7. A7's arms stay stopped and its result stands as
published. A7's rule 7 says that no further amendment changing a mechanism, a prompt, a parameter
or a rule follows in that round; A9 is commissioned against that rule, after A7's decision was
recorded, and is reported as a separate post hoc follow-up, never as A7's result and never in A7's
tables. A9 is the number this track was given; nothing in A9 depends on an A8. Where A9 and A7 (or
§1–§20 of the design) disagree for an A9 arm, A9 wins; everything A9 doesn't name stays as A3, A4,
A5 and A7 registered it.

**Why DEV2 is weaker evidence for A9, and what follows.** DEV2's A7 outcomes are public: its 444
candidate pairs, which gold pairs they include, A7's reachable set R, and two DEV2 passages quoted
in A7's note (question a09's pair and the one unparsed Brindle Farm reply). Developing a prompt
against DEV2 would make its bar meaningless. So A9 registers a **development protocol**:

1. the prompts and the model are developed **only on the old research dev split**
   (`eval/research/dev`) **and v0.7 dev** (`eval/dev`), within a fixed, logged budget (§A9.2);
2. then they are **frozen** in a commit, before any A9 configuration touches DEV2;
3. the frozen configuration is evaluated **once on DEV2** for the dev decision (§A9.8);
4. and **once on SEALED2** (`~/sage-eval-sealed/research2-test`) if it passes (§A9.9). SEALED2 is
   the only evidence for A9 that A7's results could not have shaped.

**What was known or computed before this commit.** For A9: no code, no prompt text, no LLM call,
no number on any split. The registrant read A7's registration and dev note, `eval/research2/README.md`,
the category counts of the three dev splits' question files (counts only), and Ollama's
`/api/version`, `/api/tags`, `/api/show` and `/api/ps` (model names, digests, capabilities, the
loaded model's VRAM). No DEV2 document or question text was opened for A9, and nothing under
`~/sage-eval-sealed` was touched. Every number below comes from A7's published notes, the design
documents or that metadata.

---

## A9.1 What A7 showed, and what A9 changes

- **The plumbing worked; the model took the exit.** All 1,390 generation requests matched the
  registered prompt byte for byte, replies were deterministic across sandboxes and runs, and the
  routes proposed the gold pair of 15 of DEV2's 26 association questions (9 of the 14 in R). Every
  gold pair came back `NONE`, including a09's "Samir" pair, the very shape A7 was built around.
  The one non-`NONE` DEV2 reply was a well-formed sentence without the `STATEMENT:` prefix.
- **Two causes are plausible, and A7 can't separate them:** (a) the 7B model's capacity for
  cross-passage entity resolution; (b) the prompts: a one-word `NONE` exit offered as an equal
  option, two examples that are both positive and none that shows when `NONE` is right, and a
  free-text reply parsed by a prefix. A9 changes both. Its controls (§A9.6) tell them apart: the
  frozen A9 prompts with qwen2.5:7b (the prompts alone), and A7's prompts with each 14B model on
  research dev (the model alone, diagnostic D0). Together with A7 itself that is a 2 × 2 of
  {A7 prompts, A9 prompts} × {7B, 14B}.
- **Unchanged:** everything that decides what an inference can do once it exists: the candidate
  routes, the budgets, C3 and C4, storage, recall, the slot and the gates (§A9.5).
- **Reach on DEV2 is narrow, and known now.** With A7's routes unchanged and the store learned on
  the same date (§A9.6), DEV2's candidate list is A7's 444 pairs. The gold pairs it holds for
  questions in R are those of a04, a05, a07, a08, a09, a10, a12, a13 and a16; §A7.1's slot bound
  leaves **6** of them: a05, a07, a08, a10, a13, a16. So **through a gold pair DREAM2 can gain at
  most 6 DEV2 association questions, and the +4 bar needs 4 of those 6**. A statement from another
  pair that names a target chunk could add a question under the same slot rules. LLMQ2's reach is
  §A7.1's slot bound of 10; 5 of the 19 association questions that fail at A0 (a01, a11, a19, a21,
  a23) are gated out at confidence `none`, for both arms.

---

## A9.2 The development protocol

### Where development may look

| split | during development | after the freeze |
|---|---|---|
| research dev, `eval/research/dev` (91 questions: 26 association, 15 unanswerable) | **open**: documents, questions, gold chunks and every result may be read as often as wanted; LLM runs only within the budget below | one frozen run per arm (rules 3 and 4) |
| v0.7 dev, `eval/dev` (77 questions) | **open**, as research dev | one frozen run per arm (rules 3 and 4) |
| DEV2, `eval/research2/dev` | **closed**: no document, question or result is opened beyond what A7's published note quotes, and no A9 configuration is run on it. Only exception: the name check of §A9.4 (a `grep`, of which only hit or no hit is read) | **once**, the frozen configuration (§A9.8) |
| SEALED2, `~/sage-eval-sealed/research2-test` | closed | once per mechanism, only if dev passes, by the sealed stage, after the sealed analysis script is committed (§A9.9) |
| spent sealed splits (`~/sage-eval-sealed/test`, `research-test`) | never read | never read |

Smoke tests on a tiny store of text written for the test (as A7's code stage did) are not eval
data; they are outside the budget and are logged in one line each.

### The budget

- **Diagnostic D0** (at most twice, outside the budget, never frozen): A7's registered prompt set,
  unchanged, with qwen2.5:14b and with qwen3:14b (thinking off): one research-dev dream each with
  `--infer-no-store`, pair outcomes only, no retrieval run. It answers "was it the model?".
- **Probes: at most 20 configurations.** A probe is any LLM run on research dev or v0.7 dev that is
  not a full iteration: a dream alone (`--infer-no-store`), the generation or verification on a
  subset of pairs, LLMQ2 on a subset of questions.
- **Full iterations: at most 6** (I1–I6). A full iteration puts one configuration through the
  development evaluation: research dev and v0.7 dev, DREAM2 with `--dream` and LLMQ2, against A0 of
  the same binary (one A0 per split and binary, shared), scored as in §A9.7, plus the research-dev
  precision audit of the gate below. **Only a full iteration can be frozen.**
- **A configuration** is: the model, the prompt-set file (system and user templates, few-shot
  examples, JSON schemas, `num_predict` per call kind) and the gate (`a5` or `a5-tight`). Changing
  any of them makes a new configuration, so a new probe or iteration. Repeating a configuration
  (an invalid run, a run after a bug fix) does not.
- **I1 and I2** are the code commit's first prompt set (`a9-p1`) with qwen2.5:14b and with
  qwen3:14b: the model comparison at equal prompts. I3–I6 are free within §A9.4.
- **Bug fixes** are allowed at any time. They change no registered parameter, are logged, and every
  run they affect is repeated under its old id.
- When the budget is spent, development ends. There is no extension. Development may end earlier,
  once at least one full iteration meets the gate for an arm; the selection then applies to the
  iterations run.

### The log

`eval/research2/results/a9-dev-log.md`, with the prompt-set files under `eval/research2/a9-prompts/`.
Every smoke test, D0 run, probe and iteration is numbered in the order it was run, and none is left
out. Each entry records: date and time; model and Ollama digest; Ollama's version; the prompt-set
file and its sha256; the gate; what changed from which earlier configuration, and the research-dev
or v0.7-dev observation that motivated the change; the device records; LLM calls, tokens and
minutes; the results (pair outcome counts, kept statements, the research-dev gold-pair funnel, and
for full iterations the retrieval comparison and the audit).

- A full iteration's prompt-set file is committed before its first run, and its results are
  committed in the log before the next full iteration's file is committed.
- A probe's prompt-set file is kept, and committed at the latest with the next full iteration (or
  the freeze).

### The development gate, and the selection

A full iteration **meets the development gate** for an arm if, on its own runs:

- research dev association `all_hops@5`: wins − losses **≥ +2** of 26 against A0;
- **zero lost questions** on research dev (K = 5 and 10) and v0.7 dev (K = 5), with §A7.8's
  definitions;
- **false inserts within A3's limit** (K13): at most 1 of the 15 research-dev unanswerables and at
  most 3 of the 77 v0.7 dev questions;
- DREAM2 only: at least one kept statement, and **precision ≥ 0.90** on the research-dev audit
  (every kept statement if there are at most 40, else 40 drawn with seed 20261201), with §A9.7's
  rubric.

**Selection**, per arm, among the full iterations that meet the gate: the highest research-dev
association `all_hops@5` net; ties go to fewer false inserts (research dev plus v0.7 dev), then to
the higher research-dev precision (DREAM2) or fewer LLM calls per question (LLMQ2), then to the
lower iteration number. The two arms are selected independently, so they may come from different
iterations and models. **An arm for which no full iteration meets the gate stops in development**:
it is not run on DEV2 or SEALED2, and the note says so plainly.

The gate serves only to select and to decide whether DEV2 is spent. After the freeze only §A9.8
and §A9.9 decide.

### The freeze

One commit, before any A9 run on DEV2. It holds, per arm that met the gate: the selected iteration;
the frozen prompt-set file (copied to `eval/research2/a9-prompts/frozen-dream2.json` or
`frozen-llmq2.json`) and its sha256; the model name and Ollama digest; Ollama's version; the
options; the `num_predict` values; the gate; the variant names (`eval/research2/a9-variants.json`);
the binary's sha256 and the `params_hash` values; the complete development log; the selection,
computed by the rule above; and the DEV2 analysis script that computes §A9.8's rules from the
result files.

Nothing in it changes afterwards. If the model's digest or the binary changes after the freeze (a
re-pull, a build from other sources), the frozen configuration no longer exists and A9 stops. A
rebuild from the same sources with the same sha256 is the same binary.

---

## A9.3 Models, options, device

| setting | value |
|---|---|
| provider, URL | `ollama`, `http://localhost:11434` (this machine; nothing remote). Ollama 0.21.0 at registration |
| candidate models (the decision arms) | **qwen2.5:14b** (digest `7cdf5a0187d5…22f6`, Q4_K_M, 14.8B); **qwen3:14b** (digest `bdbd181c33f2…debe8`, Q4_K_M, 14.8B, a thinking model) with **thinking off** |
| control model | **qwen2.5:7b** (digest `845dbda0ea48…697e`, A7's model) |
| one model per arm | every call of an arm (generation, verification, LLMQ) uses that arm's frozen model |
| `temperature` | **0** |
| `seed` | **20261201**, as `options.seed` on every call |
| `num_ctx` | 8192 |
| `format` | the call kind's JSON schema (Ollama structured outputs) |
| `num_predict` | frozen per call kind; at most generation 256, verification 48, LLMQ 96 |
| calls | strictly one at a time |
| timeout | 120 s per call. In a dream an LLM error stops the dream; in LLMQ2 it is `llm_error`, and a decisive run with any `llm_error` is invalid and repeated (at most twice, recorded) |

- **Thinking off.** Every qwen3:14b request carries `"think": false` (SAGE's model selection already
  sets it for models whose capabilities include `thinking`; the request bytes are checked). A reply
  with a non-empty `thinking` field is a bug under rule 1. The qwen2.5 models have no thinking mode
  and get no `think` field.
- **No LLM answers.** A9 runs no `sage ask` in any decision (§A9.6).
- **Device: the GPU only.** The RTX 4070 Ti has 12 GB. At registration `/api/ps` showed qwen2.5:14b,
  loaded by another client, at 10.86 GB fully in VRAM with `context_length` 8192, so only one 14B
  model fits at a time. Every run records `/api/ps` and `nvidia-smi` before and after each phase and
  each dream, and the dream digest's first and last call (A7's records).
  - A run is valid only if every record that shows the arm's model loaded shows it fully in VRAM
    (`size_vram` = `size`).
  - A record of the CPU or a split, or a device change during a run, makes the run invalid. It is
    repeated later on the GPU under the same id. There is no CPU fallback: a 14B dream on this CPU
    would take hours, and A9 compares nothing across devices. If the GPU is reclaimed, A9 waits.
- **The Ollama server is shared** with other projects, whose requests between A9's are not
  controlled. A7 found answer text depending on the server's earlier requests; rule 1's
  determinism checks measure the same thing for the replies A9 depends on.

---

## A9.4 Prompt design principles

The prompt texts are **not** in this registration. The code commit writes the first set (`a9-p1`)
and development revises it within the budget. Every prompt set, in every probe and iteration, must
follow these principles; a set that breaks one is not run.

**Every call kind.**

1. **Few-shot examples written fresh** for A9: not taken, paraphrased or adapted from any eval split
   (DEV2, research dev, v0.7 dev; SEALED2 can't be checked, by rule), from A7's prompts or from the
   design documents. Every capitalised token of the examples is checked with a case-insensitive
   whole-word `grep -rilw` over `eval/research2/dev`, `eval/research/dev`, `eval/dev`,
   `docs/research`, `README.md` and `eval/research2/README.md`; none may occur (common words and
   month or day names excepted, listed). The check's output goes into the log.
2. **Examples are text in the prompt**, either inside the user message or as earlier user and
   assistant turns of the chat (the choice belongs to the set). Each example passage is at most 300
   characters.
3. **Structured output.** Each call sends its JSON schema as Ollama's `format`. The reply is parsed
   as JSON and checked against the schema; a reply that doesn't parse or doesn't fit is `unparsed`.
   The schema puts the fields in which the model names what it compares **before** the field in
   which it decides, so the cheapest reply is never a one-word exit.
4. **Temperature 0 and the fixed seed**, one call at a time.
5. **Both outcomes shown, positives at least as often as negatives**, in every call kind's examples.
6. Plain instructions. Nothing names an evaluation, a split, a question or an answer.
7. **Size:** the system message and examples together at most 6,000 characters per call kind, so
   that a call with two 1,500-character passages, or LLMQ's 6,000 characters of sources, fits in
   `num_ctx` 8192 with room for the reply.

**Generation (DREAM2).** Between 4 and 8 examples.

- They show **entity resolution across two passages**, at least one each of: the same full name in
  both; a first name in one and the full name in the other; a surname or short form against the
  full name; an alias or nickname that one passage itself ties to the full name; a role or
  description that one passage itself ties to a name.
- They show **when to answer `NONE`**, at least one each of: two different people sharing a first
  name (another surname, or details in the passages that contradict); passages about unrelated
  things; the same entity, but a combination that adds nothing that one passage doesn't say alone.
- **Schema, fields in this order:** the shared mention as passage A names it (`""` if none); as B
  names it (`""` if none); the decision `same` ∈ {`"yes"`, `"no"`}; the statement (`""` unless
  `same` is `"yes"`). Extra fields (for example a short reason) are allowed only before `same`.
- **Parsing:** `"no"` → `none`; `"yes"` with an empty statement → `no_statement` (a new outcome,
  not kept); `"yes"` with a statement → the statement goes through A7's C1 limits (4–60 words, at
  most 600 bytes), C3, C4 and the verification, unchanged.
- The instruction asks for one sentence that names the entity by the fullest name the passages
  give, joins a fact from A with a fact from B, and adds nothing the passages don't say.

**Verification.** Between 3 and 6 examples: at least one supported statement that rests on a
first-name and full-name link, one that adds a fact, one that joins two different entities. Its
rule is A7's: a first name, surname or short form in one passage is the same entity as a fuller
name in the other unless something in the passages contradicts it. Schema: an optional short
reason, then `supported` ∈ {`"yes"`, `"no"`}. `"yes"` keeps the statement, `"no"` rejects it, and
anything unparsed is `verify_unparsed` (not kept).

**Follow-up query (LLMQ2).** Between 3 and 6 examples:

- a question about an attribute of someone or something it names by role, description, first name
  or alias, where the sources name the entity but don't give the attribute → a query made of the
  name as the sources give it and the attribute asked for;
- a question the sources already answer → no query;
- sources that mention nothing the question's entity could be → no query.

Schema: the entity whose fact is missing, as the sources name it (`""` if none), then the query
(`""` for none). An empty query is `none`. A query goes through A7's checks: 1 to 20 words, and
different from the question after normalisation; otherwise `unparsed`, treated as none. The
sources are rendered as in A7 (at most 5, at most 6,000 characters).

**What development may change:** the prompt texts and examples (within these principles), the
field names and descriptions (within the field order above), `num_predict` (within the maxima), the
model (one candidate per arm) and the gate (`a5` or `a5-tight`). Nothing else.

---

## A9.5 What stays as in A7, and what the code adds

**Unchanged** from §A7.3–§A7.5 and the readings note §A7.14, for DREAM2 and LLMQ2:

- the candidate pairs (concept and dense routes, 12 pairs per group, 3 neighbours, q90), their
  order, the budget of N_P = 800 generation calls and at most 1,600 calls per dream, the passage
  rendering and its 1,500-character cut, and which passage is A;
- C1's limits, C3, C4, the verification step and its place, and the outcome records;
- the storage (`INFR`, `IFEM`, `IFLX`, `IPRS`, `cube.infer.jsonl`), pointer-only memories marked as
  SAGE's inference, the idempotent pair cache, `--infer-no-store`;
- inference recall (§A7.4: GI0, GI1, fused memory retrieval, GI3, N_I = 4, the judge, GI4, notes,
  the slot, GI5, at most one memory acting per query, the inserted hits' fields);
- LLMQ's steps 1 and 3–8 (§A7.5), with A9's prompt and parsing in step 2;
- the gates: `a5` (floor −1.6, δ 0.5) or `a5-tight` (floor 0.0, δ 1.5), A7's values, chosen in
  development;
- the product (default build), whose commands are unchanged and never read the new sections.

**BOTH is not registered in A9.** A third arm would be a third chance at the bar without a new
question.

**The code adds** (research build, `--features cube`, only):

- **prompt sets as JSON files** (`eval/research2/a9-prompts/<id>.json`): system and user templates,
  examples, schemas, `num_predict` per call kind. A research-build option selects one at run time
  for the dream and for LLMQ (the code stage names the option in the readings note). The file's
  sha256 enters the dream's and the search's `params_hash` and is reported in the digest and in
  `cube.llmq`. **Without the option A7's prompt set is used and A7's request bytes are unchanged**
  (tested), so A7's runs stay reproducible;
- Ollama's `format` in the request, and examples as earlier chat turns when a set uses them;
- the JSON parsers and the `no_statement` outcome;
- the thinking check (a reply with thinking content is an error, recorded as a bug);
- `eval/research2/a9-variants.json` and the run wrapper with the date pin (§A9.6).

**Hermetic tests** (a fake LLM, no network): parsing of each call kind, schema violations giving
`unparsed`, `no_statement`, loading and hashing a prompt-set file, A7's set giving A7's request
bytes, `format` and `"think": false` in the request bytes, a reply with thinking rejected, a
different prompt set invalidating the pair cache, and every A7 test still passing.

A **readings note** (§A9.14) comes with the code, before any A9 number (that is, before D0).

---

## A9.6 Arms and runs

| arm | dream | `search` flags | model | role |
|---|---|---|---|---|
| **A0** | – | plain (no `--cube`) | – | reference |
| **DREAM2** | `sage dream --json --no-bridges --llm --infer`, frozen set | `--cube --cube-arm infer --cube-gate <frozen gate>` | frozen | decision arm |
| **LLMQ2** | – | `--cube --cube-arm llmq --cube-gate <frozen gate>`, frozen set | frozen | decision arm |
| **NULL2** | as DREAM2, plus `--infer-no-store` | as DREAM2 | DREAM2's | every retrieval delta exactly 0 |
| NULL2 control | none (`--dream-null`) | as DREAM2 | – | drift control: every delta exactly 0 |
| **DREAM2-7b** | as DREAM2, with qwen2.5:7b | as DREAM2 | qwen2.5:7b | control (prompts alone); reported, no rule |
| **LLMQ2-7b** | – | as LLMQ2, with qwen2.5:7b | qwen2.5:7b | control; reported, no rule |

**After the freeze, in this order, each run once** (invalid runs are repeated and recorded):

1. **Research dev and v0.7 dev:** A0, DREAM2, LLMQ2, NULL2, the NULL2 control (research dev),
   DREAM2-7b, LLMQ2-7b. An arm that already fails rule 3 or rule 4 here stops and is not run on DEV2.
   Whether these frozen runs reproduce the selected iteration's hit lists is reported.
2. **DEV2:** A0; DREAM2 (`--dream`, sandbox kept), then its audit committed, then its results read;
   NULL2; the NULL2 control; the determinism test (two dreams of A0's state in two sandboxes, as
   `a7_det.py`); LLMQ2; DREAM2-7b (audited the same way, reported); LLMQ2-7b.

**Harnesses** as §A7.7: `run_eval2.py` with `--reference <A0 run>`, `--dream`, `--dream-null` and
`--variant-map eval/research2/a9-variants.json` on DEV2; `a7_harness.py` for research dev and v0.7
dev; K = 5 and 10. **No `--answers`**: A9 makes no answer claim. A7 found 14 to 22 answer texts
changing between identical prompts with the server's earlier requests, which swamps any effect of 1
to 3 questions.

**Config files:** `/tmp/sage-r5d-llm-<model>.toml`, A7's `[llm]` block (provider `ollama`, the
URL, temperature 0.0, seed 20261201, timeout 120) with the arm's model, and `[memory] corrections =
false`.

**The date pin.** v0.8 titles a note "Note from <local date>", and the title is embedded and
rendered (A7's rule-1 finding). Every A9 run (development, decisions, SEALED2) is made under
`a7_shift_clock.c` with `SHIFT_SECONDS` = 86,400 × (days since 2026-12-01), so every note carries
2026-12-01. A0 and the arms of a split then see identical stores, and DEV2's store, rendered
passages and candidate list are A7's. A run in which a note carries another date (it crossed local
midnight) is invalid and repeated.

**Sandboxes:** `HOME = SAGE_HOME = /tmp/sage-r5d-<x>` with `.sage -> .`; harness prefixes
`sage-r5d-eval2-`, `sage-r5d-rd-` and `sage-r5d-v7-`.

---

## A9.7 Metrics

As §A7.8, unchanged: each harness's retrieval metrics; association `all_hops@5` (the headline) and
`@10`; the lost-question definitions per split; gold chunks; false inserts (no *named* chunk is
gold; the stricter "no *added* chunk is gold" reported too); notes on unanswerables counted; the
funnel per association question (DEV2 and research dev: the gold pair a candidate and by which
route, its outcome, kept, judged, the decision; LLMQ2: q2, whether q2 finds a target chunk, the
decision).

**Inference precision.** A7's rubric: `S`, `U-fact`, `U-link`, `U-other`; flags `T`, `X`, `D`;
precision = #S / #kept. **On DEV2, every kept statement** of DREAM2's DEV2 dream is audited against
its two passages (and the store, for the link), with labels in
`eval/research2/results/a9-dev2-inference-audit.jsonl`, **committed before the auditor opens the
arm's question-level results** (the harness's stdout and results file). DREAM2-7b's statements are
audited the same way into the same file under their own arm, reported. On research dev and v0.7 dev:
every kept statement if there are at most 40, else 40 drawn with seed 20261201 (research dev's is
the development gate's audit).

**Costs**, reported for every run:

- development in total: D0, probes and iterations, with LLM calls, tokens and GPU minutes;
- per dream: generation and verification calls, prompt and generated tokens, minutes (total, LLM,
  embedding), the device and the model's VRAM from `/api/ps`;
- per LLMQ2 search past the gates: calls, milliseconds p50 and p95, tokens;
- the 2 × 2 of prompts and model sizes, where measured;
- latency per process as §A7.8, with the load average before each run. No rule uses latency.

---

## A9.8 Dev decision rules, in this order, per arm

1. **K14-A9, bugs.** Each of these is fixed before any claim, after which the affected runs are
   repeated. Fixing a bug changes no registered parameter.
   - §A7.9 rule 1's list: the plain path not reproducing the references; any retrieval difference
     between NULL2's after and before phases, in the NULL2 control, between DREAM2's "before" phase
     and A0, or in a plain search after a dream; `knowledge.bin` not byte-identical after a dream; a
     second dream with no new input making an LLM call or writing different `INFR`, `IFEM`, `IFLX`
     or `IPRS` bytes; two dreams from one state sending different request bytes for a pair.
   - The references (all date-pinned runs are learned on 2026-12-01):
     - DEV2: `eval/research2/results/baseline-v0.8/dev-A0.json` (sha256 `9e756cab…fdeb`, 198 lists);
     - research dev: A7's research-dev A0, `/tmp/sage-r4d-eval/res/rd-A0.json` (sha256
       `488d4aba…aa1a`, learned 2026-12-01), copied read-only before use. If it is gone, A5's
       reference with one A0 run pinned to 2026-11-30, as A7 did;
     - v0.7 dev: A5's `eval/results/dev-v07-20261129-204505.json` (77 lists), copied read-only
       from the main checkout, as A7 did.
   - Added for A9: a qwen3:14b request without `"think": false`, or any reply with thinking content;
     a request without the frozen schema as `format`; a request whose prompt-set sha256 isn't the
     frozen one.
   - Recorded, not a bug: replies that differ for identical request bytes. They are listed, the
     write-up doesn't call the dream deterministic, and decisions use the harness runs as they are.
2. **Precision** (DREAM2): DEV2 precision **≥ 0.90**, with at least one kept statement. Otherwise
   DREAM2 stops, whatever its retrieval shows.
3. **False inserts, A3's limit**, at the frozen gate and with no tightening: **at most 1 of the 15
   DEV2 unanswerables, at most 1 of the 15 research-dev unanswerables, and at most 3 of the 77 v0.7
   dev questions** carry a false insert. Otherwise the arm stops. (The gate was chosen in
   development; after the freeze there is no second gate.)
4. **The dev bar:** DEV2 association `all_hops@5` **wins − losses ≥ +4 of 26** against A0 (for
   DREAM2, its "after" phase), **and zero lost questions in any category** on DEV2, research dev
   and v0.7 dev (K = 5 and K = 10 where the harness has both), on the frozen runs. Otherwise the arm
   stops.
5. **Pass:** the arm goes to §A9.9. **Fail:** the arm stops, and the note says so with the
   per-question lists. There is no further development, no second freeze and no second DEV2 run.
   DEV2 has then been used twice for LLM dreaming and is no longer a clean decision split for it;
   the note says so.

The control arms (qwen2.5:7b) are reported against the same rules for information. They can't
pass, and they never go to SEALED2.

---

## A9.9 SEALED2, once per mechanism

**Preconditions**, all of them:

- the arm passed §A9.8;
- the **sealed analysis script is committed**: it reads only result files, prints only aggregate
  numbers and the rule outcomes, and was tested on DEV2's result files;
- the binary's sha256, the model's Ollama digest, the prompt set's sha256 and the `params_hash`
  values equal the freeze's. Otherwise there is no sealed run, and A9 stops.

**The run**, by the track's final sealed stage only, quiet: A0 once and each passing arm once on
`~/sage-eval-sealed/research2-test` (DREAM2 with `--dream`, for its before and after phases), with
no answers, the date pin and the GPU. Only aggregate numbers leave `~/sage-eval-sealed`. The sealed
dream's kept statements are audited privately by the sealed stage with §A9.7's rubric; the labels
stay under `~/sage-eval-sealed/research2-test/` and only the precision is reported.

**Claims:**

- **Mechanism claim** (DREAM2, LLMQ2; "it improves association recall"): SEALED2 association
  `all_hops@5` net **≥ +3** against A0 (K11's bar; A7 asked +4), **no lost question** in any
  category of SEALED2 (K = 5 and 10), and false inserts on **at most 1 of the 15** unanswerables.
  The last two conditions are carried over from A7's sealed claim.
- **"Dreaming makes SAGE smarter"** (DREAM2 only): in its own paired before/after-dream comparison
  on SEALED2, with no new input between the phases: **at least 4 association questions improved**
  (`all_hops@5` false → true), **0 questions worsened** in any category's lost-question metrics
  (K = 5 and 10), **and** the sealed precision ≥ 0.90.
- **No comparison claim.** If both arms ran, their paired difference is reported.

Otherwise there is no claim. Either way nothing goes on the default path (that would need its own
latency and scale registration), and nothing is retuned.

---

## A9.10 Statistics

As §A7.10: every arm against A0 of the same split and binary, paired per question; per-category
wins and losses with their ids; the exact two-sided McNemar test on the discordant pairs; the
harnesses' percentile bootstrap (2,000 resamples; seed 20261201 for research eval v2, 20261130 for
the research harness) for each metric and each paired delta; dream arms also with their
before/after deltas. A +4–0 result has McNemar p = 0.125 and +3–0 has p = 0.25: the bars are
decision rules, not significance claims, and the write-up says so. Gains on association questions
whose target can be reached by meaning alone are flagged.

**The post hoc caveat goes next to every DEV2 number:** DEV2's result belongs to a configuration
chosen after A7 failed on DEV2, with DEV2's reach known. Only the SEALED2 result is free of that.

---

## A9.11 Predictions, registered before any code

| # | prediction |
|---|---|
| P9.1 | D0 (A7's prompts): both 14B models still answer `NONE` to ≥ 80% of research-dev pairs, about 55%; neither writes a statement for more than half of the research-dev gold pairs among the candidates, about 75%. |
| P9.2 | A9's first prompt set with a 14B model (I1, I2): `same = "yes"` on 15–50% of research-dev pairs; statements kept after C3, C4 and the verification for 5–25% of the pairs (about 30–140); the commonest drop after a statement is C3 or the verification. |
| P9.3 | The frozen DREAM2 model is qwen2.5:14b with about 55%; the two arms freeze on the same model with about 70%. |
| P9.4 | Development uses 4–6 full iterations (the budget of 6 binds with about 50%) and 8–20 probes. DREAM2 meets the development gate in some iteration with about 45%, LLMQ2 with about 40%; both stop in development with about 35%. |
| P9.5 | The frozen research-dev and v0.7-dev runs reproduce the selected iteration's hit lists exactly, about 85%. |
| P9.6 | DEV2's candidate list equals A7's 444 pairs, with identical rendered passages, about 95%. |
| P9.7 | DEV2, DREAM2: 20–120 kept statements; **precision 0.80–0.97, point 0.90; chance ≥ 0.90 about 50%**; the likeliest errors are `U-link` and `U-fact`. |
| P9.8 | DEV2, DREAM2, association `all_hops@5`: **net 0 to +5, point +2; chance ≥ +4 about 20%**; gains among a05, a07, a08, a10, a13, a16; no association loss; `@10` net 0 to +5. |
| P9.9 | DEV2 false inserts: DREAM2 0–2 of 15, LLMQ2 0–4 of 15. Rule 3 stops DREAM2 with about 25%, LLMQ2 with about 40%. |
| P9.10 | LLMQ2 writes a follow-up query for 30–80% of the questions past the gates; DEV2 association **net 0 to +5, point +2; chance ≥ +4 about 20%**; it loses 0–3 questions outside association. |
| P9.11 | **Chance of passing the dev bar** (unconditional, stopping in development included): **DREAM2 about 10%, LLMQ2 about 10%, at least one about 18%.** |
| P9.12 | The controls (A9's frozen prompts with qwen2.5:7b): statements on 5–30% of pairs (A7's prompts: 0.1%); DEV2 association net 0 to +2; LLMQ2-7b writes follow-ups for 10–60% of the questions past the gates. |
| P9.13 | Costs on the GPU: a 14B dream takes 10–45 min per dev split (450–1,000 calls, 0.4–1.5 M prompt tokens); LLMQ2 adds +0.8 to +3 s to the p50 of `search -n 5`; development takes 5–15 GPU hours in all. |
| P9.14 | SEALED2, given a dev pass: the mechanism claim (≥ +3) holds with about 40%, the dreaming claim with about 25%. |

**The likeliest single outcome:** neither arm passes. DREAM2 stops at DEV2's +4 (only 6
slot-reachable gold pairs) or at precision; LLMQ2 at false inserts or a lost question. Stopping in
development is the next likeliest.

---

## A9.12 Run discipline

- Work happens only in the worktree `/home/cwolff/Code/sage-r4-wt/llm-dream`, on
  `research/llm-dream`. The main checkout (`research/r4`) is not touched, the branch is never reset
  or rewritten, and nothing is pushed.
- `CARGO_TARGET_DIR=/tmp/sage-build-r4d`, cargo with the real `HOME`, **one cargo command at a
  time**. The build is A7's: `cargo build --release --locked --features cube,bundled-models --bin
  sage-cli`.
- Sandboxes are `HOME = SAGE_HOME = /tmp/sage-r5d-<x>` with `.sage -> .`. `~/.sage` is never opened,
  written or listed; only `~/.sage/corpus/*.txt` may be copied into a sandbox (A9 has no scaled run,
  so none is). The `[llm]` files live under `/tmp`.
- Harness runs go one at a time (the GPU and the machine are shared), with `uptime` and the device
  records before and after each run.
- The spent sealed splits are read by no one. SEALED2 is read only by the track's sealed stage, once
  per mechanism, after the sealed analysis script is committed.
- Results go to git-ignored JSON under `/tmp/sage-r5d-eval/`, and to committed notes: the
  development log, the DEV2 audit, and `eval/research2/results/a9-llm-dream-v2-dev.md` with the
  commands, the per-question lists, the costs and a "held / didn't hold" line for every prediction
  of §A9.11. Negative results go in the same tables as positive ones.
- Commits end with the line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

---

## A9.13 Order of work

1. This amendment, committed alone.
2. The code (§A9.5) with its hermetic tests, the readings note §A9.14 and the first prompt set
   `a9-p1` (written fresh, its name check logged), committed before any A9 number.
3. Development (§A9.2): D0, probes and full iterations, each logged.
4. The freeze, in one commit, with the DEV2 analysis script.
5. The frozen runs on research dev and v0.7 dev, then DEV2 once (§A9.6), with the DEV2 audit
   committed before DREAM2's results are read, and the dev note.
6. Only for arms that pass: the sealed analysis script committed, then SEALED2 once.

### Registered parameters at a glance

| parameter | value |
|---|---|
| status | post hoc, after A7's dev results; A7 not reopened |
| development splits | research dev (`eval/research/dev`) and v0.7 dev (`eval/dev`) only; DEV2 closed until the freeze |
| budget | D0 ≤ 2 (A7's prompts × the two 14B models, not freezable); probes ≤ 20 configurations; full iterations ≤ 6 (I1, I2: `a9-p1` × qwen2.5:14b, qwen3:14b) |
| development gate | research dev association net ≥ +2; zero lost on research dev and v0.7 dev; false inserts ≤ 1/15 and ≤ 3/77; DREAM2 research-dev precision ≥ 0.90 |
| selection | research-dev association net; then fewer false inserts; then precision or fewer calls; then the earlier iteration |
| models | qwen2.5:14b or qwen3:14b (`think: false`) per arm; control qwen2.5:7b; GPU only |
| options | temperature 0, seed 20261201, `num_ctx` 8192, `format` = JSON schema, one call at a time, `num_predict` ≤ 256 / 48 / 96 |
| prompts | written fresh; few-shot, both outcomes, positives ≥ negatives; name check; mentions before the decision; ≤ 6,000 characters of instructions and examples |
| unchanged from A7 | routes, 800-call budget, 1,500-character passages, C1 limits, C3, C4, verification, storage, recall, slot, `a5` / `a5-tight` values |
| arms | A0, DREAM2, LLMQ2, NULL2, NULL2 control; controls DREAM2-7b, LLMQ2-7b (no rule); no BOTH; no answers |
| dev bar | precision ≥ 0.90 on every kept DEV2 statement; false inserts ≤ 1/15 (DEV2), ≤ 1/15 (research dev), ≤ 3/77 (v0.7 dev), no tightening; DEV2 association `all_hops@5` net ≥ +4 of 26; zero lost questions on DEV2, research dev and v0.7 dev (K = 5 and 10) |
| sealed | once per mechanism after the analysis script is committed; mechanism claim net ≥ +3, no lost question, ≤ 1/15 false inserts; dreaming claim ≥ 4 improved, 0 worsened before/after the dream, sealed precision ≥ 0.90 |
| date pin | every run learned as of 2026-12-01 (`a7_shift_clock.c`) |

---

## A9.14 Readings note (2026-12-01, with the A9 code, before any A9 number)

Reserved for the code stage (§A9.13 step 2): the readings the code needs that A9 doesn't give,
appended here and committed with the code, before any A9 number. A reading can't change a
registered parameter, principle or rule.

These are those readings. None changes a registered parameter, principle or rule, and none was
chosen after an A9 number: none exists. No split was read, run or scored to make them; the only LLM
runs so far are the code's two smoke runs, on a 6-chunk store of text written for the test (logged
in `eval/research2/results/a9-dev-log.md`). The code is `src/cube/prompts.rs` (prompt sets and their
parsers), `src/cube/infer.rs` (DI with a set), `src/cube/recall.rs` (LLMQ with a set),
`src/cube/llm.rs` and `src/inference/ollama.rs` (example turns, `format`, the thinking check),
`src/app/cube.rs`, `src/app.rs` and `src/bin/sage_cube_cli.rs` (the options); the tests are
`src/cube/tests/a9.rs` and the A9 test at the end of `src/app/cube/tests.rs` (a loopback mock of
Ollama).

**Options.**

1. *The research-build options* (§A9.5): `sage dream --json --no-bridges --llm --infer
   --infer-prompts FILE` (it needs `--infer`) for the dream's generation and verification calls,
   and `sage search|ask --cube --cube-arm infer|llmq --cube-gate G --cube-prompts FILE` for LLMQ.
   A dream given a set without `--infer` is refused. Without the options every request is A7's,
   byte for byte (tested against a literal request body).
2. *The set's identity* is the sha256 of the file's bytes. It is the digest's
   `inference.prompts_sha256` (A7's prompts' sha256 without a set), and `inference.prompt_set`
   records `{id, sha256, path, num_predict}`. The dream's `params_hash` appends
   `a9;prompt_set=<id>;prompt_sha256=<sha256>;np_gen=…;np_verify=…;np_llmq=…;format=json_schema` to
   A7's string (A7's string and hash are unchanged without a set), so a different set invalidates
   the pair cache. A search in an A7/A9 arm given `--cube-prompts` appends the same string to its
   `params_hash`, reports `cube.prompt_set` `{id, sha256}`, and `cube.llmq.prompt_set` when LLMQ
   ran. In DREAM2's searches (`--cube-arm infer`) the set changes nothing but that hash.

**The prompt-set file** (`eval/research2/a9-prompts/<id>.json`).

3. *Fields:* `id`; `note` (free text, never sent); and `generation`, `verification`, `llmq`, each
   with `system`, `user` (the template), `examples`, `schema`, `num_predict`, and `decision_field`
   (generation, verification) and `text_field` (generation's statement, LLMQ's query). Unknown
   fields are refused. The templates' placeholders are `{A}`, `{B}` (generation),
   `{A}`, `{B}`, `{statement}` (verification) and `{q}`, `{sources}` (LLMQ), each exactly once, in
   that order; they are filled as A7's `fill` fills them (never rescanning inserted text).
4. *Examples as chat turns.* Each example is `{vars, reply, note}`: the user turn is the call kind's
   template filled with `vars`, the assistant turn is `reply`, minified in the file's key order.
   They go between the system message and the user message, in file order. Examples written into
   the system or user text instead need no field (§A9.4 principle 2 leaves the choice to the set).
5. *The schema* is kept as written: minified (whitespace outside strings removed, key order and
   strings unchanged) and sent as `format`, after `think`. `serde_json::Value` sorts keys, so the
   schema is never round-tripped through it. Supported: a top-level object of string properties,
   `enum` on a property, `required`. The loader checks §A9.4's field order (generation: at least two
   fields before the decision, the statement right after it and last; verification: the decision
   last; LLMQ: at least one field before the query, the query last), that the decision's `enum` is
   exactly `yes`/`no`, that the decision and text fields are required, `num_predict` within 256 /
   48 / 96, and that every example reply fits the schema and gives its fields in the schema's order.
6. *Principles checked outside SAGE* (`eval/research2/a9_prompt_check.py`, run before a set is
   used, its output logged): the example counts, positives ≥ negatives (a non-empty statement or
   query, or `supported = "yes"`), passages ≤ 300 characters (an LLMQ example's sources are split at
   `[n] `), the 6,000 characters (the system message plus each example's filled user turn and
   minified reply, as SAGE sends them), no word naming an evaluation, a split, a question or an
   answer in anything sent (so the LLMQ template says "Search:", not "Question:"), and the name
   check: every capitalised token of the examples through `grep -rqiw` over the six paths of §A9.4
   (quiet: only hit or no hit is read, DEV2 included). The allowed common words are listed in the
   script (`COMMON`); any other token that hits fails the set.

**Parsing (§A9.4).**

7. *Robust to formatting, strict about the schema.* The reply is trimmed; it is the JSON object if
   the whole reply parses as one, else the first `{` that starts a complete JSON object (a code
   fence or text around the object is ignored). Every `required` field must be present, every field
   a string; `enum` values are compared trimmed and case-insensitively (and stored lower-cased).
   Anything else is `unparsed` (`verify_unparsed` for the verification). Statements and queries are
   trimmed and lose one pair of surrounding quotes, as C1's rule.
8. *Outcomes.* Generation: decision `no` → `none` (whatever the statement says); `yes` with an
   empty statement → `no_statement`; `yes` with a statement → C1's 4–60 words and 600 bytes (else
   `unparsed`), then C3, C4 and the verification, unchanged. `no_statement` is outcome code 7 in
   `IPRS`, and the digest's `outcomes` list it (0 in A7 dreams). LLMQ: an empty query → `none`; a
   query must have 1–20 words and differ from the question after normalisation (else `unparsed`).
   The side file `cube.infer.jsonl` adds the parsed fields (`generate.fields`, `verify.fields`), and
   `cube.llmq.call.fields` holds LLMQ's.
9. *LLMQ's values:* `{q}` is the question, trimmed; `{sources}` A7's rendered sources (at most 5,
   6,000 characters), unchanged.

**The request and the model.**

10. *Request bytes:* `{model, messages: [system, (user, assistant)…, user], stream: false,
    options: {temperature, num_predict, num_ctx, seed}, think?, format}`, serialised once, its
    sha256 recorded, posted unchanged (A7's client). `num_predict` is the set's value for the call
    kind. `think` is what SAGE's model selection sets: `false` for a model whose `/api/show`
    capabilities include `thinking` (qwen3:14b), absent otherwise (qwen2.5:14b, qwen2.5:7b).
11. *The thinking check* applies to every call (A7's too): a reply whose `message.thinking` is
    non-empty after trimming is an error. In a dream it stops the dream (nothing is saved); in LLMQ
    it is `llm_error`. Either is a bug under rule 1 (§A9.8).

**Runs and tools.**

12. *The run wrapper* `eval/research2/a9_harness.py SPLIT ARM`: the date pin (`a7_shift_clock.c`
    through `LD_PRELOAD`, `SHIFT_SECONDS` = 86,400 × local days since 2026-12-01, computed at the
    run's start), A9's sandbox prefixes, `--no-model-cache`, and the device records (`/api/ps`,
    `nvidia-smi`, load average, local date) before and after the run. It builds the arm's flags
    from `--prompts` (made absolute: the harnesses run sage in the sandbox) and `--gate`, as §A9.6's
    table. A run is marked `valid_device: false` if the arm's model shows anything but the GPU in
    its records; the dream digest's first and last call are read with it. A run whose start and end
    fall on different local dates is marked `crossed_midnight`, and its notes' dates are checked.
    The wrapper refuses DEV2 until the freeze. Research dev runs with K = 5 and 10, v0.7 dev with
    K = 5; A0 runs with the same `[llm]` file (it makes no LLM call there: no answers).
13. *The variant map.* Development runs take their flags from the wrapper. The variant map
    `eval/research2/a9-variants.json` (DEV2's `run_eval2.py --variant-map`) is written by the
    freeze, with the frozen files' absolute paths, because a variant map's paths are read in the
    sandbox.
14. *Probes* (`eval/research2/a9_probe.py`): the dream's generation and verification on a chosen
    subset of a SAGE dream's candidate pairs, straight against Ollama, with SAGE's request bytes
    (`rebuild` checks them against a dream's recorded sha256s; 4 of 4 for each smoke run). Its C3 is
    SAGE's; its C4 is approximate (content terms are lower-cased alphanumeric runs without the
    lexical index's stopwords), so a probe's outcome counts are a signal, never a result. LLMQ probes
    run `sage search` with the set in a copy of a kept A0 sandbox.
15. *The development analysis* (`eval/research2/a9_dev.py`): A7's comparisons and definitions
    (`a7_dev.py`, `cube_a3.py`) against the split's shared A0; the gate as §A9.2; the research-dev
    audit sample is `random.Random(20261201).sample` over the kept statements in pair order when
    there are more than 40. It refuses DEV2 and `~/sage-eval-sealed`.
16. *The references:* A7's research-dev A0 (`/tmp/sage-r4d-eval/res/rd-A0.json`, sha256
    `488d4aba…aa1a`), A5's v0.7 dev reference and R3's gold chunk ids were copied read-only to
    `/tmp/sage-r5d-eval/refs/`.
17. *Build:* `serde_json`'s `raw_value` feature (already in the lock's build through another
    crate) is named in `Cargo.toml`; `Cargo.lock` is unchanged.
