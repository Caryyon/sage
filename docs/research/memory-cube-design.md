# The Memory Cube: synthesised design

Status: research design for branch `research/memory-cube` (on v0.7, PR #65). No cube code
exists yet. This is the design the research track builds. It replaces the three candidate
designs, which are kept unchanged as appendices:

- Appendix A: [`cube-design-engineering.md`](cube-design-engineering.md), the base of this design;
- Appendix B: [`cube-design-neuro.md`](cube-design-neuro.md);
- Appendix C: [`cube-design-dynamics.md`](cube-design-dynamics.md);
- Appendix D (§16): a summary of the two independent reviews that chose the synthesis.

Where this document and an appendix disagree, this document wins. The brief is
[`docs/v0.7-learning-design.md`](../v0.7-learning-design.md), "North star" and "Research track:
the Memory Cube", including the decisions on affect signals and on the success bar. The
yardstick is [`eval/research/README.md`](../../eval/research/README.md).

Numbers marked *measured* come from a run that exists, with its file named. Everything else is
an estimate and is marked as one.

---

## 0. Summary

- **Base and grafts.** The spine is Appendix A (engineering): cheap, staged, kill criteria, the
  product retriever untouched. Grafted onto it:
  - from Appendix B (neuro): concept cells that include name components, the bridged
    cross-encoder as the hop-2 judge, overlapping replay with tiered verification, ACT-R use
    importance, the affect roles, the episode log, the rival baselines and the invariants;
  - from Appendix C (dynamics): the discipline for the map (measured placement with random and
    hash controls, document centring γ = 0.5, conductance gating, basins, Morton levels, the
    halo), the residual query, and the proof that priors are bounded tiebreakers.
- **Two layers, two files.**
  - The *fast layer* (`cube.index.bin`) is a concept index: which chunks mention which names,
    identifiers and phrases. It is updated when you learn, so a new memory can be associated
    with old ones at once, with no dream ("learn instantly").
  - The *slow layer* (`cube.bin`) holds what only dreaming makes: verified links and aliases,
    topic sheets, contradiction flags, use and affect, and the 3D map.
  - Both hold pointers (chunk ids, byte ranges), never copies of text. `knowledge.bin` stays
    the only source of truth, and no cube code writes it.
- **Recall** (`--cube`):
  1. The v0.7 retriever runs unchanged.
  2. If its confidence is `none`, the cube adds nothing, so abstention can't change.
  3. Seeds are the top-3 hits with relevance `low` or better.
  4. Candidates are the other chunks that share a bridge concept with a seed (plus verified
     links after a dream). A cheap prefilter keeps 2.
  5. The cross-encoder judges each as a second hop, with the question plus the seed's bridging
     sentence as its query.
  6. At most one association enters the top k. It replaces the lowest-ranked hit whose source
     already appears higher, and only when that hit is not protected and the judge clears a
     relative gate.
  7. Confidence is copied from plain retrieval, never recomputed.
- **Corrections win** through an online check at `learn`/`remember`: a newer note or file with
  a correction cue that conflicts with an older fact in exactly one value slot supersedes it.
  This component can graduate independently of the association bar.
- **Topic questions** ("what do you know about X?") get a topic sheet: cited sentences about X
  from several sources. Up to 3 of its sentences that aren't already shown are appended to the
  lowest-ranked redundant hit. The step is purely additive (nothing shown is removed), and an
  equal-budget control measures whether the sheet beats "just retrieve more".
- **Dreaming** (`sage dream`) runs these steps:
  1. replay, prioritised and interleaved;
  2. link proposal and verification against the store, including alias discovery;
  3. co-use learning;
  4. entity and region sheets;
  5. contradictions and staleness;
  6. decay of derived state only;
  7. map update;
  8. a digest ("while you were away I connected X and Y").

  Dreams are deterministic for a given count budget and seed.
- **The 3D map** is a self-organising map, measured against random, hash and 2D placement. It
  serves as:
  - the IVF codebook for the kNN graph;
  - the strata for interleaved replay;
  - the units for region sheets;
  - the affect halo that gives newcomers a replay prior;
  - the visualisation.

  It enters recall only as ablation arms.
- **The bar** (exact text in §12.1): at least **3 more association questions net of 26**
  (+10 points) on dev and again on the sealed test; no category of the research eval loses a
  question net; the v0.7 eval within 1 point; `search_n5_reported` p50 delta < 100 ms.
- **Honest expectations, registered now** (§12.8):
  - the fast path alone can probably clear dev: about 55% chance, and about 40% to also clear
    the sealed test;
  - dreaming adds 0–2 association questions, so "dreaming makes it measurably smarter" will
    probably *not* be shown on association with n = 26; topic sheets and corrections are its
    likelier channels;
  - the map most likely adds nothing to recall.
- **Order of work:**
  - S0: oracle, then kill if fewer than 6 actionable questions pass;
  - S1: the fast path;
  - S2: dream links;
  - S3: topic sheets and corrections;
  - S4: map and affect;
  - S5: scale, then the sealed test once.

---

## 1. Evidence that shaped the synthesis

### 1.1 The yardstick that exists

`eval/research/` has a dev split in the repo and a sealed test split in
`~/sage-eval-sealed/research-test/`, each with 91 questions:

| category | n |
|---|---|
| association | 26 |
| topic-summary | 12 |
| correction | 10 |
| salience | 10 |
| one-shot | 8 |
| direct (control) | 10 |
| unanswerable | 15 |

The dev store has 63 sources and 178 chunks (*measured*). All three appendices assumed 60–80
association questions. With 26, one question is 3.8 points, so **+10 points means 3 more
questions answered across both hops, net**. Every piece of power arithmetic in the appendices
(n = 60/80) is void.

### 1.2 Plain v0.7 on research dev (*measured*)

Source: `eval/research/results/dev-20261130-065844.json`, bundled-reranker build
(`sage 0.7.0-dev`), K = 5 unless noted.

| metric | value |
|---|---|
| association `all_hops_hit@5` | **0.115 (3/26)**, CI [0.00, 0.23]; @10 0.192 |
| association `anchor_hit@5` / `target_hit@10` | 0.885 / 0.231 |
| direct (the target hop asked by name) `hit@1` | 1.000 |
| topic-summary `fact_coverage@5` | 0.806 (@10 0.946) |
| correction `win@5` | 0.5 (5/10) |
| salience `important_first@5` | 0.3 (3/10) |
| one-shot `hit@5` / `hit@1` | 1.000 / 0.875 |
| unanswerable `abstain_acc` | 0.533 (near-miss 0.4, out-of-domain 0.8) |
| answerable `false_abstention` | 0.118 (association: 0.308) |
| `search_n5_reported` p50 / p95 (in process) | 356 / 567 ms, on a shared machine under heavy load (v0.7 tuning measured 111 ms p50) |

The targets can be found when they are named (direct hit@1 = 1.0), and anchors are found
(23/26). **Association is the only missing piece, and the headroom is large.**

### 1.3 Confidence is structurally low on bridge questions

Overall confidence is the maximum per-hit relevance (`src/knowledge/retrieve.rs`, the
`confidence` line after the hits are built). On the 26 association questions it is
**medium 3, low 15, none 8** (*measured*). The cross-encoder scores whether a passage *answers*
the question, and the anchor of a bridge question doesn't. So it scores Low or None even at
rank 1.

Consequences:

- Any design that seeds only from confident hits can act on at most 3 questions. That covers
  Appendix A's `logit ≥ 0`, Appendix C's `≥ Medium`, and in practice Appendix B's
  σ(seed)·σ(r_b) ≥ τ_b product.
- Seeds must be chosen for being *anchors*, not answers.

### 1.4 Reach: which dev questions any bar-eligible cube can act on

Funnel:

- 26 questions.
- Minus 8 with confidence `none`, where the cube adds nothing. Seven of those have the anchor
  at rank 1.
- Minus 3 that already pass: a15, a17, a24.
- Minus 3 whose anchor is not in the top 3: a04 at 6, a22 absent, a25 at 4.
- That leaves **12 actionable**, of which a18's anchor is below `low` (logit −1.73 < −1.6),
  so **11** have a seed.

| id | bridge (dir.) | conf. | anchor rank | anchor σ (logit) | literal or name-component bridge? |
|---|---|---|---|---|---|
| a07 | same-name | medium | 1 | 0.785 (+1.30) | yes: "Pemberton Cells" (target already at rank 9) |
| a11 | same-name (reverse) | medium | 1 | 0.649 (+0.61) | yes: "Oona" → "Oona Haverkamp" (component) |
| a16 | partial | medium | 1 | 0.576 (+0.31) | no: "the eleven schools" (a description) |
| a20 | same-name | low | 1 | 0.434 (−0.27) | yes: "Teodor Malik" |
| a26 | same-name | low | 1 | 0.359 (−0.58) | yes: "Tallinn office" |
| a12 | partial | low | 1 | 0.310 (−0.80) | yes: "Hallgarth" (component) |
| a23 | same-name | low | 1 | 0.297 (−0.86) | yes: "Hugo Brannigan" → "Hugo" (component) |
| a14 | same-name | low | 1 | 0.288 (−0.90) | yes: "Galena" |
| a13 | role | low | 1 | 0.256 (−1.07) | no: "our QA lead" / "head of quality" |
| a01 | alias | low | 2 | 0.222 (−1.26) | no, until a dream verifies "Teo" ↔ "Teodor Malik" |
| a19 | same-name | low | 1 | 0.198 (−1.40) | yes: "Northmere Schools Trust" |

Eight of the 11 can be bridged by a concept index that knows name components. The other three
need alias discovery, a description match or an LLM. So the fast path must convert **3 of
about 8**, with no collateral loss, on dev and then again on test.

First-name bridges are common: Oona and Hugo here, and, out of reach today, Bettina, Priya,
Mei-Lin and Bram (confidence `none`) and Ingrid (anchor at rank 4). They are why Appendix A's
refusal to bridge through first names is dropped. Shared first
names (Maria Okafor / Maria Lindqvist in the v0.7 dev world) stay blocked by the AMBIGUOUS flag
(§5.1).

The lexical residual is designed out. The split's validator ensures no question shares a
distinctive term with its target source (0.50 shared content terms per question). So choosing
*which* posting of the bridge concept is the target needs a semantic hop-2 judge. That is why
the bridged cross-encoder is grafted in (§6.5).

### 1.5 Slot exposure (*measured* on the same run)

- **Association questions that already pass** have targets at rank 5 (a15) and rank 4 (a17,
  a24), and an anchor at rank 4 (a15). All of these are *unique-source* hits.
- **Topic-summary.** Rank 5 is a redundant-source hit (its source appears higher) in 9 of 12
  questions. Key facts sit at rank 4 (6 facts, 1 of them on a redundant hit) and rank 5
  (3 facts, 2 on redundant hits).
- **One-shot and direct**: no gold at rank 4 or 5.
- **Correction**: the stale span sits on a redundant hit in c02 and c06. Dropping it can only
  help.
- **v0.7 dev** (reported by review 2): the dev-031 paraphrase gold is at rank 4 on a redundant
  hit, and rank 5 is also redundant.
- **Every one of the 11 actionable questions** has a redundant-source hit available: the
  lowest is at rank 5 for 9 of them, rank 4 for a26 and rank 2 for a07.

So the safe single-slot policy is to **drop the lowest-ranked unprotected redundant-source hit
and append the association at rank k** (Appendix A's P2, refined). Appendix A's default P1
("replace rank 5 if its logit < 0") would cost a15, because every logit is negative in a
low-confidence result. Any two-slot policy would endanger dev-031, a17 and a24. Topic
questions never receive an association (§6.3).

### 1.6 Latency under load

The jina reranker scores 10 full-length pairs in parallel in 232 ms median / 359 ms p95, and in
sequence in 372 ms (`eval/results/tuning-v0.7.md`, at load average 10–25). The baseline
in-process search is already 356 ms p50 on this shared machine.

The cube therefore:

- calls the reranker for at most **2 short pairs**, and only after every cheap condition of the
  gate holds;
- keeps a no-reranker arm as the latency fallback (§6.5);
- runs variant and baseline back to back with the load average recorded (§12.6).

### 1.7 Corrections have headroom too

Correction `win@5` is 5/10 (*measured*). Each of the five losses (c01, c03, c05, c07, c09) is a
later file or note that should supersede an older fact.

- Four carry a correction cue that the cue lists in Appendices A–C would catch: "is now",
  "will now start", "has changed to", "now departs".
- The fifth, the Obsidian change notice (`later/obsidian-console-port.txt`), carries only
  "CHANGE NOTICE" and an unrelated "no longer". So it tests whether the frame match, not the
  cue alone, carries the decision.

---

## 2. The chosen architecture

```
                         knowledge.bin (truth; never written by cube code)
learn/remember ──▶  chunks, embeddings, MemoryMeta  ◀──ids───────────────────────────────┐
     │ --cube                     │                                                        │
     ▼                            │ read-only snapshot                                     │
cube.index.bin (fast layer) ◀─────┤                          cube.bin (slow layer, dream-only writer)
 concepts, postings, components,  │                          links + aliases, topic sheets, conflicts,
 online supersessions             │                          use/affect, map (SOM, cells, basins, halo), kNN
     │                            ▼                                                        ▲
     │      question ─▶ Retriever (v0.7, unchanged) ─▶ hits + logits + confidence          │
     │                            │                                                        │
     └──────────────▶  cube::recall: corrections → seeds → G2 → candidates → prefilter ────┘
                                  → bridged judge → gate → one slot │ topic mode
                                  ▼
                       hits (+via), associations, superseded, topic   (confidence = plain)

sage dream: reconcile → map → affect/use → replay → propose → verify → episodes
            → sheets → contradictions/staleness → decay → save cube.bin → digest
```

### 2.1 What comes from where

| component | taken from | changed here |
|---|---|---|
| Query-time concept index, reconciled at load; new chunks bridge at once | A §5.1–5.2 | concepts include name components with an AMBIGUOUS flag (B §7.1); persisted by `learn/remember --cube`; incremental update proven equal to a rebuild (I11) |
| Seeds | reviews | top-3 hits with relevance ≥ `low`; no σ(seed) multiplier; off when confidence is `none` |
| Unexplained-query guard G2 | A §6.2–6.3 | unchanged |
| Hop-2 prefilter | C §6.3 (residual query f3), A (IDF) | one of three listed scorers, chosen in S0 and then frozen |
| Hop-2 judge | B §8.1 (bridged cross-encoder) | at most 2 pairs; *relative* gate (review 2); cheap no-reranker arm |
| Slot policy | A §6.4 (P2) | lowest *unprotected* redundant-source hit; bridge partners protected |
| Confidence never recomputed; abstention unchanged | A, B, C | – |
| Online supersession | B §9.6 (fast path at `remember`), A §7.5 (note check at reconcile) | covers cue-bearing files as well as notes; can be switched off; can graduate alone |
| Prior as a provable tiebreaker | C §8.4 | its own arm only |
| Topic sheets | A §7.4 (entity hubs), B §9.4 (pointer summaries), C §6.6 (sheets enter hits) | additive continuation of one redundant hit; online sheet before any dream; equal-budget control |
| Replay | B §9.2 (prioritised and interleaved) | count budgets; SLIMM congruence dropped (unvalidated constants) |
| Link verification | A §7.3 (V1–V5), B §7.3 (tiers, Lesk) | fixed rules, no fitted tier-0 model; a labelled audit instead of a training set |
| Alias discovery | A §5.2, B §7.1 | dream-only, rule-proposed and verified; first names allowed if unambiguous |
| Co-use links | B §9.5 (episode log) | – |
| Contradictions | A §7.5 (one differing slot, heading context), B §9.6 (frame/value split) | combined |
| Staleness | A §7.5 (stat + hash) | – |
| Decay | B §5.3, §7.4 (ACT-R; w = max(v, s), so verified links never decay) | one use-importance; no separate strength field |
| Map | C §4–5 (SOM, γ = 0.5, conductance, basins, Morton levels, halo), A §5.3 (IVF codebook) | off the recall path except as ablation arms |
| Affect | B §5 roles, C §8 gate and prior | tone gate ρ ≥ 0.5 (valence) and ≥ 0.4 (arousal) |
| File format | A §9 (sectioned, per-section checksums, lazy load) | two files with one writer each |
| Rival baselines | B (A0+, online bridging), A (PRF), C (kNN graph, placement controls) | all run with the same judge, gate and slot |

### 2.2 What was rejected, and why

| rejected | from | reason |
|---|---|---|
| Absolute gate p2 = σ(logit_seed)·σ(r_b) ≥ τ_b over the grid {0.4…0.7} | B | blocks almost every low-confidence anchor; the factorisation doesn't hold for this reranker on bridge questions (§1.3) |
| Seeds need logit ≥ 0 / relevance ≥ Medium | A, C | reach ≤ 3 of 26 (§1.3) |
| Link evidence needs df ≤ max(3, 0.002·N) | C | rejects about half of the dev bridges (df 3–5 for "Teodor Malik", "Hallgarth", "Hugo", …) |
| A 7-weight logistic recall scorer fitted on the dev multi-hop questions | C | about 20 positives; overfitting |
| Up to 2 insertions into any non-Medium slot | C | every slot of a low-confidence result is exposed, including the anchor |
| P1 (replace rank 5 if its logit < 0) | A | costs a15 (§1.5) |
| Never bridge through first names | A | loses component bridges (Oona, Hugo, Hallgarth) |
| Two displaceable slots (ranks 4–5) | B | dev-031, a17, a24 (§1.5) |
| Links exist only after a dream | B | contradicts "learn instantly", and makes the dream delta an artefact of deferring work |
| `--cube` without `cube.bin` is an error | A | breaks the harness's `--dream` "before" phase (§10.4); without a dream the cube now runs as the fast layer only |
| Fitted tier-0 verifier needing 400 labelled pairs and 300 twice-rated affect sentences before anything runs | B | heavy prerequisites; links get a fixed rule plus a 200-pair audit; affect labels are needed only at S4 |
| The activation wave as the default recall arm | C | its own pilot puts 7% of bridge partners among the 10 nearest; it stays an ablation |
| `sage feedback` for answer ratings | B, C | the name is taken by the v0.6 router (`src/bin/sage.rs`, `Commands::Feedback`); use `sage rate` |

---

## 3. Invariants (each one a hermetic test)

- **I1.** `sage dream` leaves `knowledge.bin` byte-identical and never takes the store's write
  lock. No cube code writes `knowledge.bin`. Derived affect is never written to `MemoryMeta`.
- **I2.** Without `--cube`, output is byte-identical to the same build's v0.7 path. With the
  harness, `--dream` without `--cube` gives deltas of exactly 0.
- **I3.** With `--cube`, `RetrievalResult.confidence` equals the plain confidence, in every arm
  except the exploratory `--cube-bridged-confidence`.
- **I4.** With `--cube` and plain confidence `none`, hits equal plain hits, in every
  bar-eligible arm.
- **I5.** With `--cube`, hits 1..k equal plain hits 1..k in plain order except for:
  - (a) a confirmed supersession placing the new chunk directly above the old one;
  - (b) one redundant-source hit removed, with the later hits moving up one rank and the
    association appended at rank k;
  - (c) adjacent swaps in the `--cube-priors` arm only.

  There is at most one association per result.
- **I6.** Every hit, span, link and sheet sentence resolves to a live chunk id at query time.
  All text shown is read from the store at that moment, except an optional LLM-polished sheet
  in `cube.topic`, which is labelled, verified and invalidated with its sources.
- **I7.** A removed or superseded chunk is never surfaced as an association or sheet sentence,
  and never seeds. As a plain hit it carries `superseded_by`.
- **I8.** Dreams with count budgets are deterministic for a given (store, cube, seed), so
  `--dream-null` deltas are 0, and two dreams from the same state write identical `cube.bin`
  files.
- **I9.** An unreadable or foreign cube file is an error with a hint, never silently empty. A
  missing `cube.bin` is the defined "no dream yet" state (`dreams: 0`), not an error.
- **I10.** Deleting `cube.bin` and `cube.index.bin` loses derived state only. Plain commands
  never open either file.
- **I11.** The fast layer after any sequence of `learn`, `remember`, `forget` and `reindex`
  equals the fast layer rebuilt from scratch (`sage cube index --check`; the dream checks it
  too).
- **I12.** Caps bound query work: a synthetic hub concept with df 10,000 costs the same as one
  with df 64.
- **I13.** Salience pairs, staging/production values and templated version lines are not
  supersessions; "the gateway port changed to 9443" is.

---

## 4. Data structures and file format

The cube refers to memories by **chunk id** (`StoredChunk::id`, a `u64` that is never reused),
never by store row: rows move when sources are removed. A chunk's text never changes under
the same id (a changed file gets new ids), so a pointer `(chunk_id, byte range)` is valid
exactly when the id exists. At load, each layer builds `node → row` with `store.row_of`
(`u32::MAX` marks a tombstone).

### 4.1 Common container

Both files use one container, following `knowledge.bin`'s rules: lengths checked against the
file size before allocating, checksums, atomic save (temp file, fsync, rename, directory
fsync), and helpers shared through a new `knowledge::fileio` module (a refactor of `store.rs`
that doesn't change behaviour).

```text
offset  size     field
0       6        magic  b"SAGECI" (cube.index.bin) | b"SAGECB" (cube.bin)
6       4        format_version u32 LE (= 1)
10      8        header_len u64 LE
18      …        bincode(Header)                      [bincode DefaultOptions, as the store]
…       4        n_sections u32
…       n·32     directory: { tag [u8;4], offset u64, len u64, checksum u64, pad u32 }
…       …        sections: flat little-endian arrays; strings as arena + u32 offsets
…       8        file checksum u64 over every preceding byte (the store's `Checksum`)
```

- **Section checksums.** Each section has its own checksum, so a query reads only the sections
  it needs (seeking through the directory) and verifies everything it reads. The full-file
  checksum is verified by `sage cube status` and by the dream.
- **Compatibility.** Unknown tags are skipped (forward compatibility). A newer
  `format_version` is an error ("upgrade SAGE").
- **Binding.** Both headers bind the file to its store and fast layer:

  ```rust
  struct Binding {
      store_created_at: u64,       // StoreHeader::created_at; differs → ForeignStore error
      embedder_id: String, dim: u32,
      store_next_id_seen: u64,     // ids ≥ this are new since the file was written
      id_digest: u64,              // xor-fold of splitmix64(id) over the covered chunks
      n_chunks: u64,
  }
  ```

  After a `reindex` (new embedder, same ids, same text), the fast layer stays valid, while the
  map, kNN graph and affect directions in `cube.bin` are rebuilt by the next dream. Until then,
  `--cube` uses links, aliases and sheets and says so once.

### 4.2 `cube.index.bin`, the fast layer

There is one writer at a time: `learn --cube`, `remember --cube`, `forget --cube` and
`sage cube index` write it while holding the **store's** write lock, which they hold anyway.
So the index can never race the store it describes. The dream only reads and checks it.

```rust
struct IndexHeader { binding: Binding, extractor_version: u32, params_hash: u64, n_live: u64 }
```

| tag | layout | at 100k (est.) |
|---|---|---|
| `NODE` | `chunk_id u64, flags u16 (NOTE, HAS_CUE, TOMBSTONE), n_occ u16, pad u32`, sorted by id | 1.6 MB |
| `CONC` | `{str_off u32, str_len u16, kind u8 (Phrase, Name, Identifier, Acronym, Number), flags u8 (STOP, HUB, AMBIGUOUS, GENERIC), df u32, sdf u32}` + UTF-8 arena sorted by normalised form (binary search) | ≈ 4.5 MB (150k concepts) |
| `CPOS` | concept → node CSR: `offsets u32[M+1]`, `{node u32 (high bit: title/heading only), standalone u8}` | ≈ 3.8 MB (800k postings) |
| `COMP` | phrase → components and component → phrases CSR (for first names and partial names) | ≈ 0.5 MB |
| `CASE` | lower-cased word → `{cap_mid u32, lower u32}` (case statistics) | ≈ 3 MB |
| `SINI` | word → nodes where it occurs capitalised only at sentence start (for exact incremental re-extraction) | ≈ 1 MB |
| `SUPP` | online supersessions: `{old u64, new u64, concept u32, key u64, old_span (u32,u16), new_span (u32,u16), cue u8, status u8 (Confirmed \| Suspect)}` | < 0.1 MB |

At query time every section except `CASE` and `SINI` is loaded (about 10 MB at 100k). The
node → concepts inverse is rebuilt at load from `CPOS`, which is linear and cheap.

### 4.3 `cube.bin`, the slow layer

The writer is `sage dream` only, under `cube.bin.lock`.

```rust
struct CubeHeader {
    binding: Binding, dreams: u32, params_hash: u64, seed: u64, created_at: u64, updated_at: u64,
    lattice: u16, level: u8,                    // L per side; operating level ℓ* (§8.2)
    affect: Option<AffectDirections>,           // valid only for binding.embedder_id
    episodes_cursor: (u64 /*file identity*/, u64 /*offset*/),
}
```

| tag | layout | at 100k (est.) | read at query time? |
|---|---|---|---|
| `MEMO` | per memory, sorted by chunk id, 40 B: `chunk_id u64, morton u64 (3×16-bit position; MAX = unplaced), cell u32, last_replay u32, replay_count u16, flags u16 (DORMANT, SUPERSEDED, CONFLICT, STALE_SUSPECT, LINKS_DIRTY, NOTE), importance_eff u8, use_strength u8, novelty u8, valence i8, arousal u8, consolidation u8, seen_access u32, pad u16` | 4.0 MB | flags only |
| `PROT` | SOM prototypes `f32[L³·384]`, unit rows | 6.3 MB (16³) | no |
| `CELL` | occupied cells at ℓ*: `prefix u32, start u32, len u32, conductance [u8;26], halo [u8;4], pad u16, basin [u32;3]` (56 B) | ≤ 2.8 MB | no |
| `KNN_` | 16 neighbours per memory: `nbr u32[16], cos u16[16]` (cos·65535, clamped at 0) | 9.6 MB | no |
| `LINK` | CSR by memory, both directions: `offsets u32[n+1]`, `{dst u32, concept u32, kind u8 (Concept, Alias, Knn, CoUse, Description), level u8 (0 rule, 1 reranker, 2 LLM, 3 user), verified u8, use_strength u8, created u16, confirmed u16}` (16 B); out-degree ≤ 12 | 3–7 MB | yes |
| `ALIA` | verified alias pairs `{a u32, b u32 (concept ids), rule u8, level u8, verified u8, pad u8}` | < 0.1 MB | yes |
| `SUMM` | sheets: `{key u32, kind u8 (Entity \| Region), label, spans [(chunk_id u64, start u32, len u32)] ≤ 12, built_dream u32, member_digest u64}`; region centroids `f32[384]`; optional LLM text with per-sentence citations | ≈ 2 MB | spans and labels |
| `BASN` | `{id u32, scale u8, peak_cell u32, n_mem u32, label [u32;5], sheet u32, member_digest u64}` | < 0.2 MB | no |
| `CONT` | dream-found conflicts and supersessions (same record as `SUPP`) | < 0.5 MB | yes |
| `REJ_` | `u64` hashes of rejected pairs, with the dream number | ≤ 1.6 MB | no |
| `AFFC` | tone directions `v_val, v_ar f32[384]`, calibration, held-out ρ | 3 KB | no |
| `STAT` | placement quality history, link audit numbers, verification counts | small | no |

That is about 30–35 MB on disk at 100k, of which about 10 MB is read at query time. At dev
size (178 chunks) both files are under 200 KB.

### 4.4 Side files

All in the data dir (`Sage::home()`), research build only:

| file | written by | content |
|---|---|---|
| `cube.bin.lock` | `sage dream` | write lock (the store's `WriteLock` pattern) |
| `cube.episodes.jsonl` | `ask`/`chat` (unless `--no-record`), `sage rate` | `{"store_created","at","answer_id","ids"}` and `{"answer_id","rating"}`; ids only, never query text; consumed by cursor |
| `last_answer.json` | `ask` (unless `--no-record`) | `answer_id` and cited ids, for `sage rate` |
| `cube.dreams.jsonl` | `sage dream` | one digest per dream, capped at 100 lines |

---

## 5. The fast layer: concepts, index, online supersession

### 5.1 Concept extraction (no model)

The cube tokenises on its own over `StoredChunk::text`, the source title and `heading_path`,
in **original case**. `lexical.rs` is untouched.

- **Tokens** are maximal alphanumeric runs joined by inner `-` `_` `.` `:` `/` (`KES-1418`,
  `v2.3`, `10.0.0.5`, `8443/tcp`), with a trailing `'s`/`’s` stripped.
- **Kinds:**
  - **Identifier:** letters and digits together, dotted quads, ports with a protocol, versions.
  - **Number:** at least 3 digits and not a year between 1900 and 2100. A Number is used for
    corrections; it bridges only if df ≤ 8.
  - **Acronym:** all capitals, at least 2 letters. GENERIC if df > 32.
  - **Name:** a capitalised word that is not sentence-initial. A sentence-initial word counts
    when its store-wide case ratio, cap_mid / (cap_mid + lower), is ≥ 0.8. If the word never
    occurs except sentence-initially, it counts when its lower-case form occurs nowhere in the
    store. So "However" is out and "Teo" is in.
  - **Phrase:** a maximal run of 2–5 Names, allowing `of`, `the`, `de`, `van`, `von`, `da`,
    `del` and `&` inside, with a leading "The" stripped ("Vale of Tarrow Water Board",
    "Hallgarth Farms Cooperative").
  - **Components:** each Name word of a Phrase, recorded in `COMP`.
- **Normalisation:** NFKC, lower case, whitespace collapsed. The display form is the most
  frequent original surface.
- **Flags:**
  - STOP: weekdays, months, titles (Mr/Mrs/Dr/Ms), "I", Chapter/Part/Book/Section/Step/
    Table/Figure/Note headings, Gutenberg boilerplate, single letters, Roman numerals, and any
    concept with sdf > max(50, 2% of sources).
  - HUB: df > 64.
  - AMBIGUOUS: a component of 2 or more distinct phrases (the two Marias).
  - A component is **name-like** if it is at least 3 letters long and its case ratio is ≥ 0.8.
    So "Hallgarth", "Tarrow", "Oona" and "Hugo" are name-like, and "Water", "Schools",
    "Office" and "Cells" are not.
- **Matching** a seed concept c to candidates:
  1. *same form:* `postings(c)`;
  2. *phrase → component:* if c is a Phrase, the standalone occurrences of each name-like,
     non-AMBIGUOUS component of c ("Hugo Brannigan" → "Hugo", "Hallgarth Farms Cooperative"
     → "Hallgarth");
  3. *component → phrase:* if c is a standalone Name that is a name-like component of exactly
     one Phrase p, `postings(p)` ("Oona" → "Oona Haverkamp");
  4. *after a dream:* the postings of c's verified aliases (`ALIA`, §7.4).

  Title and heading occurrences count (high bit in `CPOS`). To stop a title concept linking
  every chunk of a document, candidates are capped at 2 per (concept, candidate source).

### 5.2 Maintenance and reconciliation

- **`learn --cube` / `remember --cube`** (research build): after the store is saved, and still
  under the store's write lock, the command:
  1. extracts concepts for the new chunks;
  2. updates `CASE`;
  3. re-extracts the chunks listed in `SINI` for any word whose case ratio crossed 0.8;
  4. updates df/sdf;
  5. runs the online supersession check (§5.3);
  6. writes `cube.index.bin` atomically.
- **`forget --cube`** tombstones the forgotten ids and recomputes df for the affected concepts.
- **At every `--cube` load,** chunks of the store that aren't in the index are reconciled in
  memory: tombstones for vanished ids, extraction for new ids. Extraction costs about 0.1 ms
  per chunk (estimate, Appendix A). The reconciled state isn't written: searching never
  writes. If more than 2,000 chunks are behind, the CLI says so on stderr ("the cube index is
  N chunks behind; run `sage cube index`"). The search still works, and `cube.index_lag` and
  `cube.load_ms` show the cost in JSON.
- With no `cube.index.bin` at all, the whole index is built in memory at load. This is fine at
  dev size (about 20 ms). At the 17k scaled size it would take about 1.7 s per process, which
  is why scaled runs use the `cube-online` variant (§10.4).
- **Exactness:** I11 holds because every store-wide statistic the extractor reads (`CASE`,
  df, sdf) is maintained incrementally, and the only rule with a store-wide threshold (the
  case ratio) re-extracts exactly the chunks it affects.

### 5.3 Online supersession ("corrections win" at once)

The check runs for each new chunk from a `note:` source or a file, at `learn/remember --cube`
and at reconciliation. Above 20 new chunks in one reconciliation, the rest wait for
`sage cube index` or a dream.

1. **Value sentences.** These are sentences with 1 to 3 value tokens: ports, versions, dates,
   times, money, durations, numbers with units, number words, identifiers, or capitalised
   names other than the shared concept.
2. **Candidates.** Chunks from *older* sources (by `learned_at`) that share a non-hub concept
   with the sentence or are among the new chunk's top 10 hits from plain retrieval run with
   the chunk's text. Retrieval is already loaded by `learn`; this costs one query.
3. **Slot conflict.** Split each sentence into values V and a frame F:
   - F holds the content words, the shared concept, the heading-path tokens, and
     *identifier numbers* (a number after version/batch/step/room/route/chapter/platform/
     firmware, or after a capitalised noun).
   - A conflict needs all of: J(F_s, F_t) ≥ 0.6, |F_s ∩ F_t| ≥ 3, values of the same type that
     are disjoint, and every other identifier token equal (exactly one differing slot).
   - This rejects "Version 2.2 was released on 17 June" against "Version 2.3 was released on
     22 September", and staging against production ports under different headings.
4. **Direction.**
   - If the newer chunk carries a cue, the record is `Confirmed` (new supersedes old). The cue
     list is frozen at the end of S0: changed to, has changed, is now, are now, now, no longer,
     moved to, is moving to, will now, instead of, updated to, revised, rescheduled,
     corrected, correction, change notice, replaces, supersedes.
   - Without a cue, the record is `Suspect`: it is reported and never ranks. Equal
     `learned_at` also gives `Suspect`.
5. The record goes to `SUPP`. The dream re-runs the check over the whole store (§7.7), and
   anything it adds goes to `cube.bin`'s `CONT`.

---

## 6. Recall: integration with the v0.7 retriever

### 6.1 Integration (no change to `retrieve.rs`, `lexical.rs` or `calibration.rs`)

```rust
// src/app/cube.rs: child module of app, #[cfg(feature = "cube")], so it can reach the private
// Sage::loaded() / embedder() / reranker().
pub fn search_cube(&self, q: &str, s: &SearchOptions, c: &CubeOptions) -> Result<CubeRetrieval, AppError> {
    let loaded = self.loaded()?.ok_or(..)?;                      // store + Retriever (v0.7)
    let cube = self.cube(&loaded.store)?;                         // fast layer (reconciled) + Option<slow layer>
    let qemb = self.embedder(..)?.embed_query(q)?;
    let trace = loaded.retriever.retrieve_embedded(q, Some(&qemb), &s.retrieve_options())?;  // unchanged
    let t0 = Instant::now();
    let mut out = cube::recall(&cube, &loaded.store, loaded.retriever.lexical_index(),
                               self.reranker().as_deref(), q, &qemb, trace, c)?;
    out.result.elapsed_ms += t0.elapsed().as_millis() as u64;    // cube time counts in elapsed_ms
    Ok(out)
}
```

It uses only APIs that already exist:

- `RetrievalTrace` (`result.hits` with `rerank_score` logits and `relevance`; `candidates`
  for the control arms);
- `KnowledgeStore::{chunk, embedding, row_of, source_title, header}`;
- `LexicalIndex::{query_terms, doc_freq, score}` and `lexical::for_each_term`;
- `Reranker::score`, which scores each pair in a run of its own;
- `chunk::{split_sentences, embed_text_for, context_header}`;
- `Calibration` thresholds for relevance levels.

`cos(q, b)` for any candidate is one `dot` with the normalised query.

Touch points outside `src/cube`, each behind the feature or behaviour-preserving:

1. `knowledge/mod.rs`: `mod vecmath` becomes `pub(crate) mod vecmath`.
2. `knowledge::fileio` (§4.1).
3. `app.rs`: `#[cfg(feature = "cube")] mod cube;`. Under the feature, `record_access` also
   appends to `cube.episodes.jsonl`, and `ask` writes `last_answer.json`.
4. `src/bin/sage.rs`: gated flags and subcommands (§10).

A fifth change is made only if S1 latency requires it: split `Retriever::run` into the stages
before and after reranking, so the judge's pairs share the head's parallel reranker run
(Appendix A's option B). That is a pure refactor with an equality test over every dev query.

### 6.2 The algorithm

```
recall(trace, q, qemb, opts):
  plain = trace.result;  out = plain.clone();  k = |plain.hits| requested
  ℓ_i = hits[i].rerank_score (logit),  C = plain.confidence

  # 1. corrections win (Confirmed records from SUPP ∪ CONT; off with --cube-no-correct)
  for each (old → new) with old among out.hits:
      annotate old.superseded_by = new
      if new ranks below old or is absent: place new directly above old
         (if absent: drop the hit chosen by slot(), §6.4, else the last hit)

  if C == None and !opts.none_included: return out          # I4: abstention untouched
  if topic_intent(q): return topic_mode(out, …)              # §6.6; no association in topic mode

  # 2. seeds: anchors, not answers
  S = [h ∈ out.hits[0..3] : ℓ_h ≥ L_seed (−1.6, the calibrated `low` boundary), !superseded(h)]
  if S = ∅: return out

  # 3. G2, the single-hop guard: how much of the question do the seeds leave unexplained?
  Q = lexical.query_terms(q) with IDF;  covered = ∪ index terms of text, title and headings of S
  U = Σ_{t∈Q∖covered} idf(t) / Σ_{t∈Q} idf(t);   if U < U_min: return out

  # 4. candidates
  for s in S:
     for c in bridge_concepts(s):         # ≤ 12 by IDF; not STOP/HUB; no token of c is a query term
        for b in match(c) (§5.1) ∪ links(s) (verified, cube.bin, after a dream):
           skip b ∈ out.hits, source(b) = source(s), near-duplicate of a hit (the retriever's
                Jaccard rule), superseded(b), tombstoned(b)
           record (b, s, c, via)           # ≤ 2 per (c, source(b)); ≤ 2,400 touches in all
  P2 = top 2 by the prefilter (§6.5) with the δ-bounded prior tiebreak (§9.4)

  # 5. hop-2 judge: one parallel reranker call, ≤ 2 short pairs
  for (b, s, c) in P2:
     r_b = reranker(q + "\n" + bridge_sentence(s, c), embed_text_for(b) truncated to 160 tokens)
  b* = argmax r_b

  # 6. gate and slot
  d = slot(out.hits, S)                   # §6.4; None if no unprotected redundant hit
  if |out.hits| < k:  append b*  (if it clears the gate below with ℓ_d := −∞)
  elif d is None:     b* → associations  (listed, never counted)
  else:
     τ_eff = τ − Δ_v if (s*, b*) is a dream-verified link else τ
     if r_b* ≥ τ_eff and r_b* ≥ ℓ_d + δ:  remove d; append b* at rank k with `via`
     else:                                b* → associations
  # 7. (--cube-priors arm only) δ-bounded adjacent swaps among plain hits, §9.4
  out.confidence = C                      # I3: copied, never recomputed
```

`bridge_sentence(s, c)` is the first sentence of s (from `chunk::split_sentences`) that
contains c's surface form or one of the forms that matched, cut to 48 tokens. If c occurs only
in the title or headings, it is `context_header(title, heading_path)` plus the first sentence.

### 6.3 Gate summary

| | condition | value |
|---|---|---|
| G0 | plain confidence ≠ `none` (bar arms) | – |
| G1 | the seed is in the top 3 with logit ≥ `L_seed` | −1.6, fixed; the "any top-3 seed" arm is an ablation |
| G2 | unexplained query mass U ≥ `U_min` | tuned, {0.1, 0.2} |
| G3 | b is from another source than its seed, isn't a hit or a near duplicate of one, and isn't superseded | – |
| G4 | literal evidence: c (or the matched component, phrase or verified alias) occurs word-bounded in both texts or headers, **or** (s, b) is a dream-verified link | – |
| G5 | not a topic-intent query | – |
| G6 | r_b ≥ τ_eff (absolute floor) | τ tuned, {−1.6, −0.8, 0}; Δ_v tuned in S2, {0, 0.8} |
| G7 | r_b ≥ ℓ_d + δ (relative to the hit it displaces) | δ tuned, {0, 0.5, 1.0} |
| G8 | a displaceable slot exists (§6.4) | – |

The relative gate G7 follows review 2. The two logits come from different queries (q ⊕ bridge
sentence vs q), so G7 is a heuristic margin, not a calibrated comparison. With low-confidence
results the absolute floor G6 usually binds.

### 6.4 Slot policy (P2, refined)

```
slot(hits, S):
  for i in (k−1) down to 1:                       # 0-based; rank 1 is never redundant
     h = hits[i]
     if source(h) ∉ {source(hits[j]) : j < i}: continue     # unique-source hits are protected
     if relevance(h) ≥ Medium: continue                     # confident hits are protected
     if ∃ s ∈ S: source(h) ≠ source(s) and h shares a bridge concept with s: continue
                                                            # h is already a seed's chain partner
     return i
  return None
```

The association always takes rank k. When a redundant hit above rank k is removed, the hits
below it move up one, so a unique-source hit at rank 5 moves to rank 4 and stays in the top 5.

Arms:

- **P0** never inserts: the association goes to `associations` only. This is the
  regression-free reference.
- **2SLOT** applies the procedure twice. It is an ablation, never the bar configuration.
- **P1** (Appendix A's default) is not run. §1.5 already shows its loss.

The inserted `Hit` is built from the store chunk:

- `dense_score = cos(q, e_b)` and `lexical_score` = b's BM25 row score;
- `rerank_score = None`;
- `score = min(σ(r_b*), score of the hit above)`, so the list stays monotone;
- `relevance = min(relevance(seed), level(r_b*))`, using the calibrated thresholds;
- `via = {kind: concept|component|alias|link, seed: chunk_id, concept: "<surface>",
  bridged_logit: r_b*, prefilter, link_level?}`.

### 6.5 Prefilter and judge

The **prefilter** picks the 2 candidates that go to the judge. S0 chooses one of three scorers
by "the target is among the top 2 of the bridge concept's postings", measured on the 11
actionable dev questions, and the choice is then frozen:

- **F-dense:** cos(q, e_b);
- **F-residual:** cos(q_res, e_b), where q_res = normalise(q − Σ_{s∈S} ⟨q, e_s⟩ e_s) is the
  part of the question the seeds haven't explained (Appendix C, f3);
- **F-idf-residual:** IDF of the bridge concept first, then F-residual.

The **judge** is the bridged cross-encoder r_b (Appendix B §8.1): one call to the existing
reranker, at most 2 pairs of ≤ 48 + 16 tokens of query and ≤ 160 tokens of passage, run in
parallel.

- *Cost:* about 15–40 ms unloaded and 40–120 ms on the loaded shared machine (estimate from
  23–37 ms per full-length pair; S0 measures it).
- *Cheap arm* (`--cube-arm cheap`): no reranker call. The judge is F-residual standardised
  over the candidates, with fixed thresholds set in S0 from the oracle data. This is the
  latency fallback (Appendix B's A2-cheap).
- *Without a reranker* (dev builds without the model, `--lexical-only`): associations are
  listed and nothing is inserted. `cube.judge = "none"` says so. Nothing changes silently.

### 6.6 Topic mode

- **Intent:** a case-insensitive match of
  - `^(what|everything) do (you|i) know about (.+?)\??$`
  - `^tell me (everything )?about (.+)$`
  - `^(summari[sz]e|overview of|give me an overview of|recap) (.+)$`

  or `--topic`. All 12 dev topic questions are "What do you know about X?".
- **Resolve X**, in this order:
  1. the longest concept Phrase or Name inside the normalised X;
  2. after a dream, a verified alias;
  3. after a dream, a region sheet, by votes of the plain top 20 hits' basins (σ(logit) per
     hit).

  If none resolves, there is no topic sheet.
- **Sheet:**
  - the dream sheet for that key, if one exists and its `member_digest` still matches;
  - otherwise, the **online sheet**: the §7.6 algorithm at query time over `match(X)`, without
    aliases or use importance. It costs about 1–15 ms (estimate), so even an undreamt cube has
    one (the dreamless state, §10.4).
- **Into the hits (additive):**
  1. `new` = the sheet's sentences whose normalised text isn't already contained in the top-k
     text, in sheet order, up to 3 sentences and 80 words.
  2. d = `slot(hits, ∅)`.
  3. If d exists and `new` is non-empty, d keeps its whole text and gets
     `"\n\nAlso about X: " + join(new)` appended. d gets
     `appended = {offset, citations: [(chunk_id, start, len)]}`, and `via.kind = "topic"`.
  4. Otherwise the sheet appears only in `cube.topic`.

  Because d's own text is kept, the top k shows a strict superset of the plain text, so
  topic-summary can't lose a fact.
- **Equal-budget control** (`--cube-topic-control`): the same procedure, but `new` comes from
  the next plain candidates after the returned hits (`trace.candidates` in final order) under
  the same 3-sentence / 80-word budget. If the sheet doesn't beat this control, consolidation
  isn't a capability on this eval, only "more text" (§13, K7).
- `cube.topic` always carries the full rendered sheet (≤ 12 sentences, each cited, grouped by
  source with `display_title`). `ask --cube` answers a topic question from the sheet's
  sentences: extractively in order, or as the numbered sources of the grounded LLM prompt.

### 6.7 Output contract (`search --cube --json`)

The JSON is a superset of `sage::app::search_json`, so the harness keeps working:

```json
{"query": "...", "confidence": "low", "elapsed_ms": 371,
 "hits": [{"rank": 1, "...v0.7 fields...": "..."},
          {"rank": 5, "chunk_id": 88, "source": "...", "text": "...", "score": 0.11, "relevance": "low",
           "via": {"kind": "component", "seed": 12, "concept": "Hugo Brannigan → Hugo",
                   "bridged_logit": -0.42, "prefilter": "residual"}}],
 "cube": {"arm": "full", "dreams": 1, "index_lag": 0, "load_ms": 4, "cube_ms": 31, "judge": "reranker",
          "seeds": [12], "gate": {"U": 0.61, "displaced": {"rank": 5, "chunk_id": 40, "logit": -2.1},
                                  "decision": "inserted"},
          "associations": [], "superseded": [{"chunk_id": 311, "by": 9020}], "topic": null}}
```

- `elapsed_ms` includes `cube_ms`. Load time is reported separately as `cube.load_ms`, and the
  harness's wall-clock numbers include it (§12.6).
- `--cube-trace` adds every candidate with its prefilter score, r_b, the plain-query logit
  ℓ(q, b) (one more pair in the same parallel call) and each gate value. It is used only by S0,
  tuning and `sage cube explain`.
- Text output marks an inserted hit "(related to [1] through Hugo Brannigan)" and a superseded
  hit "(superseded by [n])".

### 6.8 Exploratory arms that never count toward the bar

- **`--cube-none` (None-included).** The cube also runs when plain confidence is `none`, and
  confidence stays `none`. It can raise `all_hops_hit@5` on questions where `ask` still
  abstains (7 dev questions have the anchor at rank 1 under `none`). A retrieval gain the user
  never sees in an answer is hollow, so it is reported separately and never counted.
- **`--cube-bridged-confidence`.** A dream-verified link with r_b ≥ τ_conf lifts overall
  confidence from `none` to `low`. This changes abstention, so it must not lose a question in
  `unanswerable`, which includes 4 broken-chain traps shaped exactly like association
  questions. It is the largest lever (8 of 26) and the riskiest, and it stays off the default
  path whatever it shows in this track.

---

## 7. Dreaming (`sage dream`)

### 7.1 Phases

```
D0  lock cube.bin.lock (fail fast); read the store snapshot (atomic rename, no store lock);
    check the binding; diff ids: new / vanished / re-learned sources
    re-learned sources: map old → new chunks of the same source by token Jaccard ≥ 0.8 (greedy);
    matched: use, affect and links re-pointed, LINKS_DIRTY set (re-verified on next replay)
D1  rebuild the fast layer in memory from scratch; compare with cube.index.bin + reconcile (I11);
    a mismatch is reported as a bug and the rebuilt one is used for this dream
D2  map: first dream = full layout; later = place new memories + online refinement on the
    replay sample; re-layout on triggers (§8.3); cells, conductance, quality metrics; kNN graph
D3  use and affect: novelty, explicit importance, ACT-R use, feedback credit from episodes,
    tone (if its gate passed), halo; replay priorities (§7.2)
D4  replay selection (§7.2)
D5  replay events: online SOM step; consolidation counter; overlapping replay → link proposals
    (§7.3) → rule checks → verification queue ordered by priority
D6  verification (§7.3) and alias discovery (§7.4), within the pair budget
D7  episodes → co-use links and feedback (§7.5); cursor advanced
D8  sheets: rebuild dirty entity sheets, then region sheets (§7.6)
D9  contradictions, supersessions, staleness (§7.7)
D10 decay, dormancy, link pruning, out-degree caps (§7.8)
D11 save cube.bin atomically; digest to stdout (or JSON with --json) and cube.dreams.jsonl (§7.9)
```

**Budgets are counts by default,** so a dream is deterministic (I8):

- `--replay N`: the default is min(N_store, 20,000);
- `--verify-pairs M`: the default is 2,000;
- `--llm-calls K`: the default is 20, and only with `--llm`.

`--budget-secs S` is an optional wall-clock cap for users. If it binds, the report says
`"stopped_early": true`. An eval run in which it binds is invalid, and the harness records it.

All random choices (SOM sampling, k-means, the interleaved sample) are seeded from
`--seed` (default: the store's `created_at`).

### 7.2 Replay: prioritised and interleaved (Appendix B §9.2, simplified)

```
need_i = max(I_explicit_i, U_i, 0.5·halo_importance_i) + 0.05
gain_i = 1                                   if new since the last dream, LINKS_DIRTY or re-learned
       = (1 − c_i)·(0.5 + 0.5·novelty_i) + 0.5·[suspect_i]          otherwise
amyg_i = 1 + max(arousal_i, 0.5·halo_arousal_i) + 0.25·|valence_i|   (tone terms are 0 if tone is off)
tag_i  = 1 + 0.5·max{ I_explicit_j : |learned_at_j − learned_at_i| ≤ 1 h, j ≠ i }   (behavioural tagging)
P_i    = need_i · gain_i · amyg_i · tag_i ;   P_i = 0 if DORMANT
```

Here `I_explicit` is `MemoryMeta::importance` (0.75 for `remember`, 1.0 for `--important`),
`U_i` is the ACT-R use importance (§9.1), and `c_i` is the consolidation counter,
`c ← c + 0.25·(1 − c)` per replay.

- **The batch.** Half the batch is the highest P_i (all memories new since the last dream come
  first: "sleep after learning"). The other half is a stratified uniform sample of older placed
  memories, with cells drawn in proportion to size and members drawn uniformly; dormant
  memories are included.
- **The order alternates** prioritised and old: that alternation is the CLS interleaving.
  Ties are broken by a seeded hash.
- **Ablations:** uniform priority, no amygdala term, no tagging, no halo, and no interleaving
  (an all-prioritised batch).

### 7.3 Link proposal and verification

**Proposals** come from overlapping replay. For a replayed focal memory i, partners must be
from another source:

- *concept:* `match(c)` for each bridge concept of i (non-STOP, non-HUB, sdf ≥ 2);
- *alias candidates:* §7.4;
- *kNN:* i's 16 neighbours whose cosine is at or above the store's 90th percentile of
  neighbour cosines. This is the only route for description bridges;
- *co-use:* episodes (§7.5);
- *bridge field (map arm only):* Appendix C's §5.2 superposition. It is ablated and off by
  default.

Each focal memory keeps its best 8 proposals by `idf(c) + cos(i, j) + 0.5·cocites`. Pairs in
`REJ_` from the last 3 dreams are skipped.

**Verification** (the `level` and `verified` fields record the result):

| check | what | cost |
|---|---|---|
| R1 literal | the concept (or matched component or phrase) occurs word-bounded in both texts or headers; kNN-only proposals need a shared term with IDF ≥ 6 | µs |
| R2 specific | not STOP/HUB/AMBIGUOUS; the candidate cap holds | µs |
| R3 corroborated | ≥ 2 independent proposers (concept + kNN, concept + co-use, …), or the two *sources* share ≥ 2 other non-hub concepts | µs |
| V1 reranker | reranker(i's sentence containing c, ≤ 48 tokens → j's `embed_text_for`, ≤ 160 tokens) ≥ −1.6, the calibrated `low` boundary; rejects coincidental collisions such as "Wren" the fraud service vs "Wren" the child | ≈ 23 ms per pair in parallel (*measured* basis: 232 ms per 10 pairs) |
| V2 LLM (`--llm`) | "Do both passages refer to the same ⟨c⟩? Answer YES or NO, then quote the words in each passage that show it." Accepted only if YES **and** both quotes are substrings of the respective texts | one LLM call |

A pair is accepted if R1 ∧ R2 ∧ (V1 ∨ R3), plus V2 when `--llm` is on and the LLM is
reachable. Accepted links are written to `LINK` with `verified`:

- 0.7 for R3 without V1;
- σ(r + 1.6) for a V1 pass;
- 0.95 for V2;
- 1.0 when the user confirms through review.

Rejected pairs go to `REJ_`. A link to a superseded chunk is redirected to its superseder.

**Audit, not training.** At S2, 200 proposed pairs from dev plus books are labelled "same
referent and informative". The audit reports precision of verified and unverified links. The
fixed thresholds above are changed only if verified precision is < 0.85 (K6), and then only
made stricter.

### 7.4 Alias discovery (dream-only)

Rules propose aliases, and verification decides:

- **(a) Prefix name.** A standalone name-like Name x of at least 3 letters that is a proper
  prefix of exactly one name-like component y, of exactly one Phrase p: "Teo" → "Teodor" →
  "Teodor Malik"; "Rafa" → "Rafael Quintero-Nash".
- **(b) Initial and surname.** "R. Achterberg" ↔ "Roz Achterberg": the surname is equal, the
  initial matches, and the pair is unique.
- **(c) Description and role** ("the Tarrow water people", "our QA lead" / "head of
  quality"): proposed only from kNN pairs, accepted only by V2 (LLM). Without an LLM they are
  never accepted, and the report says how many were left unresolved.

(a) and (b) need R3, meaning the two sources share another non-hub concept (for example
"Garnet" near both mentions), plus V1 or V2. Accepted aliases go to `ALIA`. From then on they
take part in `match()` (§5.1, route 4) and in topic resolution.

### 7.5 Co-use and feedback (Hebbian)

For each episode with cited set S and feedback f:

- for each pair i ≠ j in S, `s_ij ← s_ij + 0.3·(1 − s_ij)·g(f)`, with g(+1) = 1,
  g(none) = 0.3 and g(−1) = −1, floored at 0. A CoUse link is created if none exists. Such
  links are grounded in the user's own use, so they need no verification;
- feedback credit `fb_i` (§9.1).

Eval runs use `ask --no-record`, so no episodes exist there. Co-use is measured only in the
scripted-use experiment of S4.

### 7.6 Consolidation: topic sheets (pointers only)

**Entity sheets** are built for each concept with at least 4 member chunks from at least 2
sources and df ≤ 400 (the HUB flag doesn't apply). Members are `match(c)`, plus verified alias
postings after a dream.

**Region sheets** are built for each fine basin (§8.5) with at least 8 non-dormant members from
at least 2 sources. Each is labelled by its top 5 class-based TF-IDF terms.

The same procedure builds both, and also the online sheet (§6.6):

1. **Sentences.** Split member texts with `chunk::split_sentences` into byte ranges. Drop
   sentences under 5 words, near duplicates (token Jaccard > 0.7, which also removes the
   chunker's one-sentence overlaps), sentences of superseded chunks, and sentences of dormant
   chunks unless they are needed for source coverage.
2. **Score.**
   `score(s) = (Σ_{w∈s} idf(w)) / √len(s) + 0.5·min(2, #value tokens)`, then
   `× (1 + 0.5·importance_eff(chunk))`, then `× (1 if s or its heading contains c or an
   alias, else 0.6)`. Online sheets use explicit importance only.
3. **Select** by MMR with λ = 0.7 on token Jaccard. The first pass goes round-robin across
   sources. Selection stops at 12 sentences or 250 words, with at most 3 sentences per chunk.
4. **Store** the `SentPtr`s, the label, `built_dream` and `member_digest`. A region sheet also
   stores the normalised, score-weighted mean of its members' *stored* embeddings as its
   centroid, which costs no embedder call.
5. **Optional `--llm` polish** writes at most 6 sentences, each citing `[n]`. Every number, ID
   and capitalised token must occur in a cited span, or that sentence is dropped. If more than
   30% are dropped, the polish is discarded. Polished text appears only in `cube.topic` and in
   `ask`, never in the appended hit text, which stays verbatim.

The dream's sheet can differ from the online sheet through:

- aliases;
- use importance;
- supersessions and conflicts found by the dream;
- region sheets for topics that no concept names.

That is what the dream's topic-summary delta measures.

### 7.7 Contradictions, supersessions, staleness

- **Store-wide pass.** The §5.3 check runs over every value sentence. Candidate pairs:
  - share a non-hub concept with cos ≥ 0.75, or
  - lie in the same or adjacent cells with cos ≥ 0.85.
- **Results.** A cued direction gives a `Confirmed` supersession. One missed online, for
  example a file learned without `--cube` before a crash, is caught here. No cue gives a
  `Conflict`: reported, never ranked. With `--llm`, V2 can confirm a `Conflict` into a
  direction, but only with quotes that are substrings of both passages.
- **Staleness, report only.**
  - For every file source, `stat` the path. A missing file is reported "gone". If the mtime is
    later than `learned_at`, hash the file; a hash different from `content_hash` is reported
    "changed on disk; run `sage learn <path>`".
  - Time-bound language whose absolute date has passed (will, planned, scheduled, deadline,
    due, next, upcoming, by + a date) is flagged `STALE_SUSPECT`.
  - `note:` and `legacy:` sources are skipped.

### 7.8 Decay: derived state only, nothing is forgotten

- **Link weight** is `w = max(verified, use_strength)`. `use_strength ← 0.95·use_strength`
  per dream; dormant memories' CoUse links decay twice as fast. A link is pruned when w < 0.05
  and level < 3, and out-degree is capped at 12, weakest first. Verified links therefore never
  decay away (Appendix B, H11).
- **Use importance** fades through the ACT-R `−d·ln L` term unless the memory is cited again
  (§9.1). Explicit importance never decays.
- **Dormant** means: no explicit importance, never cited, at least 60 days old, novelty < 0.2,
  and replayed at least 3 times.
  - Effect: replay priority 0 (still interleaved), out of sheets unless needed for source
    coverage, and CoUse links decay faster.
  - Never: deletion from the store, any change to plain recall, or deletion of a verified link.
  - The digest calls dormant memories "resting".

### 7.9 The digest (`sage dream`, `--json`)

Human output (stderr when `--json` is given):

```
Dream 3: 41 s over 17,633 memories (212 new since the last dream; 4,000 replayed, half interleaved).
Connected across documents (verified against your notes and files):
  • Garnet charter > Team  ↔  Newsletter, March  via "Teodor Malik" = "Teo" (alias, verified)
Topics updated: Teodor Malik (9 facts, 4 sources) · Hallgarth Farms Cooperative (7 facts, 3 sources)
Corrections: Pemberton Cells lead time 8 weeks (supplier-contracts-2026.md) → 11 weeks (your note, 30 Nov)
Possible conflicts to review (sage cube review): 1
Changed on disk since learned: ~/notes/garnet-pilot.md (run sage learn to update)
Resting: 1,204 memories haven't mattered in 60 days (still searchable)
```

`--json` prints one object on stdout. The harness stores it as `dream.report`, or withholds it
in quiet mode.

```json
{"dream": 3, "seconds": 41.2, "seed": 1796043150,
 "store": {"chunks": 17633, "new_since_last": 212},
 "budget": {"replay": 4000, "verify_pairs": 2000, "llm_calls": 0, "stopped_early": false},
 "index_check": {"equal": true},
 "links": {"proposed": 9120, "verified": 611, "rejected": 1380, "by_kind": {"concept": 540, "alias": 4, "knn": 51, "co_use": 16}},
 "aliases": {"proposed": 12, "verified": 4, "unresolved_descriptions": 7},
 "sheets": {"entity": 41, "region": 9, "rebuilt": 3},
 "corrections": {"confirmed": 1, "conflicts": 1},
 "stale": {"changed_on_disk": 1, "gone": 0, "time_bound": 3},
 "decay": {"links_pruned": 12, "resting": 1204},
 "map": {"lattice": 14, "level": 1, "occupied_cells": 2301, "knn10_preserved": 0.41,
         "random_control": 0.02, "topographic_error": 0.03, "same_source_share": 0.71, "drift": 0.02},
 "affect": {"tone": false, "valence_rho": 0.38, "arousal_rho": 0.21},
 "digest": ["..."], "cube_bytes": 412339, "params_hash": "9f3c…"}
```

---

## 8. The map (the cube proper)

The design doc says "position means meaning". The map is built so that claim is *measured*:
Appendix C's pilot found that v0.6's hash placement kept 2% of neighbourhoods, the same as
random placement.

### 8.1 Placement input

- Placement uses document-centred vectors: `x_i = normalise(e_i − γ·μ_src(i))` with
  **γ = 0.5**. In the pilot, this cut the same-source share of map neighbours from 93% to 73%
  and doubled the bridge partners among the 10 nearest. γ = 0 is the ablation.
- Conductance, prototypes for kNN, and every recall feature use the *original* `e_i`. Centring
  moves memories on the map, never their scores.
- "Association bending" (Appendix C §4.1, η) is an S4 ablation only.

### 8.2 Lattice, training, positions, levels

- **Lattice:** `L = clamp(round(cbrt(N/6)), 4, 16)` units per side. That gives 4 at dev size
  (178 chunks), 14 at 17k and 16 at 100k (about 24 chunks per unit). S4 also measures 24³ and
  32³ at 17k/100k, because preservation fell from 0.50 to 0.34 between 4 and 26 chunks per
  unit in the pilot.
- **Training:**
  - Initialise from the top 3 principal components of a source-stratified sample of
    min(N, 30k), using randomised SVD; deterministic.
  - Batch spherical SOM, 12 epochs, with a Gaussian neighbourhood whose σ falls geometrically
    from L/2 to 0.7 units.
  - Replay-salient memories weigh 2 in the sums (magnification), capped.
- **Positions** are continuous: a soft-argmax (β = 30) over the BMU and its 26 neighbours,
  clipped to ±0.5 unit. They are quantised to 16 bits per axis and stored as a Morton code.
- **Levels:** level ℓ splits each axis into 2^(4+ℓ) cells (16 … 256), which gives "256³
  addressable". The operating level ℓ\* is the smallest ℓ at which the median occupancy of
  occupied cells is ≤ 4. "Cells subdivide when crowded" therefore means ℓ\* rises with N
  (expected: 0 at dev size, 1 or 2 at 100k; measured in S4).
- Members sorted by Morton code make every cell, at any level, a contiguous range.

### 8.3 Incremental learning and re-layout

- New memories get a BMU and a position.
- **Online refinement** runs over the replay sample with η = 0.02 and σ = 1 unit (slow,
  interleaved learning).
- **Drift** is the share of memories whose ℓ\* cell changed.
- **A full re-layout** runs when any of these holds:
  - N ≥ 1.5× the N at the last layout;
  - topographic error > 0.2;
  - kNN@10 preservation dropped by more than 0.05;
  - drift > 10%;
  - `--relayout`.

  Basins are then re-matched by member Jaccard ≥ 0.5, so their ids and sheets survive.

### 8.4 Conductance

`G(c, n) = clip((cos(μ_c, μ_n) − θ_g) / (1 − θ_g), 0, 1)` for occupied lattice neighbours.
μ is the mean of the members' original embeddings. θ_g is the 30th percentile over adjacent
occupied pairs; it is self-calibrating, because BGE cosines bunch between 0.37 and 0.83.
Folds, where the SOM laid two unrelated topics side by side, become walls.

### 8.5 Basins, the halo, and the kNN graph

- **Basins** (Appendix C §5.3):
  1. Density is `ρ0(c) = Σ_{non-dormant m∈c} (0.5 + 0.5·importance_eff_m)`.
  2. Smooth it with k ∈ {1, 4, 12} gated steps, one per scale.
  3. Watershed by steepest ascent over conducting neighbours.
  4. Persistence merge: adjacent basins merge when the saddle is above 0.8 × the lower peak;
     basins with fewer than 3 members join their best-conducting neighbour.
  5. Stable ids by Jaccard. Labels by c-TF-IDF (`LexicalIndex::doc_freq`).
- **Halo:** the per-cell mean of (importance_eff, arousal, |valence|, novelty), then 3 gated
  Jacobi steps `H ← 0.7·H0 + 0.3·Σ G·H_n / Σ G`. It is used only for replay priority and the
  newcomer prior (§9.3), never for ranking.
- **kNN graph** (16 neighbours, original cosine):
  - exact tiled all-pairs for N ≤ 30k: about 1.1·10¹¹ multiply-adds at 17k, a few seconds at
    the *measured* 24 GMAC/s;
  - above 30k, IVF through the SOM codebook: each memory's candidates are the members of its
    32 nearest units in 384-d. Recall@16 against exact is measured on 1,000 memories, and
    nprobe rises to 64 if it is below 0.9.

### 8.6 Quality, controls and jobs

**Quality metrics,** in every dream report and in `STAT`:

- kNN@10 preservation: the share of a memory's 10 exact neighbours within its cell plus the 26
  around it, and within its 50 nearest map positions;
- topographic error;
- the same-source share of map neighbours;
- bridge-partner proximity versus random cross-document pairs;
- drift.

**Controls,** computed at each full layout: random placement, v0.6-style hash placement, and a
2D SOM with the same unit count (plus a PCA-3 octree in S4).

**Jobs:**

1. the IVF codebook for the kNN graph;
2. the strata for interleaved replay;
3. the units for region sheets;
4. the halo prior for newcomers' replay priority;
5. candidate pairs for the contradiction pass;
6. `sage cube export` for a 3D viewer.

**On the recall path only as arms:**

- `lattice`: members of the seed's cell and its 26 neighbours become extra candidates, through
  the same prefilter, judge and gate;
- `wave`: Appendix C's C1, a 4-step query-conditioned truncated personalised PageRank over the
  gated lattice plus links, with k-winners-take-all M = 128 and α = 0.3.

Each arm is run with random, hash and 2D placement as controls.

**Gate G0** (Appendix C), checked at 17k chunks (dev + 20 books):

- (a) the SOM keeps ≥ 10× random placement's kNN@10 and ≥ 0.25 absolute;
- (b) entity-bridge partners are within the 50 nearest map positions ≥ 1.3× as often as
  random cross-document pairs.

If (b) fails for every γ, the `lattice` and `wave` arms are not run, and the map keeps only
its substrate jobs (K8).

---

## 9. Affect: salience, never feeling

User-facing words are "importance" and "tone". All values are derived, kept in `MEMO`, and
never written to `MemoryMeta` (I1).

### 9.1 Signals

| signal | computation | range |
|---|---|---|
| novelty | `MemoryMeta::novelty` (at insert). If it is `None`, use 1 − max cos over other-source members of the memory's cell and its 26 neighbours, flagged approximate | 0..1 |
| explicit importance | `MemoryMeta::importance`: `remember` 0.75, `--important` 1.0; kept across re-learns by `app.rs` | 0..1 |
| use (ACT-R) | n = `access_count` + episode citations not yet folded; L = days since `learned_at` (≥ 1); `B = ln((n + 1)/(1 − d)) − d·ln L`, d = 0.5; `U = σ(B − 1)` if n > 0, else 0. Only *cited* use counts: being retrieved does not | 0..1 |
| feedback | `sage rate good\|bad` credits or blames the last answer's cited chunks; 30-day half-life | fb⁺, fb⁻ |
| importance_eff | `clamp(max(I_explicit, 0.8·U) + 0.2·fb⁺ − 0.3·fb⁻, 0, 1)` | 0..1 |
| valence / arousal | projection of the stored embedding on directions fitted to a labelled set (§9.2) | −1..1 / 0..1 |

### 9.2 Tone

- **Labelled set:** `eval/research/affect/labels.jsonl`, about 300 sentences written for the
  purpose (ops notes, incidents, letters, recipes, minutes), never taken from eval documents.
  They are rated by two people, or by an LLM with a 50-item human audit, and the agreement is
  reported. About 40 anchor phrases per pole are kept only as a fallback initialisation.
- **Direction:** ridge regression of the labels on the embeddings, with λ by 5-fold CV, or the
  difference of the anchor means, whichever has the higher held-out ρ. Calibration:
  `valence = 2Φ(z) − 1`, `arousal = Φ(z)`, with z standardised over the corpus. Cost: two dot
  products per chunk.
- **Gate:** held-out Spearman ρ ≥ **0.5 for valence** and ≥ **0.4 for arousal**. A dimension
  that fails is disabled and reported as a negative result. Expectation: BGE-small embeds topic
  more than tone, so "outage" reads as negative and urgent. That is roughly right for salience,
  which is why tone only reorders replay.
- With `--llm`, a dream may re-score tone for the 200 highest-importance memories, recording
  the source.

### 9.3 Roles

| signal | replay priority | recall |
|---|---|---|
| importance_eff | the need term | the prior (§9.4) |
| novelty | the gain term | the prior, small weight |
| arousal (+ halo arousal) | multiplier (the "amygdala" term) | none |
| valence | \|valence\| as a small multiplier | none (shown in `cube show` and the digest) |
| temporal tag (same session as an important item) | multiplier | none |
| halo importance | need for newcomers before they have any use | the prior, small weight |

### 9.4 The prior is a provable tiebreaker (Appendix C §8.4)

`π(m) = 0.6·importance_eff + 0.25·halo_importance + 0.15·novelty`, which lies in [0, 1].

- **Among cube candidates** (always on): `z'(m) = z(m) + δ_c·π(m)` on the prefilter score
  standardised over the candidates, with δ_c = 0.02 fixed. Since π ∈ [0, 1],
  `z'(a) − z'(b) ≥ z(a) − z(b) − δ_c`, so a gap larger than δ_c is never inverted.
- **Among plain hits** (`--cube-priors` arm only): two adjacent hits with the same relevance
  level and logits within δ_h may swap if the lower one has the higher π. δ_h is tuned in S4
  over {0, 0.05, 0.1}. A swap never crosses a relevance level and never moves a hit by more
  than one rank. The arm is off for the bar runs and reported separately with its own
  displaced-gold count. Its target is the salience category (baseline 3/10).

---

## 10. CLI and API contract (research build)

### 10.1 Build

- A new lean cargo feature: `cube = []`, with no candle and no `embedded-llm`. `research`
  doesn't imply it.
- The eval binary is built with `--features cube,bundled-reranker` into its own
  `CARGO_TARGET_DIR`. The **same binary** runs the plain baseline (no `--cube`), which must
  reproduce the v0.7 baseline JSON (I2).
- Builds without `cube` keep today's CLI exactly.

### 10.2 Commands

```
sage search "<q>" [--json] [-n N] --cube [--cube-arm ARM] [--cube-slots 1|2] [--cube-seeds low|any]
                  [--cube-none] [--cube-bridged-confidence] [--cube-priors] [--cube-no-correct]
                  [--cube-no-topic] [--cube-topic-control] [--cube-param KEY=VALUE]... [--cube-trace]
sage ask "<q>" [--json] [--no-llm] [-k N] [--no-record] --cube [same --cube-* flags] [--topic]
sage learn <paths…> [-r] [--important] [--cube]       # --cube: also update cube.index.bin (§5.2)
sage remember "<text>" [--important] [--cube]         # --cube: also the online correction check (§5.3)
sage forget <source> [--cube]

sage dream [--json] [--replay N] [--verify-pairs M] [--llm [--llm-calls K]] [--seed S]
           [--budget-secs S] [--no-verify] [--uniform-replay] [--no-interleave] [--no-sheets]
           [--relayout] [--rebuild] [--dry-run]
sage dream --grid [--show] [--steps N]                # the v0.6 NCA-grid dream, kept as is

sage cube status [--json]           # both layers: sizes, binding, lag, dreams, quality, counts, last digest
sage cube index [--check]           # rebuild the fast layer (store write lock) / verify I11
sage cube explain "<q>" [--json]    # seeds, U, candidates, prefilter, r_b, ℓ(q,b), every gate value
sage cube show <chunk-id|source>    # concepts, links + evidence, cell, basin, affect, priority
sage cube links <chunk-id|source>   # verified links with evidence and level
sage cube topic "<name>"            # a sheet, cited
sage cube review [--accept ID | --reject ID] [--json]   # conflicts and supersessions
sage cube export [--format json|ply] --out FILE         # map + links for a viewer
sage cube reset                     # delete cube.bin, cube.index.bin and cube.* logs (store untouched)
sage rate good|bad                  # feedback on the last answer's cited chunks
```

- **`sage dream` in a `cube` build** runs the cube dream. The v0.6 grid dream
  (`Commands::Dream { show, steps }` in `src/bin/sage.rs` today) moves behind `--grid`, so
  `sage dream --json` is unambiguous.
- **`sage dream --json` in a build without `cube`** is rejected by the argument parser (non-zero
  exit), so the harness skips its "after" phase. That is the right outcome for a plain build.
- **Exit codes:** 0 on success, including "nothing to do" for an empty store; non-zero on any
  error, including a foreign or corrupt cube file.
- **`sage status --json`** in a `cube` build adds
  `"cube": {"index": {"bytes", "lag", "concepts"}, "dreams", "last_dream_at", "bytes"}`. The
  harness records this as `status_after`.
- **`--cube-arm`** values:

  | arm | what it does |
  |---|---|
  | `full` (default) | fast layer + dream links and aliases + corrections + topic mode |
  | `fast` | ignores `cube.bin`: the online-bridging rival, Appendix B's A1 |
  | `prf` | candidates from one BM25 pass over the seeds' rare terms that the query lacks (Appendix C's f4, Appendix A's PRF baseline), same judge and gate |
  | `p0` | never insert |
  | `cheap` | no reranker judge |
  | `a0plus` | plain with `rerank_candidates = 13`, no cube: "it just reranks more" |
  | `links-only` | dream links, no concept postings |
  | `knn-ppr` | personalised PageRank on the kNN graph, seeded like the cube |
  | `lattice`, `wave` | §8.6 |

- **`--cube-param`** overrides a tuned knob (`tau`, `delta`, `u_min`, `delta_v`, `delta_h`)
  for grid runs without rebuilding. The values used are echoed in `cube.params`.

### 10.3 Library API (`src/app/cube.rs`, `impl Sage`, `#[cfg(feature = "cube")]`)

```rust
pub fn search_cube(&self, q: &str, s: &SearchOptions, c: &CubeOptions) -> Result<CubeRetrieval, AppError>;
pub fn ask_cube(&self, q: &str, a: &AskOptions, c: &CubeOptions) -> Result<(Answer, CubeRetrieval), AppError>;
pub fn dream(&mut self, o: &DreamOptions) -> Result<DreamReport, AppError>;
pub fn cube_index(&mut self, check_only: bool) -> Result<IndexReport, AppError>;
pub fn cube_status(&self) -> Result<CubeStatus, AppError>;
pub fn topic(&self, name: &str) -> Result<Option<TopicSheet>, AppError>;
pub fn review(&mut self, d: ReviewDecision) -> Result<(), AppError>;
pub fn rate(&mut self, good: bool) -> Result<usize, AppError>;

pub struct CubeRetrieval {
    pub result: RetrievalResult,            // plain-compatible; confidence = plain (I3)
    pub associations: Vec<Association>,     // judged but not inserted
    pub superseded: Vec<(u64, u64)>,
    pub topic: Option<TopicSheet>,
    pub info: CubeInfo,                     // arm, dreams, lag, load_ms, cube_ms, judge, gate trace
}
```

The `Hit` and `RetrievalResult` contract types are unchanged. `via` and `appended` live in a
parallel `Vec<Option<HitCubeInfo>>` and are merged into the JSON. MCP is unchanged in this
research phase.

### 10.4 Alignment with `eval/research/README.md`

| harness mode | what it runs | behaviour in a `cube` build |
|---|---|---|
| plain (no `--variant`) | `search --json -n K`; `ask --json --no-record` | the v0.7 path, byte-identical (I2) |
| `--variant cube` (built in: `--cube` on search and ask) | `search … --cube`; `ask … --cube` | the `full` arm. Without `cube.bin` this is the **dreamless state**: fast layer, online supersessions, online topic sheets, `dreams: 0` |
| `--variant cube --dream` | before; `sage dream --json`; `sage status --json`; after | before = dreamless; after = dreamless + one dream. **The delta is what dreaming adds beyond online bridging** |
| `--variant cube --dream-null` | before; after | every delta must be exactly 0 (I8) |
| `--dream` without a variant | before; dream; after | every delta must be exactly 0 (I1, I2): a free invariant check |
| `--scaled` | books are learned after the corpus | use `cube-online`, so the index is persisted at learn time; otherwise every search pays the in-memory build |
| quiet (sealed) | the same, quiet | unchanged: the harness stores no text, and the cube's stderr notices never contain question or passage text |

The proposed `eval/research/cube-variants.json` is created at S1 in its own commit and used
with `--variant-map`:

```json
{"cube-online": {"learn": ["--cube"], "remember": ["--cube"], "search": ["--cube"], "ask": ["--cube"]},
 "cube-fast":   {"search": ["--cube", "--cube-arm", "fast"], "ask": ["--cube", "--cube-arm", "fast"]},
 "cube-prf":    {"search": ["--cube", "--cube-arm", "prf"],  "ask": ["--cube", "--cube-arm", "prf"]},
 "cube-p0":     {"search": ["--cube", "--cube-arm", "p0"],   "ask": ["--cube", "--cube-arm", "p0"]},
 "cube-cheap":  {"search": ["--cube", "--cube-arm", "cheap"], "ask": ["--cube", "--cube-arm", "cheap"]},
 "a0plus":      {"search": ["--cube", "--cube-arm", "a0plus"], "ask": ["--cube", "--cube-arm", "a0plus"]},
 "cube-2slot":  {"search": ["--cube", "--cube-slots", "2"], "ask": ["--cube", "--cube-slots", "2"]},
 "cube-seedsany": {"search": ["--cube", "--cube-seeds", "any"], "ask": ["--cube", "--cube-seeds", "any"]},
 "cube-none":   {"search": ["--cube", "--cube-none"], "ask": ["--cube", "--cube-none"]},
 "cube-topic-control": {"search": ["--cube", "--cube-topic-control"], "ask": ["--cube", "--cube-topic-control"]},
 "cube-priors": {"search": ["--cube", "--cube-priors"], "ask": ["--cube", "--cube-priors"]},
 "cube-noverify": {"search": ["--cube"], "ask": ["--cube"], "dream": ["--no-verify"]},
 "cube-uniform":  {"search": ["--cube"], "ask": ["--cube"], "dream": ["--uniform-replay"]}}
```

Harness changes this design asks of the eval workstream (separate commits, each with a test on
`fake_sage.py`):

1. record per-hit `relevance`, `rerank_score` and `via` in the result JSON (today it keeps
   `rank`, `source`, `score` and the text);
2. record the `cube` object of each search when not quiet;
3. teach `fake_sage.py` `--cube` on `learn`/`remember` and the `--cube-*` flags it should
   ignore.

The `cube.load_ms` and wall-clock numbers already flow through the existing latency fields.

---

## 11. Cost model

The measured bases are:

- the scan and tiled-dot benchmarks of Appendix A §11: 14.5 ms to scan 100k × 384 on one
  thread, and 24 GMAC/s tiled, both at load average about 42;
- the reranker timings in `eval/results/tuning-v0.7.md`;
- the pilot of Appendix C §2.3.

Everything else is an estimate.

**Per query** (in process, added to plain):

| step | dev (178) | 100k |
|---|---|---|
| corrections, seeds, G2, candidate expansion (≤ 2,400 touches) | < 0.5 ms | < 1 ms |
| prefilter (residual cosines over ≤ 2,400 candidates) | < 0.1 ms | ≤ 1 ms |
| judge: ≤ 2 short reranker pairs in parallel, only when gates G0–G5 hold | 15–40 ms unloaded; 40–120 ms loaded | same (doesn't grow with N) |
| online topic sheet (topic intent only) | < 1 ms | 1–15 ms |
| **total** | **+1–2 ms without a judge call; +20–120 ms with one** | **+3–8 ms / +25–125 ms** |

**Per process:**

- loading the query-time sections takes under 5 ms at dev size and about 15–45 ms for about
  20 MB at 100k;
- reconciliation costs about 0.1 ms per chunk behind.

**Sizes:** see §4.2–4.3. At 100k, `cube.index.bin` is about 14 MB and `cube.bin` about
30–35 MB, of which about 20 MB in total is read per query.

**Dream** (8 threads):

| phase | dev | 17k | 100k |
|---|---|---|---|
| fast-layer rebuild and check | ms | 1–2 s | 2–4 s |
| map: full layout / incremental | < 1 s | 10–30 s / 2–5 s | 30 s–2 min / 5–15 s |
| kNN graph (exact ≤ 30k, IVF above) | ms | 3–8 s | 8–15 s |
| replay and proposals | ms | 1–3 s | 3–10 s |
| verification (≤ 2,000 reranker pairs; about 23 ms per pair in parallel) | ≈ 5–15 s (≤ 600 pairs) | ≈ 45 s | ≈ 45 s |
| sheets, contradictions, staleness, decay, save | < 1 s | 5–15 s | 15–40 s |
| **total** | **≈ 10–20 s** | **≈ 1.5–2 min first, ≈ 1 min after** | **≈ 2.5–4 min first, 1–1.5 min after** |

Peak RAM stays under 1 GB at 100k (store about 0.26 GB, models about 0.3–0.4 GB, cube and
buffers about 0.2 GB). `--llm` adds 5–30 s per CPU-LLM call, capped by `--llm-calls`.

---

## 12. Experiment plan

### 12.1 The success criteria, verbatim from `docs/v0.7-learning-design.md`

> Success bar to join the default path: ≥10 points absolute gain on multi-hop recall@5 on dev,
> confirmed on a sealed test split, with no category regressing by more than 1 point and
> <100 ms added latency. The new categories get their own dev/sealed-test split, written
> independently, like the v0.7 eval.

> It joins the default path only if it beats the plain retriever on new eval categories
> (association, salience, consolidation) without hurting the existing ones.

and the north-star claim:

> **dreaming makes it measurably smarter**: cross-document and topic-summary accuracy rises
> after a dream cycle, with no new input.

### 12.2 Operational form (from `eval/research/README.md`, "Deciding")

| criterion | measured as | pass |
|---|---|---|
| gain | `association/all_hops_hit@5`, variant minus baseline, same build, same split; paired per question | **≥ +3 questions net of 26** on dev **and** on `~/sage-eval-sealed/research-test` |
| no regression (research eval) | every other category, paired per question | no category loses a question net. "Lost" means: topic-summary, any key fact fewer; correction, `win@5` true → false; salience, `important_first@5` true → false; one-shot and direct, `hit@5` true → false (hit@1 changes reported); unanswerable, `abstain` true → false; any answerable question, `false_abstention` false → true |
| no regression (v0.7 eval) | `eval/run_eval.py --search-arg=--cube --ask-arg=--cube` on the v0.7 dev split (test split once, at S5) | no category down more than 1 point; in practice, no question lost |
| latency | `search_n5_reported` p50, variant minus baseline, back to back in one session with the load average recorded | < 100 ms; the p95 delta and the per-process wall delta are also reported and expected < 100 ms at dev and 17k |
| consolidation and salience | topic-summary `fact_coverage@5` and salience `important_first@5`, paired | reported against plain; must not lose (above); a gain is a secondary claim |
| dreaming | `--variant cube --dream` deltas | association **and** topic-summary deltas positive with a 95% bootstrap CI excluding 0; `--dream-null` deltas exactly 0; no other category loses a question |

Two arithmetic notes, stated before any data:

- **3–0 is not significant.** With n = 26, a 3-win/0-loss result has an exact two-sided
  McNemar p of 0.25. The bar is a pre-declared decision rule, not a significance claim, and
  the write-up says so.
- **The dreaming rule needs at least 4 improved and 0 worsened.** For the association delta's
  percentile CI to exclude 0, the chance that a bootstrap resample contains none of the
  improved questions must be below 2.5%. With 3 improved it is (23/26)²⁶ ≈ 4.1%; with 4 it is
  (22/26)²⁶ ≈ 1.3%. So the dreaming rule needs at least 4 association questions improved and 0
  worsened by the dream alone.

**The bar's variant** is chosen on dev before the sealed run. It is the `full` arm after one
dream if the dream adds anything there, else the dreamless `full` arm. In either case it runs
with frozen parameters (`params_hash` recorded).

### 12.3 Pre-registration

This document is the pre-registration. Before any S1 number exists:

- S0 may choose only among the options listed here: the prefilter scorer, the cheap-judge
  thresholds, and the final cue list.
- Those choices are appended to this file as a dated amendment, committed before S1.
- Any later change to a frozen item needs a dated amendment with its reason. The results
  report lists every amendment.

**Tuned on dev only** (the only knobs):

| knob | grid | stage |
|---|---|---|
| τ (absolute judge floor) | {−1.6, −0.8, 0} | S1 |
| δ (margin over the displaced hit) | {0, 0.5, 1.0} | S1 |
| U_min (G2) | {0.1, 0.2} | S1 |
| Δ_v (lower floor for dream-verified links) | {0, 0.8} | S2 |
| δ_h (priors arm) | {0, 0.05, 0.1} | S4 |

- **Objective:** maximise the net association gain on research dev, subject to zero lost
  questions on every other question of research dev and of v0.7 dev. Ties go to the more
  conservative setting: higher τ, then δ, then U_min.
- **Cross-validation:** leave-one-out over the 26 association questions is reported next to
  the in-sample number.
- **One tuning loop per stage.** No second grid after seeing the first grid's result (K1).

**Fixed a priori:** every other constant in §5–§9 (seeds 3, L_seed −1.6, 12 concepts per
seed, 2 per (concept, source), prefilter top 2, HUB 64, the case ratio 0.8, the replay
formula, verification thresholds, sheet sizes, the map constants, δ_c 0.02, the tone gates).
They are recorded in `params_hash`.

### 12.4 Arms and baselines

Every recall arm uses the same seeds, judge, gate and slot policy unless the arm *is* that
component, so only the named factor differs.

| id | arm | isolates |
|---|---|---|
| A0 | plain v0.7 | reference |
| A0+ | `a0plus`, 13 reranked candidates | "the cube just reranks more" (a07's target is already at rank 9) |
| A1 | `fast`, the concept index online, no dream | online bridging, the REMERGE rival; also the dreamless state |
| PRF | `prf`, rare-term BM25 second pass | "is a concept index needed at all?" |
| P0 | `p0` | regression-free reference; how often the judge is right but no slot was free |
| CHEAP | `cheap` | latency vs precision |
| SEEDS-ANY | `--cube-seeds any` | the a18-type anchor below `low` |
| 2SLOT | `--cube-slots 2` | risk of a second slot (expected losses) |
| FULL0 / FULL1 | `full` before / after one dream | the dream's contribution beyond A1 |
| LINKS | `links-only` | links without postings |
| KNN-PPR | `knn-ppr` | a graph rival for association |
| LATTICE / WAVE | §8.6, each with random, hash and 2D placement controls | the map on the recall path |
| NOVERIFY | dream with `--no-verify` | verification is load-bearing |
| UNIFORM | dream with `--uniform-replay` | prioritised replay (budget experiment) |
| CYCLES | FULL after 0, 1, 2, 4 and 10 dreams with no input | "smarter after dreaming", and stability |
| TOPIC-CTL | `--cube-topic-control` | sheet vs equal-budget "more retrieval" |
| NONE-INCL, BRIDGED-CONF | §6.8 | exploratory; never toward the bar |
| PRIORS | `--cube-priors` | salience tiebreak |

### 12.5 Stages, go/no-go and kill rules

**S0: oracle and headroom (1–2 days; a research binary, no product code).**

`src/bin/sage_cube_oracle.rs` (`required-features = ["cube"]`) holds the prototype extractor
and judge, which later move to `src/cube/`. It runs on a sandboxed research-dev store
(`HOME=SAGE_HOME=/tmp/sage-r1-oracle` with a `.sage -> .` symlink) and measures, per
association question:

1. the seed logits and the reach table (§1.4), recomputed from logits instead of σ(score);
2. **O1** (extractability): do anchor and target share a concept under §5.1's frozen rules?
3. the target's rank among the matched postings under F-dense, F-residual and F-idf-residual;
4. r_b for the target versus the other top-2 candidates and versus the displaced hit's logit;
5. which hit `slot()` would remove, on every question of both dev splits (exposure);
6. the latency of 2 short pairs in parallel, p50/p95, on the shared machine with the load
   average recorded, and under `taskset -c 0-7`;
7. map G0 at 17k (dev + the 20 books, copied read-only from `~/.sage/corpus` into the
   sandbox): kNN@10 for 3D vs 2D vs PCA vs random vs hash, γ ∈ {0, 0.5}, and entity-level
   bridge proximity.

Then freeze the prefilter (the best "target in top 2"), the cheap-judge thresholds and the cue
list, and commit the amendment.

- **Go** if at least 6 of the 11 actionable questions are *oracle-positive*: shared concept
  (O1), target in the prefilter's top 2, and r_b(target) ≥ max(−1.6, ℓ_d) and above the other
  candidate.
- **Kill K0** if fewer than 6: the recall track stops, because +3 net would need almost every
  positive to survive the gate on dev and again on test.

**S1: the fast path (dreamless).**

Build `cube::{format, concepts, recall}`, `learn/remember --cube`, the arms, and
`cube-variants.json`. Run A0, A0+, A1 = FULL0, PRF, P0, CHEAP, SEEDS-ANY and 2SLOT on research
dev and on v0.7 dev, and run the §12.3 grid once.

- **Go** if the best pre-registered arm reaches ≥ +3 net with zero lost questions elsewhere and
  in-process p50 < +100 ms.
- **Kill K1** if not, after the one grid: write the negative result, don't open the sealed
  test, stop the recall track.
- **K2** if clearing +3 needs `--cube-none`, `--cube-bridged-confidence`, 2 slots, or a
  displaced protected hit: that is not allowed and is reported as a failure of the approach.
- **K3** if PRF ≥ A1 − 1 question on dev **and** PRF loses no more questions than A1 at 17k
  (S5): the concept index isn't justified for recall. The recall mechanism that would graduate
  is PRF, and the write-up says so. The concept index then serves only sheets, corrections and
  the dream.
- **K4** if the judge's p50 cost is ≥ 100 ms and CHEAP can't reach +3: stop.

**S2: dream links.**

Build `cube::{dream, replay, links}` (aliases, kNN, co-use, verification) and run FULL0 vs
FULL1 (`--variant cube --dream`), `--dream-null`, `--dream` without a variant, NOVERIFY,
LINKS, KNN-PPR, and Δ_v ∈ {0, 0.8}. Audit 200 links.

- **K5:** a non-zero `--dream-null` delta, or any change to plain output after a dream, is a
  bug. Fix it before any dream claim.
- **K6:** verified link precision below 0.85 means tightening verification before anything
  else.
- **K6′:** if NOVERIFY is about equal to verified at equal losses, V1 is dropped as
  unnecessary (a cheaper dream).
- A dream component that makes any category lose a question is fixed or removed.
- The association part of the dreaming claim is made only if ≥ 4 improved and 0 worsened
  (§12.2). Otherwise the report says "dreaming adds no measurable association recall on this
  split".

**S3: topic sheets and corrections.**

Run the online sheet (FULL0) vs the dream sheet (FULL1) vs TOPIC-CTL; corrections online vs
off (`--cube-no-correct`); contradiction precision on the templated traps (staging and
production, version lines) and on salience pairs (I13).

- **K7:** if the sheet doesn't beat TOPIC-CTL on `fact_coverage@5`, consolidation is reported
  as "not a capability on this eval: as good as retrieving more". Sheets stay a convenience
  (`cube.topic`) and the topic-mode insertion is dropped.
- Corrections graduate independently of the association bar if `win@5` rises with zero
  losses in every category on both evals. That decision is made at S5 on the sealed splits.

**S4: map and affect.**

- **Map:** G0; LATTICE and WAVE with controls; 16³ vs 24³ vs 32³; γ = 0 vs 0.5; the
  interleaving churn test (learn research dev, dream ×3, add 20 books, dream ×3 with and
  without interleaving; measure the adjusted Rand index of the old memories' basins, sheet
  churn and retained verified links).
- **Replay prioritisation under budget** at 17k: a verification budget of 25% of proposals
  per dream, 8 dreams, priority vs uniform. The metric is the share of important-tagged
  bridges linked after each dream.
- **Affect:** the tone gate, PRIORS on salience with its δ_h grid, the halo on and off,
  arousal in replay on and off.
- **Stability:** CYCLES up to 10 dreams. Metrics must not degrade, and drift, link count and
  the Gini of use importance must level off.
- **The scripted-use experiment for co-use:** about 200 usage questions by a different author.
  Any with cosine > 0.85 to an eval question, or sharing a 5-gram with one, is dropped.
- **K8:** if G0 fails, or LATTICE/WAVE add less than +1 question over LINKS, the map stays off
  the recall path for good. The neighbourhood-preservation numbers are published whichever
  way they go.
- **K9:** a tone dimension below its gate is disabled; a prior that changes no metric is
  dropped.
- **K10:** drift or degradation over repeated dreams means fixing the dynamics before any
  further eval.

**S5: scale, then the sealed test once.**

- Scaled research dev (17k chunks with the 20 books) with `cube-online`: false-fire rate,
  losses and latency.
- A synthetic 100k store (`knowledge::perf`-style) for cost only: latency, load, dream time,
  RAM. 100k real-text quality stays unmeasured unless about 100 more public-domain books are
  fetched once into a sandbox, and the report says which.
- Then, once, with frozen parameters: the research sealed test (A0, A1, PRF, final) and the
  v0.7 sealed test with `--cube` for the 1-point rule.
- **K11:** a sealed result below +3 net, or any lost category, means not on the default path.
  No retuning on what the test showed. A second sealed run is allowed only after a new,
  committed pre-registration, and both results are reported.

### 12.6 Run discipline

- **Sandboxes.** Every run uses a sandbox, `HOME=SAGE_HOME=/tmp/sage-r1-<x>` with a
  `.sage -> .` symlink (the harness makes its own). The live `~/.sage` is never opened. The
  books in `~/.sage/corpus/*.txt` are only read and copied.
- **Builds.** Each build uses its own `CARGO_TARGET_DIR` and the real `HOME` for cargo. Run one
  cargo command at a time, because the machine is shared and memory is tight.
- **Latency.** Variant and baseline run back to back in one session, alternating order across
  repeats, with `uptime` recorded before each. The latency claim also needs one run under
  `taskset -c 0-7` (the reference-laptop emulation).
- **Results** go to `eval/research/results/` (git-ignored JSON) plus a committed
  `eval/research/results/cube-S<n>.md` per stage. Each note has: the exact commands, the
  per-question win/loss lists, exact McNemar, the bootstrap CIs, and a "held / didn't hold"
  line for each prediction in §12.8. Test numbers appear only as aggregates.

### 12.7 Statistics

Every comparison is paired per question:

- wins and losses;
- exact two-sided McNemar;
- the harness's percentile bootstrap (2,000 resamples, fixed seed);
- for dreams, the paired deltas with improved and worsened counts.

Categories of 8–12 questions are reported as counts. Tuned values are reported with
leave-one-out CV. Negative results are reported in the same tables as positive ones.

### 12.8 Predictions, registered before any code

| # | prediction | basis |
|---|---|---|
| P1 | S0: 5–8 of the 11 actionable questions are oracle-positive | §1.4: 8 literal or component bridges; target choice is the uncertain step |
| P2 | S1: the best arm gains **+3 to +5** association questions on dev. About 55% chance it clears dev and about 40% that it also clears the sealed test | both reviews |
| P3 | S1: PRF comes within 1 question of A1 on dev, so K3's dev condition probably holds. Its weakness shows at 17k (S5): more false fires than A1, because BM25 treats the generic parts of names ("cells", "trust", "office") as ordinary words | word-level BM25 over the seed's rare terms also matches first names and partial names |
| P4 | S1: zero lost questions with the P2 slot on research dev and v0.7 dev; 2SLOT loses at least 1 | §1.5 |
| P5 | S1 latency, in process: +1–8 ms when the judge isn't called; +20–120 ms when it is; p50 delta < 100 ms | §11 |
| P6 | S2: the dream adds **0 to +2** association questions on dev. **The association part of the dreaming rule fails** | 4–5 alias, role and description bridges per split, mostly LLM-only; actionable ones: a01, a13, a16 |
| P7 | S2: verified link precision ≥ 0.85; unverified (NOVERIFY) < 0.6 | Appendix A |
| P8 | S3: correction `win@5` rises from 5/10 to 8–10/10 with online supersession, with 0 salience losses | §1.7 |
| P9 | S3: the online sheet adds +0.03 to +0.08 `fact_coverage@5` over plain. The dream sheet adds 0 to +0.03 over the online sheet. TOPIC-CTL lands within ±0.03 of the sheet | §1.5: rank-5 hits are redundant in 9/12 |
| P10 | S4: 3D ≈ 2D (difference in kNN@10 ≤ 0.03); SOM much better than random or hash; LATTICE and WAVE add 0 ± 1 question over LINKS | Appendix C pilot |
| P11 | S4: tone valence ρ 0.3–0.5 (the 0.5 gate likely fails), arousal lower; PRIORS changes salience by +0 to +2, other categories by 0 | Appendices A–C |
| P12 | S4: 10 dreams with no input leave every metric flat; link count and drift level off | verified links don't decay |
| P13 | S5: at 17k, books raise the false-fire rate of component bridges; the gate keeps losses at 0; latency stays in budget | – |

---

## 13. Risks and kill criteria

| # | risk | how it shows | guard | stop rule |
|---|---|---|---|---|
| 1 | Too few actionable bridges: confidence is `none` on 8 of 26, and seeds are low | S0 reach and oracle | seeds at `low`; anchors, not answers | **K0**: < 6 oracle-positive → stop the recall track |
| 2 | The hop-2 judge can't pick the target among the postings (the residual is designed out lexically) | S0 item 3–4 | semantic prefilter, bridged cross-encoder | covered by K0 and K1 |
| 3 | A single-hop question loses a gold hit | per-question discordance on both evals | confidence `none` off; G2; one slot; unique-source, Medium and chain-partner protection; P0 reference | **K2**; any loss in the frozen config means not on the default path |
| 4 | Small n: 3–0 is noise (p = 0.25); dev and test come from the same plan | the test fails after dev passes | one tuning loop; few knobs; LOO; frozen extractor; test run once | **K11** |
| 5 | Online bridging (A1) or PRF does all the work, so dreaming isn't needed for recall | FULL1 ≈ FULL0; PRF ≈ A1 | the dream delta is measured against A1 by design | **K3**; the dreaming claim for association is withdrawn (P6) |
| 6 | Latency under load | judge p50 under load | ≤ 2 short pairs; judge only after the cheap gates; CHEAP arm; option B batching | **K4** |
| 7 | Hub and homonym false fires grow with distractors ("Hugo" in a novel; "Wren") | S5 false-fire rate | HUB/STOP/AMBIGUOUS; name-like components; 2 per (concept, source); judge; V1 in dreams | a loss at 17k blocks graduation |
| 8 | Wrong supersession (salience pairs, templated values) | correction or salience loss; I13 tests | one differing slot; heading frame; cue needed for a direction; `Conflict` never ranks | a lost salience or one-shot question → corrections stay off the default path |
| 9 | The topic channel looks good only because of extra text | TOPIC-CTL ≈ sheet | additive by construction; an equal-budget control | **K7** |
| 10 | The dream improves by redoing work the fast layer missed (index drift) | `index_check.equal = false` | one writer per file; I11 | a mismatch is a bug, and the dream delta is void until fixed |
| 11 | The map encodes documents, not meaning, or nothing at all | G0; same-source share; controls | γ-centring; conductance; random and hash controls | **K8** |
| 12 | Runaway reinforcement (rich get richer) | Gini of use importance; replay share of the top 1% > 20% | priors are tiebreakers; floor ε in need; interleaving; decay | **K10** |
| 13 | Tone measures topic | held-out ρ | tone only reorders replay | **K9** |
| 14 | Overfitting dev through many knobs | in-sample ≫ LOO | 5 knobs on small grids; everything else fixed | LOO gain < +3 → report the bar as not credibly met even if in-sample passes |
| 15 | A non-deterministic dream | `--dream-null` ≠ 0; differing `cube.bin` bytes | count budgets; seeded randomness; deterministic tie-breaks | **K5** |
| 16 | LLM enrichment invents things or leaks data | audit; remote notice | quotes must be substrings; per-sentence citations; extractive fallback; `--llm` opt-in with the same remote notice as `ask` | an invented fact in an audit → `--llm` stays out of the eval |
| 17 | Research code harms the product | default build changes | the `cube` feature; plain commands never open cube files; no writes to `knowledge.bin` | I1, I2 tests in CI |

**When to stop the whole track.**

- If K0 or K1 fires, the cube has no claim on the association bar. It may continue only as
  corrections (its own claim), topic sheets (gated by K7), the digest and the map as a
  visualisation. It must not be described as making SAGE better at connecting ideas.
- If K1, K7 and K8 all fire, the research track ends with a written negative result.
  Supersession is the only component that may still graduate, on its own evidence.

---

## 14. Implementation order and tests

1. `knowledge::fileio` (refactor; every store test still passes). The `cube` feature, gated
   CLI stubs, and `sage dream` routing (`--grid`).
2. **S0:** `src/bin/sage_cube_oracle.rs` with the prototype extractor and judge. Write the S0
   note and the amendment.
3. `cube::{format, concepts}` (fast layer, reconcile, I11), `cube::recall` (seeds, G2,
   candidates, prefilter, judge, gate, slot, corrections), `cube::correct` (online
   supersession), topic mode with the online sheet, `src/app/cube.rs`, the `--cube*` flags,
   `cube-variants.json`. **S1.**
4. `cube::{dream, replay, links}` (aliases, kNN, co-use, verification, digest, `sage rate`,
   episodes). **S2.**
5. `cube::sheets` (entity and region), and the dream-wide contradiction and staleness pass.
   **S3.**
6. `cube::{som, map}` (layout, positions, levels, conductance, basins, halo, IVF, controls,
   export), and `cube::affect`. **S4.**
7. Scale runs and the sealed runs. **S5.**

Modules in `src/cube/`, with rough sizes:

| module | ~LOC |
|---|---|
| `mod.rs` | 300 |
| `format.rs` | 350 |
| `concepts.rs` | 500 |
| `recall.rs` | 450 |
| `correct.rs` | 300 |
| `sheets.rs` | 250 |
| `dream.rs` | 500 |
| `replay.rs` | 200 |
| `links.rs` | 400 |
| `knn.rs` | 200 |
| `som.rs` | 450 |
| `affect.rs` | 200 |
| CLI | 350 |

The S1 slice (items 1–3) is about 2,300 lines.

**Hermetic tests** (`HashEmbedder` or `testing::BowEmbedder`, a scripted reranker,
`HomeGuard` sandboxes):

- I1–I13, each one;
- hits, spans and links resolve; caps bound the work;
- the "Wren" collision is rejected by V1;
- the two Marias never bridge alone; "Teo" ↔ "Teodor Malik" is proposed and verified only
  with corroboration;
- a sheet cites only spans that contain its sentences;
- an appended topic hit keeps its full original text;
- reconciliation after learn, forget, re-learn and reindex;
- a corrupt, foreign or newer-version cube file is an error;
- `sage dream --json` prints exactly one JSON object on stdout;
- `fake_sage.py` and the harness accept the new flags.

---

## 15. Open questions

- **Product shape.** Should an association take a slot in the top 5 for users, or appear only
  in `associations` (P0), with the top-5 version used for the eval? The bar needs the top 5;
  the product choice waits for the numbers.
- **Corrections without `--cube`.** Should confirmed supersessions apply to plain search? It is
  cheap, independent of the cube, and a north-star claim. It is decided at S5 on its own
  evidence (§12.5, S3).
- **Bridged confidence** (§6.8) is the biggest lever on this split (8/26). It needs its own
  pre-registration, guarded by the broken-chain traps, and is out of scope for this track's
  bar.
- **Should derived affect go into `MemoryMeta`** (valence and arousal computed at learn time)
  if the cube graduates? Not during research (I1).
- **100k real-text quality** needs more distractor text than the 20 books (17,455 chunks).
  Without it, 100k is a cost measurement only.
- **A cube per specialist pack** is possible (each pack has its own store) and out of scope.
- **Query text in episodes** would enable a learned query → memory layer. It is a privacy step:
  off unless the user decides otherwise.

---

## 16. Appendix D: the reviews that chose this synthesis

Two independent judges read all three designs, the brief, `eval/research/README.md` and the
baseline run. They checked every cited API against `src/` (all exist) and spot-checked the
measured claims: Appendix C's pilot output and Appendix A's benchmark and extraction scripts.
No code was changed. One judge ran `sage status` in a deleted sandbox; neither touched
`~/.sage`.

Scores (weights: bar likelihood ×3, honesty/testability ×2, cost/risk ×2, fidelity to the
vision ×2, clarity ×1):

| design | judge 1 | judge 2 (contrarian) |
|---|---|---|
| A engineering | **7.3** | **6.7** |
| C dynamics | 7.0 | 6.2 |
| B neuro | 6.5 | 6.1 |

**Shared findings:**

- None of the three designs, as written, can clear the bar on the split that exists, because
  each seed gate excludes most of the 26 association questions (§1.3).
- All three assumed 60–80 questions.
- Both proposed the same synthesis: Appendix A's spine, Appendix B's memory (concept cells
  with components, bridged judge, replay and verification, affect roles), and Appendix C's map
  discipline.

**Judge 2's points adopted here:**

- the relative gate;
- the redundant-source slot (P2) instead of P1;
- recording logits and relevance in the harness;
- pre-registering the None-included and bridged-confidence arms as exploratory;
- shipping supersession independently of the cube.

**Judge 1's points adopted here:**

- measure the dream's delta with the fast path on;
- a lower floor for dream-verified links as the honest route by which dreaming adds recall;
- protect a displaced hit that is already a seed's chain partner;
- no association insertion on topic questions;
- the tone gates;
- the S0 kill at 6.

Both expected the map to add nothing to recall, and both asked that this be reported
plainly. That prediction is P10.

---

## 17. Amendments (dated)

§12.3 asks for every amendment to be appended here, dated, and committed before the evaluation
it affects. The S0 note (`eval/research/results/cube-S0.md`) lists them. A3, which registers new
mechanisms after K0, has its own section (§18); A4, the readings its code needed, is §19. A5,
registered after R3's dev results, is §20; the readings its code needed are §20.9. A6, which
opens a new round (corrections detector v3, decided on the research evaluation v2), is §21; the
readings its code needed are §21.13.

### A1 (2026-11-30, before any S0 number): how the S0 oracle reads the open points

Committed with `src/bin/sage_cube_oracle.rs` and `eval/research/cube_s0.py`, before their first
run. These are readings of points the text above leaves open, not changes to a registered item.
None was chosen after seeing an S0 number.

**Extractor (§5.1).**

1. Sentences come from `chunk::split_sentences`. A word is sentence-initial when it is the
   first token of its sentence that contains a letter, so a list marker is skipped
   ("- Bettina: lamb…" makes "Bettina" sentence-initial).
2. Titles and headings are Title Case, so every word in them is treated like a
   sentence-initial word: it is a Name only by the case-ratio rule. The case statistics count
   capitalised words in body text only, and lower-case words anywhere (body, title, headings).
3. A word whose case ratio is undefined (it never occurs capitalised mid-sentence or in lower
   case) counts as a Name and as name-like (the "Teo" rule).
4. A Phrase is a run of Names separated only by whitespace inside one sentence or header, with
   `of the de van von da del` and `&` allowed between Names. Punctuation, a possessive `'s`, a
   list-STOP word or any other word ends a run. A leading "The" is stripped before counting.
   Runs of more than 5 Names make no Phrase; their Names stay standalone.
5. A Name inside a Phrase is a component occurrence. Rule 1 (`postings(c)`) for a Name holds
   only its standalone occurrences, so the two Marias can't bridge through rule 1 either.
   df counts every occurrence.
6. An AMBIGUOUS Name is never a bridge concept (any rule), and rule 2 skips it.
7. Kinds: Identifier = letters and digits in one token, or digits with ≥ 2 dots (dotted quads,
   x.y.z versions); decimals, times and dates are not concepts. Number = all digits, ≥ 3 of
   them, not 1900–2100. Acronym = ≥ 2 letters, all upper case; Roman numerals are STOP. A token
   that mixes letters with `.` `:` `/` `_` ("e.g", "and/or") is not a concept.
8. Normalisation is lower-casing and whitespace collapsing; NFKC is left to S1. Checked: NFKC
   is the identity on both dev splits; in the 20 books only "½", "ϰ", "ſ" and "…" change, none
   of them in a capitalised word.
9. A concept's kind is its most frequent kind, its display form its most frequent surface.
10. The STOP list also covers 3-letter weekday and month abbreviations, "Gutenberg-tm" and
    "eBook(s)". The sdf threshold is max(50, ⌈2% of sources⌉).

**Recall (§6.2–§6.5), as the oracle computes it.**

11. `bridge_concepts(s)`: the concepts with a standalone occurrence in s (text, title or
    headings) that are not STOP, HUB, GENERIC or AMBIGUOUS, Numbers only with df ≤ 8, and none
    of whose `lexical::for_each_term` terms is a query term; the best 12 by IDF (lowest df;
    ties by normalised form). IDF is the BM25 formula ln(1 + (N − df + 0.5)/(df + 0.5)) over
    chunks.
12. A candidate reached through several (seed, concept) records keeps the record with the
    highest-IDF concept (ties: the first seed by rank). Its bridge sentence and its
    F-idf-residual use that concept.
13. The cap of 2 per (concept, candidate source) can't change a top 2 chosen by the same
    scorer, so the oracle doesn't apply it. The 2,400-touch budget is applied and counted.
14. Judge inputs: "tokens" are `chunk::estimate_tokens` (SAGE's estimate, not the reranker's
    WordPiece count). The bridge sentence is cut at a word end to ≤ 48, the passage
    `embed_text_for(b)` to ≤ 160. The question itself is not cut.
15. In `slot()`, "h shares a bridge concept with s" means h is in `match(c)` for some c in
    `bridge_concepts(s)`.
16. In trace mode every candidate of an association question is judged. The reranker scores
    each pair in a run of its own, so a pair's score doesn't depend on which others are
    judged. The latency of the real 2-pair call is measured separately (item 6).

**S0 measurements and decision rules.**

17. A "target" is any chunk containing the target span or one of its alternatives, with the
    harness's normalisation; an "anchor" likewise.
18. Oracle-positive (§12.5): the cube could act (plain confidence ≠ `none`, no topic intent),
    `slot()` finds a hit, a target chunk is in the scorer's top 2, and its r_b is
    ≥ max(−1.6, ℓ_d) and above the other top-2 candidate's r_b. The go/kill rule counts over
    the 11 questions named in §1.4. The actionable set recomputed on the audited split
    (item 1) is reported next to it, not instead of it.
19. Prefilter choice: the most targets in the top 2 on the 11. Ties go to (a) more
    oracle-positives on the 11, then (b) more targets in the top 2 over all 26, then (c) the
    simpler scorer, in the order F-dense, F-residual, F-idf-residual.
20. Cheap judge: b* is the candidate with the higher F-residual in the frozen prefilter's top
    2; z = (F-residual(b*) − mean) / population SD over the question's candidates (z = 0 with
    one candidate); insert iff z ≥ z_min and F-residual(b*) ≥ c_min. The grid is z_min ∈ {off,
    0, 0.5, 1, 1.5, 2} × c_min ∈ {off, 0.3, 0.4, 0.5, 0.6}. The choice maximises targets minus
    non-targets accepted over every research-dev question where the cheap judge would be asked
    (a fire on a non-association question counts as a non-target); ties go to the higher
    thresholds.
21. Cue list: kept as written unless a correcting source in research dev carries no listed
    cue. No cue is removed in S0: a false cue matters only after a one-slot frame conflict,
    which S3 measures.
22. Map G0 (item 7): 3D lattice L = clamp(round(∛(N/6)), 4, 16) (14 at 17k), 2D SOM with the
    same unit count (52²), 12 epochs, PCA-3 placement, uniform random placement, and hash
    placement emulating v0.6 (FNV-1a of the 384 sign bits into a 256³ grid). G0(a) uses
    "kNN@10 kept": the share of a chunk's 10 exact cosine neighbours among its 10 nearest map
    positions, the pilot's metric that the 0.25 bar refers to. Also reported: the share within
    the 50 nearest positions, and for the SOMs within the BMU and its lattice neighbours.
    Preservation is measured against the original embeddings' neighbours for both γ. G0(b)
    uses entity-bridge pairs from the extractor (chunks of different sources sharing an
    eligible concept under rules 1–3) among the research-dev chunks, the pilot's population;
    each control pair is a random chunk pair from the same two documents; "within the 50
    nearest" is averaged over both directions. All cross-source pairs (sampled to 200,000) are
    reported too.
23. The sandboxes are `/tmp/sage-r2-*` (`/tmp/sage-r1-*` was the earlier run's prefix), with
    the same `HOME = SAGE_HOME` and `.sage -> .` discipline.

### A2 (2026-11-30, after S0, before any S1 number): the S0 freeze, and K0

The three choices §12.3 leaves to S0, made by the rules registered in A1 (19–21) from the S0
oracle data (`eval/research/results/cube-S0.md`). No S1 code or number exists.

1. **Prefilter: F-idf-residual** (IDF of the bridge concept first, then cos(q_res, e_b)). It
   puts the target in the top 2 for 5 of the 11 registered questions, against 3 for F-dense
   and 1 for F-residual; no tie-break was needed.
2. **Cheap-judge thresholds: z_min = 2.0, c_min = 0.6.** With b* the higher-F-residual
   candidate of the F-idf-residual top 2, b* is the target on 1 of the 30 research-dev
   questions where the cheap judge would be asked (rd-a12), and every setting of the grid
   that accepts it accepts at least 24 non-targets. The registered rule (most targets minus
   non-targets, ties to the higher thresholds) therefore picks the corner that accepts
   nothing in sample: on dev the CHEAP arm is the P0 arm. It is frozen as is, not retuned.
3. **Cue list: unchanged** (§5.3, item 4). Every one of the 10 research-dev correcting sources
   (5 files, 5 notes) carries a listed cue, including the Obsidian change notice ("change
   notice", "no longer"); no later memory that isn't a correction carries one.

**K0 fires.** 2 of the 11 registered actionable questions are oracle-positive with the
frozen prefilter (rd-a11, rd-a26; §12.5 needs ≥ 6). The result doesn't hinge on the prefilter
or on A1's readings: with a perfect prefilter at most 4 of the 11 clear the judge and slot
gates (rd-a11, rd-a19, rd-a20, rd-a26), and the union over the three scorers is 3. Per §12.5
and §13 the recall track stops here. S1's association arms are not built or run, and the
sealed test is not opened for association. What may continue is listed in §13 ("When to stop
the whole track"): online supersession (with this cue list) as its own claim, topic sheets
gated by K7, the digest, and the map as a visualisation and substrate (G0, measured at S0,
is in the S0 note). Reviving association recall needs a new, committed pre-registration.

---

## 18. Amendment A3 (2026-11-30, after K0, before any code or number for its mechanisms)

**Corrections win, and bridge memories built by `sage dream`: the pre-registration.**

This amendment is committed alone, before any code for the mechanisms it registers exists and
before any of their numbers. It registers:

1. **CORR**, online supersession (§5.3), as its own claim, which §13 allows to continue after
   K0;
2. **the A3 dream** (`sage dream`): offline, deterministic and idempotent, with its digest;
3. **BRIDGE**, a new association mechanism motivated by the S0 failure analysis. A2 requires a
   new, committed pre-registration to revive association recall; this is it.

Every parameter below is fixed. There is no tuning grid; the only allowed change is the single
tightening step of K13 (§18.8), whose values are registered here too. Where §18 and §1–§17
disagree for an A3 arm, §18 wins (§18.10 lists each change); §1–§17 stay as the record of the
original plan. A3 doesn't revive the original S1 association path (seeds, G2, prefilter, bridged
judge): K0 still stops it. Topic sheets, the map and affect are not part of A3.

### 18.1 Why bridges: what S0 showed

K0 had two causes (`eval/research/results/cube-S0.md`):

- **The hop-2 judge.** The bridged cross-encoder (the question plus the seed's bridge sentence,
  against a candidate chunk) ranked the target first among the candidates in 1 of the 7
  registered questions where the target was a candidate. The bridge sentence lifted every
  candidate alike (+1.69 logits for targets, +1.88 for the others). It doesn't resolve a first
  name in the passage against a full name in the query (rd-a23: "Hugo" against "Hugo Brannigan
  (finance director)").
- **Extractor noise.** All-capital title words became Acronyms of df 1, and words at line
  starts that never occur in lower case became Names under A1.3 ("Background", "Decisions",
  "Present", "Switching"). With the highest IDF they filled the seed's 12 bridge-concept places
  (a07) and brought in a14's best wrong candidate (the Acronym "REVIEW"). A hard line break
  joined "Achterberg Finnair" into a Phrase and made "Achterberg" AMBIGUOUS (a24).

Bridges change the question put to the cross-encoder. Offline, a dream pairs a sentence from one
source with a sentence from another source that the concept index says name the same thing
("Hugo Brannigan" and "Hugo"), and stores the pair as one short passage, the **bridge key**. At
query time the reranker judges the question against the key the way it judges any passage: does
this passage answer the question? The key holds both hops, so the cross-encoder no longer has to
link a name across query and passage; the concept index made that link at dream time. Keys are
found by the retriever's own hybrid fusion, run over the keys: the anchor half carries the
question's terms, and the target half carries the attribute asked for (by meaning, since the
split's validator removed shared distinctive terms). There are no seeds, no 12-concept cap per
seed and no prefilter. Extractor noise matters only through which keys exist, and §18.2 removes
it at the source.

Stated before any data: bridges reach only same-name and name-component bridges. Alias, role and
description bridges (rd-a01, a03, a06, a10, a13, a16) are out of reach by construction, and the 8
association questions whose plain confidence is `none` are out of reach by I4.

### 18.2 Extractor v2 (used by every A3 mechanism)

`extractor_version = 2`. §5.1 and A1's readings 1–10 stay, except as X1–X3 change them. The rules
don't refer to the eval's questions; the S0 cases are their unit tests.

- **X1, hard and soft line breaks.** Inside a paragraph, a line break is *soft* (a wrap) when
  the line before it is at least 60 characters long after trimming and doesn't end in `:`. Every
  other line break is *hard*. Titles and headings are lines of their own. A hard line break ends
  a Phrase run (amending A1.4, which read every line break as whitespace), and the word after it
  is *line-initial*. A soft break stays whitespace.
  - Tests: "Passenger: R. Achterberg⏎Finnair AY 0073" makes no Phrase "Achterberg Finnair";
    "Background⏎Femi Adeyemi-Clarke leads Galena" makes no Phrase "Background Femi
    Adeyemi-Clarke"; a 90-column wrap inside "the Vale of⏎Tarrow Water Board" keeps the
    Phrase.
- **X2, shouted lines.** A line is *shouted* when it has at least 2 tokens made only of letters,
  each with at least 2 letters, and more than half of those tokens are all upper case.
  - In a shouted line, an all-capital token is an Acronym only if the same token occurs as an
    Acronym in some line of the store that isn't shouted. Otherwise it is read in Title Case as
    a header word, so it is a Name only under X3.
  - Words in shouted lines count in no case statistic, as header words don't (A1.2).
  - The fast layer keeps, for each all-capital word seen only in shouted lines, the chunks that
    hold it. Its first occurrence as an Acronym outside a shouted line re-extracts them, as
    `SINI` does for the case ratio, so I11 still holds.
  - Tests: "GALENA: BATTERY REDESIGN, DESIGN REVIEW NOTES" makes no Acronym ("Galena" is a Name
    only if "galena" is a name word); "CHANGE NOTICE" makes no concept; "QA" in "our QA lead"
    stays an Acronym, and so does an all-capital "QA" in a shouted line, because of that other
    occurrence.
- **X3, name words (replaces A1.3).** A word is *initial* when it is the first letter-bearing
  token of a sentence (A1.1), line-initial (X1), or in a title, heading or shouted line (A1.2,
  X2). The case statistics are otherwise as before: cap_mid counts capitalised non-initial
  occurrences in body text, and lower counts lower-case occurrences anywhere. A word w is a
  **name word** when
  - (a) cap_mid(w) + lower(w) > 0 and cap_mid / (cap_mid + lower) ≥ 0.8 (§5.1's case ratio), or
  - (b) cap_mid(w) + lower(w) = 0, and w occurs at least once in an initial position directly
    followed, on the same line with only spaces between, by a name word under (a): the first
    word of a two-word name at the start of a sentence or line ("Bettina Lund leads …").

  An initial capitalised word is a Name only if it is a name word; a non-initial capitalised
  word is a Name as before. A1.3 (an undefined ratio makes a Name) is withdrawn. Name-like means
  at least 3 letters and a name word.
  - Tests: "Background", "Decisions", "Present: …", "Switching supplier would …" and "Teo, who
    …" make no Name; "Yusuf Demirci" at a line start makes the Phrase; "- Bram: …" makes the
    Name "Bram" when "Bram Oosterhuis" opens a sentence elsewhere in the store.
  - Consequence: "Teo" is no longer a Name, so §7.4's alias rule (a) couldn't propose "Teo" for
    "Teodor". Aliases are not part of A3.

### 18.3 Corrections win (CORR)

**What runs.** The online check of §5.3, at `learn --cube`, `remember --cube` and
reconciliation, with §5.3's parameters, frozen:

| parameter | value |
|---|---|
| value sentence | 1 to 3 value tokens |
| candidates | chunks of strictly older sources (by `learned_at`) that share a non-STOP, non-HUB concept with the sentence, or are among the new chunk's top 10 plain hits for its own text |
| frame overlap | J(F_s, F_t) ≥ 0.6 and \|F_s ∩ F_t\| ≥ 3 |
| values | of one type and disjoint; every other identifier token equal (exactly one differing slot) |
| direction | a cue in the newer chunk gives `Confirmed` (new supersedes old); no cue, or equal `learned_at`, gives `Suspect` (reported, never ranks) |
| cues (A2; 18) | changed to, has changed, is now, are now, now, no longer, moved to, is moving to, will now, instead of, updated to, revised, rescheduled, corrected, correction, change notice, replaces, supersedes |
| reconciliation limit | 20 new chunks per reconciliation; the rest wait for `sage cube index` or a dream |

**Readings** of the points §5.3 leaves open. Any further reading the code needs is committed as a
dated amendment before the first CORR number.

1. **Value types**, in this order (a token takes the first type that matches):
   - port: a number after "port" or "ports", or an `N/tcp` / `N/udp` Identifier;
   - version: digits with at least one dot after "version", "v", "release" or "firmware", or an
     x.y.z Identifier;
   - date: a day and a month name in either order, with or without a year; ISO `yyyy-mm-dd`;
     `d/m/yyyy`;
   - time: `h:mm`, `h am`/`h pm`, "noon", "midnight";
   - money: a currency symbol or code with a number, or a number with "pounds", "dollars",
     "euros", "pence" or "cents";
   - duration: a number or number word with minute(s), hour(s), day(s), week(s), month(s) or
     year(s);
   - number with unit: a number directly followed by `%`, a `°` unit, or a token of 1 to 3
     letters that is not a stopword of the lexical index ("kg", "Wh", "GB");
   - number word: one to twenty, the tens to ninety, hundred, thousand, dozen;
   - identifier: an Identifier concept;
   - name: a Name or Phrase concept other than the shared concept.
2. **The frame F** of a sentence: its `lexical::for_each_term` terms that are neither stopwords
   of the lexical index nor inside a value token, plus the normalised shared concept, plus the
   terms of the chunk's heading path, plus *identifier numbers*. An identifier number is a
   number directly after version, batch, step, room, route, chapter, platform or firmware, or
   directly after a non-initial capitalised word; it counts in F, not in the values.
3. **Pairing.** Every value sentence of the new chunk is checked against every value sentence of
   each candidate chunk. A (new chunk, old chunk) pair gets at most one record, from its first
   conflicting sentence pair in sentence order.
4. **Cues** match case-insensitively and word-bounded in the newer chunk's text, with whitespace
   collapsed.
5. Concepts come from extractor v2.

**What a supersession does to ranking.** Only `Confirmed` records act (`SUPP`, plus `CONT` after
a dream), and only in arms with corrections on:

- the plain confidence must not be `none`. I4 holds for every A3 arm, which settles §6.2's order
  (it ran corrections before the I4 check);
- if the old and the new chunk are both among the returned top k and the new one ranks below the
  old one, the new chunk moves to directly above the old one, and the hits between them move
  down one. Records apply in order of the new chunk's `learned_at`, then its chunk id;
- the old hit is annotated `superseded_by` whenever it is returned, whether or not the new one
  is (JSON field; text output "(superseded by [n])");
- nothing is ever deleted or inserted. A new chunk that isn't in the top k stays out (§6.2's
  insertion of an absent new chunk is dropped), the returned set is the plain set, and
  confidence is copied (I3).

So CORR can't change any set-based @k metric. It can change only the order inside the top k:
correction `win@k`, salience `important_first@k`, hit@1 and MRR. This is a hermetic test
(I5′(a), §18.6).

**Graduation test.**

- *Dev.* CORR against A0 on research dev: correction `win@5` rises, meaning wins − losses ≥ +1
  with no correction question lost; and no question is lost in any other category of research
  dev (§12.2's definitions) or of v0.7 dev run with `--cube` (§18.8's definitions). A pass sends
  CORR to the sealed confirmation. A fail stops it, and the report says so.
- *Sealed, once, after the freeze (§18.8, rule 7).* The same test on the research test split and
  the v0.7 test split. A pass means corrections graduate, which makes them eligible for the
  default-path decision of §15 ("Corrections without `--cube`"). A fail means they don't, with no
  retuning (K11's discipline).
- 5–0 has an exact McNemar p of 0.0625, and 3–0 of 0.25. The test is a registered decision rule,
  not a significance claim.

### 18.4 The A3 dream (`sage dream`)

Under A3, only these phases of §7.1 are built:

- **D0:** lock, snapshot, binding;
- **D1:** rebuild the fast layer with extractor v2, and compare it with `cube.index.bin` if one
  exists (I11);
- **DB:** bridges (§18.5);
- **D9:** the store-wide supersession pass of §7.7 through its concept route only (pairs that
  share a non-HUB concept with cos ≥ 0.75; the map route isn't built);
- **D11:** save `cube.bin` and print the digest.

Replay, links, aliases, co-use, sheets, decay, the map and affect are not built.

The dream is:

- **Offline-only.** It makes no network access and calls no LLM; `--llm` exists only for the
  exploratory arm. The store's own embedder (bundled) is called, on bridge keys only. The dream
  never takes the store's write lock and leaves `knowledge.bin` byte-identical (I1). It writes
  only `cube.bin`, `cube.bin.lock` and `cube.dreams.jsonl`. A hermetic test runs it with the proxy
  variables pointing at an unroutable address and no LLM configured.
- **Deterministic.** A3's phases use no randomness. Keys are embedded in batches of 32 in key
  order, so batch composition is fixed. For a given store and parameters, two dreams write
  byte-identical `BRDG`, `BKEM`, `BKLX`, `BGRP` and `CONT` sections and report the same
  `bridges.set_hash`. Only the header's counters and timestamps, and the digest's timings and
  load average, differ.
- **Idempotent.** A second dream with no new input rebuilds the same bridge set
  (`bridges.new` = `bridges.removed` = 0, the same `set_hash`), and every `--cube` query returns
  the same output before and after it. The bridge set is a function of the store, not of
  earlier dreams.

**Digest.** `sage dream --json` prints one object on stdout with these fields:

| field | meaning |
|---|---|
| `dream`, `seconds`, `load_avg` | dream number (header counter), wall time, 1/5/15-minute load average at the start |
| `timings_ms.{load, index, groups, select, embed, lexical, corrections, save, total}` | wall time per phase |
| `offline` | true unless `--llm` |
| `seed` | recorded; A3's phases use no randomness |
| `store.{chunks, sources, new_since_last, removed_since_last}` | the snapshot |
| `extractor.{version, concepts, shouted_lines, index_check.equal}` | v2; the I11 check (null when there is no `cube.index.bin`) |
| `bridges.{enabled, verify}` | `enabled` is false under `--no-bridges`; `verify` is `none` or `llm` |
| `bridges.groups.{eligible, used}`, `bridges.groups.excluded.{single_source, idf, hub, stop, ambiguous, generic, number}` | §18.5, steps 1–2 |
| `bridges.{mentions, sentences_selected, candidate_pairs, near_duplicate_pairs, capped_per_group, capped_total}` | §18.5, steps 3–6 |
| `bridges.{made, new, removed}` | **bridges made** (keys written), and the change against the previous dream |
| `bridges.by_kind.{phrase, name, identifier, acronym}` | keys by group kind |
| `bridges.set_hash` | 64-bit hash of `BRDG`, so idempotence can be checked from the JSON alone |
| `bridges.llm.{calls, accepted, rejected, unparsed, unreachable}` | exploratory arm only, otherwise null |
| `corrections.{confirmed, suspect, online, found_by_dream, new_since_last}` | **supersessions found**: the records in `SUPP` ∪ `CONT`, by origin |
| `budget.{max_bridges, per_group, llm_calls, stopped_early}` | 20,000; 32; the LLM call cap; whether `--budget-secs` bound (an eval run where it did is invalid) |
| `cube_bytes`, `params_hash` | the size of `cube.bin`; the hash of every A3 parameter |
| `digest` | the human lines, also printed on stderr |

The human digest says, for example: "Dream 1: 14 s over 178 memories. Linked N sentence pairs
across documents through G shared names, e.g. "Hugo Brannigan" (Board minutes) ↔ "Hugo"
(Newsletter). Corrections: C confirmed, S to review." In quiet mode the harness withholds the
report, as it does today.

### 18.5 Bridge memories: construction (phase DB)

1. **Concept groups,** from the v2 fast layer:
   - each Phrase p forms a group G(p): p plus its name-like, eligible, non-AMBIGUOUS components
     (§5.1, rules 2–3). Its occurrences are p's standalone occurrences and those components'
     standalone occurrences;
   - every other concept c with standalone occurrences forms G(c) = {c}, except a name-like
     Name that is a component of exactly one Phrase, which belongs to that Phrase's group.
2. **Eligible groups.** All of these must hold:
   - no member is STOP, HUB, GENERIC or AMBIGUOUS;
   - the kind is Phrase, Name (name-like), Identifier or Acronym. **Numbers never bridge**;
   - sdf(G) ≥ 2: occurrences in at least two sources;
   - df(G) ≤ 64 (HUB applied to the group);
   - **the IDF threshold: idf(G) ≥ ln 10 ≈ 2.303**, with A1.11's BM25 IDF over chunks and
     df(G) = the number of live chunks with an occurrence of the group. This admits groups in at
     most (N − 4)/10 chunks: df ≤ 17 at 178 chunks; at 17,455 chunks the HUB limit (64) binds
     first. The reason: a concept in more than about one chunk in ten is a topic of the store,
     not a link between two parts of it.
3. **Mentions.** A mention of G in source S is a body sentence (`chunk::split_sentences`, per
   chunk) in which the extractor records a standalone occurrence of a member of G, and which
   has at least 4 lexical terms. If G occurs in S only in titles or headings, its mention is the
   first body sentence of the first chunk (by id) whose title or heading path holds the
   occurrence.
4. **Sentence selection: at most 2 per (G, S).**
   - the first mention in source order (chunk id, then byte offset);
   - the highest-scoring other mention by §7.6's score, Σ_{w∈s} idf(w) / √len(s) +
     0.5·min(2, #value tokens), with A1.11's IDF and §18.3's value tokens. Ties go to source
     order, and a near duplicate of the first mention (token Jaccard > 0.7) is skipped.

   The first mention usually introduces the thing; the second is the most informative other
   statement about it.
5. **Pairs.** For every two sources S_a ≠ S_b of G, each selected sentence of S_a is paired with
   each selected sentence of S_b (at most 4 pairs per source pair), except near duplicates
   (token Jaccard > 0.7). The key score is score(x) + score(y).
6. **Caps.**
   - **Per group, at most 32 keys**: the best by key score (ties: lower chunk ids, then
     offsets).
   - A sentence pair reached through several groups is kept once, under the group with the
     higher IDF (ties: normalised form).
   - **At most 20,000 keys per dream**: groups are taken in decreasing IDF (ties: normalised
     form), each with its kept keys, until the cap is reached.

   The digest reports what each cap removed.
7. **The key.** Its two halves are ordered by (chunk id, byte offset), so the older memory comes
   first. Each half is formatted as the retriever formats a passage,
   `chunk::embed_text_for(title, heading_path, sentence)`, with the sentence cut at a word end to
   at most 48 tokens (A1.14's estimate). The key text is half(a) + "\n" + half(b).
8. **Indexing.** The key text is embedded with the store's embedder on the document side (as
   chunks are), and indexed with `lexical::for_each_term` and the product's BM25 parameters.
9. **Storage (pointer-only, I6).** New `cube.bin` sections:
   - `BRDG`, per key: `{key_id u32, group u32, a: (chunk_id u64, start u32, len u32), b:
     (chunk_id u64, start u32, len u32), score f32}`;
   - `BKEM`: `f32[384]` per key;
   - `BKLX`: term → key postings (CSR), with key lengths;
   - `BGRP`: the group table (normalised form, display form, df, sdf, idf).

   No text is stored. A key's text is rebuilt from the store at query time, and a key with a
   chunk id that is no longer live is skipped.
10. `--no-bridges` skips steps 1–9 (the NULL arm). `--llm --bridge-verify llm` adds the
    exploratory verification of §18.7.

### 18.6 Bridge recall (`--cube-arm bridge` and `bridge-corr`)

For a query q with k hits requested, after plain retrieval (unchanged) and, in `bridge-corr`,
after the correction step (§18.3):

1. **Preconditions.**
   - **GB0:** the plain confidence is not `none` (I4).
   - **GB1:** no topic intent (§6.6's patterns).
   - A reranker is loaded. Without one, nothing is inserted and `cube.judge` is `"none"`.
   - With no `cube.bin`, or no keys in it, nothing happens: the dreamless state equals A0.
2. **Key retrieval.** Dense: cos(q, key) for every key, an exact scan. Lexical: BM25 of q over
   the keys. The best 20 of each list are fused by the retriever's linear fusion (w = 0.7,
   min–max over the union; ties: higher cosine, then higher BM25, then lower key id).
3. **Filter and pre-gate,** walking the fused order:
   - **GB2:** skip a key if both its chunks are among the returned hits; if one of its chunks is
     no longer live; if a chunk it would add is a near duplicate of a returned hit (the
     retriever's rule); and, in `bridge-corr`, if one of its chunks is superseded by a
     `Confirmed` record;
   - **GB3 (the fused side beats the weakest returned hit):** skip a key whose cos(q, key) is
     below the lowest cos(q, e_h) among the returned hits (stored embeddings);
   - keep the first **N_B = 4** keys.
4. **Judge.** One parallel reranker call scores r(q, key text) for those keys. b* is the key
   with the highest r (ties: fused order). Only b* is tried; there is no fallback to the next
   key.
5. **Gate on the reranked side.**
   - **GB4, the floor:** r* ≥ −1.6, the calibrated `low` boundary.
   - **GB5, the margin:** r* ≥ ℓ_max + **δ_B**, with **δ_B = 0.5**, where ℓ_max is the highest
     rerank logit among the returned hits. The pair must be judged a better answer than any
     returned passage alone. So it beats the weakest returned hit, and every hit it could
     displace, by more than δ_B.
6. **Slot policy.** Let m be the number of b*'s chunks that are not among the returned hits
   (1 or 2).
   - While fewer than k hits are returned, a missing chunk takes a free place.
   - Otherwise, for each missing chunk in turn, d = `slot(hits, S)` (§6.4, read as A1.15), where
     S are §6.2's seeds (top-3 hits with logit ≥ −1.6) and b*'s returned chunk, if any, is
     protected as well. So the only hit ever removed is a redundant-source one: never rank 1, a
     unique-source hit, a hit at `medium` or above, a seed's chain partner, or the bridge's own
     chunk. Hits below a removed one move up one rank.
   - If a needed slot doesn't exist, nothing is inserted (decision `no_slot`; b* is listed in
     `cube.associations`).
   - The missing chunk or chunks are appended at the end, in key order.
   - At most one bridge per query.
7. **Inserted hits**, built as in §6.4:
   - `dense_score` = cos(q, e_b), and `lexical_score` = its BM25 row score;
   - `rerank_score = None`;
   - `score = min(σ(r*), score of the hit above)`;
   - `relevance = min(level(r*), plain confidence)`, so overall confidence is unchanged (I3);
   - `via = {kind: "bridge", key, concept: <display form>, partner: <other chunk id>,
     key_logit: r*}`.

   `cube.bridge` records the keys judged, r*, ℓ_max, the removed hits and the decision
   (`inserted`, `below_floor`, `below_margin`, `no_slot`, `none_eligible` or `gated`).
   `--cube-trace` adds every key's fused rank and cosine.

**Cost per query** (estimate): the key scan and BM25 take under 1 ms at dev size and about 3 ms at
20,000 keys; the reranker scores at most 4 short pairs in parallel, which S0 measured at
33–56 ms p50 for 2 pairs at load 35–68. Loading `BKEM` is up to about 31 MB at 20,000 keys and is
reported in `cube.load_ms`.

**I5′ (replaces I5 for A3 arms; a hermetic test).** With `--cube`, hits 1..k equal plain hits 1..k
in plain order except for:

- (a′) a `Confirmed` supersession with both chunks returned: the new chunk moves to directly
  above the old one;
- (b′) one bridge: up to two unprotected redundant-source hits are removed (later hits move up),
  and its missing chunk or chunks are appended at the end.

Rank 1 never changes under (b′). Under (a′) it changes only when the plain rank-1 hit is
superseded by a returned chunk.

**Two slots.** §12.5's K2 counted "needs 2 slots" as a failure of the original approach, and §1.5
warned against a fixed second slot at ranks 4–5. Here a bridge takes a second slot only when
neither of its chunks was retrieved, and only a hit that `slot()` itself would remove. Every gain
that used two slots is named in the report, and P20 predicts at most one.

### 18.7 Arms

All arms run one binary, built with the real `HOME` for cargo and one cargo command at a time:
`CARGO_TARGET_DIR=/tmp/sage-build-r3 cargo build --release --locked --features
cube,bundled-models --bin sage-cli`. Its plain path must reproduce the v0.7 baseline's hits
exactly (I2, checked under K14).

The variants go into `eval/research/cube-variants-a3.json`, committed with the code:

| arm | research harness | learn / remember | dream | search | role |
|---|---|---|---|---|---|
| **A0** | plain | plain | – | plain | reference |
| **CORR** | `--variant a3-corr` | `--cube` | – | `--cube --cube-arm corr` | the corrections graduation test |
| **BRIDGE** | `--variant a3-bridge --dream` | plain | `sage dream --json` | `--cube --cube-arm bridge` | K12, K13 on the "after" phase; the "before" phase must equal A0 |
| **BRIDGE+CORR** | `--variant a3-bridge-corr --dream` | `--cube` | `sage dream --json` | `--cube --cube-arm bridge-corr` | the combined configuration; its "before" phase is CORR |
| **NULL** | `--variant a3-null --dream` | plain | `sage dream --json --no-bridges` | `--cube --cube-arm bridge` | K14: every delta exactly 0 |
| NULL controls | `--variant a3-bridge --dream-null`; `--dream` with no variant | plain | none; `sage dream --json` | as named | K14 |
| **LLM** (exploratory) | `--variant a3-bridge-llm --dream` | plain | `sage dream --json --llm --bridge-verify llm --llm-calls 400` | `--cube --cube-arm bridge` | never counts toward the bar |

- `ask` gets the same flags as `search`. Answers are not part of any decision.
- `bridge` ignores supersession records entirely, so BRIDGE+CORR against BRIDGE isolates
  corrections.
- **The LLM arm** verifies the same candidate keys before they are kept, in step 6's priority
  order, with §7.3's V2 prompt adapted: "Passage A: … Passage B: … Do both passages refer to
  the same ⟨display form⟩ (the same person, place, organisation or thing)? Answer YES or NO,
  then quote the words in each passage that show it." A key is kept only on YES with both
  quotes substrings of their halves. Keys beyond the call budget are not kept in this arm, and
  the report says whether the budget bound. It uses the sandbox's `[llm]` configuration; if no
  LLM is reachable, the arm isn't run and the report says so.
- **v0.7 dev**: `eval/run_eval.py --split-dir eval/dev` with A0, CORR (`--learn-arg=--cube` and
  the search flags), BRIDGE, BRIDGE+CORR and NULL. `run_eval.py` gets a `--dream` option (run
  `sage dream --json` plus any `--dream-arg` once, after learning and before the questions, and
  store the report in `meta`), in its own commit with a test, before any A3 number.
- **Harness recording** (§10.4, items 1–2, if not done yet; own commits, before any A3 number):
  per-hit `rerank_score` and `via`, and each search's `cube` object when not quiet.

### 18.8 Decision and kill rules

**Definitions.**

- **Lost question.** Research eval: §12.2's list. v0.7 eval: hit@5 true → false (answerable),
  `relearn_correct` true → false, `abstain` true → false (near-miss, out-of-domain),
  `false_abstention` false → true. hit@1 and MRR changes are reported and named, and are not
  counted as losses.
- **Gold chunk** of a question: a chunk that contains, under the harness's normalisation, any of
  its spans or their alternatives: the association anchor or target, topic key facts, the
  correction's new or stale span, the salience pair's important or other span, one-shot and
  direct evidence; on v0.7, the question's evidence spans. Unanswerable questions have none.
- **False fire:** a bridge inserted (at least one chunk added) on a question where neither of
  its two chunks is gold.

**Rules, applied in this order.**

1. **K14, determinism and plain output.** Each of these is a bug, fixed before any claim, after
   which every A3 run is repeated:
   - a non-zero delta (any metric, any question, or any hit list that differs) in NULL or in
     either NULL control;
   - BRIDGE's "before" phase differing from A0;
   - any plain (no `--cube`) hit list differing after a dream;
   - `knowledge.bin` not byte-identical after a dream;
   - two dreams from one state writing different `BRDG`, `BKEM`, `BKLX`, `BGRP` or `CONT`
     bytes, or a second dream changing them;
   - the A3 binary's plain path not reproducing the v0.7 baseline's hits
     (`dev-answers-20261130-091823.json`, 182 lists);
   - `index_check.equal = false`, or the offline test failing.

   Fixing a bug doesn't change a registered parameter.
2. **CORR's dev test** (§18.3), independent of the bridge track.
3. **K13, false fires** (BRIDGE against A0). It fires if more than 10% of the research-dev
   unanswerable questions (2 or more of 15), or more than 5% of the v0.7 dev questions (4 or
   more of 77), carry a false fire.
   - Then **tighten once**, to the registered values δ_B = 1.5 and a GB4 floor of 0.0 (the
     `medium` boundary). Re-run every bridge arm on both dev splits, and apply K13 and then K12
     at the tightened gate.
   - If K13 fires again, **the bridge track stops**.
   - False fires in every other category are reported as well.
4. **K12, association** (BRIDGE against A0, at the gate in force). **The bridge track stops** if
   `association/all_hops_hit@5` gains fewer than 3 questions net (wins − losses) of 26 on
   research dev, or if any category of research dev or of v0.7 dev loses a question.
5. **Latency.** `search_n5_reported` p50 of BRIDGE and of BRIDGE+CORR minus A0: back to back in
   one session, `uptime` recorded before each run, the order alternated over 2 repeats, plus one
   run under `taskset -c 0-7`. It must be under +100 ms, or the bridge track doesn't go to the
   sealed test; the report then says it passed on quality and failed on latency. The p95 and
   per-process wall deltas are reported too.
6. **Scale, before any sealed run of a bridge arm.** The configuration that passed rules 1–5,
   and A0, run on scaled research dev (the 20 books, `--scaled`; learning with `--cube` so the
   fast layer is persisted). It must lose no question, and its false-fire rate on unanswerables
   must stay within K13's 10%. Otherwise it is not on the default path.
7. **Freeze, then the sealed test, once.** A dated note records `params_hash` and the binary's
   sha256 before `~/sage-eval-sealed` is opened.
   - The sealed configuration is BRIDGE+CORR if both mechanisms passed and BRIDGE+CORR itself
     gains at least 3 association questions net and loses no question on either dev split;
     otherwise each passing mechanism runs on its own arm.
   - A bridge arm passes with at least +3 association questions net on the research test split
     and no lost question in any category of the research test or the v0.7 test. Otherwise K11
     applies: not on the default path, and no retuning.

**The dreaming claim.** BRIDGE's "after" minus "before" is entirely the dream's work, because no
keys exist before a dream. The association part of §12.2's dreaming rule is claimed only with at
least 4 association questions improved and 0 worsened by the dream (the bootstrap CI then
excludes 0). Bridges don't act on topic questions (GB1), so A3 can't support the topic-summary
half, and the write-up says the full north-star claim is not shown.

**Statistics** (§12.7). Every arm is compared with A0, paired per question:

- per-category wins and losses, with their question ids;
- exact two-sided McNemar on the discordant pairs;
- the harness's percentile bootstrap (2,000 resamples, seed 20261130) for each metric and each
  paired delta.

No parameter is tuned, so there is no leave-one-out. Gains on questions whose asked attribute has
a single filler in the world (`eval/research/AUDIT.md`) are flagged, because a key can match them
by meaning alone. The four broken-chain traps' bridge decisions are listed one by one.

**Funnel** (diagnostic only; no rule uses it), per association question:

1. an eligible group links an anchor chunk and a target chunk;
2. a gold key exists (one half in an anchor chunk, the other in a target chunk);
3. it is among the 4 keys judged;
4. it is b*;
5. it passes GB4 and GB5;
6. a slot exists;
7. all hops are in the top 5.

**Run discipline** (§12.6):

- Sandboxes are `HOME = SAGE_HOME = /tmp/sage-r3-<x>` with a `.sage -> .` symlink; the two
  harnesses' own sandboxes keep their own names.
- `~/.sage` is never opened. Only `~/.sage/corpus/*.txt` is copied, for the scaled run.
- Results go to git-ignored JSON plus a committed `eval/research/results/cube-A3.md` with the
  commands, the per-question lists, the tests, and a "held / didn't hold" line for each
  prediction below.

### 18.9 Predictions, registered before any code

**The reachable set R:** the association questions bridges can act on. They have plain
confidence other than `none`, don't pass already, have a same-name or name-component bridge, and
weren't slot-blocked in S0. R = **a04, a07, a11, a12, a18, a19, a20, a22, a23, a24, a25, a26**
(12). The other 14 are:

- 8 with confidence `none`: a02, a03, a05, a06, a08, a09, a10, a21;
- 2 that already pass: a15, a17;
- a01 (alias), a13 (role) and a16 (description);
- a14, which had no displaceable hit in S0.

| # | prediction |
|---|---|
| P14 | CORR on research dev: correction `win@5` goes from 5/10 to 7–9/10 (net +2 to +4), with no correction or salience question lost. P8 (8–10/10) is checked as registered. Chance that the dev graduation test passes: about 65%. |
| P15 | CORR: `Confirmed` supersessions number 4–9 on research dev and 0–2 on v0.7 dev. At most 2 v0.7 dev questions are reordered at all, and none is lost. |
| P16 | BRIDGE on research dev: association `all_hops_hit@5` net **+2 to +5** over A0 (point estimate +3), every gain in R, no association question lost. Chance that K12 passes (+3 or more, and no lost question on either dev split): about 40%. |
| P17 | BRIDGE: topic-summary, one-shot and direct are unchanged at @5, and hit@1 is unchanged on every question of both splits. |
| P18 | False fires at the registered gate: 0–1 of the 15 research-dev unanswerables and 0–3 of the 77 v0.7 dev questions. Chance that K13 fires: about 25%. |
| P19 | Funnel over R: a gold key exists for 8–12 of the 12; it is among the 4 judged for 6–10; it is b* and passes the gate for 3–7. |
| P20 | At most 1 gain needs two slots. |
| P21 | K14: NULL and both controls give exactly 0, the plain path reproduces the baseline, and two dreams write identical bridge sections. If this fails the first time, the likeliest cause is non-deterministic embedding. |
| P22 | The dream on research dev makes 200–1,500 keys in 5–60 s at load 30–60, and `cube.bin` stays under 5 MB. v0.7 dev falls in the same ranges. |
| P23 | Latency at load 30–60: the BRIDGE p50 delta is +25 to +90 ms (chance it is under +100 ms: about 70%); CORR's is +0 to +10 ms. |
| P24 | BRIDGE+CORR: association within ±1 question of BRIDGE, correction within ±1 of CORR. |
| P25 | The association part of the dreaming rule (at least 4 improved, 0 worsened): about 30%. |
| P26 | Scaled (17k chunks): at most 2 more false fires than unscaled and no lost question (about 60%); the 20,000-key cap binds or nearly binds; the dream takes 2–15 min at load 30–60. |
| P27 | LLM arm, if run: it keeps 40–80% of the keys; association within ±1 of BRIDGE; false fires no more than BRIDGE's. |
| P28 | Sealed, given a dev pass: BRIDGE clears +3 with no loss again with about 50% chance; CORR passes with about 70%. |

### 18.10 What A3 changes in §1–§17 (A3 arms only)

1. §5.1 and A1.3–A1.4: extractor v2 (X1–X3), `extractor_version = 2`.
2. §6.2, step 1: corrections reorder only when both chunks are returned; the insertion of an
   absent new chunk is dropped; corrections obey I4.
3. I5 is replaced by I5′. For the bridge track only, §18.6's slot rule replaces K2's ban on two
   slots.
4. I7 holds in the arms with corrections on; `bridge` doesn't read supersession records.
5. §7.1: the A3 dream builds only D0, D1, DB, D9 (concept route) and D11. New sections: `BRDG`,
   `BKEM`, `BKLX` and `BGRP` in `cube.bin`, and a fast-layer section for X2's shouted-line
   words.
6. New flags: `--cube-arm corr|bridge|bridge-corr`; `sage dream --no-bridges`,
   `--bridge-verify llm`.
7. §12.5 S3's corrections rule is made exact (§18.3); the decision still waits for the sealed
   splits.
8. The association bar of §12.1–§12.2 is unchanged.

### 18.11 Order of work

1. This amendment, committed alone.
2. The code, with hermetic tests: I1–I4, I5′, I6, I7 as scoped, I8 and K14, I11, I13, X1–X3's
   tests, the dream's offline test, and `sage dream --json` printing exactly one object. It
   covers extractor v2, CORR, the A3 dream with DB, bridge recall, the CLI flags,
   `cube-variants-a3.json` and the harness changes of §18.7. Any reading the code needs that §18
   doesn't give goes into a dated amendment before the first A3 number.
3. The dev runs, in §18.8's order, and the note `cube-A3.md`.
4. Only after a pass: scale, the freeze, and the sealed test once.

---

## 19. Amendment A4 (2026-11-30, with the A3 code, before any A3 number): implementation readings

§18.11 asks for every reading the code needs that §18 doesn't give to be committed as a dated
amendment before the first A3 number. These are those readings. None changes a registered
parameter or rule of §18, and none was chosen after seeing an A3 number: none exists. The code is
`src/cube/`, `src/app/cube.rs` and `src/bin/sage_cube_cli.rs` (`--features cube`).

**Files and the fast layer.**

1. `cube.index.bin` is rewritten after every `learn`, `remember` and `forget` with `--cube` by a
   full rebuild of the concept index, under the store's write lock (taken again right after the
   store is saved; `Sage::learn` itself is unchanged). The online check runs for every chunk the
   previous file didn't cover. I11 holds by construction, so the incremental machinery (`SINI`,
   X2's shouted-word section) isn't needed. Sections: `CIDX` (the concept index), `COVR` (covered
   chunk ids), `SUPP`. `cube.bin` adds `SEEN` (the chunk ids a dream covered, for "new/removed
   since the last dream") to §18.5's `BRDG`, `BKEM`, `BKLX`, `BGRP` and `CONT`.
2. The container is §4.1's. Sections hold bincode values (the store's `DefaultOptions`) or
   little-endian `f32` arrays (`BKEM`), not hand-laid arrays. `knowledge::fileio` isn't created:
   the store's checksum and temp-file and fsync helpers are made `pub(crate)` instead (no
   behaviour change).
3. Reconciliation at query time runs only in arms with corrections, and only when the plain
   confidence isn't `none`: the first 20 uncovered chunks by id get the online check in memory
   (all chunks are uncovered when there is no `cube.index.bin`). A3's arms learn with `--cube`,
   so they never reconcile.
4. `slot()`'s chain-partner rule needs the fast layer. It is loaded only when a bridge needs a
   slot: from `cube.index.bin` when that covers exactly the store's chunks, else built in memory.
   Its time counts in `cube.load_ms`, not in `elapsed_ms`.

**Extractor v2.**

5. X1: "the line before it" is the physical line of the chunk text ending at that line break. A
   line-initial word is the first letter-bearing token after a hard break (as A1.1 reads
   sentence-initial).
6. X2: a line is a physical line of the chunk text (soft-wrapped lines count separately), a title
   or a heading. "Made only of letters" means every character is alphabetic, so `SIGN-OFF`
   doesn't count. Titles and headings that aren't shouted count as "lines of the store" for the
   acronym rule. A word read in Title Case has the Title Case surface.
7. X3(b): the next token must be capitalised (or an all-capital word of a shouted line read in
   Title Case), and its lower-case form a name word under (a). "Only spaces" means one or more
   spaces or tabs. A consequence, stated now: a sentence-initial verb that never occurs in lower
   case, followed by a name ("Ask Hugo"), becomes a name word. In a real store such verbs occur in
   lower case.
8. NFKC is still not applied (A1.8's check stands).

**CORR (§18.3).**

9. Value types, in A3's order:
   - port: a number that is the first number within the 3 tokens after "port" or "ports", or an
     `N/tcp` / `N/udp` token ("the gateway port changed to 9443" is a port);
   - version: a dotted number that is the first number within the 3 tokens after "version", "v",
     "release" or "firmware"; a `v2.3` token; any x.y.z number;
   - date: a day (1–31, optionally with st, nd, rd or th) and a month name or 3-letter
     abbreviation in either order, with an optional 4-digit year, separated by spaces or a comma;
     ISO `yyyy-mm-dd`; `d/m/yyyy`;
   - time: `h:mm`, `h am`, `h pm`, `9am`, "noon", "midnight";
   - money: £, $, € or ¥ directly before a number; GBP, USD, EUR, CHF, JPY, SEK, NOK, DKK, CAD,
     AUD or NZD next to a number; a number followed by pound(s), dollar(s), euro(s), pence or
     cent(s);
   - duration, number with unit, number words: as registered (the 1–3-letter unit rule is
     literal, so "12 too" counts); number words become digits;
   - identifier: a token of the Identifier class not taken by an earlier type;
   - name: a Name or Phrase with a standalone occurrence in the sentence, other than the shared
     concepts.

   Values are compared after normalisation: lower case, number words as digits, units in the
   singular, dates as "day month [year]".
10. Identifier numbers: an all-digit token that is not part of a value, directly (only
    whitespace between) after version, batch, step, room, route, chapter, platform or firmware,
    or after a capitalised word that isn't the sentence's first word. They are index terms of
    the sentence, so they are in F, and they must be equal on both sides.
11. The shared concepts of a sentence pair are every concept that occurs (standalone or as a
    component) in both sentences. All are excluded from the name values and added to F; the
    record's `concept` is the first in normalised order. "1 to 3 value tokens" is counted for the
    pair, after that exclusion.
12. F is the sentence's index terms outside its non-name value tokens, minus the index terms of
    its name values, plus the shared concepts' normalised forms, plus the index terms of the
    chunk's heading path (not the title).
13. "Exactly one differing slot": for each value type, the set of normalised values; exactly one
    type differs, both sentences have values of that type, and those sets are disjoint; every
    other type's set is equal (absent on both sides included); identifier numbers are equal.
14. Online candidates: chunks with any occurrence of a non-STOP, non-HUB concept that occurs in
    one of the new chunk's value sentences, and the chunks of `Retriever::retrieve(<the new
    chunk's text>, top_k = 10)`, with the reranker when one is available (what plain
    `sage search -n 10` returns). Only chunks of sources with a strictly smaller `learned_at`
    count. `learned_at` has a resolution of one second, so a correction learned in the same second
    as its stale source is never checked, and two chunks of one `learn` call can supersede each
    other when the call crosses a second boundary between their files.
15. D9: chunk pairs of different sources sharing a non-HUB concept (any occurrence) with stored
    cosine ≥ 0.75. The newer chunk is the one whose source has the larger `learned_at`; equal
    times give `Suspect` (oriented by chunk id). Pairs that already have a `SUPP` record are
    skipped.
16. Corrections act, and annotate `superseded_by`, only when the plain confidence isn't `none`
    (I4), and only for records whose two chunks are live. Records apply in the order (new chunk's
    `learned_at`, new id, old id).

**Bridges (§18.5–§18.6).**

17. Groups: a Phrase's members are the Phrase and its name-like components that are eligible
    (A1.11) and not AMBIGUOUS. An excluded group is counted under the first rule it fails, in this
    order: number, stop, hub (flag), ambiguous, generic, `not_name_like` (a Name group whose
    concept isn't name-like; an extra digest key), single_source, hub (group df > 64), idf.
18. Mentions: "lexical terms" are `lexical::for_each_term` emissions, duplicates included. The
    title and heading fallback applies when a source has no body-sentence standalone occurrence
    of the group, and its sentence also needs 4 terms.
19. §7.6's score: the sum of the IDF of the sentence's index terms (duplicates included; BM25 IDF
    from the store's document frequencies), divided by the square root of their number, plus
    0.5·min(2, the sentence's non-name value tokens).
20. Caps in the order listed: per group the best 32; then a sentence pair kept by several groups
    stays in the first of them in the order decreasing IDF, normalised form; then groups in that
    order fill the 20,000 cap, the last one partly. The digest also reports
    `duplicate_across_groups`. Key ids follow this final order. `BGRP` holds only groups with a
    key.
21. A key half uses the sentence's byte span as `split_sentences` returns it (inner whitespace
    kept), cut with A1.14's token estimate.
22. BM25 over the keys: the query's unique index terms, IDF over the keys, a key's length is the
    number of index terms of its text, and the average length is over the keys. Fusion as in the
    retriever: min–max over the union, and a BM25 of 0 is never evidence.
23. GB3 compares cos(q, key), with the stored key vector, to the cosines of the returned hits'
    stored embeddings with the normalised query.
24. `level(r*)` uses the reranker's calibrated thresholds (jina: low −1.6, medium 0, high 2).
25. `slot()`'s seeds are the top 3 of the current list (after corrections in `bridge-corr`)
    with logit ≥ −1.6; their bridge concepts are A1.11's, with extractor v2 and the query's index
    terms.

**CLI, dream and the exploratory arm.**

26. `--cube` without `--cube-arm` runs `bridge-corr`. `--cube-gate tight` gives K13's single
    registered tightening (δ_B = 1.5, floor 0.0); the CLI accepts no other gate values.
27. With `--cube`, `search --json` is a superset of the plain object: every hit also has
    `chunk_id` and `rerank_score`, an inserted hit `via`, a superseded hit `superseded_by`, and
    there is a `cube` object. `elapsed_ms` is the plain retrieval (from embedding the query) plus
    the cube's time; `cube.load_ms` is separate. `sage status --json` adds `cube`, read from file
    sizes and `cube.dreams.jsonl` without opening `cube.bin`.
28. `--budget-secs` is checked between embedding batches; keys not yet embedded are dropped and
    `stopped_early` is true. `timings_ms.groups` is 0: eligibility and selection are one pass,
    timed as `select`. An empty store is "nothing to do": exit 0 and `"dream": null`.
29. The LLM arm: the registered prompt, at most 200 tokens; YES or NO is the first word; quotes are
    text between straight or curly double quotes; a key is kept with at least two quotes, one a
    substring of half A and one of half B (whitespace collapsed, case ignored). With no LLM
    configured and reachable, the dream exits non-zero and the arm isn't run.
30. The variants are in `eval/research/cube-variants-a3.json` (`a3-corr`, `a3-bridge`,
    `a3-bridge-corr`, `a3-null`, `a3-bridge-llm`, and the tightened `a3-bridge-tight`,
    `a3-bridge-corr-tight` for K13's step). On v0.7 dev the same flags go through
    `--learn-arg`, `--search-arg`, `--ask-arg`, `--dream` and `--dream-arg`.

---

## 20. Amendment A5 (2026-11-30, after R3, before any A5 code or number)

**A fair bridge gate and broader corrections: the pre-registration after R3.**

This amendment is committed alone, before any code for it exists and before any of its numbers.
It registers two changes and the rules that decide them:

1. **GB5′**, a bridge gate that compares a bridge with the hit or hits it would displace, and
   tries the next judged key when the best one has no slot or fails (§20.2);
2. **detector v2** for corrections (CORR5): broader value types and a dense same-statement test
   in place of A3's frame rule (§20.3).

**A5 is post hoc, and dev can't confirm it.** Both changes were chosen after reading R3's dev
results (`eval/research/results/cube-R3.md`): the bridge funnel (the gold key was b* for 6 of the
12 reachable questions and passed GB4 and GB5 for 1) and the reasons the 10 dev corrections made
no `Confirmed` record. A5 is therefore shaped by the failures of the very dev data it will be run
on. A dev pass would show only that the changes do what they were built to do on the data that
motivated them; a dev failure stops them. **Only the research sealed test, run once with frozen
parameters, can confirm A5**, and the write-up says so whatever dev shows.

No A5 number exists: neither R3's result files nor any store has been re-scored under GB5′ or
detector v2 before this commit. The predictions (§20.6) use only numbers already published in
`cube-S0.md` and `cube-R3.md`.

Where §20 and §18–§19 disagree for an A5 arm, §20 wins (§20.7 lists each change). Everything A5
doesn't name stays as A3 and A4 registered it: bridge construction (§18.5) and the dream, GB0–GB4,
`slot()` and its protections, N_B, δ_B, the tightening values, CORR's candidate routes and cue
list, what a supersession does to ranking, §18.8's definitions, the statistics and the run
discipline. A3's arms stay runnable: their flags keep A3's behaviour. The LLM arm, topic sheets,
the map and affect are not part of A5.

**This round ends with A5.** A mechanism that fails on dev stops, and the note says so. No further
amendment that changes a mechanism, a parameter or a rule follows in this round; only the readings
note the code needs (§20.8), committed before the first A5 number, may follow.

### 20.1 What R3 showed

**Bridges.** GB5 asked for r* ≥ ℓ_max + δ_B, with ℓ_max the highest logit among the returned
hits, nearly always rank 1's. A bridge never displaces rank 1: `slot()` removes only an
unprotected redundant-source hit below rank 1 and below `medium`. GB5 thus required a key to beat
a passage it never competes with. §18.6 justified it as "so it beats … every hit it could
displace", which holds but overshoots: the original gate (§6.2, §6.3 G7) was r_b ≥ ℓ_d + δ, against
the logit of the hit displaced. Among the 6 reachable questions where the gold key was b* in R3:
a24 passed GB4 and GB5 but had no slot; a20 missed GB5 by 0.22 and a26 by 0.30; a07's key (+0.91)
was below a returned hit at +1.30; a22 (−1.37 against −0.86) failed GB5 and a18 (−1.83) the floor.
And only b* was tried: when it had no slot (a24) or failed the margin, the other judged keys,
already scored in the same reranker call, were never considered.

**Corrections.** R3 recorded 0 `Confirmed` supersessions on research dev and on v0.7 dev. Read
against the registered rules (cube-R3.md, "Rule 2"):

- the frame rule (J ≥ 0.6 with ≥ 3 shared terms) rejects corrections that explain themselves:
  c01 has J ≈ 0.19 (4 shared frame terms of 21), c08 at most 2 shared terms;
- bare numbers (c04, "it is now 7720") and weekdays (c07, "Thursday") are not value types;
- a value on one side only counts as a second differing slot (c02's "Glenrannoch Lodge", c10's
  "Feldspar"), and the tokenizer splits "£1,320" at the thousands comma.

### 20.2 The bridge gate GB5′

`--cube-gate a5` (and `a5-tight`, §20.5 rule 3) in the arms `bridge` and `bridge-corr`. Steps 1–3
of §18.6 (GB0–GB3, key retrieval, the first N_B = 4 keys kept) and step 7 (the inserted hits) are
unchanged. Steps 4–6 become:

4′. **Judge and order.** One parallel reranker call scores r(q, key text) for the kept keys, as
    before. The keys are tried in decreasing r (ties: fused order). The first key that passes 5′
    is inserted and no other is tried: still at most one bridge per query, and at most N_B keys
    tried.

5′. **For the key b under trial,** with logit r_b:
    - **GB4 (unchanged):** r_b ≥ −1.6. Keys are tried in decreasing r, so the first key below the
      floor ends the trial.
    - **Slot (unchanged rules, now before the margin):** on a copy of the current list (after
      corrections in `bridge-corr`), each of b's missing chunks, in key order, takes a free place
      while fewer than k hits remain, else removes d = `slot(list, S)` with b's returned chunk, if
      any, protected (§18.6 step 6, A1.15, A4.25). S, the seeds, is computed once per query from
      the current list. If a needed slot doesn't exist, b fails with `no_slot`.
    - **GB5′, the margin over the displaced:** r_b ≥ ℓ_ref + δ_B with **δ_B = 0.5**, where ℓ_ref is
      the highest rerank logit among the hits that b's insertion would remove. A free place
      removes nothing and counts as −∞ (§6.2: "ℓ_d := −∞"), so a key that only fills free places
      needs only GB4. A hit that `slot()` would remove but that has no logit counts as +∞. If b
      fails, it is reported `below_margin` and the next key is tried on the unchanged list.

6′. **Insertion** of the first key that passes: as §18.6 step 6 (the removed hits leave, later
    hits move up, the missing chunks are appended in key order) and step 7.

The decision is `inserted`; else `below_floor` (no key passes GB4), `no_slot` (every key past GB4
lacks a slot), or `below_margin` (at least one key past GB4 had a slot, and none passed GB5′);
`none_eligible` and `gated` as before. `cube.bridge` adds `tried` (per key tried: key, r, the
removed hits' ranks, chunk ids and logits, ℓ_ref, and the reason) and `key_rank` (the inserted
key's place in the r order), and keeps `r_star` (the highest r) and `l_max` for comparison with
R3. I5′ is unchanged: rank 1 never changes under (b′), and at most two hits are removed.

| parameter | A3 | A5 | reason |
|---|---|---|---|
| margin reference | ℓ_max, the best returned hit | ℓ_ref, the best hit removed (−∞ for a free place) | an insertion costs only what it removes; this is §6.3's G7 |
| keys tried | b* only | judged keys over the floor, in decreasing r, until one passes (≤ N_B) | b* failing on its slot or margin says nothing about the next key, which the same reranker call already scored |
| order | GB4, GB5, then slot | GB4, slot, then GB5′ | ℓ_ref needs the slot |
| δ_B | 0.5 | 0.5 | unchanged (A3's value, from §6.3's grid {0, 0.5, 1.0}) |
| GB4 floor | −1.6 | −1.6 | unchanged |
| N_B | 4 | 4 | unchanged |
| K13's tightening | δ_B 1.5, floor 0.0 | the same values, on GB5′ and GB4 (`a5-tight`) | unchanged |

The comparison is still between different passages under one query (a two-sentence key against a
chunk), so GB5′ is a heuristic margin, as §6.3 said of G7. GB5′ is looser than GB5 by construction.
What it lets through on unanswerable questions is what K13 measures (§20.5), and §20.6 predicts
the cost. `slot()` may now run for up to 4 keys; the fast layer is still loaded at most once per
query (A4.4), and the reranker is still called once.

### 20.3 Corrections: detector v2 (CORR5)

`--cube-corr a5` on `learn`, `remember` and `dream` selects detector v2. Without it the A3 detector
runs, so A3's arms reproduce. Records carry their detector version. A5's arms learn with `--cube`,
so they never reconcile (A4.3); a reconciliation, if one runs, uses the detector recorded in
`cube.index.bin`.
Unchanged: the candidate routes (§18.3, A4.14); the value-sentence size (1 to 3 value tokens,
counted with V1's types and the pair's names as in A4.11); the pairing (A3 reading 3);
identifier numbers (A4.10, equal on both sides); the cue list (A2); the `learned_at` order
(A4.14); and everything a record does to ranking (§18.3, A4.16: only `Confirmed` records act,
only when the plain confidence isn't `none`, only by moving the new chunk directly above the old
one when both are returned; nothing is deleted or inserted; I3, I4, I5′(a′)). What changes:

**V1. Value types**, in this order (a token takes the first type that matches): port, version,
date, time, money, duration, number with unit, number word, **weekday**, identifier, **number**,
name. A4.9's readings stand, with these additions:

- *Thousands separators.* Digit groups joined by commas, the first of 1 to 3 digits and each later
  one of exactly 3 ("1,320", "17,455"), are one number in every type that takes a number,
  normalised without the commas ("£1,320" is the money value £1320).
- *Date ranges.* A day, then "to", "-" or "–", then a day and a month name with an optional year
  ("9 to 11 February", "16–18 February 2027") is one date, normalised "d1-d2 month [year]";
  likewise "day month to day month [year]", normalised "d1 month1-d2 month2 [year]".
- *Weekday.* Monday to Sunday and their plurals, in any case, normalised to the singular
  lower-case name. Weekdays stay STOP as concepts (A1.10); they are values only.
- *Number.* Any number (digits, with an optional decimal part or thousands separators) not taken by
  an earlier type, normalised without separators. This covers codes ("7720") and years outside a
  date. A number in an identifier-number position (A4.10) stays an identifier number, not a value.

**V2. Conflict.** A sentence s of the newer chunk C and a sentence t of the older chunk O conflict
when all of these hold:

- (a) **identifier numbers** are equal (unchanged): they name the subject (platform 4, room 12);
- (b) **one filled slot differs.** With A4.13's per-type value sets (V1's types plus the pair's
  name values, A4.11): among the types that **both** sentences fill, exactly one has different
  sets, and those two sets are disjoint. A type that only one sentence fills is ignored: a
  correction adds detail ("from firmware 3.2") or leaves some out ("Glenrannoch Lodge"). Two
  filled slots that both differ still mark two different statements: §5.3's "Version 2.2 was
  released on 17 June" against "Version 2.3 was released on 22 September" is rejected, as before;
- (c) **a shared subject term.** A sentence's subject terms are the index terms
  (`lexical::for_each_term`) of its chunk's title and heading path and of the sentence itself,
  outside its value tokens (name values included) and outside any span that matches a cue, each
  light-stemmed with the split validator's rule (strip the first of "ing", "ed", "es", "s", in
  that order, that ends the term and leaves at least 3 characters;
  `eval/research/validate_research_split.py`), plus the pair's shared concepts (A4.11). The two
  sets must intersect;
- (d) **the same statement, by meaning:** cos(E(s), E(t)) ≥ **τ = 0.75**, where E(x) is the
  store's embedder on the document side (as chunks and bridge keys are embedded), applied to
  `chunk::embed_text_for(title, heading_path, x)` with x cut at a word end to at most 48 tokens
  (A1.14's estimate), L2-normalised.

The tests run in the order (a), (b), (c), (d). Sentence embeddings are computed only for pairs that
pass (a)–(c), in a fixed order and in batches of 32, and cached per (chunk, sentence) within one
check. V2 replaces A3's frame rule (J(F_s, F_t) ≥ 0.6 and |F_s ∩ F_t| ≥ 3) and A4.12–A4.13's
"exactly one differing slot". A record's `vtype` is the differing type of (b); it also stores the
cosine of (d).

**V3. Direction.** `Confirmed` iff C's source has a strictly larger `learned_at` than O's (A4.14)
and a cue (A2's list, matched as A3 reading 4) occurs **in s, or in C's title or heading path**;
otherwise `Suspect` (reported, never ranks). The record says where the cue was (`sentence`,
`title` or `heading`). A3 accepted a cue anywhere in the newer chunk; a cue qualifies the
statement it is in, and a "now" elsewhere in a long chunk says nothing about this value.

**V4. The dream (D9).** Its candidate route is unchanged (chunk pairs of different sources that
share a non-HUB concept with stored cosine ≥ 0.75, A4.15); with `--cube-corr a5` it applies V1–V3.
The dream therefore also calls the embedder on D9's sentence passages (§18.4 said "on bridge keys
only"). It stays offline, deterministic and idempotent.

**Why τ = 0.75.** It is the cosine that §7.7 and A3's D9 registered for "two chunks that share a
concept and may supersede each other", reused rather than a new number. No cosine of any dev
sentence pair was computed before choosing it (none has been computed at all). Here it applies to
sentence passages, which are shorter than chunks; whether 0.75 is too strict for a short note
against one sentence of a long document is something dev can expose and only the sealed test can
settle.

**Not included: a "newer version in the same source family" route.** Every research-dev correcting
source carries a cue (A2), and no two research-dev sources form a version family, so dev could not
measure such a route's precision; on v0.7 dev a new version of a file replaces its own source
(relearn) and needs no supersession. A route dev can't check would enter the sealed run untested,
so `Confirmed` still needs a cue.

| parameter | A3 (detector v1) | A5 (detector v2) | reason |
|---|---|---|---|
| value types | port, version, date, time, money, duration, number with unit, number word, identifier, name | + weekday, + number; thousands separators; date ranges | corrections are written with codes, weekdays, prices over 1,000 and date ranges |
| same statement | J(F) ≥ 0.6 and \|F ∩\| ≥ 3 | V2(c) a shared subject term, and V2(d) cos ≥ τ = 0.75 | the Jaccard rule punishes a correction for explaining itself (c01: J ≈ 0.19); meaning is the test, and a literal anchor keeps coincidences out |
| differing slot | exactly one type differs, all others equal | exactly one of the types both fill differs, disjointly | detail on one side only is not a second conflict |
| cue position | anywhere in the newer chunk | in the conflicting sentence, the title or the heading path | locality |
| identifier numbers, candidates, 1–3 values, cue list, ranking effect, D9's candidate route | | unchanged | not a cause of R3's result |

**What dev can show (stated from cube-R3.md only).** c06 can't be found: "Friday 12 December,
18:00, in the canteen" and "moving to the back room of the Railway Arms" fill no common value type
("canteen" is not a value). The five corrections A0 doesn't win are c01, c03, c05, c07 and c09; at
K = 5 each has its stale chunk at rank 1 and its new chunk at rank 2 (R3), so a true `Confirmed`
record for any of them makes it a win. c02, c04, c06, c08 and c10 are already wins, and a true
record can't lose them. So correction `win@5` can rise by at most 5 on research dev.

**False supersession: how it is measured.**

- A *true* supersession is a `Confirmed` record whose new chunk is gold for a correction question's
  new evidence and whose old chunk is gold for the same question's stale evidence (§18.8's gold
  chunks). Every other `Confirmed` record is *false*.
- Controls: (i) the 10 salience pairs of research dev (two true, similar memories with different
  values, neither carrying a cue): a `Confirmed` record between a pair's two memories, in either
  direction, is false; (ii) v0.7 dev, which has no cross-source corrections (relearn replaces the
  source), so every `Confirmed` record there is false; (iii) every other record on research dev.
- Reported: every record, `Confirmed` and `Suspect`, with its two chunks' sources, the sentence
  spans, the type, the cue's position and the cosine, per split; and the questions whose returned
  lists (every K the harness runs) a false record reorders or annotates (`superseded_by`).
- Limits, part of CORR5's dev test: **FS1**, no salience pair carries a `Confirmed` record; **FS2**,
  false records reorder or annotate the returned lists of at most 3 of the 77 v0.7 dev questions
  and at most 4 of the 91 research-dev questions (K13's 5% rate: 4 or more of 77, or 5 or more of
  91, fail). `Suspect` records on salience pairs are reported, as a measure of what the cue rule
  holds back; they are not limited.

### 20.4 Arms

One binary for every arm: `CARGO_TARGET_DIR=/tmp/sage-build-a5 cargo build --release --locked
--features cube,bundled-models --bin sage-cli`, with the real `HOME` for cargo and one cargo
command at a time. The variants go into `eval/research/cube-variants-a5.json`, committed with the
code.

| arm | research harness | learn / remember | dream | search | role |
|---|---|---|---|---|---|
| **A0** | plain | plain | – | plain | reference |
| **CORR5** | `--variant a5-corr` | `--cube --cube-corr a5` | – | `--cube --cube-arm corr` | the corrections test |
| **BRIDGE5** | `--variant a5-bridge --dream` | plain | `sage dream --json` | `--cube --cube-arm bridge --cube-gate a5` | K13, K12; its "before" phase must equal A0 |
| **BRIDGE5+CORR5** | `--variant a5-bridge-corr --dream` | `--cube --cube-corr a5` | `sage dream --json --cube-corr a5` | `--cube --cube-arm bridge-corr --cube-gate a5` | the combined configuration; its "before" phase is CORR5 |
| **NULL5** | `--variant a5-null --dream` | plain | `sage dream --json --no-bridges` | as BRIDGE5 | K14: every delta exactly 0 |
| NULL controls | `--variant a5-bridge --dream-null`; `--dream` with no variant | plain | none; `sage dream --json` | as named | K14 |
| tightened | `a5-bridge-tight`, `a5-bridge-corr-tight` | as above | as above | `--cube-gate a5-tight` | only if K13 fires (§20.5 rule 3) |
| **A3 reproduction** | R3's `a3-corr`, `a3-bridge`, `a3-bridge-corr` (`cube-variants-a3.json`) | as in R3 | as in R3 | as in R3 | K14: the A5 binary with A3's flags gives R3's hit lists |

- v0.7 dev: `eval/run_eval.py --split-dir eval/dev` with A0, CORR5, BRIDGE5, BRIDGE5+CORR5 and
  NULL5, through `--learn-arg`, `--search-arg`, `--dream` and `--dream-arg`.
- `bridge` ignores supersession records (as in A3), so BRIDGE5+CORR5 against BRIDGE5 isolates
  corrections. Answers (`--answers`) are not run: no rule uses them. The LLM arm is not run.

### 20.5 Decision rules, in this order

The definitions are §18.8's (lost question, gold chunk, false fire) and §20.3's (false
supersession).

1. **K14** (§18.8 rule 1, every item), plus:
   - (a) the A5 binary with A3's flags reproduces R3's hit lists for CORR, BRIDGE and BRIDGE+CORR
     (`eval/research/results/cube-R3-rd-{CORR,BRIDGE,BC}-r1.json`, 182 lists each;
     `cube-R3-v7-{CORR,BRIDGE,BC}.json`, 77 each);
   - (b) the A5 dream writes `BRDG`, `BKEM`, `BKLX` and `BGRP` byte-identical to A3's on the same
     store (`set_hash` `94853f5b567f2159` on research dev, `c6c55eb33d59db79` on v0.7 dev):
     bridge construction is unchanged;
   - (c) for every question, BRIDGE5's judged keys and their r equal R3's BRIDGE (to the recorded
     precision): GB0–GB3 and the judge are unchanged, and only the decision after them differs;
   - (d) two dreams with `--cube-corr a5` from one state write byte-identical `CONT`.

   A failure is a bug: it is fixed, and every A5 run is repeated. Fixing a bug doesn't change a
   registered parameter.
2. **CORR5's dev test** (independent of the bridge track). Against A0 on research dev: correction
   `win@5` wins − losses **≥ +2**, no correction question lost, no question lost in any other
   category of research dev or of v0.7 dev, and FS1 and FS2 hold. A pass sends CORR5 to the
   freeze; a fail stops it.
3. **K13 at the A5 gate** (BRIDGE5 against A0), A3's limit: it fires if 2 or more of the 15
   research-dev unanswerables, or 4 or more of the 77 v0.7 dev questions, carry a false fire. Then
   tighten once, to `a5-tight` (δ_B = 1.5 in GB5′, floor 0.0 in GB4), re-run every bridge arm on
   both dev splits, and apply K13 and then K12 at the tightened gate. If K13 fires again, the
   bridge track stops.
4. **K12 at the gate in force** (BRIDGE5 against A0). The bridge track stops unless
   `association/all_hops_hit@5` gains **at least 3 questions net** of 26 on research dev and **no
   category** of research dev or of v0.7 dev loses a question.
5. **Latency** (§18.8 rule 5, unchanged): `search_n5_reported` p50 of BRIDGE5 and of
   BRIDGE5+CORR5 minus A0, measured as R3 did, under +100 ms.
6. **Scale** (§18.8 rule 6, unchanged), before any sealed run of a bridge arm.
7. **Freeze, then the sealed test, once.** A dated freeze note records `params_hash` and the
   binary's sha256 before `~/sage-eval-sealed` is opened; nothing before this stage reads it. A0
   and the sealed configuration run once each on the research test split and on the v0.7 test
   split, quiet. The configuration is chosen as in §18.8 rule 7: BRIDGE5+CORR5 if both mechanisms
   passed and the combination itself clears rules 2–4 on both dev splits, else each passing
   mechanism on its own arm. **A claim is made only if**:
   - bridges: `association/all_hops_hit@5` net **≥ +3** on the research test split, and no category
     of the research test or the v0.7 test loses a question;
   - corrections: correction `win@5` net **≥ +1** on the research test split, and no category of
     either test split loses a question.

   Otherwise K11 applies: no claim, not on the default path, no retuning. False fires and false
   supersessions on the sealed splits are reported in aggregate and decide nothing.
8. **If dev fails, stop.** A mechanism that fails rule 2, 3 or 4 stops. The note says so plainly,
   with the per-question lists, and no further amendment follows in this round.

**The dreaming claim** is §18.8's (at least 4 association questions improved and 0 worsened by the
dream alone); BRIDGE5's "after" minus "before" is the dream's work.

**Statistics** (§18.8, unchanged): every arm against A0, paired per question; per-category wins and
losses with their ids; exact two-sided McNemar on the discordant pairs; the harness's percentile
bootstrap (2,000 resamples, seed 20261130) for each metric and each paired delta. No parameter is
tuned, so there is no leave-one-out. A 3–0 result has McNemar p = 0.25 and a 2–0 result p = 0.5:
the bars are decision rules, not significance claims, and an A5 dev result is not independent of
the data that motivated A5. Gains on single-filler questions (`eval/research/AUDIT.md`) are
flagged; the four broken-chain traps' decisions are listed one by one; every insertion, and every
unanswerable's decision, is listed with its `tried` keys.

**Funnel** (diagnostic only), per association question: a gold key exists; it is among the keys
judged; its place in the r order; the first key over the floor that has a slot, and whether it is
gold; whether that key passes GB5′; whether the inserted key is gold; all hops in the top 5.

**Run discipline.** Sandboxes are `HOME = SAGE_HOME = /tmp/sage-a5-<x>` with a `.sage -> .`
symlink; the two harnesses' own sandboxes keep their own names. `CARGO_TARGET_DIR` is
`/tmp/sage-build-a5`, cargo runs with the real `HOME`, one cargo command at a time. The machine is
shared and memory is tight: harness runs go one at a time, and the latency block runs back to back
with nothing else of ours running, `uptime` recorded before each run. `~/.sage` is never opened;
only `~/.sage/corpus/*.txt` is copied into a sandbox, for the scaled run. `~/sage-eval-sealed` is
read only by the sealed stage. Results go to git-ignored JSON plus a committed
`eval/research/results/cube-A5.md` with the commands, the per-question lists, the tests, and a
"held / didn't hold" line for each prediction below.

### 20.6 Predictions, registered before any code

From the numbers in cube-S0.md and cube-R3.md only; no A5 number exists.

| # | prediction |
|---|---|
| P29 | BRIDGE5 at the A5 gate, research dev: association `all_hops_hit@5` net **+2 to +5** over A0 (point +3), every gain in R, no association question lost. The likeliest gains are a07, a20 and a26: their gold key was b* above the floor in R3 (r* +0.91, +0.01, −0.38), and their slot hits in S0 (−1.89, −1.33, −2.31, with the S0 extractor) lie more than δ_B below. |
| P30 | K13 at the A5 gate: false fires on **2–5 of the 15** research-dev unanswerables (in R3, u03, u04, u05, u09 and u10 had b* above the floor and were stopped only by GB5) and on 2–8 of the 77 v0.7 dev questions (R3: 24 `below_margin` decisions there). **Chance K13 fires: about 65%.** |
| P31 | If the tightening step is taken: 0–1 false fires of 15 and 0–3 of 77; association net 0 to +2 (of R3's gold b*, only a07 at +0.91 and a20 at +0.01 are over the 0.0 floor); K12 passes at the tightened gate with about 10%. |
| P32 | **Chance the bridge track passes dev** (K13 and K12 at the gate in force, no lost question on either split): **about 25%**. |
| P33 | BRIDGE5 loses 0–2 questions outside association over both dev splits (none with about 65%); hit@1 is unchanged on every question (I5′). |
| P34 | Funnel over R: a gold key exists for 12 and is judged for 7, exactly as in R3 (rule 1(c)); the first key over the floor with a slot is gold for 3–6; a gold key is inserted for 3–6. At most 1 gain uses two slots. |
| P35 | K14 is clean the first time, including the A3 reproduction and the identical bridge sections. |
| P36 | Latency at load 15–60: BRIDGE5's p50 delta +20 to +90 ms (under +100 with about 75%); CORR5's −10 to +10 ms. |
| P37 | CORR5, research dev: true `Confirmed` records for **5–9 of the 10** corrections, never c06; correction `win@5` 5/10 → **7–10/10** (net +2 to +5, point 9/10), gains only among c01, c03, c05, c07 and c09; no question lost. **Chance CORR5's dev test passes (with FS1 and FS2): about 55%.** The likeliest failure is τ: a short note against one sentence of a long document may fall below 0.75. |
| P38 | False supersession: 0 `Confirmed` records on the salience pairs (no salience memory carries a cue, A2); `Suspect` records on 3–7 of the 10 pairs; false `Confirmed` records 0–2 on research dev and 0–3 on v0.7 dev, touching 0–2 questions per split. FS1 and FS2 hold with about 85%. |
| P39 | CORR5's online check adds 1–60 s to research-dev learning (corpus and timeline) over CORR's A3 detector (reported; no rule). |
| P40 | BRIDGE5+CORR5: association within ±1 question of BRIDGE5, correction within ±1 of CORR5. |
| P41 | The association part of the dreaming rule (at least 4 improved, 0 worsened): about 15%. |
| P42 | Sealed, given a dev pass: bridges clear +3 with no lost category with about 35%; corrections clear net ≥ +1 with no lost category with about 70%. |

The likeliest single outcome: CORR5 passes dev and goes to the sealed test; BRIDGE5 stops at K13
or at K12.

### 20.7 What A5 changes in §18–§19 (A5 arms only)

1. §18.6 steps 4–6: GB5 becomes GB5′ (§20.2), with the fallback to the next judged key, the slot
   before the margin, and the `tried` and `key_rank` fields. A4.26's gate values gain `a5` and
   `a5-tight`.
2. §18.3 readings 1–2 and A4.9, A4.12–A4.13: detector v2 (V1–V3), including the cue position. New
   flag `--cube-corr a5` on `learn`, `remember` and `dream`.
3. §18.4: with `--cube-corr a5` the dream also embeds D9's sentence passages (V4).
4. §18.3's dev graduation test: net ≥ +2 (was ≥ +1), plus FS1 and FS2. The sealed corrections test
   keeps net ≥ +1.
5. §18.9's predictions stand as R3 recorded them; A5's are §20.6.

Everything else in §18–§19 is unchanged.

### 20.8 Order of work

1. This amendment, committed alone.
2. The code, with hermetic tests: GB5′ (a key that beats its displaced hit but not ℓ_max is
   inserted; a key with no slot falls through to the next; a free place needs only GB4; rank 1
   never changes), detector v2 (each new value type, thousands separators, date ranges, the
   one-sided-detail rule, §5.3's "Version 2.2 / 2.3" rejection, the cue position, τ's boundary),
   I5′, K14 and the A3 reproduction, the dream's offline test with `--cube-corr a5`, and
   `cube-variants-a5.json`. The tests use their own sentences, not the dev pairs. Any reading the
   code needs that §20 doesn't give is appended here as a dated readings note, committed before
   the first A5 number; a reading can't change a registered parameter or rule.
3. The dev runs, in §20.5's order, and the note `cube-A5.md`.
4. Only after a pass: latency, scale, the freeze, and the sealed test once.

### 20.9 Readings note (2026-11-30, with the A5 code, before any A5 number)

§20.8 asks for every reading the A5 code needs that §20 doesn't give to be appended here before the
first A5 number. These are those readings. None changes a parameter or rule registered in §18–§20,
and none was chosen after seeing an A5 number: none exists. No dev pair was read or scored to make
them. The code is `src/cube/` (`correct.rs`, `recall.rs`, `dream.rs`, `index.rs`, `format.rs`),
`src/app/cube.rs` and `src/bin/sage_cube_cli.rs` (`--features cube`).

**A3's flags stay A3.** Without `--cube-corr a5` and with the gates `registered` and `tight`, the
code paths are A3's: detector v1 is A3's scanner, frame rule and slot rule unchanged; the gate
judges the same keys, takes b* and checks GB4, GB5 and the slot as before; `cube.index.bin` and
`cube.bin` are written in A3's format (below), byte for byte; `params_hash` is A3's
(`2899586ac98f19ad`, pinned by a test). Bridge construction never uses detector v2: §18.5's sentence
score (A4.19) keeps A3's value tokens, so `BRDG`, `BKEM`, `BKLX` and `BGRP` don't depend on
`--cube-corr` (rule 1(b)).

**Corrections, detector v2 (§20.3).**

1. *Thousands separators* are read under detector v2 only. A digit group of 1 to 3 digits followed,
   with only a comma between, by groups of exactly 3 digits is one number; the last group may carry
   a decimal part ("£1,320.50" is £1320.50). A comma followed by a space, a later group of another
   length, or a first group of 4 or more digits ends the number.
2. *Date ranges* (detector v2): "d1 SEP d2 month [year]" and "d1 month1 SEP d2 month2 [year]", where
   SEP is the word "to", or "-" or "–" (with or without spaces), and a "d1-d2" token (the tokenizer
   keeps "16-18" as one token); days take A4.9's syntax (1–31, optional st/nd/rd/th); the separator
   between a day and its month is A4.9's (spaces or a comma). Ranges are tried before single dates.
   Month-first ranges ("February 9 to 11") and a token such as "Feb-18" are not ranges.
3. *Weekday*: the seven full names and their plurals ("Thursdays"), any case; abbreviations ("Thu")
   are not weekdays. *Number*: digits with at most one decimal point after the thousands commas are
   removed; a dotted number with two or more dots stays a version (x.y.z, A4.9). An all-digit token in
   an identifier-number position (A4.10, computed on the same tokens) is never a number value.
4. *Value sentences* follow the detector: under v2 a value sentence is one with 1 to 3 of V1's value
   tokens (or a name), and the online check's concept route (A4.14, unchanged) takes the concepts of
   those sentences.
5. *V2(c), subject terms.* A sentence's subject terms are: the index terms of its chunk's title (the
   source's title, as `embed_text_for` uses it) and of every heading of its heading path, with cue
   spans blanked; and the sentence's index terms with its (non-name) value tokens and cue spans
   blanked, minus the index terms of the pair's name values (as A4.12 removes them from F; title and
   heading terms are not reduced). Every term is light-stemmed after that removal. A shared concept
   (A4.11: any occurrence in both sentences) satisfies (c) by itself. A *cue span* is every
   occurrence of every cue of A2's list, case-insensitive, with no letter or digit on either side,
   and any whitespace between a cue's words.
6. *V2(d), the cosine.* The sentence is its `split_sentences` byte span. Passages are embedded with
   the store's embedder on the document side and L2-normalised; τ is inclusive (cos ≥ 0.75). "One
   check" is one online check (one `learn`, `remember` or `forget --cube`, or one reconciliation) or
   one D9 pass. Within it, every chunk pair's sentence pairs that pass (a)–(c) are collected first
   (online: new chunks by id, then candidates by id; D9: row pairs in order); the passages they need
   are embedded once each, in first-use order, in batches of 32; then each chunk pair's record is its
   first sentence pair in sentence order with cos ≥ τ. Passages of later sentence pairs are embedded
   even when an earlier pair of the same chunk pair passes.
7. *V3, the cue.* It is looked for in the conflicting sentence, then the newer chunk's title, then
   each heading of its heading path; the record keeps the first cue found (A2's list order, as A3's
   `find_cue`) and `cue_pos` `sentence`, `title` or `heading`. A cue only elsewhere in the newer chunk
   is recorded with `cue_pos` `chunk` and gives `Suspect` (reported for diagnosis: A3 would have
   confirmed it). Equal `learned_at` (D9 only) gives `Suspect` whatever the cue.
8. *Which detector runs.* `learn --cube` and `remember --cube` run the one `--cube-corr` names (`a3`,
   the default, or `a5`); `forget --cube` and a query-time reconciliation run the one recorded in
   `cube.index.bin` (v1 without a file). Records already in `SUPP` are kept when a later check uses
   the other detector; each record carries its detector.
9. *Files.* Format version 2 differs from A3's version 1 only in the supersession records: `SUPP` and
   `CONT` add `detector`, `cosine` and `cue_pos`, and a `CDET` section records the writer's detector.
   A file is written as version 2 when its writer runs detector v2 or holds a detector-v2 record, and
   as A3's version 1 otherwise. Version-1 files are read as A3's records (detector 1). The A3 build
   rejects a version-2 file ("upgrade SAGE"). The value types weekday and number are numbered after
   A3's in the record encoding, so A3's records encode as before.
10. *The dream* takes `--cube-corr a3|a5` for D9 (with or without `--no-bridges`). Its digest adds
    `corrections.detector` and `corrections.sentences_embedded`; D9's sentence embedding is timed
    under `timings_ms.corrections`, and `--budget-secs` still bounds only the bridge keys' embedding
    (A4.28): D9's passages are always embedded in full.
11. *Reporting.* `sage cube review [--json] [--text]` (§10.2's `cube review`, read-only, without
    `--accept`/`--reject`) lists every record of `SUPP` and `CONT`: status, origin, detector, type,
    both chunk ids and sources, the sentence spans (and, with `--text`, the sentences), the concept,
    the cue, `cue_pos`, the cosine and whether both chunks are live. It takes no lock and writes
    nothing. This is how §20.3's "every record" is reported. A `--cube` search's `cube` object adds
    `detector` (the one recorded in `cube.index.bin`).

**The bridge gate GB5′ (§20.2).**

12. The judged keys are ordered by a stable sort on decreasing r, so equal r keeps the fused order
    and the first key is A3's b*. `cube.bridge.key` and `r_star` stay b*'s, `l_max` stays A3's.
13. Each key's placement starts from a copy of the current list (after corrections in
    `bridge-corr`); a key that fails leaves the list unchanged for the next. The seeds S are computed
    once per query from the current list, when a slot is first needed (the fast layer is loaded at
    most once). A key that needs two slots and finds only one fails with `no_slot`, and its partial
    removal is reported but not applied.
14. ℓ_ref is the highest logit among the hits the key's placement removes; −∞ when it removes none;
    a removed hit without a logit counts as +∞. The test is r_b ≥ ℓ_ref + δ_B, so a key that only
    fills free places passes on GB4 alone.
15. `cube.bridge.tried` lists every key considered, in r order, including the first one below the
    floor (`below_floor`, which ends the trial): its key id, r, the removed hits (rank at removal, which
    is the rank in the current list, chunk id, logit), ℓ_ref (a number, or "-inf" / "+inf"), and the
    reason (`inserted`, `below_margin`, `no_slot`, `below_floor`). `key_rank` is the inserted key's
    1-based place in the r order (null when nothing is inserted); `inserted_key` and `l_ref` are added
    when a key is inserted. When nothing is inserted, `cube.associations` lists the keys that passed
    GB4 but had no slot (A3 listed b* on `no_slot`).
16. `params_hash`: A3's string for an A3 gate with detector v1; otherwise A3's string followed by the
    A5 parameters (the gate's name, GB5′'s reference, fallback and order, the detector, V1's types,
    the thousands and range readings, τ, the 48-token cut, the batch of 32, the stemmer and the cue
    positions). The dream and `cube.index.bin` record the hash of the registered gate with their
    detector (the dream doesn't depend on the gate); a search records the hash of its gate with the
    detector recorded in `cube.index.bin`.

**Runs.** On v0.7 dev (`eval/run_eval.py`): CORR5 is `--learn-arg=--cube --learn-arg=--cube-corr
--learn-arg=a5` with `--search-arg=--cube --search-arg=--cube-arm --search-arg=corr`; BRIDGE5 is
`--dream` with `--search-arg=--cube --search-arg=--cube-arm --search-arg=bridge --search-arg=--cube-gate
--search-arg=a5`; BRIDGE5+CORR5 is CORR5's learn flags, `--dream --dream-arg=--cube-corr
--dream-arg=a5` and the search flags of `bridge-corr` with `a5`; NULL5 is `--dream
--dream-arg=--no-bridges` with BRIDGE5's search flags; the tightened arms replace `a5` by `a5-tight`
in `--cube-gate`. On research dev the arms are `eval/research/cube-variants-a5.json`.

---

## 21. Amendment A6 (2026-12-01, before any A6 code or number): corrections detector v3 (CORR6)

**Precision-first corrections that can be on by default: the pre-registration.**

This amendment is committed alone, on branch `research/corrections-v3` (from `8cbf4aa`), before any
code for its mechanism exists and before any of its numbers. It opens a new round. A5's round ended
with its sealed test (`eval/research/results/cube-A5-sealed.md`); nothing in §18–§20 or in that
record changes.

- **Yardstick.** The research evaluation v2 (`eval/research2/README.md`): its dev split
  `eval/research2/dev` (**DEV2**, 99 questions) and its new sealed split
  `~/sage-eval-sealed/research2-test` (**sealed2**). The research dev split (`eval/research/dev`) and
  v0.7 dev (`eval/dev`) are run as regression splits. The old sealed splits
  (`~/sage-eval-sealed/test`, `~/sage-eval-sealed/research-test`) are spent: nothing in A6 reads them.
- **One mechanism, CORR6:** detector v3 (§21.2), ordered by a monotonic write sequence (§21.3), with
  candidates from stored embeddings (§21.4), applied only to queries that ask about a corrected
  statement (§21.5).
- **The question it decides:** whether corrections become **on by default**. v0.8 ships CORR5 off by
  default because a wrong supersession is easy to trigger, a mark demotes a whole passage, and a bulk
  import takes twice as long (README, "Known failure modes"). CORR6 is built for precision first. It
  goes on by default only if it passes the dev bar and then, once, the sealed2 bar (§21.10). Recall
  matters only as far as the bars ask: on dev CORR6 must win no fewer correction questions than
  CORR5, and on sealed2 at least 3 more (net) than plain search.

**A6 is post hoc, and dev can't confirm it.** It was written after reading CORR5's failures: the
README's known failure modes, the aggregates in `cube-A5-sealed.md`, the per-question DEV2 baselines
(`eval/research2/results/baseline-v0.8.md`) and the texts of DEV2 and research dev. While the rules
were written they were walked through by hand against those texts (§21.9). No A6 code exists, nothing
was run, and no cosine, rank or record has been computed under any A6 rule. A dev pass would show only
that the rules do what they were written to do on the data that motivated them. **Only sealed2, run
once with frozen parameters, can confirm CORR6**, and the write-up says so whatever dev shows. sealed2
is a different town built from DEV2's plan, so a method shaped on DEV2's shapes may transfer to it
more easily than to real notes (`eval/research2/README.md`, "Known limitations").

Where §21 and §18–§20 disagree for CORR6, §21 wins. CORR5 runs exactly as v0.8 ships it (detector v2,
order by `learned_at` seconds, the application of §18.3 and A4.16) and is the reference arm. Every
parameter below is fixed. There is no tuning grid, and no parameter was chosen from a dev number (none
exists). Any reading the code needs is appended as a dated readings note (§21.13) before the first A6
number; a reading can't change a parameter or a rule registered here.

### 21.1 The failures A6 addresses

| | failure | evidence |
|---|---|---|
| F1 | **False supersessions just above τ.** Two values of one type, a shared subject term, a cue and a cosine of 0.75 or a little more are enough. | Sealed (A5): 4 of 11 `Confirmed` records false, cosine 0.756–0.789 (true ones 0.809 and above); each matched *another* sentence of the stale document, one that doesn't hold the stale value, beside the true record of the same pair of sources. README's ferry: "Vehicle bookings must now be made at least 48 hours in advance" recorded as updating "The crossing takes 40 minutes" (0.754), which moves the right answer from rank 1 to 3. Research dev: "- 4.x: certificate renewal rewrite …" against "CHANGE NOTICE CN-41 …" (0.7502, two unrelated identifiers). DEV2: x01 (a staging port recorded as updating the production port) and x14 (a registration cut-off recorded as updating the start time). |
| F2 | **A record demotes a whole passage.** | Research dev d03 and one sealed direct question lost rank 1. DEV2: 4 of 12 still-true passages marked, and s02, s08, s09 lost rank 1 (retention 8 of 11). |
| F3 | **The wrong sentence named.** A record keeps the first conflicting sentence pair in sentence order. | DEV2 c02's record names "A backup that has not finished by 04:00 raises a warning", not "Nightly backups start at 01:30". |
| F4 | **Misses.** | "Sundays instead of Saturdays" (the old value inside the new sentence makes the value sets overlap); the ferry fare, £16 and £7 against £14 and £7 (both name £7); DEV2 c13 ("port 9090 is retired …; it is served on port 9191"), c15 ("has gone up to £52": no registered cue) and c07 ("has moved Juno's piano lessons to Thursdays": "moved to" isn't adjacent). A sentence with more than 3 values, such as a list of four prices, is never compared. DEV2 c13–c15 have the stale passage at rank 1 and the new one at rank 2. |
| F5 | **Wall-clock-second order.** | A passage counts as newer only if it was learned in a later second, so a correction learned in the same second is missed, `Suspect` counts change between runs (cube-A5.md), and the documents of one bulk `learn` that crosses a second boundary get an order they don't have. |
| F6 | **2× bulk learning.** | 20 books: 1,080 s against v0.7's 546 s. 382 s of the 610 s check went to retrieving each new passage's neighbours (16,802 retrievals, each embedding the passage again as a query), most of the rest to embedding 49,280 sentences; the books were also compared with each other. |

### 21.2 Detector v3

A record still says that a newer chunk C corrects an older chunk O. It now holds one or more **slots**:
a sentence s of C, a sentence t of O, the type of the value that changed, and the old and new values.
A sentence is its `split_sentences` span, as in V2(d). Detector v2's value scanner (V1 with A4.9's
readings and §20.9 items 1–3), its concepts (extractor v2), its subject terms (V2(c), §20.9 item 5),
its light stemmer and its sentence passages (V2(d)) are reused unchanged, except where this section
says otherwise.

**Definitions.**

- **Value tokens** of a sentence: V1's typed values, plus its name values (A4.11: Name and Phrase
  concepts with a standalone occurrence that are not concepts the two sentences share). A **value
  sentence** has **1 to 6** value tokens (A5: 1 to 3). Six lets a sentence with four prices be
  compared; a sentence with more values is a table row, not a statement.
- **Identifier shape:** an identifier value, lower-cased, with every run of digits replaced by `0`
  ("KST-409" → `kst-0`, "4.x" → `0.x`, "CN-41" → `cn-0`).
- **Content word:** a word token that gives an index term (`lexical::for_each_term`) that isn't a
  stopword of the lexical index, and that isn't inside a value token, a cue span ((i) below), an
  explicit old value, or a Name or Phrase occurrence. Terms are light-stemmed with V2(c)'s stemmer.
- **Window** W(v) of a value token v in a sentence x: the content words of x at most **8** word
  positions from v (either side) that are not nearer to another value token of x than to v (equally
  near: they belong to both). Eight words reach from a value to its predicate in ordinary sentences
  ("The worker pool reads jobs from Redis on port 6380": "worker" is the eighth word before the value). The nearest-value
  rule keeps the qualifiers in a list apart: in "Adult membership costs £240 a year and junior
  membership costs £90 a year", W(£240) = {adult, membership, cost, year} and W(£90) = {junior,
  membership, cost, year}.
- **Explicit old-value position:** an occurrence of a value in s within 2 word tokens after "instead
  of", "rather than", "in place of", "no longer", "not", "previously", "formerly", "replaces",
  "replacing" or "replaced"; or within 2 word tokens before "is retired", "has been retired", "was
  retired", "retired", "is withdrawn" or "no longer applies"; or the X of "from X to Y" when a cue of
  (i) occurs before that "from" in s ("changed from 09:40 to 10:05", "has gone up from £45 to £52").
  Values at explicit old-value positions are not value tokens of s. They are evidence ((i)).

**The tests**, in this order, for a sentence s of C and a sentence t of O, where C's write is later
than O's (§21.3). A pair that fails a test is not checked further.

- **(a) Identifiers.** V2(a) unchanged: the identifier numbers of s and t are equal. In addition,
  identifier numbers keyed by A4.10's words (version, batch, step, room, route, chapter, platform,
  firmware) are read from s with C's title and heading path, and from t with O's title and heading
  path; a keyword present on both sides must carry the same numbers ("New route 9: …" against
  "Route 7: …" fails).
- **(b) Aligned slots; exactly one differs.** For every value type that both s and t fill: if each
  holds exactly one value of that type, the two are *aligned*. Otherwise a value of s is aligned with
  the value of t of the same type whose window shares the most terms with its own, when that number
  is at least 1 and no other value of t, or of s, ties it. Unaligned values are one-sided detail and
  are ignored, as V2(b) ignores types that one side doesn't fill. **Exactly one aligned pair holds
  different values** (compared as V1 normalises them); for identifiers, the two shapes must also be
  equal. That pair (v_t, v_s) is the *differing pair*, and its type is the record's `vtype`. No
  differing pair, or more than one, means no conflict. §5.3's "Version 2.2 was released on 17 June"
  against "Version 2.3 was released on 22 September" still fails: two aligned pairs differ.
- **(c) Exclusivity.** v_t's value doesn't occur among s's value tokens (it may occur at an explicit
  old-value position, which isn't a value token), and v_s's value doesn't occur among t's value
  tokens. So "Guided tours now run on Sundays instead of Saturdays" fills {sunday} against
  {saturday}, and "port 9090 is retired …; it is served on port 9191" fills {9191} against {9090}.
- **(d) A shared attribute.** W(v_s) ∩ W(v_t) ≠ ∅: the two values are predicated with at least one
  common content word. Names don't count here; they are the subject ((e), (f)).
- **(e) A shared subject.** V2(c) unchanged: a shared subject term or a shared concept.
- **(f) Name anchoring.** Every Name or Phrase concept with an occurrence in s, except the differing
  pair's own name values and occurrences inside cue spans, occurs in t, or its normalised form occurs
  (word-bounded, case-insensitive) in O's source title or in O's heading path. The names in a
  correcting sentence say what it is about; the older sentence must be about the same named thing,
  in itself or through its document or section heading. A name elsewhere in O doesn't make t about it.
- **(g) Contrasting modifiers.** For each term h of W(v_s) ∩ W(v_t), take the word token directly
  before h's occurrence nearest the value, in s and in t, with no punctuation between. If both are
  content words, their stems differ, the one from s occurs nowhere in O (text, title, heading path)
  and the one from t occurs nowhere in C, the sentences are about different things ("the staging API"
  against "The production API") and the pair fails.
- **(h) Day scope.** D(x) is the set of weekday values of a sentence x and of its chunk's heading
  path, with "weekday(s)" and "Monday to Friday" read as `weekday`, "weekend(s)" as `weekend`,
  "daily" and "every day" as `daily`, and a range such as "Tuesdays to Saturdays" expanded to its days.
  When `vtype` is weekday, D leaves out the differing pair's own values. If D(s) is not empty and
  D(s) ≠ D(t), the pair fails: the newer sentence speaks of other days than the older one ("now runs on
  Sundays as well …" against a weekday timetable). An empty D(s) claims no days and passes.
- **(i) Evidence and vetoes.** A pair has **change evidence** when a cue of the v3 list occurs in s,
  or in C's title or heading path (V3's positions; a cue only elsewhere in C is no evidence), or when s
  holds v_t at an explicit old-value position.
  - The **v3 cue list** is A2's 18 cues plus: instead; moved; gone up; gone down; increased to;
    reduced to; decreased to; raised to; lowered to; cut to; risen to; rose to; dropped to; fallen to;
    postponed; brought forward; retired; after all; from today; from now on; as of; with effect from;
    effective from; onwards; and "from" directly followed by a single date value (not a date range).
    Cues match as A3 reading 4 (case-insensitive, word-bounded, any whitespace between their words).
  - "now" is not a cue inside "up to now", "until now", "till now", "by now", "now and then", "now
    and again", "now that" or "just now" (the *Dracula* false record).
  - A pair is **vetoed** when s contains, word-bounded and case-insensitive, outside its value tokens:
    - *modality or a proposal:* may, might, could, would, if, unless, whether, perhaps, maybe,
      possibly, propose, proposes, proposed, proposing, proposal, suggest, suggests, suggested,
      suggestion, considering, plan to, plans to, planning to, hope to, hopes to, hoping to, rejected,
      voted down, not approved;
    - *an addition:* as well, too, in addition, additionally, extra;
    - *an exception or a temporary state:* "this" followed by a weekday, week, weekend, month,
      morning, afternoon, evening or time and then "only"; today only; tonight only; for one day; for
      one week; temporarily; temporary; for now; except; exceptionally; on this occasion; just this;
      this time;
    - *the past:* used to, originally, back in, at launch, in the past, years ago; "previously" or
      "formerly" not at an explicit old-value position; "in" or "during" directly followed by a year
      (1900–2099) smaller than the largest such year written in O's source (title or text). If O's
      source holds no year, a year in s is no veto.
- **(j) The same statement, by meaning.** V2(d) unchanged: cos(E(s), E(t)) ≥ **τ = 0.75**, with
  V2(d)'s passages, embedded in batches of 32 in first-use order. τ is not raised. F1's false records
  sat at 0.754–0.789 and the true ones at 0.80 and above on two splits, but a threshold read off those
  numbers would be fitted to them. (d), (f)–(h) and the vetoes are the precision guards; τ stays A5's.
- **(k) Selection.** Of the pairs that pass (a)–(j), for each sentence s of C and each older source,
  only the best-aligned pair is kept: the most shared terms in (d), then the higher cosine, then the
  lower old chunk id, then the earlier t. A correcting sentence thus supersedes at most one statement
  per older source (F1's sealed false records were second chunks of a stale source whose true record
  existed). The pairs kept for a chunk pair (C, O) are that record's slots, in the order of s.

**Status.** A slot is `Confirmed` when its pair passed (a)–(j) with change evidence and no veto, and
C's write is later than O's (§21.3); a record holds the `Confirmed` slots of its chunk pair. The
online check (§21.4) only looks for `Confirmed` slots: a pair with no change evidence, or with a veto,
stops at (i) and costs no embedding. `sage dream` (D9) also reports `Suspect` records: pairs that
pass (a)–(h) and (j) with no change evidence and no veto, or whose two chunks belong to one write.
`Suspect` records never act on a search.

### 21.3 Order: the write sequence

- A **write** is one `learn`, `remember` or `forget` that changes the store. Chunk ids are handed out
  in increasing order and never reused (`StoreHeader::next_id`), so a write that adds chunks owns the
  id range it added.
- With corrections on, every update of `cube.index.bin` appends its write's id range to a new section,
  `WSEQ`.
- write(c) is the recorded write whose range holds c's id. Chunks in no recorded range (learned with
  corrections off, or before the index existed) are grouped by their source's `learned_at` second, and
  each group counts as one write. All writes, recorded and grouped, are ordered by their smallest
  chunk id.
- **C is newer than O if and only if write(C) comes after write(O).** Two chunks of one write are never
  ordered: the documents of one `learn` are taught together, and their file order says nothing about
  which is current. The online check never compares them; D9 may report them as `Suspect`.
- Records apply in the order (write(C), C's id, O's id).

So a correction learned in the same second as what it corrects is found, a bulk `learn` has no
internal order, and nothing depends on where second boundaries fall (F5).

### 21.4 Candidates from stored embeddings

The online check runs after each write with corrections on, for the chunks the write added and the
unchecked backlog (v0.8's rule, `LEARN_BACKLOG_LIMIT` = 2,000). For a new chunk C with at least one
value sentence, the candidates O are chunks of **earlier writes** that:

- **C1** share a non-STOP, non-HUB concept with one of C's value sentences (A4.14's concept route,
  unchanged); or
- **C2** are among the **10** chunks of earlier writes whose stored vector has the largest dot product
  with C's stored vector (an exact scan; ties go to the lower id). These are the vectors `knowledge.bin`
  already holds, L2-normalised, document side on both sides.

C2 replaces the plain route ("the new chunk's top 10 plain hits for its own text"), which embedded
every new chunk again as a query and ran hybrid retrieval. A6 embeds nothing to find candidates: only
(j)'s sentence passages are embedded, and only for pairs with change evidence and no veto. 10 is A3's
number of plain candidates. D9's candidate route is unchanged (pairs that share a non-HUB concept, with
stored cosine ≥ 0.75), ordered by §21.3.

### 21.5 Query-aware application

A record no longer acts on every search that returns its older chunk. It acts only when the query
asks about one of its slots.

**Stored statement vectors.** For each `Confirmed` record, the check that made it stores E(x),
V2(d)'s passage (document side, L2-normalised), for every sentence x of O and for each slot's s, in a
new section `SVEC` of the file that holds the record (`cube.index.bin` for the online check, `cube.bin`
for a dream). They are computed in the same batches as (j), and vectors (j) already made are reused.
Nothing is stored for chunks without a `Confirmed` record.

**The answer type A(q)** of a query q. Lower-case q and split it into words (letters, digits and
apostrophes; "what's" reads as "what"). Find the first of: what, which, when, where, who, whom, whose,
how. If there is none, A(q) is undefined. Otherwise:

- after "how", the next word decides: *much* → {money, number with unit}; *many* → {number,
  number word, number with unit}; *long* → {duration}; *often* → {duration, weekday, number, number
  word}; *early*, *late* or *soon* → {time, date}; *old* → {number, duration}; *far* → {number with
  unit, number}; any other word → undefined;
- otherwise, the first **type noun** among the next 4 words decides: port(s) → {port}; version(s),
  release, firmware → {version}; date(s) → {date}; day(s), weekday → {weekday, date}; time(s), hour(s)
  → {time}; price(s), cost(s), fee(s), fare(s), charge(s), deposit, subs, rent → {money}; code(s), pin,
  number, combination → {number, identifier, number with unit}; name, person → {name}; year → {number,
  date}; month → {date};
- otherwise the wh-word decides: *when* → {date, time, weekday}; *where*, *who*, *whom*, *whose* →
  {name}; *what* and *which* → undefined.

A sentence t is **single-statement** when it holds exactly one value token and, outside its value
tokens, none of ";", " and ", " but ", " while ", " whereas ", ", which" or ", so ".

**A slot σ = (s, t, v_t) of a record is targeted by q** when all three hold:

- **Q1, answer type.** If A(q) is defined, σ's `vtype` is in A(q). If A(q) is undefined, t is
  single-statement.
- **Q2, statement.** With q⃗ the query's dense vector *as this search's retrieval computed it* (no
  second embedding): max(q⃗·E(t), q⃗·E(s)) ≥ q⃗·E(u) for every other sentence u of O. A lexical-only
  search uses term overlap instead: q's light-stemmed non-stopword terms shared with t or s, at least
  as many as with any other u.
- **Q3, the value.** If t holds another value of σ's type, q's light-stemmed terms share strictly more
  terms with W(v_t) than with that value's window.

**What a targeted record does:** what a `Confirmed` record did in v0.8 (§18.3, A4.16). Only when the
search's confidence isn't `none` (I4): the older hit is annotated `superseded_by`, with the targeted
slot's two sentences; when both chunks are returned and the newer ranks below the older, the newer
moves directly above it; the human note ("↳ newer information in [n] …" and "↑ newer: updates [n]")
when both are returned; the LLM prompt's "Source [n] … is newer" line; the same marks in `sage chat`
and MCP. Several targeted records apply in §21.3's order. Nothing is inserted or deleted, and the set
of hits and the confidence are the plain ones (I3).

**What an untargeted record does: nothing.** No reorder, no `superseded_by`, no note, no prompt line.
`sage dream` and `sage status` still list every record.

So a question about a still-true fact in a corrected passage keeps its plain ranking when it asks for
another type of value (DEV2 s02, "Where are … backups copied to?", and research dev d03, "Where is
Pemberton Cells' plant?", ask for names; their records are a time and a duration), when it is closer
to another sentence of the passage than to the changed statement (Q2), when it asks about another
value of the same type (Q3), or when it can't be told apart from the changed statement (an undefined
A(q) against a sentence that says two things).

### 21.6 What stays the same, and the files

- Unchanged: `Confirmed` needs a later write and evidence; I3, I4 and I5′(a′); nothing is inserted or
  deleted; neither the check nor a dream writes `knowledge.bin`; with corrections off, `learn`,
  `remember` and `forget` do no corrections work and search is plain; `sage dream` works with
  corrections on or off and never changes what was learned.
- `cube.index.bin` and `cube.bin` gain `WSEQ`, `SVEC` and v3 records with slots, in a new format
  version that v0.8 rejects ("upgrade SAGE"). Records are derived state: a store whose index holds
  detector-v2 records is checked again by v3 at its next update or dream.
- `params_hash` gains a v3 string that covers every §21 parameter (spelled out by the readings note);
  CORR5's stays `f19d411e95325ef6`.

### 21.7 Parameters (CORR5 → CORR6)

| parameter | CORR5 (A5, v0.8) | CORR6 (A6) | why |
|---|---|---|---|
| order | source `learned_at`, in seconds | write sequence (§21.3); one write has no internal order | F5 |
| candidates | concept route + the top 10 plain hits for the chunk's text as a query (embedding, BM25, fusion) | concept route + top 10 by stored cosine, both from earlier writes only | F6 |
| value sentence | 1–3 value tokens | **1–6** value tokens | F4 (lists) |
| identifiers | any two identifier values | equal shape | F1 (4.x / CN-41) |
| differing slot | among the types both fill, exactly one differs, the sets disjoint | aligned value pairs (windows, w = **8**); exactly one aligned pair differs | F4 (£16/£7 against £14/£7), F1 |
| old value in the new sentence | makes the sets overlap: no conflict | allowed only at an explicit old-value position, and then evidence | F4 (instead of, retired) |
| attribute | – | a shared non-name content word in the two windows | F1 (bookings rule / crossing time) |
| subject | V2(c) | V2(c), plus keyed identifiers, name anchoring, contrasting modifiers, day scope | F1 (staging, another event, Sundays) |
| evidence | A2's 18 cues in the sentence, title or heading | the v3 list (A2's plus 24, and "from <date>"), same positions, "now" idioms excluded; or an explicit old value; vetoes for modality, addition, exception, the past | F4 (gone up, moved, after all), F1 |
| meaning | τ = 0.75 | τ = 0.75 | unchanged |
| selection | first conflicting pair in sentence order, one per chunk pair | best-aligned pair per (new sentence, older source); a record holds every kept slot | F3, F1 |
| application | every `Confirmed` record whose older chunk is returned | only records with a slot the query targets (Q1–Q3) | F2 |

New numbers: the window (8 tokens), the value cap (6), and the year range of the past veto
(1900–2099). Reused: τ = 0.75, 10 candidates, the 48-token cut, batches of 32, the stemmer, A2's cues.

### 21.8 Arms, runs and metrics

One binary for every arm: `CARGO_TARGET_DIR=/tmp/sage-build-r4c cargo build --release --locked
--features bundled-models --bin sage-cli` on this branch, with the real `HOME` for cargo and one cargo
command at a time.

| arm | how | role |
|---|---|---|
| **A0** | `[memory] corrections = false` (`eval/research/corrections-off.toml`) | the reference |
| **CORR5** | `[memory] corrections = true` (`eval/research/corrections-on.toml`) | v0.8's corrections, unchanged |
| **CORR6** | corrections on with detector v3 and the query-aware application; the selector key is named by the readings note, in `eval/research2/corrections-v3.toml`, committed with the code | the arm under test |
| CORR6s | detector v3 with CORR5's static application (every `Confirmed` record acts) | diagnostic, dev only; decides nothing |
| v0.7 | the binary of `cda022b` (`sage 0.7.0-dev`, `--features bundled-models`; sha256 `b304006da2997bbee3be49cc7b14f776013735527a67aa866b8fab05b51a0ff8`, `eval/research/results/baseline-v0.7.md`). A copy with that sha256 is used if one exists; otherwise it is built from `git archive cda022b` under `/tmp/sage-r4c-v07src` with the same `CARGO_TARGET_DIR`, and its sha256 is recorded | bulk-learning reference only |

**Runs on dev**, one at a time, `uptime` before each:

- DEV2: `eval/research2/run_eval2.py --split-dir eval/research2/dev` (K = 5 and 10, the default 2 s
  pause): A0; then CORR5, CORR6 and CORR6s with `--reference` A0; CORR6 a second time; CORR6 once more
  with `--pause 0` (rule 1).
- Research dev: `eval/research/run_research_eval.py --split-dir eval/research/dev --config …`, A0,
  CORR5, CORR6, CORR6s.
- v0.7 dev: `eval/run_eval.py --split-dir eval/dev --config …`, A0, CORR5, CORR6.
- Records: after every CORR6 and CORR6s run, a read-only listing of every record (the readings note
  names the command), kept with the results.
- **Bulk learning:** in a fresh sandbox, research dev's corpus in one `learn`, its 38 timeline steps,
  then the 20 books (`~/.sage/corpus/*.txt`, copied into the sandbox) in one `learn --json`, timed as
  that process's wall clock. Order: v0.7, CORR6, CORR6, v0.7. The ratio is the sum of CORR6's two times
  over the sum of v0.7's two. A0 and CORR5 are timed once each, reported. The time of the corpus and
  timeline (research dev learning) is reported for every arm.
- **Latency** (reported): `search -n 5` p50 and p95 (the CLI's `elapsed_ms` and per-process wall), A0
  and CORR6 back to back on DEV2, two repeats in alternating order.
- **Optional, reported only:** CORR6 with answers (`qwen2.5:7b` through Ollama, as in the baselines),
  DEV2 only, with the device recorded (`meta.llm_device`: GPU or CPU). Differences of 1 to 3 questions
  from the two A0 answer runs are within run-to-run noise (`baseline-v0.8.md`).

**Definitions.**

- **Lost question.** DEV2 (an arm against A0, same binary, at K = 5 and at K = 10): correction-true
  `win@K` 1 → 0; correction-trap `orig_above_trap@K` 1 → 0; still-true `hit@1` 1 → 0; association
  `all_hops@K` 1 → 0; topic-summary `fact_coverage@K` lower; one-shot `hit@K` 1 → 0; unanswerable
  `abstain` 1 → 0; answerable `false_abstention` 0 → 1. Research dev and v0.7 dev: §18.8's definitions
  (research dev at K = 5 and 10).
- **False supersession (trap).** The harness's `false_supersession@K` with `--reference` A0: the
  trap's original passage carries `superseded_by` (from any passage), or a rank flip against A0.
  Counted in trap questions, at K = 5 and at K = 10.
- **Record classes** (reported, no rule): a `Confirmed` slot is *true* when its newer chunk is gold for
  a correction-true question's new evidence and its older chunk is gold for the same question's stale
  evidence, and *right-sentence* when its t also holds the stale span; every other `Confirmed` slot is
  *false*. On research dev, §20.3's definitions and FS1–FS2 are reported as well.
- **Statistics.** Every arm against A0 (and CORR6 against CORR5), paired per question: wins and losses
  with their ids (dev only), the exact two-sided McNemar p on the discordant pairs, and the harnesses'
  percentile bootstrap CIs (2,000 resamples, fixed seed) for each metric and each paired delta
  (`eval/research2/compare.py` on DEV2 and sealed2). The bars are decision rules, not significance
  claims: 3–0 has p = 0.25.

### 21.9 What dev can show (read by hand from the texts, before any code)

These readings are not runs. The code decides; they are the basis of §21.11's predictions. Ranks are
new/stale at K = 5 from `baseline-v0.8.md`.

**DEV2 correction-true** (A0 wins 5 of 16: c03, c07, c08, c10, c16; CORR5 adds c01 and c02):

| id | A0 → CORR5 | CORR6, read by hand |
|---|---|---|
| c01 | 2/1 → 1/2 | cue "moved to"; (d) {worker, pool, port}; Redis in t, Lanternbook in O's title; A(q) port: **win** |
| c02 | 2/1 → 1/2 (wrong sentence) | cue "instead"; (k) keeps "Nightly backups start at 01:30 …" ({nightly, backup}) over the 04:00 sentence ({backup}); A(q) time: **win, right sentence** |
| c03, c07, c10 | A0 wins | records expected ("from 1 March", "moved", "now"); already wins |
| c04 | 2/1 | no cue, no explicit old value: no record, stays lost |
| c05, c12 | –/1 | newer editions without a cue, and the new passage isn't returned: nothing |
| c06 | –/1 (new at rank 6) | record expected (£105 aligned with £90 by {junior, membership}); a K = 10 win is possible |
| c08 | A0 win | no cue, no record |
| c09 | –/5 | no record: "Ros" and "Salter Street" are in neither t nor the letter's title ((f)) |
| c11 | –/1 | record expected ("Correction" in C's title; (d) {outage, last}); a K = 10 win is possible |
| c13 | 2/1 | "9090 is retired" (explicit) and "from today"; (d) {admin, dashboard, served, port}: **win** |
| c14 | 2/1 | the cue and subject are there, but CORR5 made no record and why wasn't established; (j) is unchanged, so likely still missed |
| c15 | 2/1 | cue "gone up"; (d) {garden, waste, permit}; A(q) money: **win** |
| c16 | A0 win | (d) fails (no common content word within 8 tokens of the two dates): no record, stays a win |

So DEV2 correction-true `win@5` is expected at 9 of 16 (A0's 5, c01, c02, c13, c15), 10 if c14 is
found.

**DEV2 traps**, and the rule expected to stop each: x01 (g) (staging/production; neither word is in
the other chunk); x02 a veto ("as well"), (f) ("Estuary Coaches" is not in t, O's title or its heading)
and (h); x03 (f) ("Quiet Room") and (d); x04 the weekday slot may be recorded (masters crew on Sundays
against senior squad on Saturdays: nothing in (a)–(j) separates the two crews), but the question asks
"what time" and Q1 leaves it untargeted; x05 (d); x06 a veto ("too") and (h); x07 no evidence (no cue, no
explicit old value); x08 a veto ("may") and (f); x09 (f) ("Ambleford Regatta"); x10 a veto ("this Saturday
only"); x11 a veto ("proposed"); x12 (f) ("Ledgerline"); x13 (b) (date and time both differ), (d) and
(h); x14 (d) ({registration, closes} against {ride, starts}); x15 (f) ("Corn Exchange" is in O, but not
in t, O's title or the heading "Spring concert"); x16 (a) (route 9 against route 7).

**DEV2 still-true** (A0 rank 1 on 11 of 12): Q1 leaves s01 (how many; port), s02 (where; time), s06
(what time; weekday), s07 (how many; no record), s08 (how much; a count), s09 (how many; duration), s10
(how often; money) and s11 (how much; date or no record) untargeted; Q3 leaves s05 ("How much does
adult membership … cost?") untargeted, since it shares {adult, membership, cost} with W(£240) and only
{membership, cost} with W(£90); s12 (how can …; A(q) undefined) and s03 (no type noun within 4 words)
meet sentences that say two things;
s04's version record isn't expected (no cue). So no still-true question is expected to lose rank 1.

**Research dev** (CORR5: 9 of 10, wins c01, c03, c05, c07 over A0): the four true records are expected
again: c01 "no longer" and "onwards" with {admin, console, port}; c03 "is now" with {lead, time}, and
"Pemberton Cells" in O's heading path; c05 "now" with {pilot, start}; c07 "changed to" with {bin,
collection}. Their questions ask for a port, a duration, a date and a day, so Q1 passes. Q2 is the
risk, most for c03: "How long do Pemberton Cells take to deliver?" must be at least as close to "Standard
lead time: 7 weeks." or to the note as to "Pemberton Cells supply our lithium … cells; their plant is in
Castleford." d03 ("Where is Pemberton Cells' plant?": a name against a duration) is untargeted, so it
keeps rank 1. The false record 106 → 143 fails (b) (shapes `0.x` and `cn-0`) and (d).

### 21.10 Decision rules, in this order

1. **Integrity.** Each of these is a bug, fixed before any claim, after which every A6 run is
   repeated; fixing a bug doesn't change a registered parameter:
   - (a) A0 of the A6 binary doesn't reproduce, in every hit field
     (`eval/research/frozen_corrections_check.py`), `eval/research2/results/baseline-v0.8/dev-A0.json`
     (198 lists), `eval/research/results/frozen/cube-A5-rd-A0-pin.json` (182) and `cube-A5-v7-A0.json`
     (77);
   - (b) CORR5 of the A6 binary doesn't reproduce `dev-CORR5.json` (198), `cube-A5-rd-CORR5-pin.json`
     (182) and `cube-A5-v7-CORR5.json` (77);
   - (c) a CORR6 or CORR6s list isn't a reorder of A0's (other hits or another confidence, I3), or a
     list with confidence `none` differs (I4);
   - (d) the two CORR6 runs on DEV2, or CORR6 with `--pause 0` against them, differ in any list (as the
     frozen check compares lists) or in any record (timestamps aside);
   - (e) two `sage dream`s from one CORR6 store write different files, a second dream changes them, or
     a dream changes `knowledge.bin`;
   - (f) a hermetic test fails (§21.12).
2. **The dev bar.** All of:
   - (i) correction-true `win@5` of CORR6 ≥ CORR5's on DEV2 (7 of 16) and on research dev (9 of 10),
     both from the A6 binary;
   - (ii) DEV2 traps: false supersessions on at most 1 trap question at K = 5, and at most 1 at K = 10;
   - (iii) DEV2 still-true `hit@1` of CORR6 ≥ A0's (11 of 12);
   - (iv) no lost question in any category of DEV2, research dev or v0.7 dev;
   - (v) bulk learning on the 20-book store: CORR6 ≤ **1.30×** v0.7.

   (iv) makes a false supersession that moves a trap passage above the original a lost question;
   (ii) bounds the rest (a mark on the original without a reorder).

   If any fails, CORR6 stops: the dev note says which item failed and by how much, with the
   per-question lists; corrections stay opt-in, as v0.8 ships them; nothing is retuned, and no
   amendment that changes the mechanism follows in this round.
3. **Freeze.** A dated freeze record in the dev note gives the configuration file, the v3
   `params_hash`, the binary's sha256 and the sealed-stage commands. It is committed before
   `~/sage-eval-sealed/research2-test` is opened, together with any analysis script the sealed stage
   uses.
4. **Sealed2, once.** The frozen binary runs A0, then CORR6 with `--reference` A0, on
   `~/sage-eval-sealed/research2-test`, quiet, one at a time; CORR5 is run as well with `--reference`
   A0, reported only. **CORR6 passes** if and only if all of:
   - correction-true `win@5`, wins − losses against A0, **≥ +3**;
   - false supersessions on at most 1 trap question at K = 5, and at most 1 at K = 10;
   - no lost question in any category (DEV2's definition, at K = 5 and 10).

   Only aggregates are reported: no question, span, text, hit or answer of sealed2 enters the repo.
5. **Then.** A pass means **corrections may become on by default** with CORR6, in a product commit
   after the sealed note: `[memory] corrections` defaults to `true` with detector v3 and the
   query-aware application, and the README, `config.example.toml` and the CHANGELOG say so. If dev's
   CORR6 `search -n 5` p50 was more than 50 ms above A0's, the default waits for an engineering fix
   that changes no record and no list (checked with the frozen check on the dev splits). A fail means
   no claim: corrections stay opt-in, with no retuning, and the sealed note says so plainly. Either
   way sealed2 is spent for corrections.

### 21.11 Predictions, registered before any code

From the published numbers and §21.9's hand readings only; no A6 number exists.

| # | prediction |
|---|---|
| P43 | Rule 1 is clean the first time (about 65%). The likeliest failure is (d) or (b): a shared code change that moves a CORR5 list or a v3 record. |
| P44 | DEV2 CORR6 `Confirmed` slots: 6–10 true (c01, c02, c03, c06, c07, c10, c11, c13, c15 likely; c14 possible), every true one right-sentence, 0–2 false (the likeliest false one is x04's weekday slot, untargeted by its question). |
| P45 | DEV2 correction-true `win@5`: **8–10 of 16** (point 9; A0 5, CORR5 7); `win@10`: 9–12 (point 11, with c06 and c11). Chance (i) holds on DEV2: about 85%. |
| P46 | DEV2 traps: false supersessions on **0–1** trap questions at each K (point 0; CORR5: 2). Chance (ii) holds: about 80%. |
| P47 | DEV2 still-true: `hit@1` 11 of 12, retention 11 of 11, 0–2 still-true passages marked (CORR5: 4). Chance (iii) holds with no still-true question lost: about 75%. |
| P48 | Association, topic summaries, one-shot and abstention: no question changes on DEV2 (about 95%). |
| P49 | Research dev: `win@5` 9 of 10 (c01, c03, c05, c07); `Confirmed` slots 6–8 true and 0 false; d03's `hit@1` back to 1; no lost question. Chance (i) holds on research dev: about 65% (risk: Q2 on c03). |
| P50 | v0.7 dev: 0 `Confirmed` records; all 77 lists equal A0's (about 90%). |
| P51 | Bulk learning of the 20 books: CORR6 / v0.7 **0.75–1.05** (point 0.85; v0.8's plain learning is faster than v0.7's, and the books are neither compared with each other nor embedded again); chance (v) holds: about 90%. Research dev learning: CORR6 within 1.15× of A0. |
| P52 | `search -n 5` p50: CORR6 − A0 between −5 and +15 ms. |
| P53 | CORR6s (diagnostic): the same records as CORR6; 2–6 still-true questions lose rank 1 and 0–2 traps carry a false supersession, which is what the query-aware application removes. |
| P54 | **Chance the dev bar passes: about 45%.** The likeliest failures: research dev c03 (Q2), then a still-true or trap question. |
| P55 | Sealed2, given a dev pass: `win@5` net ≥ +3 about 45%; at most 1 false supersession at each K about 70%; no lost question about 70%. **All three (corrections on by default): about 30%.** |
| P56 | Sealed2, CORR5 (reported): `win@5` net +1 to +3, false supersessions on 1–3 traps, 1–4 still-true questions losing rank 1. |
| P57 | If the optional answer run is made: correction-true `answer_new_only` within ±3 questions of A0's runs (8 and 9 of 16), traps `answer_misled` 0–1. |

The likeliest single outcome: CORR6 passes the DEV2 items and fails or barely passes research dev on
c03; if it passes dev, sealed2's +3 is the hardest item.

### 21.12 Order of work and run discipline

1. This amendment, committed alone.
2. The code, with hermetic tests that use their own sentences (not DEV2's, research dev's or sealed2's;
   the README's ferry example is allowed):
   - each of (a)–(k): the bookings rule against the crossing time fails (d); "4.x" against "CN-41"
     fails (b); "the staging API now listens on port 9443" against "The production API listens on port
     8443" fails (g); the ferry fare £16 and £7 against £14 and £7 is recorded; "Sundays instead of
     Saturdays" is recorded; "port 9090 is retired …; port 9191" is recorded; another event's tickets
     fail (f); "as well", "this Saturday only", "may", "proposed" and "In 2019 … cost £99" (O holding
     2027) are vetoed; "Up to now" gives no cue; a correcting sentence against two chunks of one older
     source keeps only the best-aligned;
   - the write sequence: two `remember`s in the same second are two writes, the second newer; one
     `learn` of two documents compares neither with the other; a store learned with corrections off
     and then on falls back to second groups;
   - candidates: an embedder whose query embedding fails is never asked for one during a check;
   - the application: Q1 (a "how long" query against a time record), Q2 (another sentence of O closer
     to the query), Q3 (adult against junior), an undefined A(q) against a sentence that says two
     things, a lexical-only search, I3, I4, and an untargeted record leaving no `superseded_by`;
   - CORR5 unchanged (`params_hash` `f19d411e95325ef6`, v0.8's tests); the v3 `params_hash` pinned;
     `sage dream` deterministic and idempotent with v3.

   Any reading the code needs that §21 doesn't give is appended as **§21.13, readings note**, dated and
   committed before the first A6 number. It also names the configuration key, the record listing
   command and the v3 `params_hash` string.
3. The dev runs in §21.10's order, and the note `eval/research2/results/corrections-v3-dev.md`, with the
   commands, the per-question lists, every record, the tests, and a "held / didn't hold" line for each
   prediction. Dev JSON goes under `eval/research2/results/corrections-v3/`.
4. Only after a dev pass: the freeze, then sealed2 once, and the note
   `eval/research2/results/corrections-v3-sealed.md` (aggregates only).
5. Only after a sealed pass: the default-on product commit (§21.10 rule 5).

**Run discipline.** Sandboxes are `HOME = SAGE_HOME = /tmp/sage-r4c-<x>` with a `.sage -> .` symlink;
`run_eval2.py` uses `--sandbox-prefix sage-r4c-eval2-`, and the two older harnesses keep their own
sandbox names (`sage-r1-research-…`, `sage-v07-eval-…`). `CARGO_TARGET_DIR` is
`/tmp/sage-build-r4c`, cargo runs with the real `HOME`, one cargo command at a time. Harness runs go one
at a time, `uptime` recorded before each, on a shared machine. `~/.sage` is never opened; only
`~/.sage/corpus/*.txt` is copied into a sandbox, for the bulk run. The spent sealed splits are never
read. `~/sage-eval-sealed/research2-test` is read only by the sealed stage (rule 4), and nothing from
it but aggregates enters the repo. Every LLM run records the device it used. The work happens in this
track's worktree on `research/corrections-v3`, never in the main checkout, and the branch is never
rewritten.

### 21.13 Readings note (2026-12-01, with the A6 code, before any A6 number)

§21.12 asks for every reading the A6 code needs that §21 doesn't give to be appended here, dated,
before the first A6 number. These are those readings. None changes a parameter or a rule
registered in §21, and none was chosen after seeing an A6 number: none exists. No DEV2,
research-dev or sealed2 sentence was read or scored to make them; the hermetic tests use their own
sentences and the README's ferry example. The code is `src/corrections/v3.rs` (detector v3, the
write sequence, the candidates, the D9 pass, `SVEC`), `src/corrections/target.rs` (the
query-aware application), `src/corrections/{correct,index,dream,update,params,apply,format}.rs`,
`src/app/corrections.rs`, `src/app.rs` (search), `src/knowledge/retrieve.rs`, `src/config.rs` and
`src/bin/sage.rs`; the tests are `src/corrections/tests_v3.rs`, the unit tests of `target.rs` and
`config.rs`, and the detector-v3 tests at the end of `src/app/corrections/tests.rs`.

**What the next stage needs.**

- *Selecting CORR6:* `[memory] corrections_detector = "v3"` (default `"v2"`: CORR5, as v0.8 ships
  it), committed as `eval/research2/corrections-v3.toml`. CORR6s adds
  `corrections_application = "static"` (`eval/research2/corrections-v3-static.toml`); with
  detector v3 the default is `"query-aware"`. A0 and CORR5 keep
  `eval/research/corrections-off.toml` and `eval/research/corrections-on.toml`, unchanged.
- *The record listing:* `sage dream --list --json` (the default build). It prints every record of
  `cube.index.bin` and `cube.bin`, of any detector, with its file, whether both chunks are live
  and both sentences. A detector-3 record also carries `new_write` and every slot: type, old and
  new value, both sentences and spans, the shared window terms, cosine, cue, `cue_pos`,
  `explicit_old`, `old_window`, `rival_windows` and `single_statement`. For each file it gives
  the detector, `params_hash`, size, `WSEQ` and the number of stored statement vectors. It is
  read-only: no dream runs, no lock is taken, nothing is written. Without `--json` it prints one
  line per record.
- *`params_hash`:* CORR5's stays `f19d411e95325ef6`. Detector v3's is **`087aed84bd9cfaed`**,
  pinned by `tests_v3::the_params_hashes_are_pinned`. It is the 64-bit FNV-1a of the string below:
  A5's string with `detector=3`, followed by `;a6;` and every A6 parameter and reading. It is
  recorded in `cube.index.bin`, `cube.bin`, the dream digest and `sage status --json`
  (`corrections.params_hash`, next to the new `corrections.detector` and
  `corrections.application`). Whether a search applies the records query-aware or statically is
  not in the hash: the files don't depend on it.

```text
a3;extractor=2;case_ratio=0.8;hub=64;generic=32;number_df=8;concepts_per_seed=12;values=1..3;plain_candidates=10;frame_j=0.6;frame_shared=3;reconcile=20;dream_cos=0.75;keyword_window=3;cues=changed to|has changed|is now|are now|now|no longer|moved to|is moving to|will now|instead of|updated to|revised|rescheduled|corrected|correction|change notice|replaces|supersedes;group_idf=2.3025851;group_df=64;mention_terms=4;near_dup=0.7;per_group=32;max_keys=20000;half_tokens=48;embed_batch=32;key_top=20;fusion_w=0.7;seeds=3;l_seed=-1.6;n_judged=4;floor=-1.6;delta_b=0.5;a5;gate=registered;margin_ref=displaced;free_place=-inf;no_logit=+inf;keys_tried=decreasing_r;order=floor,slot,margin;detector=3;value_types=port,version,date,time,money,duration,number_with_unit,number_word,weekday,identifier,number,name;thousands=1;date_ranges=1;slots=both_filled;tau=0.75;sent_tokens=48;sent_batch=32;stem=ing|ed|es|s;stem_min=3;cue_pos=sentence|title|heading;a6;values=1..6;window=8;nearest_value=ties_both;id_shape=lower,digit_runs_0;keyed_ids=version|batch|step|room|route|chapter|platform|firmware;align=one_each|window_overlap>=1,unique_row_col;differing=exactly_one_aligned;exclusive=explicit_old_allowed;attribute=shared_window_term;subject=v2c;names=anchored_in_t|title|heading;modifiers=prev_token_content,absent_other_chunk;days=weekday|weekend|daily,ranges,heading_path;cues=changed to|has changed|is now|are now|now|no longer|moved to|is moving to|will now|instead of|updated to|revised|rescheduled|corrected|correction|change notice|replaces|supersedes|instead|moved|gone up|gone down|increased to|reduced to|decreased to|raised to|lowered to|cut to|risen to|rose to|dropped to|fallen to|postponed|brought forward|retired|after all|from today|from now on|as of|with effect from|effective from|onwards;from_date=1;now_idioms=up to now|until now|till now|by now|now and then|now and again|now that|just now;explicit_after=instead of|rather than|in place of|no longer|not|previously|formerly|replaces|replacing|replaced;explicit_before=is retired|has been retired|was retired|retired|is withdrawn|no longer applies;explicit_reach=2;from_x_to_y=after_cue;explicit_of=v1_values;veto_modal=may|might|could|would|if|unless|whether|perhaps|maybe|possibly|propose|proposes|proposed|proposing|proposal|suggest|suggests|suggested|suggestion|considering|plan to|plans to|planning to|hope to|hopes to|hoping to|rejected|voted down|not approved;veto_addition=as well|too|in addition|additionally|extra;veto_exception=today only|tonight only|for one day|for one week|temporarily|temporary|for now|except|exceptionally|on this occasion|just this|this time;this_only=week|weekend|month|morning|afternoon|evening|time+weekday+month;veto_past=used to|originally|back in|at launch|in the past|years ago;veto_scope=outside_v1_values_and_names;year_range=1900..2099;years=token,iso,dmy;names_on_v1_values=values_not_names;tau=0.75;select=shared,cos,old_id,t;suspect=dream_only;order=write_seq,second_groups;candidates=concept+stored_top10;svec=old_sentences+new_slots;svec_missing=untargeted;wh=what|which|when|where|who|whom|whose|how;type_noun_window=4;single_statement=;| and | but | while | whereas |, which|, so ;q2_lexical=union;q3=strictly_more;answer_types=how:much=money+number_with_unit,many=number+number_word+number_with_unit,long=duration,often=duration+weekday+number+number_word,early=time+date,late=time+date,soon=time+date,old=number+duration,far=number_with_unit+number;nouns:port=port,ports=port,version=version,versions=version,release=version,firmware=version,date=date,dates=date,day=weekday+date,days=weekday+date,weekday=weekday+date,time=time,times=time,hour=time,hours=time,price=money,prices=money,cost=money,costs=money,fee=money,fees=money,fare=money,fares=money,charge=money,charges=money,deposit=money,subs=money,rent=money,code=number+identifier+number_with_unit,codes=number+identifier+number_with_unit,pin=number+identifier+number_with_unit,number=number+identifier+number_with_unit,combination=number+identifier+number_with_unit,name=name,person=name,year=number+date,month=date;wh:when=date+time+weekday,where=name,who=name,whom=name,whose=name,what=,which=
```

**Readings: detector v3 (§21.2).**

1. *Sentences and value tokens.* A sentence's word tokens are `text::token_spans`; a V1 value
   covers the word tokens its byte span overlaps. A sentence is analysed when it has a V1 value or
   a standalone Name or Phrase occurrence, and at most 6 V1 values outside explicit old-value
   positions. The registered count (1 to 6 value tokens: V1 values plus name values) is checked per
   pair, for s without its explicit old values and for t with all of its values.
2. *Names and V1's type order.* A Name or Phrase occurrence is located in the sentence by matching
   its concept's normalised words against consecutive lower-cased word tokens. An occurrence that
   overlaps a V1 value is that value, not a name (V1: a token takes the first type that matches,
   and name is last). Example: "Sundays" is the weekday value sunday, although the extractor makes it a
   Name concept, because only singular weekday names are on its stoplist. A concept with a standalone
   occurrence is a name value unless every located occurrence overlaps a V1 value. A concept the
   text doesn't show (no token match) is a name value without a position: it partitions no window,
   and its own window is empty. Detector v2's code didn't apply the type order to names; detector
   v2 is unchanged.
3. *Content words and windows.* A word token is a content word when `lexical::for_each_term` gives
   it at least one term and it overlaps no V1 value (explicit old values included), no v3 cue span
   ("from <date>" included) and no located Name or Phrase occurrence, shared or not. Its terms are
   all of `for_each_term`'s terms of the token, light-stemmed. W(v) holds the terms of the content
   words at most 8 tokens from v whose distance to v is the smallest among that sentence's value
   tokens in the pair (ties: all of them). (d) and (k) count W(v_s) ∩ W(v_t) on these terms.
4. *(a), keyed identifiers.* An all-digit token directly after (only whitespace between) one of
   the 8 keywords, case-insensitive, in s, in C's title or in a heading of C's heading path (likewise
   t with O). For each keyword with a number on both sides, the two sets of numbers must be equal.
5. *(b), alignment.* With more than one value of a type on a side, s's value a and t's value b are
   aligned when |W(a) ∩ W(b)| ≥ 1 and is strictly greater than a's overlap with every other value
   of t of that type and than b's overlap with every other value of s of that type. "No other
   value of t, or of s, ties it" is read as a strict maximum both ways, so that no value is aligned
   twice. Values compare in V1's normalised form, name values by their concept's normalised form. An
   aligned, differing identifier pair whose shapes differ fails (b).
6. *(c)* compares values within the differing type: a port 9090 and a number 9090 are different
   values.
7. *Explicit old-value positions* apply to s's V1 values. "Within 2 word tokens after" a marker:
   the value's first token is the first or second token after the marker's last token. "Within 2
   before": the value's last token is the first or second token before the marker's first token.
   Markers match as lower-cased consecutive word tokens. "from X to Y": "from" is the token directly
   before X, "to" the token directly after X, a V1 value starts at the token after "to", and a v3
   cue span ends before "from". Name values are never at explicit positions: an old name repeated
   in s is a concept the two sentences share, so it is not a name value (A4.11).
8. *(f).* A name of s needs anchoring unless it is the differing pair's own name value, or every
   located occurrence of it lies inside a cue span or overlaps a V1 value. It is anchored when it
   occurs in t (any occurrence), or when its normalised form occurs word-bounded in O's source title
   or in a heading of O's heading path (both lower-cased, whitespace collapsed).
9. *(g).* h's occurrence is the content-word token of the sentence with stem h nearest the
   differing value (ties: the earlier). The modifier is the token directly before it when only
   whitespace separates them. "Their stems differ" means no common stem. "Occurs nowhere in O" means
   none of its stems is a light-stemmed term of O's text, title or heading path (C likewise).
10. *(h).* D(x) is read from word tokens:
    - the 7 weekday names and their plurals;
    - "weekday(s)" as `weekday`, "weekend(s)" as `weekend`, "daily" and "every day" as `daily`;
    - a range "X to Y", "X - Y", "X – Y" or one token "X-Y" of weekdays is expanded cyclically,
      except Monday to Friday, which is `weekday`.

    D(s) leaves out weekday values at explicit old-value positions, which are not value tokens of
    s. The heading path is the chunk's headings, not its title.
11. *Cues.* The v3 list matches as A3 reading 4, the longest phrase first at each position: "moved
    to" is one cue span, and "propose" doesn't hide "proposed". The recorded cue is the first of the
    list (A2's 18, then the 24) among the spans found, or else "from <date>". "from <date>" is the
    token "from" directly (whitespace only) before a date value that is not a range. A range's
    normalised form contains "-" and doesn't start with a 4-digit year. In the title and heading
    path the same rules apply, with V1's values of that text. A "now" span inside one of the 8
    idioms is dropped.
12. *Vetoes.*
    - The phrase vetoes match (as the cues) on s with its V1 values and every located Name or
      Phrase occurrence blanked. Names count as value tokens here whether or not the pair shares
      them.
    - "this X only": three consecutive word tokens. X is one of week, weekend, month, morning,
      afternoon, evening and time, a weekday name or plural, or a month name or V1 abbreviation.
      "this" and "only" lie outside V1 values.
    - "previously" and "formerly" veto unless a V1 value starts within 2 tokens after them.
    - "in"/"during": the next token, with only whitespace between, is a 4-digit year from 1900 to
      2099. The years written in O's source are every 4-digit token in that range, and the year of
      each ISO `yyyy-mm-dd` or `d/m/yyyy` token, in the source's title and in the text of all its
      chunks.
13. *Single-statement.* t holds exactly one of the pair's value tokens. With its V1 values and
    located names blanked, whitespace collapsed, lower-cased and a space added at both ends, it
    contains none of the 7 separators.
14. *Status, D9 and (k).*
    - The online check records `Confirmed` slots only.
    - In D9, two chunks of one write are oriented by id. Each of their sentence pairs that passes
      (a)–(h) and (j) without a veto is `Suspect`, whatever its evidence. Across writes, a pair with
      no evidence and no veto is `Suspect`.
    - (k) runs within each status separately. A record holds its chunk pair's `Confirmed` slots if
      it has any, else its `Suspect` ones.
    - A record's own fields (spans, type, cue, cosine) repeat its first slot's. Its `concept` is the
      first slot's first shared concept, in normalised order.

**Readings: order, candidates and files (§21.3, §21.4, §21.6).**

15. *`WSEQ`.*
    - A `learn` or `remember` with corrections on records `[next_id before the write, next_id
      after)` when it added chunks. A `forget` and a dream record nothing.
    - A write whose index update fails records nothing. Its chunks then fall back to second groups,
      and stay unchecked until the next learn or dream.
    - A recorded write is keyed by the start of its range. A group of unrecorded chunks with one
      `learned_at` second is keyed by its smallest live chunk id. Records store `new_write`.
16. *Another detector's file, and which records apply.*
    - Detector v3 starts over on an index another detector wrote: its records are dropped, every
      chunk is unchecked, and it has no `WSEQ`. `sage dream` reports this as "another detector".
    - A detector-v2 writer also starts over on a format-3 file, which v0.8 rejects as newer. On
      files of formats 1 and 2 it behaves as v0.8 does.
    - Search, status and the dream use the detector `corrections_detector` names, with corrections
      on or off. Search and status use only that detector's records: detector v3 only detector-3
      records, detector v2 every record except detector-3 ones.
17. *Candidates.* C1 takes the concepts of those sentences of C that have at least one value token
    (V1 values outside explicit positions, plus standalone names) and at most 6 V1 values. C1 and C2
    both keep only chunks of earlier writes. C2 scans the stored vector of every chunk of an earlier
    write. New chunks are analysed 2,048 at a time; this bounds memory and changes no record.
18. *`SVEC`.* After (k), the passages `SVEC` needs are embedded in first-use order, in batches of
    32, reusing (j)'s vectors. They are each `Confirmed` record's older-chunk sentences in order,
    then its slots' newer sentences. A passage's vector doesn't depend on its batch, so this equals
    embedding them with (j). Keys are (chunk id, sentence start, sentence length). `cube.index.bin`
    keeps the vectors of its live `Confirmed` records, `cube.bin` those of its dream's.
19. *Format 3* is written only by detector v3: records with slots and `new_write`, `CDET` 3, `WSEQ`
    and `SVEC`. A detector-v2 writer still writes format 2, byte for byte as v0.8, through a record
    struct of its own.

**Readings: the application (§21.5).**

20. *A(q).* Words are maximal runs of letters, digits and apostrophes (’ read as '), with outer
    apostrophes trimmed and a final "'s" dropped. The first wh-word anywhere in q decides; "how" as
    the last word gives an undefined A(q). Type nouns match exactly, in lower case, among the 4 words
    after the wh-word.
21. *Q2* uses the query's dense vector as the search's own retrieval computed it.
    `Retriever::retrieve_with_query_vector` runs the same retrieval as `retrieve`, with the same
    result, and also returns the vector it embedded. The vector is requested only when it is needed
    (corrections on, detector v3, query-aware); every other search calls `retrieve` as before. A
    statement vector missing from both files leaves the slot untargeted. For a lexical-only search,
    "terms shared with t or s" is |T(q) ∩ (T(t) ∪ T(s))|, where T is the light-stemmed
    `for_each_term` terms; it must be at least |T(q) ∩ T(u)| for every other sentence u.
22. *Q3:* the query shares strictly more terms with W(v_t) than with every rival window.
23. Only records whose older chunk is among the returned hits are evaluated. A record acts with its
    first targeted slot, in slot order. The first acting record in application order annotates.
    CORR6s acts with every record's first slot.

**Reporting.** A detector-v3 `learn --json` / `remember --json` corrections report adds
`stored_routes` and `write`, and `plain_routes` is 0. The dream digest's `corrections.detector`
is 3. Dream and listing records add `new_write` and `slots`.

**What changes outside detector v3.** CORR5's path computes what v0.8's did: same `params_hash`,
and v0.8's tests pass. The other changes:

- `FORMAT_VERSION` is 3, and the format test's "newer" version is now 4.
- `CDET` is written for format 2 and later, as before.
- The v2 record layout is a struct of its own, with the same bytes.
- Reading 16's start-over on a format-3 file.

The research build (`--features cube`) never runs detector v3 and errors if asked to.

**A smoke run, not a number.** After the tests passed, the release binary was run once in a
sandbox (`HOME = SAGE_HOME = /tmp/sage-r4c-smoke`) on the README's ferry example, a hermetic-test
fixture and not a dev split, to check learn, remember, search, dream, `--list` and status end to
end. It recorded the four true supersessions (the fare, the Sunday tours, the booking notice and
the departure time) and not the booking-against-crossing one, and "How long does the crossing
take?" kept the timetable at rank 1. No reading or parameter was chosen or changed after it.

## 22. Amendment A8 (2026-12-01, after A6's dev result, before any A8 code or number): corrections detector v4 (CORR8)

**Corrections v4: the pre-registration.**

This amendment is committed alone, on branch `research/corrections-v3` at `19a2dd4`, before any code
for its mechanism exists and before any of its numbers. It opens a new round. A6's round ended with
its dev result (`eval/research2/results/corrections-v3-dev.md`): CORR6 failed the dev bar on items
(i) and (iv), and that result stands. Nothing in §21 or in that note changes. (Amendment A7, LLM
dreaming, is registered in its own file on branch `research/llm-dream`,
`docs/research/amendment-A7-llm-dream.md`; A8 doesn't depend on it.)

- **Yardstick:** unchanged from A6 (§21). DEV2 (`eval/research2/dev`, 99 questions), with research
  dev (`eval/research/dev`) and v0.7 dev (`eval/dev`) as regression splits, and the fresh sealed
  split `~/sage-eval-sealed/research2-test` (**sealed2**), which no track has opened. The spent
  sealed splits (`~/sage-eval-sealed/test`, `~/sage-eval-sealed/research-test`) are never read.
- **One mechanism, CORR8:** detector v4, which is detector v3 (§21.2) with exactly two changes:
  - (d) is computed on windows that name values don't partition (§22.2);
  - a new test **(q), qualifiers**, runs after (h) (§22.3).

  Everything else of CORR6 is kept as §21 and §21.13 registered it: the still-true protection (the
  query-aware application, Q1–Q3, §21.5), the order by write sequence (§21.3), the candidates from
  stored embeddings (§21.4), the tests (a)–(c), (e)–(k), τ = 0.75, the cues, the vetoes, `SVEC`, the
  dream (D9) and every parameter of §21.7.
- **The question it decides:** the one A6 asked. Do corrections become **on by default**? CORR8 goes
  on by default only if it passes the dev bar and then, once, the sealed2 bar (§22.7).

**A8 is post hoc, and dev can't confirm it.** It was written after reading A6's dev note: its two
failures, the texts of their sentences, CORR6's records on DEV2 and research dev, and the
diagnostic `diag.txt` (A6's code, which first test rejected which pair). Both changes are aimed at
exactly those two failures:

- **x01**: a staging note superseded the production statement, and a second record chained the
  admin-dashboard note on top;
- **rd-c03**: (d) rejected the Pemberton Cells lead-time correction, which CORR5 wins.

The hand readings of §22.6 were made against the same texts. A dev pass would show only that the
two changes do what they were written to do, without undoing what CORR6 got right. **sealed2, run
once with frozen parameters, is the judge**, and the write-up says so whatever dev shows. sealed2 is
a different town built from DEV2's plan, so a rule shaped on DEV2's shapes may transfer to it more
easily than to real notes (`eval/research2/README.md`, "Known limitations").

§21.10 rule 2 says no amendment that changes the mechanism follows *in A6's round*. A8 doesn't
reopen that round or its result. It is a new mechanism, CORR8, with its own registration, and CORR6
keeps its dev fail.

No A8 code exists. Nothing has been computed under an A8 rule: no window, record, rank or cosine.
The rd-c03 window reading in §22.2 is read by hand from A6's code (§21.13 reading 3) and the
sentence's tokens; it was not printed. Where §22 and §21 disagree for CORR8, §22 wins. CORR5 and
CORR6 run exactly as registered (v0.8's detector v2; A6's detector v3, unchanged in the A8 binary).
Every parameter below is fixed, with no tuning grid. Any reading the code needs is appended as a
dated readings note (§22.10) before the first A8 number; a reading can't change a parameter or a
rule registered here.

### 22.1 The failures A8 addresses

| | failure | evidence (A6 dev note) |
|---|---|---|
| G1 | **A qualifier of the subject away from the shared window.** (g) compares only the word directly before each shared window term. A qualifier elsewhere in the sentence, or on another word, is never compared. | DEV2 x01. "Lanternbook staging: the staging API now listens on port 9443." was recorded as updating "The production API listens on port 8443 behind the load balancer." The shared window is {listen, port}. "staging" and "production" modify "API", which isn't in it. A second record (0.779) then made the admin-dashboard note ("port 9090 is retired for the admin dashboard; it is served on port 9191 from today") update the staging note: one side about the staging API, the other about no environment at all. x01 is a false supersession and a lost question at K = 5 and 10. u01's list is reordered by the same two records. |
| G2 | **A subject name takes the attribute's words.** W(v) partitions the content words among all of a sentence's value tokens, name values included. In "Pemberton Cells' lead time on lithium cells is now 11 weeks", "lead" and "time" are nearer to the name value "Pemberton Cells" than to "11 weeks", so they fall in the name's window, not the value's. | Research dev rd-c03: (d) is the first test that fails (`diag.txt`); CORR5 wins rd-c03 and CORR6 makes no record, so CORR6 is 8/10 against CORR5's 9/10. The A6 note gave this reading as "one explanation that fits", not established. §22.2 reads it by hand. |

### 22.2 (d) under v4: windows that name values don't partition

**The rule.** For a value token v of a sentence x in a pair, **W⁺(v)** is the content words of x
(§21.2's definition, unchanged) at most **8** word positions from v that are not nearer to another
**V1 value** of x than to v (equally near: they belong to both). The V1 values are the pair's V1
value tokens of x: for s, without its explicit old values, which aren't value tokens. **Name values
don't partition W⁺.** A name value's own W⁺ is computed the same way: only V1 values compete with
it.

- **(d) under v4:** W⁺(v_s) ∩ W⁺(v_t) ≠ ∅.
- **(k)'s first key** ("the most shared terms in (d)") counts |W⁺(v_s) ∩ W⁺(v_t)|. That is what
  §21.2 already says: (k) is defined by (d)'s count.
- The record's `shared` field holds W⁺(v_s) ∩ W⁺(v_t).

**What doesn't change.** W itself (§21.2, §21.13 reading 3) is unchanged, and so is every other
rule that reads it:

- (b)'s alignment of several values of one type;
- (g), which still iterates over W(v_s) ∩ W(v_t);
- the record's `old_window` and `rival_windows`;
- Q3.

So (b), (g) and the application compute exactly what they compute in CORR6. W⁺(v) ⊇ W(v) for every
value token (its competitors are a subset of W's), so every pair that passes A6's (d) passes (d⁺):
the change only adds pairs.

**Why this is principled, not just a patch for rd-c03.**

- §21.2 (d) already says what a name is in a pair: "Names don't count here; they are the subject
  ((e), (f))." The words between a subject and its value predicate the value ("Pemberton Cells'
  lead time … is 11 weeks"). Giving them to the subject's name contradicts that reading.
- The nearest-value partition was registered to keep the qualifiers of co-ordinate values apart
  ("Adult membership costs £240 a year and junior membership costs £90 a year": W(£240) = {adult,
  membership, cost, year}, W(£90) = {junior, membership, cost, year}). Two V1 values are
  co-ordinate statements of one sentence; a name and a V1 value are not. W⁺ keeps that partition
  between V1 values exactly as A6 registered it.
- Where the differing pair is itself a name pair (a person in a role), its names still have
  windows, and V1 values still bound them.

**rd-c03, read by hand.** The tokens of s are:

> Pemberton(0) Cells(1) lead(2) time(3) on(4) lithium(5) cells(6) is(7) now(8) 11(9) weeks(10)

"Pemberton Cells" is a Phrase located at tokens 0–1 that t doesn't contain, so it is a name value
of s. "11 weeks" is the V1 duration at tokens 9–10. "on" and "is" are stopwords, and "now" is a cue.

- **A6's W:**
  - "lead" (1 from the name, 7 from the value) and "time" (2 against 6) go to the name;
  - "lithium" (4 against 4) goes to both;
  - "cells" (5 against 3) goes to the value.
  - So W(11 weeks) = {lithium, cell}.
- In t, "Standard lead time: 7 weeks.", W(7 weeks) = {standard, lead, time}. The intersection is ∅,
  and (d) fails. That agrees with `diag.txt`.
- **Under v4:** W⁺(11 weeks) = {lead, time, lithium, cell}, and W⁺(11 weeks) ∩ W⁺(7 weeks) = {lead,
  time}, so (d⁺) passes.

The tests after (d) then pass by hand:

| test | rd-c03 |
|---|---|
| (e) | the subject terms share {lead, time} |
| (f) | "Pemberton Cells" is O's heading path (`diag.txt`: heading `["Pemberton Cells"]`) |
| (g) | W(v_s) ∩ W(v_t) = ∅, so nothing is compared. Even over {lead, time}, the token before "lead" in s is inside the name, so it isn't a content word. |
| (h) | no days |
| (q) | no qualifier on either side; t has no name |
| (i) | "is now" in the sentence, and no veto |
| (j) | cosine 0.828 (`diag.txt`) ≥ 0.75 |
| (k) | O's other duration sentence ("… a retained sample of ten cells from each batch for two years") shares at most {cell} |

So the expected slot is (s, "Standard lead time: 7 weeks."), 7 weeks → 11 weeks.

Whether the record acts is then the query-aware application's, unchanged:

- Q1: "How long …" gives {duration};
- Q3: t holds one duration;
- **Q2 is the risk §21.9 named.** "How long do Pemberton Cells take to deliver?" must be at least
  as close to t or s as to every other sentence of O. The nearest rivals are "Pemberton Cells supply
  our lithium … cells; their plant is in Castleford." and "Every delivery comes with a batch
  certificate, …". A8 doesn't touch Q2.

No other rule is reopened to accept rd-c03.

### 22.3 (q) Qualifiers

**The rule.** A supersession requires that the two statements don't differ in a **qualifier** of
their subject, anywhere in the sentence. (g) compares one modifier per shared window term; (q)
compares the whole sentences, by closed classes of qualifiers.

**Lexical classes.**

- **Which tokens are scanned.** The word tokens of a sentence (`text::token_spans`), lower-cased,
  that overlap none of these:
  - a V1 value of the sentence (for s, explicit old values included);
  - a located Name or Phrase occurrence (any, shared or not; names are the last class's business).
- **How entries match.** A multi-word entry matches consecutive tokens, the longest entry first at
  each position. A hyphenated entry matches one token, since `token_spans` joins "off-peak" into a
  single token. Q_k(x) is the set of class k's normal forms found in sentence x. The title and the
  heading path are not read, except by the day class.

| class k | entries (→ normal form) |
|---|---|
| `env` (deployment environment) | production, prod → production; staging; preprod, pre-production → preprod; development, dev → dev; test, testing → test; qa; uat; sandbox |
| `day` (day scope) | **D(x) exactly as (h) computes it** (§21.2 (h), §21.13 reading 10): the sentence and its chunk's heading path; for s, without explicit old values; when `vtype` is weekday, without the differing pair's own values |
| `cond` (conditions) | if; unless; holiday, holidays → holiday; term time, term-time → term-time; half term, half-term → half-term; off peak, off-peak → off-peak; peak |
| `edition` (seasonal editions and periods) | spring; summer; autumn; winter |
| `audience` (whom a statement is for) | adult, adults → adult; junior, juniors → junior; child, children, kid, kids → child; senior, seniors → senior; student, students → student; concession, concessions → concession; a token `under-N` or `under-Ns` → under-N, and `over-N`, `over-Ns` → over-N (N digits) |
| `leg` (journey legs and directions) | outward; return; inbound; outbound; northbound; southbound; eastbound; westbound |

**"Differ", for a lexical class.** With A = Q_k(s) and B = Q_k(t), the pair **fails (q)** when:

- **A ⊄ B**: s names a qualifier t lacks ("the staging API" against "The production API", or
  against "The API"); or
- **A = ∅ and B ≠ ∅**: t's statement is restricted and s's isn't. "The admin dashboard … port
  9191" against "the staging API … port 9443": s may be about another thing than t's restricted
  one.

It passes when A = B = ∅, or when ∅ ≠ A ⊆ B. The second case lets s correct one qualified item of
a t that lists several ("The staging API now listens on 9444" against "The production API listens on
8443 and the staging API on 9443"). Which of t's values it updates stays (b)'s alignment.

For `day`, (h) already fails A ≠ ∅ with A ≠ B. So (q) adds only A = ∅ ≠ B, and the two together
require D(s) = D(t).

**Distinct named entities (`names`).**

- **Names of a sentence x:** the Name and Phrase concepts with a located occurrence in x (§21.13
  reading 2) that lies outside V1 values and outside cue spans, other than the differing pair's own
  name values.
- **Head of a name:** the light stem of the last word of its normalised form.
- **The test.** Let N_s be the names of s whose concept doesn't occur in t, and N_t the names of t
  whose concept doesn't occur in s. The pair **fails (q)** when some a ∈ N_s and b ∈ N_t have the
  same head and neither normalised form contains the other (word-bounded). Examples: "the Quiet
  Room" against "the Estuary Room"; "Ambleford Regatta" against "the Wrenfield Spring Regatta". By
  contrast, "Wrenfield Spring Regatta" against "Spring Regatta" is one entity.
- **Why two-sided.** A name on one side only is not a contrast. Sentences name places and people
  freely: c07's t names "Wagtail Close", and its s doesn't. (f) already requires every name of s to
  be anchored in t or in O's title or heading path. `names` adds the case (f) can't see: s's name is
  anchored through O's title or heading, while t itself names another thing of the same kind.

**Where it runs, and its status.** (q) runs after (h) and before (i): a pair that fails it costs no
embedding. D9's `Suspect` records need (a)–(h), (q) and (j). The failing class is reported (`Q(env)`,
`Q(day)`, …, `Q(names)`).

**What was left out, and why** (the lists were written with the dev texts known; this says what
was considered):

- **Years.** A year in a sentence names either an edition of a recurring thing or the period from
  which a new value holds ("has gone up to £52 for 2027", DEV2 c15, a CORR6 win). DEV2's own
  taxonomy counts a newer edition of a document as a correction (c05, c12). The past veto already
  covers "in 2022 …". A year-edition rule would have removed c15's record; that was known when it
  was left out.
- **"standard", "normal", "usual"**: they mean the default, not a variant ("Standard lead time: 7
  weeks", rd-c03's t). Leaving them out was decided knowing rd-c03.
- **"first", "last", "only"**: ordinals and "only" qualify too many statements in passing ("the
  first rise in four years", c15's s; "only reachable over the office VPN", c13's t).
- **"member(s)"**: it names who belongs to a body more often than whom a price or rule is for.
- **Parts of the day ("morning", "evening")**: they mark when a change happened in DEV2's notes
  ("this morning", c01; "the open evening", c10).
- **"customer", "season"**: they occur in rd-c01's s ("customer VPN appliances") and rd-c05's t
  ("one full growing season") without restricting the statement.

Each of those words would have removed a record CORR6 gets right on dev. Leaving them out is
therefore fitted to dev, and only sealed2 can say whether the lists hold.

### 22.4 What stays the same, the files and the parameters

- **Unchanged from CORR6:**
  - `Confirmed` needs a later write and change evidence; I3, I4 and I5′(a′); nothing is inserted or
    deleted; neither the check nor a dream writes `knowledge.bin`;
  - with corrections off, `learn`, `remember` and `forget` do no corrections work, and search is
    plain;
  - the online check's candidates (C1 and C2), backlog and batches;
  - `SVEC`, `WSEQ` and the format-3 record layout;
  - the query-aware application and CORR6s's static switch (`corrections_application`).
- **Detector v4 is a detector of its own.** Its records carry detector 4 in `CDET`. As §21.13
  reading 16 says for v3, it starts over on an index another detector wrote, and search uses only
  its own records. The selector key and value, and the `params_hash` string (v3's string plus every
  A8 parameter), are named by the readings note.
- **Detector v3 stays in the binary, unchanged.** CORR6 from the A8 binary must reproduce A6's lists
  and records (rule 1(g)).

| parameter | CORR6 (A6) | CORR8 (A8) | why |
|---|---|---|---|
| (d) | W(v_s) ∩ W(v_t) ≠ ∅, W partitioned among all value tokens | W⁺(v_s) ∩ W⁺(v_t) ≠ ∅, W⁺ partitioned among V1 values only | G2 (rd-c03) |
| (k) first key | \|W ∩ W\| | \|W⁺ ∩ W⁺\| (follows (d)) | – |
| (q) | – | 5 lexical classes (`env`, `cond`, `edition`, `audience`, `leg`; A ⊆ B, and A = ∅ ⇒ B = ∅) + `day` (D(s) = D(t) with (h)) + `names` (distinct same-head names) | G1 (x01) |
| everything else | §21.7 | unchanged | – |

There are no new numbers. The window stays 8, and the lists of §22.3 are closed.

### 22.5 Arms, runs and metrics

One binary for every arm: `CARGO_TARGET_DIR=/tmp/sage-build-r4c cargo build --release --locked
--features bundled-models --bin sage-cli` on this branch, with the real `HOME` for cargo and one
cargo command at a time.

| arm | how | role |
|---|---|---|
| **A0** | `eval/research/corrections-off.toml` | the reference |
| **CORR5** | `eval/research/corrections-on.toml` | v0.8's corrections; its `win@5` is item (i)'s bar |
| CORR6 | `eval/research2/corrections-v3.toml` | A6 as registered: integrity (rule 1(g)) and a reference, decides nothing |
| **CORR8** | `eval/research2/corrections-v4.toml` (corrections on, detector v4, query-aware application by default), committed with the code | the arm under test |
| v0.7 | `/tmp/sage-r4c-eval/bin/sage-cli-v07`, sha256 `b304006da2997bbee3be49cc7b14f776013735527a67aa866b8fab05b51a0ff8` (checked before use; rebuilt from `git archive cda022b` as §21.8 says if it doesn't match) | bulk-learning reference only |

There is no static-application diagnostic arm: CORR6s showed what the query-aware application
removes, and A8 doesn't change the application.

**Runs on dev**, one at a time, with `uptime` (and `nvidia-smi`) before and after each:

- **DEV2:** `eval/research2/run_eval2.py --split-dir eval/research2/dev` (K = 5 and 10, the default
  2 s pause, `--sandbox-prefix sage-r5c-eval2-`). In order:
  - A0 r1;
  - then CORR8 r1, CORR5 and CORR6, each with `--reference` A0 r1;
  - CORR8 r2;
  - A0 r2;
  - CORR8 with `--pause 0`.

  The latency pairs are A0 r1 → CORR8 r1 and CORR8 r2 → A0 r2.
- **Research dev:** `eval/research/run_research_eval.py`: A0, CORR5, CORR6, CORR8.
- **v0.7 dev:** `eval/run_eval.py`: A0, CORR5, CORR8.
- **Note dates.** `sage remember` titles a note with the local date, and the title is embedded (A6's
  reading). Research dev and v0.7 dev are run with the local date of their frozen references,
  2026-11-30 (`TZ='XXX+20'` while the real date is 2026-12-01). DEV2 is run with the local date of
  the v0.8 baselines, 2026-12-01: the real date while it lasts, otherwise a `TZ` that gives it. The
  date and `TZ` of every run are logged. All arms of a split share one date.
- **Records:** after every CORR8 and CORR6 run, `sage dream --list --json` on the kept sandbox
  (read-only), kept with the results.
- **Determinism:** A6's `det.sh` procedure on a kept CORR8 store of DEV2 and of research dev. Two
  dreams in copy A, one in copy B with no network; every file and `cube.bin` section is hashed.
- **Bulk learning:** A6's `bulk.py`, in fresh sandboxes `/tmp/sage-r5c-bulk-<name>`: research
  dev's corpus in one `learn`, its 38 timeline steps, then the 20 books (copied from
  `~/.sage/corpus/*.txt`) in one `learn --json`, timed as that process's wall clock.
  - Order: v0.7, CORR8, CORR8, v0.7. The ratio is the sum of CORR8's two times over the sum of
    v0.7's two.
  - A0 and CORR5 aren't timed again: their code paths are A6's, and A6's times are cited.
- **Latency** (reported): `search -n 5` p50 and p95, A0 and CORR8, from the two latency pairs.
- **LLM:** none is used in the dev stage. If an answer run is added, it is reported only, records
  `meta.llm_device` (GPU or CPU), and decides nothing.

**Definitions:** as §21.8. That covers:

- a lost question: per category at K = 5 and 10 against A0, the same binary; research dev and v0.7
  dev by §18.8;
- a false supersession: the harness's `false_supersession@K` with `--reference` A0;
- the record classes (true, right-sentence, false);
- the statistics: paired wins and losses with ids (dev only), the exact two-sided McNemar p, and
  the harnesses' percentile bootstrap CIs (2,000 resamples, fixed seed), with
  `eval/research2/compare.py` on DEV2 and sealed2.

### 22.6 What dev can show (read by hand from the texts, before any code)

These readings are not runs. They are the basis of §22.8's predictions.

- **x01.** Both of CORR6's records fail (q) `env`:
  - staging → production: A = {staging}, B = {production};
  - dashboard → staging: A = ∅, B = {staging}.

  x01 returns to A0's order (production 1, staging 2), with no mark: no false supersession and no
  lost question. u01's list returns to A0's.
- **CORR6's true records stay**, checked by hand against (q):
  - DEV2: c01, c05, c07, c10, c11's time slot, c13, c15;
  - research dev: rd-c01, rd-c05, rd-c07, rd-c08, rd-c10;
  - none of their sentences holds an `env`, `cond`, `edition`, `audience` or `leg` entry;
  - `day` is ∅ on both sides in each (c07 and rd-c07 are weekday slots, whose own values are left
    out);
  - no pair has two distinct names of one head (c01: s names Lanternbook and Redis, t names Redis;
    c13: t's "VPN" is an acronym, not a name).

  (d⁺) passes wherever (d) passed. (k) can change a slot's t only where another sentence of the same
  older source now shares more W⁺ terms; none of these sources has such a sentence by hand. So DEV2
  correction-true `win@5` is expected at CORR6's 8: A0's five, plus c01, c13 and c15.
- **rd-c03**, as §22.2: a record is expected. The win depends on Q2. With it, research dev `win@5`
  is 9/10; without it, 8/10 and the bar fails again. rd-d03 ("Where …": a name) stays untargeted.
- **New records from (d⁺).** These are pairs A6 rejected at (d) only because a name value took the
  attribute's words.
  - c02's 04:00 pair still fails (d⁺). W⁺(02:15) = {begin, overlap} ("nightly" and "backups" are
    nearer to the "from 3 March" date). W⁺(04:00) = {backup, finish, rais, warn, op, channel}.
  - rd-c02 (offsite dates; an A0 win at 1/4) may gain a record. It would mark the stale passage at
    rank 4 and move nothing.
  - Others can't be ruled out by hand. Each is subject to (e)–(j) and (q), and a false one must
    also be targeted by a question to move a list.
- **Traps.** x02–x16 stay as in CORR6, with no records. (q) adds a second guard to:
  - x04 (`audience`: "senior" in t; `day`: Saturdays against Sunday mornings);
  - x09 and x15 (`names`/`edition`: "winter" in x15's s);
  - x13 (`leg`: "return" in s).
- **Still-true:** the application is unchanged, so 11/12 as CORR6, with 0 marked.
- **v0.7 dev:** CORR6 made no record; (d⁺) can add some, but (q) and the cue requirement make one
  unlikely.

### 22.7 Decision rules, in this order

1. **Integrity.** Each of these is a bug, fixed before any claim, after which every A8 run is
   repeated; fixing a bug doesn't change a registered parameter:
   - (a) A0 of the A8 binary doesn't reproduce, in every hit field
     (`eval/research/frozen_corrections_check.py`):
     - `eval/research2/results/baseline-v0.8/dev-A0.json` (198 lists);
     - `eval/research/results/frozen/cube-A5-rd-A0-pin.json` (182);
     - `cube-A5-v7-A0.json` (77);
   - (b) CORR5 of the A8 binary doesn't reproduce `dev-CORR5.json`, `cube-A5-rd-CORR5-pin.json` and
     `cube-A5-v7-CORR5.json`;
   - (c) a CORR8 list isn't a reorder of A0's (other hits or another confidence, I3), or a list with
     confidence `none` differs from A0's (I4);
   - (d) CORR8 r1, r2 and `--pause 0` on DEV2 differ in any list or in any record (timestamps and
     sandbox paths aside);
   - (e) two `sage dream`s from one CORR8 store write different files, a second dream changes them,
     or a dream changes `knowledge.bin` or `cube.index.bin`;
   - (f) a hermetic test fails (`scripts/check-hermetic.sh`, §22.9);
   - (g) CORR6 of the A8 binary doesn't reproduce A6's CORR6 lists, in every hit field, and records:
     - `eval/research2/results/corrections-v3/dev2-CORR6-r1.json` and `lists/dev2-CORR6-r1.json`;
     - `rd-CORR6.json` and `lists/rd-CORR6.json` (with A6's note date).
2. **The dev bar.** All of:
   - (i) correction-true `win@5` of CORR8 ≥ CORR5's, on DEV2 (7 of 16) **and** on research dev (9 of
     10), both from the A8 binary;
   - (ii) DEV2 traps: false supersessions on at most 1 trap question at K = 5, and at most 1 at
     K = 10; and no trap question whose `orig_above_trap@K` goes 1 → 0 against A0;
   - (iii) DEV2 still-true `hit@1` of CORR8 ≥ A0's (11 of 12);
   - (iv) no lost question in any category of DEV2, research dev or v0.7 dev (§21.8);
   - (v) bulk learning on the 20-book store: CORR8 ≤ **1.30×** v0.7.

   If any fails, CORR8 stops: the dev note says which item failed and by how much, with the
   per-question lists; corrections stay opt-in as v0.8 ships them; nothing is retuned; sealed2 isn't
   opened.
3. **Freeze.** The dev note carries a dated freeze record: the configuration file, the v4
   `params_hash`, the binary's sha256 and the sealed-stage commands. It is committed, with the
   sealed-stage analysis script, before `~/sage-eval-sealed/research2-test` is opened.
4. **Sealed2, once.** The frozen binary runs, quiet and one at a time, on
   `~/sage-eval-sealed/research2-test`:
   - A0;
   - then CORR8 with `--reference` A0;
   - then CORR5 with `--reference` A0, reported only.

   Note dates are the real date of the run, the same for all three. **CORR8 passes** if and only if
   all of:
   - correction-true `win@5`, wins − losses against A0, **≥ +3**;
   - false supersessions on at most 1 trap question at K = 5, and at most 1 at K = 10;
   - no lost question in any category (DEV2's definition, at K = 5 and 10).

   Only aggregates are reported: no question, span, text, hit or answer of sealed2 enters the repo,
   and its result JSON stays under `/tmp`.
5. **Then.**
   - **A pass** means **corrections become on by default** with CORR8, in a product commit after the
     sealed note:
     - `[memory] corrections` defaults to `true`, with detector v4 and the query-aware application;
     - the README, `config.example.toml` and the CHANGELOG say so;
     - the eval configurations keep their meaning: `corrections-on.toml` names detector v2
       explicitly (CORR5), and A0's file keeps corrections off. The frozen check on the dev splits
       must still reproduce A0 and CORR5.
     - If dev's CORR8 `search -n 5` p50 was more than 50 ms above A0's, the default waits for an
       engineering fix that changes no record and no list.
   - **A fail** means no claim: corrections stay opt-in, with no retuning, and the sealed note says
     so plainly.
   - Either way, sealed2 is spent for corrections.

### 22.8 Predictions, registered before any code

From A6's published numbers and §22.6's hand readings only; no A8 number exists.

| # | prediction |
|---|---|
| P58 | Rule 1 is clean the first time (about 70%). The likeliest failure is (g): a shared code change that moves a CORR6 record. |
| P59 | DEV2 CORR8 `Confirmed` slots: CORR6's 7 true ones, with the same sentences; 0 false (x01's two gone); 0–2 new records from (d⁺). |
| P60 | DEV2 correction-true `win@5` **8 of 16** (range 8–9); `win@10` 8–9. (i) holds on DEV2: about 90%. |
| P61 | DEV2 traps: false supersessions on **0** trap questions at each K (range 0–1), with no `orig_above_trap` flip. (ii) holds: about 90%. |
| P62 | DEV2 still-true: `hit@1` 11 of 12, retention 11 of 11, 0–1 passages marked. (iii) holds: about 90%. |
| P63 | Association, topic summaries, one-shot and abstention: no question changes on DEV2 (about 95%). u01's list equals A0's. |
| P64 | Research dev: `Confirmed` slots 6–7, all true (CORR6's 5, rd-c03, perhaps rd-c02), 0 false; `win@5` **9 of 10**; no lost question. (i) holds on research dev: about 65%, the risk being Q2 on rd-c03. |
| P65 | v0.7 dev: 0 `Confirmed` records, and all 77 lists equal A0's (about 85%). |
| P66 | Bulk learning: CORR8 / v0.7 between 0.45 and 0.80 (point 0.6). (v) holds: about 95%. |
| P67 | `search -n 5` p50, CORR8 − A0: between −5 and +15 ms. |
| P68 | **Chance the dev bar passes: about 55%.** The likeliest failures: rd-c03 untargeted by Q2 (about 30%), then a new (d⁺) record that loses a question (about 10%). |
| P69 | Sealed2, given a dev pass: `win@5` net ≥ +3, about 45%; at most 1 false supersession at each K, about 75%; no lost question, about 65%. **All three (corrections on by default): about 30%.** |
| P70 | Sealed2, CORR5 (reported): as P56. `win@5` net +1 to +3, false supersessions on 1–3 traps, 1–4 still-true questions losing rank 1. |

### 22.9 Order of work and run discipline

1. This amendment, committed alone.
2. **The code, with hermetic tests that use their own sentences** (not DEV2's, research dev's or
   sealed2's; the README's ferry example is allowed):
   - **(d⁺).** A subject name before the attribute ("Harrow Mills' delivery time on copper wire is
     now 9 weeks" against "Standard delivery time: 6 weeks") passes (d⁺), where (d) fails. Two
     co-ordinate V1 values keep their partition (adult against junior).
   - **(q), by class:**
     - "the test API now listens on port 7001" against "The live API listens on port 7000 …" fails
       `env`, and so does an unqualified s against a "staging" t; a "staging" s against a t that
       lists production and staging passes;
     - a "Sundays" t against a day-less s fails `day`;
     - an "if" t fails `cond`;
     - a "winter" s against a season-less t fails `edition`;
     - "juniors" against "adults" fails `audience`;
     - "the return coach" against "the coach" fails `leg`;
     - "the Willow Room" against "the Cedar Room" fails `names`, while "Wrenfield Spring Regatta"
       against "Spring Regatta" doesn't;
   - CORR6's v3 tests unchanged, and the v4 `params_hash` pinned.

   Any reading the code needs that §22 doesn't give is appended as **§22.10, readings note**, dated
   and committed before the first A8 number. It names the selector, the listing and the v4
   `params_hash` string.
3. **The dev runs**, in §22.7's order, and the note `eval/research2/results/corrections-v4-dev.md`.
   It has the commands, the per-question lists, every record, the tests, and a held / didn't hold
   line for each prediction. Dev JSON goes under `eval/research2/results/corrections-v4/`.
4. **Only after a dev pass:** the freeze and the sealed analysis script, committed; then sealed2
   once; then the note `eval/research2/results/corrections-v4-sealed.md` (aggregates only).
5. **Only after a sealed pass:** the default-on product commit (§22.7 rule 5).

**Run discipline.**

- Sandboxes are `HOME = SAGE_HOME = /tmp/sage-r5c-<x>` with a `.sage -> .` symlink.
  `run_eval2.py` uses `--sandbox-prefix sage-r5c-eval2-`; the two older harnesses keep their own
  sandbox names.
- Results and logs go under `/tmp/sage-r5c-eval/`.
- Cargo:
  - `CARGO_TARGET_DIR` is `/tmp/sage-build-r4c`;
  - cargo runs with the real `HOME`, one cargo command at a time;
  - the hermetic suite runs with `SAGE_HOME` pointing at an empty `/tmp` directory, as in A6.
- Harness runs go one at a time on a shared machine, with `uptime` recorded.
- `~/.sage` is never opened; only `~/.sage/corpus/*.txt` is copied, for the bulk runs.
- The spent sealed splits are never read. `~/sage-eval-sealed/research2-test` is read only by rule 4,
  once, after the freeze commit, and only aggregates from it enter the repo.
- Every LLM run records its device.
- The work happens in the worktree `/home/cwolff/Code/sage-r4-wt/corrections-v3` on
  `research/corrections-v3`. It is never reset or rewritten, and nothing is pushed.

### 22.10 Readings note (2026-12-01, with the A8 code, before any A8 number)

§22.9 asks for every reading the A8 code needs that §22 doesn't give to be appended here, dated,
before the first A8 number. These are those readings. None changes a parameter or a rule
registered in §22, and none was chosen after seeing an A8 number: none exists. No DEV2,
research-dev or sealed2 sentence was read or scored to make them. The hermetic tests use their own
sentences and the README's ferry example.

**Where the code is.**

- `src/corrections/v3.rs`: detector v4 is detector v3's code with `Detector::V4` passed through.
  `windows_plus` (W⁺), the (q) lists `Q_ENV`, `Q_COND`, `Q_EDITION`, `Q_AUDIENCE`, `Q_LEG`,
  `qualifier_sets`, `distinct_names` and `Fail::Q`.
- `src/corrections/{correct,params,index,update,dream,target}.rs`, `src/app/corrections.rs`,
  `src/config.rs`, `src/cube/dream.rs` and `src/app/cube.rs`: the detector is passed through.
- The tests: `src/corrections/tests_v4.rs`, the v4 test at the end of
  `src/app/corrections/tests.rs`, and `config.rs`'s.

**What the next stage needs.**

- *Selecting CORR8:* `[memory] corrections_detector = "v4"`, committed as
  `eval/research2/corrections-v4.toml`. The application is query-aware by default;
  `corrections_application = "static"` would select the static one, which A8 doesn't run.
- *The record listing:* `sage dream --list --json`, unchanged (§21.13). Detector-4 records carry
  `detector: 4`, `new_write` and their slots, as detector-3 records do. A slot's `shared` is (d)'s
  W⁺(v_s) ∩ W⁺(v_t); `old_window` and `rival_windows` stay A6's W.
- *`params_hash`:* CORR5's stays `f19d411e95325ef6` and CORR6's `087aed84bd9cfaed`. Detector v4's
  is **`c66b924fc88f790d`**, pinned by `tests_v4::the_v4_params_hash_is_pinned_and_names_every_a8_parameter`.
  It is the 64-bit FNV-1a of §21.13's string with `;detector=3;` replaced by `;detector=4;`,
  followed by:

```text
;a8;attribute=shared_window_plus_term;window_plus=v1_values_partition,names_do_not;select_first=shared_plus;g_windows=a6;q=after_h;q_tokens=outside_v1_values_and_located_names;q_entries=longest_first;q_differ=not_subset|empty_vs_nonempty;q_env=production|prod>production|staging|preprod|pre-production>preprod|development>dev|dev|test|testing>test|qa|uat|sandbox;q_cond=if|unless|holiday|holidays>holiday|term time>term-time|term-time|half term>half-term|half-term|off peak>off-peak|off-peak|peak;q_edition=spring|summer|autumn|winter;q_audience=adult|adults>adult|junior|juniors>junior|child|children>child|kid>child|kids>child|senior|seniors>senior|student|students>student|concession|concessions>concession|under-N|over-N;q_under_over=read_over_v1_values;q_leg=outward|return|inbound|outbound|northbound|southbound|eastbound|westbound;q_day=h_sets;q_names=located_outside_values_and_cues,not_in_other_sentence,not_own_values,same_head_stem_last_word,neither_contains_other;suspect=a-h,q,j
```

**Readings.**

1. *W⁺ (§22.2).* For each content word of the sentence, m is its distance to the nearest V1
   value of the pair's value tokens (for s, explicit old values aren't value tokens). It belongs to
   W⁺(v) of every value token v at most 8 tokens away whose distance is ≤ m. So a V1 value takes
   the words it is (jointly) nearest among V1 values; a name value takes those no V1 value is
   nearer to. A name value without a located occurrence has an empty W⁺, as its W is empty
   (§21.13 reading 2). W⁺ is computed only for (d); (b), (g), `old_window`, `rival_windows` and Q3
   read W.
2. *(q)'s lexical tokens (§22.3).*
   - The sentence's `text::token_spans`, lower-cased.
   - A token is skipped when it overlaps a V1 value of the sentence (explicit old values included)
     or a located Name or Phrase occurrence (any).
   - At each position the two-word entries are tried first, on two consecutive tokens that are
     both not skipped. Then the one-word entries are tried on the token.
   - A class's set holds normal forms.
3. *`under-N`, `over-N`.* V1 reads the digits of a token such as "under-16s" as a value, so under
   reading 2 the registered `audience` entry could never match. The token is therefore read
   whether or not it overlaps a V1 value: a token that is exactly `under-` or `over-`, then
   digits, then an optional `s`. The params string records this (`q_under_over=read_over_v1_values`).
4. *`day`.* (q)'s `day` compares the sets (h) has just computed: the sentence's D, its chunk's
   heading-path days, without s's explicit old values, and without the differing pair's own values
   when `vtype` is weekday. (h) runs first, so `Q(day)` fires only when D(s) = ∅ ≠ D(t).
5. *`names`.*
   - **N(x):** the Name and Phrase concepts with at least one occurrence located in the sentence
     (token match, §21.13 reading 2) that overlaps no V1 value and doesn't lie inside a cue span.
     A concept that isn't located doesn't count.
   - **"Doesn't occur in the other sentence":** the concept is not among the other sentence's
     concept occurrences, of any kind (the same test as (f)'s "occurs in t").
   - **The differing pair's own name values** (when `vtype` is name) are removed from both sides,
     by normalised form.
   - **Head:** the light stem of the last space-separated word of the normalised form.
   - **"Contains":** `text::contains_word` (word-bounded).
6. *Order and reports.* (q) tests `env`, `cond`, `edition`, `audience`, `leg`, then `day`, then
   `names`. The first failing class is the reported `Fail::Q` value.
7. *Files and records.*
   - Detector v4 writes format 3 with `CDET` 4, records with `detector: 4`, and its
     `params_hash`.
   - It starts over on an index another detector wrote, v3's included (§21.13 reading 16), and
     `sage dream` reports that as "another detector".
   - Search, status and the dream use only the detector-4 records under v4. Detector v3's
     configuration uses only detector-3 records, and detector v2's only those of detectors 1 and 2.
   - `SVEC` keeps the statement vectors of detector-3 and detector-4 `Confirmed` records.
8. *(k)* ranks first by |W⁺(v_s) ∩ W⁺(v_t)|, the slot's `shared`; then, as before, by the higher
   cosine, the lower old chunk id and the earlier t.

**One bug, found by the hermetic tests before any number.** `v3::svec_keys` kept the statement
vectors of detector-3 records only. A detector-4 index then held no `SVEC`, so Q2 found no vector
and left every slot untargeted. It now keeps those of detector-3 and detector-4 records. Detector
v3's behaviour is unchanged.

**What changes outside detector v4: nothing that CORR5 or CORR6 computes.**

- `test_pair` with `Detector::V3` runs exactly A6's tests: (d) reads W, and there is no (q).
- The v3 and v2 hashes are pinned unchanged, and the A6 and v0.8 tests pass unchanged. Their only
  edit is the added detector argument.
- Rule 1(g) checks this on the dev splits.
- The hermetic suite (`CARGO_TARGET_DIR=/tmp/sage-build-r4c SAGE_HOME=<empty /tmp dir>
  scripts/check-hermetic.sh`) passes: **853 passed, 0 failed**, 18 ignored (16 need the network, 2
  are release-mode performance tests). It ran in a loopback-only network namespace, and nothing
  was written under the temporary HOME.
