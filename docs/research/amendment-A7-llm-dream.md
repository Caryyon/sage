# Amendment A7 (2026-12-01, before any code or number for its mechanisms): LLM dreaming vs query-time reasoning

**The pre-registration.** This amendment to the Memory Cube design
([`memory-cube-design.md`](memory-cube-design.md)) is committed alone, on branch
`research/llm-dream` (from `8cbf4aa`), before any code for the mechanisms it registers exists and
before any of their numbers. It is a file of its own so that it doesn't collide with other tracks'
amendments to the design document (A6 belongs to another track; A7 doesn't depend on it). Where A7
and §1–§20 of the design disagree for an A7 arm, A7 wins; everything A7 doesn't name stays as A3,
A4 and A5 registered it (extractor v2, the concept index, `slot()` and its protections, the
inserted-hit fields, the statistics, the run discipline).

It registers two ways of letting the local LLM help association recall, the arms that compare them,
every parameter, both prompts of the dream and the query-time prompt verbatim, the metrics, the
decision rules and the predictions:

1. **DREAM-LLM** (sleep-time inference): `sage dream --llm --infer` reads candidate pairs of
   passages from different sources and writes at most one new statement per pair that follows from
   combining them; a verification pass keeps only supported statements; they are stored as derived
   *inference memories*. At query time a matching inference memory inserts its source passages
   through the existing slot policy, and an LLM answer sees its statement, marked as SAGE's
   inference.
2. **LLMQ** (query-time reasoning, the baseline): after the first retrieval the LLM proposes one
   follow-up query, or none; the second retrieval's best new hit is inserted through the same slot
   policy.

Every parameter below is fixed. There is no tuning grid. The only allowed change is the single
tightening step of rule 3 (§A7.9), whose values are registered here.

**What was computed before this commit.** No A7 code exists and no LLM was called for A7. The only
numbers used below that were not already published are counts read from the *published* A0 hit
lists of research eval v2 (`eval/research2/results/baseline-v0.8/dev-A0.json`, v0.8, no
mechanism): per association question, the plain confidence, the hop ranks and, at K = 5, whether a
hit below rank 1 has a source that appears higher and relevance below `medium` (an upper bound on
`slot()`, which also protects a seed's chain partners; that part needs the concept index and was not
computed); and the highest chunk id among those hits (145), as an estimate of the store's size.
Everything else comes from `cube-R3.md`, `cube-A5.md` and `baseline-v0.8.md`.

---

## A7.1 Why: what A3 and A5 showed, and what the LLM might add

- **The judge was the bottleneck.** With bridge keys built from the concept index, a gold key
  existed for all 12 reachable research-dev questions, but the cross-encoder scored the two-sentence
  key above the best returned passage by the margin for 1 of them (R3). A5's fairer gate let in the
  3 predicted gains and, with them, false fires on 2 of 15 unanswerables and 5 of 77 v0.7 questions;
  at the registered tightening 1 gain was left (`cube-A5.md`). A key is two sentences side by side;
  the cross-encoder has to link "Hugo" with "Hugo Brannigan" itself, and mostly doesn't.
- **An LLM can write the link out.** Given "Samir coaches the juniors" and "Samir Belkacem is a
  backend developer at Lanternbook", a language model can write one statement that resolves the
  entity and joins the two facts. A statement that names the full entity and the asked-for
  attribute is the kind of passage a cross-encoder scores well against the question. Writing it
  while dreaming costs LLM time once per pair, offline; asking the LLM at query time costs it on
  every question. A7 compares the two under one slot policy and one set of rules.
- **The LLM alone doesn't connect the hops at answer time.** On research eval v2 dev (DEV2), A0
  with qwen2.5:7b answers 3 of 26 association questions while both hops are in the top 5 for 7
  (`baseline-v0.8.md`): for at least 4 questions the model sees both passages and still abstains or
  misses. An inference statement shown with the sources targets that too.
- **The reach is narrow, and stated now.** Insertions keep A3's invariants: nothing happens when
  plain confidence is `none` (I4), rank 1 never changes, and only an unprotected redundant-source
  hit can be displaced. On DEV2 at K = 5 (from the published A0 hits):
  - 19 association questions fail `all_hops@5` at A0; 5 of them have confidence `none` (a01, a11,
    a19, a21, a23) and are out of reach.
  - **R = the 14 reachable questions**: a04, a05, a07, a08 (same name), a09, a10, a12, a13 (first
    name or surname vs full name), a15, a16, a17 (alias), a20 (role), a25, a26 (description).
  - For 4 of them no hit below rank 1 is redundant and below `medium` (a04, a09, a12, a20): no slot
    can exist. The upper bound on insertable questions is **10**: a05, a07, a08, a10, a13, a15, a16,
    a17, a25, a26.
  - The concept route (§A7.3) can only pair passages that share a name or a name component: of the
    10, a05, a07, a08, a10, a13 and possibly a17 (shared surname "Ashcombe", unless it is
    AMBIGUOUS). The alias, role and description questions are reachable for DREAM-LLM only through
    the dense route, and for LLMQ only if the follow-up query finds the target.
  - So a gain of +4 needs most of the slot-reachable concept questions to go through every step.

---

## A7.2 The LLM and its settings (both mechanisms and the answers)

| setting | value |
|---|---|
| provider, URL | `ollama`, `http://localhost:11434` (this machine; nothing remote) |
| model | **`qwen2.5:7b`** (the tag the v0.8 baselines used); the Ollama model digest is recorded from `/api/tags` |
| `temperature` | **0** (greedy), for the dream, LLMQ and the answers in every arm, A0 included |
| `seed` | **20261201**, sent as `options.seed` on every call (a new `[llm] seed` key) |
| `num_ctx` | 8192 (SAGE's default) |
| `num_predict` | generation 120, verification 4, LLMQ 48, answers 400 (the default `max_tokens`) |
| calls | strictly one at a time (no concurrent requests from SAGE) |
| `think` | as SAGE's model selection sets it (qwen2.5:7b has no thinking mode) |
| timeout | 120 s per call; an LLM error in the dream stops the dream (no silent skip) |

The `[llm]` file every A7 arm uses (A0 too, for its answers), written to `/tmp/sage-r4d-llm.toml`:

```toml
[llm]
provider = "ollama"
base_url = "http://localhost:11434"
model = "qwen2.5:7b"
temperature = 0.0
seed = 20261201
timeout_secs = 120

[memory]
corrections = false
```

Corrections are off in every arm, and no A7 arm reads supersession records: A7 isolates the two
mechanisms.

**Device.** The GPU is an RTX 4070 Ti (12 GB), free now; another project may reclaim it. Every run
records, at the start and end of each phase and of each dream, Ollama's `/api/ps` (`size_vram` =
`size` means GPU, 0 means CPU, between means split) and `nvidia-smi` (the research2 harness's
`llm_device` snapshot; a wrapper does the same around research-dev and v0.7-dev runs and around
dreams). The dream digest records the device at its first call and its last.

- Runs are made on the GPU while it is free. **CPU fallback:** if Ollama holds the model on the CPU
  (or split) at the start of a run, the run goes ahead and is recorded as a CPU run; cost and
  latency are then reported per device. Decisions don't depend on the device.
- A run whose snapshots show the device changed during the run is **invalid** and is repeated
  (recorded). Determinism checks compare runs on the same device only.
- Dream timeout for CPU runs: the harnesses get `--dream-timeout 28800`.

---

## A7.3 DREAM-LLM: building inference memories (dream phase DI)

`sage dream --json --llm --infer` in the research build (`--features cube`). It runs D0 (lock,
snapshot, binding), D1 (the concept index with extractor v2, I11 check), then **DI**, then D11
(save, digest). With `--no-bridges` (every A7 dream passes it) no bridge keys are built; D9's
supersession pass runs as before (its records are not read by A7 arms). The product's `sage dream`
is unchanged and never calls an LLM.

### Candidate pairs

A pair is two **chunks** (passages) of **different sources**. Two routes:

1. **Concept route** (same name, and first-name / surname / full-name components). The groups are
   A3's (§18.5 steps 1–2, extractor v2): each Phrase with its name-like, eligible, non-AMBIGUOUS
   components forms one group ("Samir Belkacem" with "Samir" and "Belkacem"); every other concept
   with standalone occurrences forms its own group. A group is eligible as in §18.5 (no member STOP,
   HUB, GENERIC or AMBIGUOUS; kind Phrase, name-like Name, Identifier or Acronym; numbers never;
   sdf ≥ 2; df ≤ 64; idf ≥ ln 10). The group's chunks are those with a standalone occurrence of a
   member, in the body or in the title or headings. Its candidate pairs are all pairs of its chunks
   from different sources, ranked by the stored-embedding cosine cos(c, d), descending (ties: the pair
   whose smaller chunk id is lower, then whose larger chunk id is lower). **At most 12 pairs per group** (the best 12). A
   pair reached through several groups is kept once, under the group with the higher IDF (ties:
   normalised form).
2. **Dense route** (cross-source neighbours). For each chunk c, its **3 nearest chunks of other
   sources** by stored cosine. The pair (c, d) is a candidate if
   cos(c, d) ≥ **q90**, where q90 is the 90th percentile (nearest rank) of cos over all unordered
   pairs of chunks from different sources in the store (computed exactly up to 5,000 chunks; above
   that over 10⁶ pairs drawn by a hash seeded with 20261201). Pairs already in the concept list are
   skipped.

**Order and budget.** All concept pairs first, groups in decreasing IDF (ties: normalised form),
each group's pairs in its cosine order; then the dense pairs by cosine, descending (ties: chunk ids).
The dream reads pairs in this order until it has made **N_P = 800 generation calls** in this dream;
the rest are left (`pairs_left`, reported; a later dream continues down the same list). A pair whose
outcome is cached (below) costs no call. **LLM calls per dream: at most 1,600** (800 generation plus
at most one verification per generated statement). No wall-clock budget (`--budget-secs` is not
used in A7); a run where the pair budget binds is valid and says so.

### The passages the LLM reads

Each passage is rendered as `"<title> › <heading> › …\n<chunk text>"` (the answer prompt's header
form without the number), cut at a word end to at most **1,500 characters** (with "…"). Passage A
is the chunk with the lower chunk id (the older memory).

### The generation prompt (verbatim)

System message:

```
You read two passages from one person's own notes and files and say what follows from combining them. You use only what the passages say, never outside knowledge.
```

User message (`{A}` and `{B}` are the rendered passages):

```
Passage A:
{A}

Passage B:
{B}

Do passages A and B mention the same person, place, organisation or thing? It may be named differently in each, for example by a first name in one and a full name in the other. If they do, write ONE new statement that follows only from combining the two passages: it must join a fact from A and a fact from B through that shared person, place, organisation or thing. Name it by the fullest name the passages give. Do not add anything the passages do not say.

Examples:
A: "The Qorvath survey team stores its readings on the Zentrell server." B: "Zentrell is hosted in the Ulvik data centre."
STATEMENT: The Qorvath survey team's readings are stored on the Zentrell server, which is hosted in the Ulvik data centre.
A: "Tessaly leads the Saturday walks." B: "Tessaly Brathwen works as a pharmacist on Kestle Row."
STATEMENT: Tessaly Brathwen, who works as a pharmacist on Kestle Row, leads the Saturday walks.

Reply with exactly one line:
STATEMENT: <one sentence>
If the passages are not about the same person, place, organisation or thing, or combining them gives nothing that neither says alone, reply exactly: NONE
```

(The example names Qorvath, Zentrell, Ulvik, Tessaly, Brathwen and Kestle Row occur in none of the
three dev splits, nor elsewhere in `docs/research` or the README; checked with `grep -ril`. A first
draft's "Mill Lane" occurs in v0.7 dev and was replaced. The sealed split couldn't be checked, by
rule.)

**Parsing (C1).** Trim the reply. If its first non-empty line is `NONE` (any case, an optional final
period) the outcome is `none`. Else the first line that starts with `STATEMENT:` (any case) gives the
statement: the rest of that line, trimmed, with one pair of surrounding quotes removed. No such line,
or a statement outside **4 to 60 words**, is `unparsed`.

### Deterministic checks (C3, C4)

Tokens are maximal runs of letters and digits after NFKC, accent stripping (as the harnesses
normalise), compared lower-cased. A passage's tokens include its title and headings.

- **C3, no new names or values.** Every statement token that contains a digit, and every token of
  two or more characters that starts with an upper-case letter and is not the statement's first
  token, occurs among passage A's or B's tokens. Otherwise `c3_fail`.
- **C4, it combines both.** With *content terms* = the lexical index's terms
  (`lexical::for_each_term`, its stopwords removed), the statement contains at least one content
  term that is in A and not in B, and at least one that is in B and not in A. Otherwise `c4_fail`.

### The verification pass (V, verbatim)

One more call, same model and options, for each statement that passed C1, C3 and C4. System message:
as above. User message:

```
Passage A:
{A}

Passage B:
{B}

Statement: {statement}

Is the statement supported by passages A and B taken together? Treat a first name, a surname or a short form in one passage as the same person or thing as a fuller name in the other, unless something in the passages contradicts it. Answer NO if the statement adds a fact that neither passage states, changes a fact, or joins two different people, places or things. Answer with one word: YES or NO.
```

The first alphabetic run of the reply, upper-cased: `YES` keeps the statement (`kept`); `NO` is
`rejected`; anything else is `verify_unparsed` (not kept). The cross-encoder is not a gate: for every
verified statement the dream records r(statement, A) and r(statement, B) from the store's reranker
as a diagnostic.

### Inference memories: storage, marking, determinism

- **What is stored** (new `cube.bin` sections; `knowledge.bin` is never written):
  - `INFR`, per kept statement in pair order: `{id u32, a chunk_id u64, b chunk_id u64, route u8
    (concept / dense), group u32 (or none), statement UTF-8 (≤ 600 bytes)}`;
  - `IFEM`: the statement's embedding, `f32[384]`, made by the store's embedder on the document side
    (as chunks are), in batches of 32 in id order;
  - `IFLX`: term → memory postings with lengths (`lexical::for_each_term`, the product's BM25
    parameters), as `BKLX` is for keys;
  - `IPRS`, the pair cache: per pair read, both chunk ids, a hash of each rendered passage, the
    outcome (`none`, `unparsed`, `c3_fail`, `c4_fail`, `rejected`, `verify_unparsed`, `kept`) and the
    kept statement's id. A pair is re-read only if a rendered passage changed, or the model digest,
    the options or a prompt changed (all four are in the `params_hash`).
  - Side file `cube.infer.jsonl`: every call of the last dream (pair, route, group, cosine, raw
    replies, outcome, the two cross-encoder diagnostics, tokens and milliseconds). Diagnostic,
    derived, safe to delete.
- **Pointer-only plus the generated text.** A memory holds two chunk ids and SAGE's own sentence;
  no passage text is copied. A memory whose chunk is no longer live is skipped at query time and
  dropped by the next dream.
- **Marked as SAGE's inference, never as knowledge.** A statement never appears as a hit, a source,
  a search result or a citation. It appears only (a) in the `via` of a hit it inserted and in the
  `cube.inference` object, (b) in `sage search` text output as
  `↳ added because SAGE inferred while dreaming (from [a] and [b]): “…”`, (c) in the LLM answer
  prompt's note (§A7.4), and (d) in `sage cube inferences [--json] [--text]`, a read-only listing for
  the audit (statement, both chunks, sources, route, group; `--text` adds both passages). `sage
  sources`, `forget`, `status` and the plain commands never show or read them.
- **Deterministic given the same model and store.** Pair order, rendering, prompts, options,
  temperature 0, the fixed seed and one call at a time are fixed by SAGE, so SAGE contributes no
  variation; whether Ollama returns identical replies for identical requests is measured (rule 1).
- **Idempotent.** A second dream with no new input reads every pair from `IPRS`, makes **0** LLM
  calls (when the first dream's budget didn't bind) and writes byte-identical `INFR`, `IFEM`, `IFLX`
  and `IPRS`. If the first dream's budget bound, the second continues down the same list and only
  adds memories from pairs after the first's last one (reported).
- **NULL switch.** `--infer-no-store` makes every call and computes every outcome exactly as above,
  then writes no `INFR`, `IFEM` or `IFLX` (an empty memory set) and no `IPRS`; the digest reports the
  outcomes.

### Digest (`sage dream --json`)

An `inference` object: `enabled`, `stored` (false under `--infer-no-store`), `model`,
`model_digest`, `options`, `prompts_sha256`, `device.{first_call, last_call}`, `candidates.{concept,
dense, total, groups, capped_per_group, duplicate_across_groups, q90}`, `budget.{pairs: 800,
calls_max: 1600, bound, pairs_left}`, `calls.{generate, verify, total, cached_pairs}`,
`outcomes.{none, unparsed, c3_fail, c4_fail, rejected, verify_unparsed, kept}`, `memories.{total,
new, removed, set_hash}`, `tokens.{prompt, generated}`, `seconds.{total, llm, embed}`, `load_avg`.
`offline` is false. `params_hash` covers every A7 parameter, both prompts, the model name and
digest and the options.

---

## A7.4 Inference recall (`--cube-arm infer`)

For a query q with k hits requested, after plain retrieval (unchanged):

1. **Preconditions** (A3's): **GI0** plain confidence is not `none` (I4); **GI1** no topic intent
   (§6.6's patterns); a reranker is loaded; `cube.bin` holds inference memories. Otherwise nothing
   happens and the result is the plain one.
2. **Memory retrieval** (as §18.6 step 2 for keys): dense cos(q, statement) over every memory (exact
   scan) and BM25 of q over `IFLX`; the best 20 of each list fused by the retriever's linear fusion
   (w = 0.7, min–max over the union; ties: higher cosine, higher BM25, lower id).
3. **Filter**, walking the fused order: skip a memory if one of its chunks is not live; if a chunk it
   would add is a near duplicate of a returned hit (the retriever's rule); **GI3** if cos(q,
   statement) is below the lowest cos(q, e_h) among the returned hits. Memories with both chunks
   already returned are *kept* (they need no slot). Keep the first **N_I = 4**.
4. **Judge.** One parallel reranker call scores r(q, statement) for those memories.
5. **Trial**, in decreasing r (stable, so ties keep the fused order). For the memory m under trial:
   - **GI4, the floor:** r_m ≥ −1.6 (the calibrated `low` boundary). The first memory below it ends
     the trial (`below_floor`).
   - If both of m's chunks are among the returned hits, m **acts as a note** (decision `noted`):
     nothing is inserted, and the trial ends.
   - Otherwise the **slot** (A5's placement, §20.2 step 5′, §20.9 items 13–14): on a copy of the
     list, each of m's missing chunks, in chunk-id order, takes a free place while fewer than k hits
     remain, else removes d = `slot(list, S)` with m's returned chunk, if any, protected; S are the
     seeds (top 3 with logit ≥ −1.6). No slot: `no_slot`, next memory.
   - **GI5, the margin over the displaced:** r_m ≥ ℓ_ref + **δ = 0.5**, ℓ_ref the highest rerank
     logit among the hits the placement removes (−∞ for free places only; +∞ for a removed hit
     without a logit). Fails: `below_margin`, next memory on the unchanged list.
   - The first memory that passes is inserted (decision `inserted`): the removed hits leave, later
     hits move up, the missing chunks are appended at the end in chunk-id order.
   - **At most one inference memory acts per query** (inserted or noted).
6. **Inserted hits** as §18.6 step 7: `dense_score` = cos(q, e_b), `lexical_score` its BM25 row
   score, `rerank_score = None`, `score = min(σ(r_m), score of the hit above)`, `relevance =
   min(level(r_m), plain confidence)`; `via = {kind: "inference", memory, statement, partner,
   key_logit: r_m}`. Confidence is copied (I3). Rank 1 never changes; at most two hits are removed.
7. **`cube.inference`** records the memories judged (id, fused rank, cos, BM25, r, both chunks), the
   `tried` list (as A5's), the decision (`gated`, `none_eligible`, `below_floor`, `no_slot`,
   `below_margin`, `inserted`, `noted`), the removed hits and `key_rank`.

**The note in LLM answers.** In `sage ask --cube --cube-arm infer` (and `infer-llmq`), when a memory
acted (inserted or noted) and **both** of its chunks are among the prompt's numbered sources, the
user message gets this line after the sources (where supersession notes go; there are none with
corrections off) and before the question, with a < b their source numbers:

```
SAGE inferred while dreaming (from [a] and [b]): {statement}
This is SAGE's own inference from sources [a] and [b], not a source; if you use it, cite [a] and [b].
```

Otherwise there is no note (`cube.inference.note` records `added` or the reason). Extractive answers
(no LLM) never use statements. The system rules and everything else in the prompt are unchanged.

**Cost per query** (estimate): the scan and BM25 well under 1 ms at dev size; one reranker call on at
most 4 short pairs, as for bridges (S0 measured 33–56 ms p50 for 2 pairs under load).

---

## A7.5 LLMQ: one follow-up query at ask time (`--cube-arm llmq`)

It runs inside the cube search, so `sage search` and `sage ask` (whose retrieval is the same search)
both use it, and retrieval metrics measure it. For a query q with k hits requested, after plain
retrieval:

1. **Preconditions:** GI0 (confidence not `none`; no LLM call otherwise), GI1 (no topic intent), a
   reranker and an LLM configured.
2. **The prompt (verbatim).** The sources are the first list's hits rendered exactly as the answer
   prompt renders them (`[n] title › heading` then the text; at most 5 sources and 6,000
   characters, the answer defaults). System message:

   ```
   You help a search engine that searches one person's own notes and files. You never answer the question yourself.
   ```

   User message:

   ```
   Question: {q}

   The search found these passages:

   {sources}

   If the passages do not answer the question because it needs a fact about a person, place, organisation or thing that the passages mention but do not give, write ONE short search query that would find that missing fact elsewhere in the notes. Use the names the passages give. Reply with exactly one line:
   QUERY: <search query>
   If the passages already answer the question, or no follow-up search would help, reply exactly: NONE
   ```
3. **Parsing.** The first non-empty line `NONE` (any case, optional period) is `none`. Else the
   first line that starts with `QUERY:` gives q2 (trimmed, one pair of quotes removed), which must
   have 1 to 20 words and differ from q after normalisation; else `unparsed` (treated as none). An
   LLM error leaves the plain list and records `llm_error` (a decisive run with any `llm_error` is
   invalid and is repeated, at most twice, recorded).
4. **Second retrieval:** plain retrieval of q2 with the same k (unchanged retriever, reranker
   included). If its confidence is `none`, decision `q2_none`.
5. **Candidates:** q2's hits in q2's order that are not among the first list's hits and not a near
   duplicate of one (the retriever's rule); the first **N_I = 4**. Each carries its q2 rerank logit
   r2.
6. **Trial**, in q2's order: **GQ4** r2 ≥ −1.6 (the first below ends the trial); the **slot** for the
   one chunk (a free place, else `slot(list, S)`, the same seeds S of the first list); **GQ5**
   r2 ≥ ℓ_ref + **0.5** (ℓ_ref as GI5). The first that passes is appended at rank k (`inserted`);
   else `below_floor`, `no_slot` or `below_margin`. **At most one chunk is inserted per query.**
7. **Inserted hit** as above with `via = {kind: "llmq", query: q2, logit2: r2}`; `relevance =
   min(level(r2), plain confidence)`; confidence copied; rank 1 never changes.
8. **`cube.llmq`** records q2 (or `none`/`unparsed`/`llm_error`), the call's milliseconds and
   tokens, the candidates with r2, `tried`, and the decision.

LLMQ's logits r2 are scored against q2, not q, so GQ5 compares logits from two different queries:
a heuristic margin, as GB5′ was (and as GI5 is for a statement against a passage). LLMQ adds no
note to the answer prompt. **Cost:** one LLM call per gated search, so an `ask` makes two (LLMQ and
the answer).

---

## A7.6 BOTH (`--cube-arm infer-llmq`)

The inference step (§A7.4) runs first. If an inference memory acted (inserted or noted), LLMQ is not
run; otherwise LLMQ (§A7.5) runs on the unchanged list. So at most one insertion per query, as in
every arm, and the answer note works as in DREAM-LLM. In a `--dream` run, BOTH's "before" phase is
LLMQ (no memories exist yet) and its after-minus-before is the dream's contribution on top of LLMQ.

---

## A7.7 Arms

One binary for every arm, built with the real `HOME` for cargo and one cargo command at a time:
`CARGO_TARGET_DIR=/tmp/sage-build-r4d cargo build --release --locked --features cube,bundled-models
--bin sage-cli`. The variants go into `eval/research2/a7-variants.json` (used by both research
harnesses), committed with the code.

| arm | dream | `search` / `ask` flags | role |
|---|---|---|---|
| **A0** | – | plain (no `--cube`) | reference; `[memory] corrections = false`, the A7 `[llm]` for answers |
| **DREAM-LLM** | `sage dream --json --no-bridges --llm --infer` | `--cube --cube-arm infer --cube-gate a5` | sleep-time inference; its "before" phase must equal A0 |
| **LLMQ** | – | `--cube --cube-arm llmq --cube-gate a5` | query-time reasoning |
| **BOTH** | as DREAM-LLM | `--cube --cube-arm infer-llmq --cube-gate a5` | both; "before" = LLMQ |
| **NULL** | `sage dream --json --no-bridges --llm --infer --infer-no-store` | as DREAM-LLM | every retrieval delta exactly 0; answer deltas give the noise floor |
| NULL control | none (`--dream-null`) | as DREAM-LLM | drift control: every delta exactly 0 |
| tightened | as the arm | `--cube-gate a5-tight` | only if rule 3 fires for that arm |

`a5` means floor −1.6 and δ = 0.5 for GI4/GI5 and GQ4/GQ5; `a5-tight` means floor 0.0 and δ = 1.5
(A3's and A5's registered tightening values), also for the note's floor.

**Splits and harnesses** (dev only until rule 6):

- **DEV2**, `eval/research2/dev` (99 questions, 26 association), `run_eval2.py` with `--config
  /tmp/sage-r4d-llm.toml --answers --ollama-url http://localhost:11434 --reference <A0 run>
  --sandbox-prefix sage-r4d-eval2- --dream-timeout 28800`, K = 5 and 10; dream arms with `--dream`
  (before, dream, after, paired deltas), NULL control with `--dream-null`.
- **Research dev**, `eval/research/dev` (91 questions), `run_research_eval.py --config
  /tmp/sage-r4d-llm.toml --variant-map eval/research2/a7-variants.json`, K = 5 and 10, no answers;
  dream arms with `--dream`.
- **v0.7 dev**, `eval/dev` (77 questions), `run_eval.py --config /tmp/sage-r4d-llm.toml` with the
  arm's flags through `--search-arg`/`--ask-arg`, `--dream --dream-arg …` for dream arms, K = 5, no
  answers.
- A0 is run once per split with the A7 binary; on DEV2 A0 with answers is run **twice** (the answer
  noise floor at temperature 0). Every arm runs once per split; nothing is repeated to pick a
  result, except invalid runs (§A7.2, §A7.5), which are repeated and recorded.

---

## A7.8 Metrics and definitions

**Retrieval** (each harness's own metrics): association `all_hops@5` (the headline) and `@10`,
`target_hit`, `anchor_hit`, by bridge type; every other category's metrics as each harness defines
them.

**Answers** (DEV2, `ask --json --no-record`, qwen2.5:7b, temperature 0): every `answer_*` metric of
research eval v2, association `answer_acc` first. Reported, with paired wins and losses; no dev rule
uses them (the secondary sealed claim of rule 6 does).

**Lost question** (against A0 of the same split, per question, at K = 5 **and** at K = 10 where the
harness has both):

- DEV2: correction-true `win@K` true → false; correction-trap `false_supersession@K` false → true
  (with `--reference` A0, so a rank flip or a lost original counts) or `orig_above_trap@K` true →
  false; still-true `hit@1` or `hit@K` true → false; association `all_hops@K` true → false;
  topic-summary any key fact found in A0 and not found; one-shot `hit@K` true → false; unanswerable
  `abstain` true → false; any answerable question `false_abstention` false → true.
- Research dev: §12.2's list (topic-summary any key fact fewer; correction `win@K`; salience
  `important_first@K`; one-shot and direct `hit@K`; unanswerable `abstain`; answerable
  `false_abstention`).
- v0.7 dev: §18.8's list (`hit@5` true → false on answerable questions; `relearn_correct` true →
  false; `abstain` true → false on near-miss and out-of-domain; `false_abstention` false → true).

hit@1 and MRR changes are reported and named, not counted as losses (rank 1 can't change by
construction; a change would be a bug under rule 1).

**Gold chunk** of a question: a chunk that contains, under the harness's normalisation, any of its
spans or their alternatives (association anchor and target; correction new and stale; trap original
and trap; still-true, one-shot and direct evidence; topic key facts; on v0.7 the evidence spans).
Unanswerable questions have none. Computed from a chunk dump of each kept sandbox (chunk ids are the
same in every sandbox of a split, as R3 checked).

**False insert** (A3's false fire, applied to both mechanisms): an insertion (at least one chunk
added) on a question none of whose *named* chunks is gold, where an inference memory names its two
chunks (A3's definition for a key) and an LLMQ insertion names its one chunk. The stricter count, "no
*added* chunk is gold", is reported too. Notes on unanswerable questions are counted and reported.

**Inference-memory precision**, audited by reading **every kept statement on DEV2** with its two
passages. Each gets one label:

- `S`, supported: every fact in it is stated by A or B, and the entity link is consistent with both
  passages and with the rest of the store (same full name; or a first name, surname or short form for
  which the auditor finds, in a chunk dump of the store, no other entity it could name);
- `U-fact`: it adds or changes a fact; `U-link`: it joins two different entities; `U-other`:
  garbled or self-contradictory.

Flags that are not errors: `T` (trivial: needs only one passage), `X` (stale: a fact in it is
corrected by a later passage in the store), `D` (duplicate of another kept statement).
**Precision = #S / #kept.** The labels go to `eval/research2/results/a7-dev2-inference-audit.jsonl`
(memory id, both chunk ids, label, flags, a one-line reason) and are **committed before the
auditor opens the arm's question-level results**: the harness's stdout and results file are not read
until that commit exists. On research dev and v0.7 dev a sample of min(40, kept) statements, drawn
with seed 20261201, is audited the same way and reported (no rule).

**Cost:** per dream, LLM calls (generate, verify), prompt and generated tokens, minutes (total, LLM,
embedding), the device; per LLMQ question, calls, milliseconds and tokens.

**Latency:** per process p50 and p95 wall time of `search -n 5`, `search -n 10` and `ask`, and the
CLI's `elapsed_ms`, for every arm, with the load average before each run. Reported; no A7 rule uses
latency. A product decision would need its own latency and scale rules.

**Funnel** (diagnostic), per association question of DEV2: a gold pair (one chunk gold for the
anchor, the other for the target) is a candidate, and by which route; it is read within the budget;
its outcome; a kept gold statement states the target answer; it is among the 4 judged; its place in
the r order; its decision; all hops in the top 5. For LLMQ: q2, whether q2's retrieval returns a
target chunk, its place, the decision.

---

## A7.9 Decision rules, in this order

1. **K14-A7, determinism and plain output.** Each of these is a bug, fixed before any claim, after
   which every A7 run is repeated (fixing a bug changes no registered parameter):
   - the A7 binary's plain path not reproducing the published A0 hit lists: DEV2
     `eval/research2/results/baseline-v0.8/dev-A0.json` (sources, chunk ids and order of every
     list), and the reference lists A5 used for research dev (`dev-answers-20261130-091823.json`,
     182 lists) and v0.7 dev (`eval/results/dev-v07-20261129-204505.json`, 77 lists), copied
     read-only from the main checkout, where they are git-ignored;
   - any retrieval difference (any hit list, any metric) between NULL's after and before phases, in
     the NULL control, between DREAM-LLM's "before" phase and A0, or in any plain (no `--cube`)
     search after a dream;
   - `knowledge.bin` not byte-identical after a dream;
   - a second dream with no new input making an LLM call (when the first's budget didn't bind) or
     writing different `INFR`, `IFEM`, `IFLX` or `IPRS` bytes, or changing any `--cube` search;
   - two dreams from one state in two sandboxes, on the same device and model digest, sending
     different request bytes (prompt, options) for the same pair.

   Not a bug, but recorded: the two dreams' replies differing for identical request bytes (Ollama
   nondeterminism at temperature 0 with a fixed seed). Then the write-up doesn't call the dream
   deterministic, the decisions use the harness runs' own dreams as they are (no re-roll, no
   choice), and the differing pairs are listed. Likewise BOTH's "before" against LLMQ, and NULL's
   answer deltas, are reported as LLM noise.
2. **Inference precision** (DEV2, DREAM-LLM's dream; BOTH's too if its memory set differs):
   precision ≥ **0.90**. Below it, DREAM-LLM and BOTH **stop**, whatever their retrieval shows.
3. **False inserts, A3's limit (K13)**, per arm (DREAM-LLM, LLMQ, BOTH) against A0, at K = 5: it
   fires if **2 or more of the 15 DEV2 unanswerables**, **2 or more of the 15 research-dev
   unanswerables**, or **4 or more of the 77 v0.7 dev questions** carry a false insert. Then that arm
   is **tightened once** to `a5-tight` and re-run on all three dev splits, and rules 3 and 4 are
   applied at the tightened gate; if it fires again, the arm **stops**.
4. **The dev bar**, per arm at its gate in force: DEV2 association `all_hops@5` **wins − losses ≥ +4
   of 26** against A0, **and zero lost questions** (any category, K = 5 and K = 10) on DEV2, research
   dev and v0.7 dev. Otherwise the arm stops. For a dream arm the arm's result is its "after"
   phase (v0.7 dev: the run after its dream), compared with the split's A0 run. (BOTH passes on its
   own numbers; it doesn't need its parts to pass.)
5. **Freeze.** Before `~/sage-eval-sealed/research2-test` is opened, a dated freeze note records,
   for each arm that passed rules 1–4: the variant, `params_hash`, the binary's sha256, the model
   name and Ollama digest, Ollama's version, the prompts' sha256 and the gate in force.
6. **Sealed (SEALED2), once**, by the track's final sealed stage only, quiet: A0 once and each arm
   that passed dev once, on `~/sage-eval-sealed/research2-test`, with `--answers` and the dream arms
   with `--dream`. The old sealed splits (`~/sage-eval-sealed/test`, `research-test`) are spent and
   are not read by anyone. Only aggregate numbers leave `~/sage-eval-sealed`. Claims:
   - **Mechanism claim** (per arm, "it improves association recall"): association `all_hops@5`
     net **≥ +4** against A0, **no lost question** in any category of SEALED2 (K = 5 and 10), and
     false inserts on **at most 1 of 15** unanswerables.
   - **"Dreaming makes SAGE smarter"** (DREAM-LLM; BOTH too if it ran): in the arm's own paired
     before/after-dream comparison on SEALED2, with no new input between the phases: **at least 4
     association questions improved** (`all_hops@5` false → true) **and 0 questions worsened** in
     any category's lost-question metrics (K = 5 and 10), **and** the precision of the sealed
     dream's kept statements, audited privately by the sealed stage with the same rubric (labels kept
     under `~/sage-eval-sealed/research2-test/`, only the aggregate reported), is ≥ 0.90.
   - **Secondary, answers** ("dreaming makes SAGE's answers better"): the same before/after
     comparison on answers: association `answer_acc` at least 4 improved and 0 answer metrics
     worsened on any question. Made only together with the main dreaming claim.
   - **Comparison** (only if DREAM-LLM and LLMQ both ran sealed): "X recovers more association
     questions than Y" needs X − Y paired net ≥ +3 on `all_hops@5` on SEALED2 **and** on DEV2;
     otherwise "no difference shown". The cost comparison (LLM calls per query vs per dream,
     latency) is reported either way.

   Otherwise no claim, nothing goes on the default path, and nothing is retuned (K11's discipline).
7. **If dev fails, stop.** An arm that fails rule 2, 3 or 4 stops; the note says so plainly, with the
   per-question lists. No further amendment that changes a mechanism, a prompt, a parameter or a rule
   follows in this round; only a readings note the code needs (§A7.13), committed before the first
   A7 number.

---

## A7.10 Statistics

Every arm against A0 of the same split and binary, paired per question: per-category wins and losses
with their ids; exact two-sided McNemar on the discordant pairs; the harnesses' percentile bootstrap
(2,000 resamples; seed 20261201 for research eval v2, 20261130 for the research harness) for each
metric and each paired delta; dream arms also with their before/after deltas. DREAM-LLM against
LLMQ, and BOTH against each, paired the same way. Nothing is tuned, so there is no leave-one-out.
A +4–0 result has McNemar p = 0.125; the bars are decision rules, not significance claims, and the
write-up says so. Gains on association questions whose target can be reached by meaning alone (dev
A0 returns 8 of 26 targets in the top 5, README "Known limitations") are flagged. Answer
differences of 1 to 3 questions are read against the two A0 answer runs and NULL's deltas.

---

## A7.11 Predictions, registered before any code

From the published numbers named above only; no A7 number exists.

| # | prediction |
|---|---|
| P7.1 | K14-A7: NULL, the NULL control and DREAM-LLM's "before" phase give exactly A0's hit lists on all three splits; the plain path reproduces the baselines; `knowledge.bin` is unchanged; a second dream makes 0 calls. Two independent dreams on the GPU return identical replies for every pair with about 75% (greedy decoding is usually, not always, bit-stable on a GPU). |
| P7.2 | Dream on DEV2 (about 146 chunks, 73 sources): 300–900 candidate pairs (concept 150–450, dense 100–450); the 800-call budget binds with about 25% (research dev about 40%, v0.7 dev about 10%); 400–1,400 LLM calls; **6–30 min on the GPU** (2–8 h on the CPU); kept statements **40–200**, 10–35% of the pairs read; `none` is the commonest outcome on dense pairs. |
| P7.3 | **Precision on DEV2 0.80–0.95, point 0.88; chance ≥ 0.90 about 40%.** The likeliest errors are `U-link` (a first name or surname joining two different people) and `U-fact` (a relation the passages imply but don't state); `X` (stale) flags on 2–10 statements, because corrections are off. |
| P7.4 | DREAM-LLM, DEV2 association `all_hops@5`: **net +1 to +5, point +3**, every gain in R and among the 10 slot-reachable questions; likeliest a05, a07, a08, a13, then a10 and a17; at most 1 alias, role or description gain; no association loss. **Chance of ≥ +4: about 25%.** `all_hops@10` net +1 to +5. |
| P7.5 | DREAM-LLM false inserts at the `a5` gate: DEV2 0–3 of 15 (5 unanswerables have a slot candidate at K = 5), research dev 0–3 of 15, v0.7 dev 0–6 of 77; **chance rule 3 fires: about 45%**. At `a5-tight`: 0–1, 0–1, 0–3, and association net 0 to +3. |
| P7.6 | DREAM-LLM loses 0–2 questions outside association over the three splits (none with about 60%); the likeliest loss is a correction-trap original or a correction's new passage removed as a redundant-source hit. |
| P7.7 | **Chance DREAM-LLM passes dev (rules 2–4): about 10%.** |
| P7.8 | LLMQ proposes a follow-up for 50–90% of the gated questions; DEV2 association net **+1 to +6, point +3**, with some gains where the dream can't reach (alias or description); chance of ≥ +4 about 30%. False inserts DEV2 1–4 of 15; **chance rule 3 fires about 55%**; it loses 0–3 questions outside association. **Chance LLMQ passes dev: about 10%.** |
| P7.9 | Latency on the GPU: LLMQ adds **+0.5 to +2.5 s** to the p50 of `search -n 5` and of `ask`; DREAM-LLM adds +10 to +60 ms to `search` (like bridges) and 0 to +0.3 s to `ask` (the note lengthens the prompt). On the CPU LLMQ adds 5–30 s. |
| P7.10 | BOTH: association within [max(DREAM-LLM, LLMQ) − 1, DREAM-LLM + LLMQ]; false inserts at least DREAM-LLM's; chance it passes dev about 10%. |
| P7.11 | Answers on DEV2 (temperature 0): A0 association `answer_acc` 2–5 of 26; the two A0 answer runs differ on 0–3 questions; DREAM-LLM +1 to +6 association answers over A0 (the note helps most where both hops are already in the top 5), LLMQ +1 to +5; unanswerable `ask_abstain` loses 0–2 in each arm. |
| P7.12 | DREAM-LLM against LLMQ on DEV2 association: \|net\| ≤ 2 with about 60%. |
| P7.13 | Research dev association `all_hops@5` (reported, no rule): DREAM-LLM net 0 to +4, LLMQ net 0 to +4. |
| P7.14 | Sealed, given a dev pass: the mechanism claim holds with about 35%, the dreaming claim with about 30%. |

**The likeliest single outcome:** neither arm passes dev. DREAM-LLM stops at precision (rule 2) or at
the +4 bar (rule 4), because the slot policy leaves at most 10 reachable questions and the concept
route reaches about 6 of them; LLMQ stops at false inserts (rule 3) or at a lost question.

---

## A7.12 Run discipline

- Sandboxes are `HOME = SAGE_HOME = /tmp/sage-r4d-<x>` with a `.sage -> .` symlink; the harnesses'
  own sandboxes use `--sandbox-prefix sage-r4d-…` where they take one.
- `CARGO_TARGET_DIR=/tmp/sage-build-r4d`, cargo with the real `HOME`, **one cargo command at a
  time**, no other build directory.
- `~/.sage` is never opened, written or listed; only `~/.sage/corpus/*.txt` may be copied into a
  sandbox (A7 has no scaled run). The `[llm]` file lives under `/tmp`, never in `~/.sage`.
- Work happens only in the worktree `/home/cwolff/Code/sage-r4-wt/llm-dream` on
  `research/llm-dream`; the main checkout is not touched; the branch is never reset or rewritten;
  nothing is pushed.
- Harness runs go one at a time (the GPU and the machine are shared); `uptime` and the device
  snapshots are recorded before and after each run.
- `~/sage-eval-sealed/research2-test` is read only by its author or auditor and by this track's final
  sealed stage; the spent splits by no one.
- Results go to git-ignored JSON plus a committed note `eval/research2/results/a7-llm-dream.md` with
  the commands, the per-question lists, the audit file, the tests, and a "held / didn't hold" line
  for each prediction of §A7.11. Negative results are reported in the same tables as positive ones.

---

## A7.13 What A7 adds, and the order of work

**Adds (research build only, `--features cube`):** `sage dream --llm --infer [--infer-no-store]`;
`--cube-arm infer|llmq|infer-llmq`; the `cube.bin` sections `INFR`, `IFEM`, `IFLX`, `IPRS`; the side
file `cube.infer.jsonl`; `sage cube inferences`; the `[llm] seed` key (sent as `options.seed` when
set; absent, nothing changes); the answer note in `ask --cube` for the `infer` arms;
`eval/research2/a7-variants.json`; the device wrapper for the research-dev and v0.7-dev runs. The
product (default build), its `sage dream`, search, ask and files are unchanged; the plain commands
never read the new sections (I10).

**Order of work:**

1. This amendment, committed alone.
2. The code, with hermetic tests (a fake LLM, no network): C1 parsing, C3 and C4 on their own
   sentences (not dev text), the verification parse, the candidate order and per-group cap, the
   budget and `pairs_left`, the cache (a second dream makes 0 calls; a changed passage is re-read),
   `--infer-no-store` leaving retrieval identical, `knowledge.bin` untouched, inference recall (a
   memory that beats its displaced hit is inserted; both chunks returned gives a note; no slot falls
   through; rank 1 and confidence never change; at most one memory acts), the note's exact text and
   its absence when a chunk isn't a numbered source, LLMQ (parse, `none`, `llm_error` leaves the plain
   list, one insertion at most), BOTH's order, the plain path unchanged, and the dream's JSON being one
   object. Any reading the code needs that A7 doesn't give is appended here as a dated readings
   note, committed before the first A7 number; a reading can't change a registered parameter,
   prompt or rule.
3. The dev runs in §A7.9's order (A0 twice with answers on DEV2, then the arms; the DEV2 precision
   audit committed before its results are read), and the note `a7-llm-dream.md`.
4. Only for arms that pass: the freeze, then SEALED2 once.

### Registered parameters at a glance

| parameter | value |
|---|---|
| model, options | qwen2.5:7b (Ollama, digest recorded), temperature 0, seed 20261201, num_ctx 8192, one call at a time |
| `num_predict` | generation 120, verification 4, LLMQ 48, answers 400 |
| concept groups | A3's §18.5 steps 1–2 (extractor v2, idf ≥ ln 10, df ≤ 64, sdf ≥ 2) |
| pairs per group | 12 (by cosine) |
| dense route | 3 nearest other-source chunks, cos ≥ q90 of all cross-source pairs |
| order | concept (group IDF desc, cosine desc), then dense (cosine desc) |
| budget | 800 generation calls per dream; ≤ 1,600 calls in all |
| passage cut | 1,500 characters |
| statement | 4–60 words; C3 (no new names or values); C4 (a term from A only and one from B only); V = YES |
| memory retrieval | fused dense + BM25, best 20 each, w = 0.7; GI3; N_I = 4 judged |
| gate `a5` | floor −1.6, δ 0.5 over the best removed hit; at most one memory acts per query |
| gate `a5-tight` | floor 0.0, δ 1.5 (rule 3's single tightening) |
| LLMQ | ≤ 5 sources, 6,000 characters; q2 1–20 words; q2 retrieval with the same k; ≤ 4 new hits tried; same gates; one insertion |
| dev bar | DEV2 association `all_hops@5` net ≥ +4 of 26; zero lost questions on DEV2, research dev, v0.7 dev (K = 5 and 10); false inserts < 2/15, < 2/15, < 4/77; DEV2 precision ≥ 0.90 |
| sealed | mechanism ≥ +4 net, no loss, ≤ 1/15 false inserts; dreaming claim ≥ 4 improved and 0 worsened before/after, sealed precision ≥ 0.90 |

---

## A7.14 Readings note (2026-12-01, with the A7 code, before any A7 number)

§A7.13 asks for every reading the code needs that A7 doesn't give to be appended here before the
first A7 number. These are those readings. None changes a registered parameter, prompt or rule, and
none was chosen after seeing an A7 number: none exists. No dev split was read, run or scored to make
them (the only LLM run so far is the code's smoke run, on a tiny invented store). The code is
`src/cube/infer.rs` (DI, the prompts, the parsers, the candidate pairs, the records),
`src/cube/llm.rs` (the client), `src/cube/recall.rs` (the `infer`, `llmq` and `infer-llmq` steps),
`src/cube/dream.rs` (DI in the dream, the sections), `src/app/cube.rs`, `src/bin/sage_cube_cli.rs`,
the note in `src/answer/`, and `[llm] seed` in `src/config.rs` and `src/inference/ollama.rs`; the
tests are `src/cube/tests/a7.rs`, the A7 tests at the end of `src/app/cube/tests.rs` (through a
loopback mock of Ollama), `src/answer/tests.rs` (the note) and `src/inference/ollama.rs` (the seed).

**The dream (§A7.3).**

1. *Where DI runs.* After DB (empty with `--no-bridges`) and before D9; an LLM or embedding error
   stops the dream before D11, so nothing is saved and the previous `cube.bin` stays. A dream
   without `--infer` writes no inference section (memories of an earlier `--infer` dream are
   dropped). `--infer` needs `--llm`, and `--infer-no-store` needs `--infer`.
2. *Concept route.* A group's chunks are its members' postings (standalone occurrences in the body,
   title or headings), as A3's group rows. As in A3 (§18.5 6a, then 6b), the per-group cap of 12 is
   applied first and the cross-group duplicate removal after it; `capped_per_group` and
   `duplicate_across_groups` count what each removed.
3. *Dense route.* Neighbour ties go to the lower chunk id; a pair found from both ends is one pair;
   `dense_in_concept` counts dense pairs skipped because the concept list holds them. q90 is the
   value at rank ⌈0.9·N⌉ of the ascending cosines. Above 5,000 chunks, draw i = 0, 1, … takes
   r = splitmix64(20261201 + 2i) mod n and s = splitmix64(20261201 + 2i + 1) mod n, skipping r = s and
   same-source pairs, until 10⁶ pairs (at most 8·10⁶ draws). A pair's cosine is the dot product of
   the stored, L2-normalised chunk embeddings.
4. *Rendering.* The whole rendered passage (header, "\n", the chunk text trimmed) is cut to 1,500
   characters with the answer prompt's rule (keep 1,499 characters, back to the last whitespace if it
   is in the second half, then "…"). The title is the source's title, trimmed, else the source.
5. *C1.* Lines are trimmed before the tests; `STATEMENT:` is matched case-insensitively at the start
   of a line; one pair of quotes is removed (`"…"`, `“…”`, `'…'`, `‘…’`, `«…»`); words are
   whitespace-separated. A statement over `INFR`'s 600 bytes is `unparsed`.
6. *C3 and C4* read the passages as the LLM read them (rendered and cut, title and headings
   included). Tokens: NFKC, then NFKD without combining marks, thousands separators dropped (the
   harness's rule), maximal runs of Unicode letters and digits. "Contains a digit" is any numeric
   character; "starts with an upper-case letter" is tested after accent stripping.
7. *The cross-encoder diagnostics* r(statement, A) and r(statement, B) (the statement is the query)
   are recorded in `cube.infer.jsonl` for every statement that reached V (kept, rejected or
   verify_unparsed), when the store has a reranker. They are never read by the dream.
8. *Budget and cache.* A cached pair is taken wherever it is in the list, also after the budget
   bound; `pairs_left` counts the uncached pairs not read. `budget.calls_max` is 2·N_P. `IPRS`
   stores the A7 dream `params_hash` (below); a different hash invalidates every entry. A passage's
   hash is fnv64 of its rendered text. A cached `kept` pair takes its statement from the previous
   `INFR` by id (if it is missing, the pair is read again). `IPRS` lists, in list order, the pairs
   read in this dream or an earlier one that are still candidates.
9. *Records.* `INFR.group` is the group's representative concept id in the store's concept index
   (`sage cube inferences` rebuilds the index to show its display form; the side file records the
   display form). A statement is embedded alone (no title), on the document side, L2-normalised.
10. *Digest.* A7's hash is `inference.params_hash`: fnv64 of the dream's A3/A5 hash followed by every
    A7 dream parameter, the model name and digest, the options (temperature, seed, num_ctx, think)
    and the prompts' sha256; the top-level `params_hash` and the file header keep the dream's A3/A5
    hash. `memories.kept` is the statements kept by the dream (also under `--infer-no-store`),
    `memories.total` those stored. `device.first_call` and `device.last_call` are `/api/ps` read
    right after the first and the last call (`gpu`, `cpu`, `split`, `not_loaded`).
11. *NULL.* `--infer-no-store` reads an existing pair cache as the stored arm does (a NULL dream from
    scratch has none) and still writes `cube.infer.jsonl`.

**Recall (§A7.4–§A7.6).**

12. GI3 uses the stored chunk embeddings, as GB3. Without a reranker or a query embedding the step is
    `gated`; a reranker failure is `gated` with an `error`. `cube.inference.acted` holds the memory
    that acted (id, both chunks, statement, r, decision); `noted` changes no hit. The gate in force
    applies to notes too (`a5-tight`'s floor 0.0 is checked before the note).
13. *The note* is two lines appended to the notes block of the user message (after any supersession
    note, before the question, with the same blank line before the block). `cube.inference.note` is
    `added`, `no_memory`, `not_numbered_sources`, `no_llm` (extractive) or `nothing_to_answer`. With
    no note the prompt is byte for byte the plain one (tested).
14. *LLMQ.* The sources are the current list (in BOTH, the unchanged list) rendered with
    `max_sources` 5 and `max_context_chars` 6,000; `{q}` is the question, trimmed. "Differs from q
    after normalisation" uses the harnesses' normalisation. The LLM is made only after GI0 and GI1
    pass, so a gated query sends no request at all. A q2 hit without a logit counts as −∞. Decisions
    beyond §A7.5's: `q2_error` (the second retrieval failed), `no_new_hits` (no candidate), `gated`
    (also when no LLM is configured), and in BOTH `skipped` (a memory acted).
15. A search's `params_hash` in an A7 arm is fnv64 of the gate's A3/A5 hash followed by A7's recall
    parameters and the sha256 of LLMQ's prompts.

**The LLM client and the build.**

16. Ollama `/api/chat`, not streaming; each request is serialised once, its sha256 recorded, and
    posted unchanged. `[llm] seed` is parsed in every build (it is config, shared with the product)
    and is sent as `options.seed` by every Ollama call when set, `sage ask` included (A0's answers);
    unset, nothing is sent and nothing changes. A7's LLM refuses `openai-compatible`; `auto` resolves
    as `sage ask` does. An empty reply is an error (as for answers), so it stops a dream and is
    LLMQ's `llm_error`.
17. `unicode-normalization` (already built through `pdf-extract`) is a direct dependency of the
    `cube` feature only; `Cargo.lock` gains that one line.
