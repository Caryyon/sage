# Memory Cube and dreaming: the engineering-first design

> **Appendix A to [`memory-cube-design.md`](memory-cube-design.md)**, kept as written. It is the
> base of the synthesised design. Where the two differ, the synthesis wins; its §2.2 lists what
> was changed and why.

Status: research design, branch `research/memory-cube` (on top of v0.7, PR #65). No code yet.
The brief is `docs/v0.7-learning-design.md`, sections "North star" and "Research track: the
Memory Cube", including the decisions on affect signals and on the success bar. This document
takes one angle: **what is the simplest design that could pass the success bar, and what does
it cost on a laptop with 100k chunks?** Everything below is grounded in the v0.7 APIs
(`KnowledgeStore`, `MemoryMeta`, `Retriever`, `RetrievalTrace`, `Sage`).

Where a number is measured, the conditions are given. Everything else is an estimate and is
marked as one.

---

## 0. Summary

- **The bet.** Multi-hop gains come from *bridges*: an entity that the first evidence passage
  (A) and the second (B) share and the question doesn't mention ("who led the project whose
  server moved to Oslo?": A mentions Oslo *and* Kestrel; B mentions Kestrel and its lead).
  Exact retrieval finds A and can't find B because B shares nothing with the question. A graph
  over chunks finds B from A in one step. A 3D position doesn't add anything that the graph
  lacks.
- **Recall path:** a sparse chunk graph with three edge types: chunk–entity (bipartite, built
  without a model), 16 nearest neighbours in embedding space, and links verified while
  dreaming. One step of spreading activation, seeded by the reranked hits, nominates at most
  **one association hit**, which may take **only the last slot (rank k)**, and only when the
  plain hit there is judged irrelevant by the reranker. The overall confidence (abstention) is
  computed before the cube runs and is never changed by it.
- **The cube itself** (batch SOM on a 16×16×16 lattice, crowded cells split as an octree up to
  256³ addresses) is built. It does what it's good for: the map, unnamed topic regions for
  consolidation, the affect halo, and serving as an IVF codebook that makes the kNN graph cheap
  to build at 100k. It enters the recall path only as an ablation arm. **Prediction: it loses to
  the kNN graph there** (section 13).
- **Dreaming** = replay by priority; link proposal (shared entity, kNN, co-citation) and
  verification against the store (literal string evidence plus a cross-encoder check; with an
  optional LLM, accepted only if its quotes occur in the text); entity-hub summaries stored as
  pointer spans with citations; contradictions found by a single differing value slot; stale
  sources (file changed on disk); decay of *derived* state only. **`sage dream` never writes
  `knowledge.bin`.**
- **Cost at 100k chunks (estimates, based on micro-benchmarks):** `cube.bin` 30–47 MB; +25–45 ms process
  start-up to load it; **+3–8 ms per query** (one optional cross-encoder check adds 25–80 ms); first dream
  1.5–2.5 min, later dreams 20–60 s; dream peak RAM about 0.8 GB.
- **No change to the product retriever is needed for the minimum version:** it uses
  `Retriever::retrieve_embedded`, `RetrievalTrace`, the store's accessors and the `Reranker`
  trait. Everything new is behind `--features research`.
- **Honest risks.** (1) "No category regresses by more than 1 point" means *no question lost*
  in categories of 10 questions, which only a non-displacing slot policy can guarantee.
  (2) Bridges that go through a *description* ("the Norwegian office") instead of a shared name
  won't be bridged without an LLM. (3) The association split doesn't exist yet. How much the
  method gains depends on how its questions are written, so they must be written
  independently of this design.
- **Order of work:** S0 baseline and oracles (days) → S1 entity bridge at query time (2–3 days).
  If S1 can't reach +10 points on dev, nothing later in this design is likely to rescue the
  recall bar, and we say so.

---

## 1. What the success bar actually demands

The bar (design doc): ≥ +10 points absolute multi-hop recall@5 on dev, confirmed on a sealed
test split; no category regressing by more than 1 point; < 100 ms added latency; laptop CPU;
~100k chunks; no LLM required.

**Slot arithmetic.** "Both evidence spans in the top 5." When the plain retriever already has A
in its top 3 (the usual case: A shares the question's words), getting B into *one* slot is
enough. One association slot is therefore sufficient for 2-hop bridge questions. A second slot
would help 3-hop questions and doubles the risk of displacing a gold hit.

**Where gold hits sit today.** In all four v0.7 final retrieval runs (dev and test, plain and
scaled, `eval/results/v0.7-final.md`), the hit@1, hit@5 and MRR values of every category
admit only rank combinations without a rank-5 gold hit. For example:

- dev paraphrase: hit@1 0.6, MRR 0.758, which fits ranks {1×6, 2, 2, 3, 4};
- test paraphrase: hit@1 0.5, MRR 0.733, which fits {1×5, 2, 2, 2, 2, 3};
- test scaled paraphrase: hit@1 0.4, hit@5 0.7, MRR 0.533, which fits {1×4, 2, 2, 3} with 3 misses.

The last slot is the cheapest one to give away. Ranks 3 and 4 are not free.

**The 1-point rule is zero-tolerance in practice.** The v0.7 categories have 4 to 20
questions, so a single lost question costs 5 to 25 points. The design must therefore be
non-displacing for single-hop questions *in fact*, not just on average. Two mechanisms do that:
a guard on how much of the query is left unexplained (G2 below) and a protected last slot. The
plan also adds an arm that never displaces anything (P0) as a reference.

**Latency accounting.** The harness runs one `sage` process per query. Two numbers get reported:
the in-process delta of `elapsed_ms` (the cube adds its own time to `RetrievalResult.elapsed_ms`)
and the wall-clock delta, which also includes loading `cube.bin`. Both must stay under 100 ms.

**Sample size.** +10 points on 60 multi-hop questions is 6 net questions. Report paired
wins/losses and an exact McNemar p-value alongside the bar (section 13). The bar itself stays
as written.

---

## 2. Invariants

1. The knowledge store is the source of truth. Every hit, summary sentence, link and
   contradiction resolves to a chunk id that exists in the store, and summary sentences to byte
   ranges of that chunk's text. Unresolvable pointers are dropped at load and never shown.
2. **Dreaming never writes `knowledge.bin`** (test: hash before and after). Explicit user
   signals still go to `MemoryMeta` through the existing write paths (`remember`,
   `learn --important`). Everything derived (affect, strength, links, summaries) lives in
   `cube.bin`.
3. The cube never changes `RetrievalResult.confidence`, so abstention behaves exactly as in v0.7.
4. With `--cube` and no gated association, the output is identical to plain search: same hits,
   order and scores (test over all dev queries).
5. No silent fallback. `--cube` with a missing or mismatched `cube.bin` is an error with a
   hint ("run `sage dream`"). A corrupt `cube.bin` is an error. The file is derived, so the
   hint says it can be deleted and rebuilt.
6. Deterministic: every random choice (SOM init and sampling, k-means, replay ε-sample) is
   seeded from `store.header().created_at`, so eval runs are reproducible.
7. Research build only (`#[cfg(feature = "research")]`). The default build is unchanged.

---

## 3. Architecture

```
                        knowledge.bin (truth)                         cube.bin (derived, pointers only)
                 ┌─────────────────────────────┐          ┌──────────────────────────────────────────────┐
 learn/remember─▶│ chunks, embeddings, MemoryMeta│◀─ids────│ NODE   id → node; affect, strength, flags     │
                 └──────────────┬──────────────┘          │ ENTS   entity strings, df/sdf, aliases        │
                                │                         │ POST   entity → nodes (CSR)                   │
 question ─▶ Retriever (v0.7, unchanged) ─▶ hits+logits   │ KNN    16 neighbours per node (+cos)          │
                                │                         │ LINK   verified links (dreamed)               │
                                ▼                         │ CELL   3D SOM lattice + octree, prototypes    │
                     cube::recall: seeds → 1-step spread ─│ SUMM   topic sheets = cited spans             │
                     → gate → last-slot merge, topic sheet│ CONT   contradictions / supersessions         │
                                                          │ AFFC   tone anchors per embedder              │
 sage dream ──▶ replay → propose → verify → consolidate ─▶└──────────────────────────────────────────────┘
               → contradictions → staleness → decay → report
```

### Options considered for "the map"

| option | neighbourhood fidelity | build at 100k | role here |
|---|---|---|---|
| chunk–entity bipartite graph | exact lexical identity (not similarity) | 2–4 s | **recall path, primary**: the bridges |
| kNN graph, 16 neighbours (IVF build / exact) | ≈0.9 recall@16 (IVF, to be measured) / exact | 8–15 s / 80–160 s | recall path, semantic edges; dreaming candidates |
| 3D batch SOM 16³ + octree to 256³ | low to moderate: 384 → 3 dims (measured in O4) | 25–40 s | map, unnamed regions, affect halo, IVF codebook; recall only as an ablation arm |
| growing neural gas | a prototype graph with no lattice coordinates | like SOM, more parameters | rejected: no 3D position without a second embedding step |
| octree over a 3D projection (PCA-3, random) | poor: 3 linear directions of 384 | < 1 s | rejected; UMAP isn't in the dependencies and is costly |

The kNN graph is exact by construction. Any 3D map is a lossy picture of it. A 3D lattice
keeps more neighbourhood structure than a 2D one, but both keep far less than the graph. That
is why the map isn't on the recall path by default. The claim "position means meaning" will be
reported with its measured number (O4).

---

## 4. Data structures and sizes at 100k chunks

Assumptions: N = 100,000 chunks, d = 384 (BGE-small), 8 distinct entities per chunk on
average (range 4–12), M = 150,000 distinct entity strings, k = 16 neighbours. The cube has its
own **node index** `0..n` (`u32`) with a `node_ids: Vec<u64>` table. Edges use node indices,
never store rows, because store rows shift whenever a source is removed (`remove_rows_of`
compacts). At load, `node_row[n] = store.row_of(node_ids[n])` (`u32::MAX` = tombstone).

| section | layout | bytes/unit | at 100k |
|---|---|---|---|
| NODE | `id u64, cell u32, pos [u8;3], flags u8, valence i8, arousal u8, novelty u8, use_imp u8, strength u16 (fixed point), half_life_days u16, last_replayed u32, last_used u32` | 32 / node | 3.2 MB |
| ENTS | UTF-8 arena (sorted by normalised form, ~14 B) + `offsets u32` + `{df u32, sdf u32, kind u8, flags u8, pad u16}` | ~30 / entity | 4.5 MB |
| ENTS aliases | `(alias_id u32, canonical_id u32)` | 8 / alias | ≤ 0.4 MB |
| POST | entity → node CSR: `offsets u32[M+1]`, `nodes u32[P]` (high bit = from title/heading only) | 4 / posting | 3.8 MB (P = 800k) |
| KNN | `nbr u32[n·16]`, `cos u16[n·16]` (fixed point, cos·65535 clamped at 0) | 96 / node | 9.6 MB |
| LINK | `{a u32, b u32, kind u8, verify u8, uses u16, entity u32, score f32, created u32, confirmed u32, strength f32}` | 32 / link | ≤ 6.4 MB (cap: 2 per node on average) |
| CELL | ≤ 8,192 cells: prototype `f32[384]` + `{parent u32, first_child u32, coord [u16;3], level u8, flags u8, n u32, strength f32, halo [f32;4], pad}` + member CSR | ~1.6 KB / cell | ≤ 13.4 MB (3.6 MB with i8 prototypes) |
| SUMM | ≤ 2,000 sheets: `{key, kind, title, spans [(node u32, start u32, len u32, score f32)] ≤ 12, centroid f32[384], built_at, store_updated_at}` (+ optional LLM text) | ~1.75 KB | 3.5 MB (+ ≤ 2 MB) |
| CONT | `{old u32, new u32, entity u32, key u64, span_old (u32,u16), span_new (u32,u16), kind u8, cue u8, status u8}` | 40 | ≤ 0.4 MB |
| REJ | hashes of pairs rejected in verification (with dream number) | 8 | ≤ 1.6 MB |
| AFFC | per embedder: `v_val, v_ar f32[384]`, corpus mean/sd, calibration ρ | – | 3 KB |
| **total on disk** | | | **≈ 30–47 MB** |

At query time only NODE, ENTS, POST, KNN, LINK, CONT and the SUMM titles and spans are loaded
(per-section directory, section 9). The prototypes (CELL) are skipped. Runtime additions are
the node → entity inverse CSR (3.6 MB, rebuilt at load) and `node_row`/`row_node` (0.8 MB).
**About 35 MB resident**, against about 260 MB for `knowledge.bin` at 100k (the scaled dev
store is 46.0 MB for 17,455 chunks, 2.6 KB per chunk) plus the BM25 index and the two models.

The cube stores **pointers, not copies**. The only text it holds is entity strings (index keys),
summary titles and, optionally, LLM-rewritten summary text, every sentence of which cites spans.

---

## 5. Building the cube: placement and learning

### 5.1 Nodes and reconciliation (every load)

`cube.bin` records the store it was built from: `store_created_at`, `store_updated_at`,
`embedder_id`, `dim`, `n_chunks`, and an id digest (xor-fold of `splitmix64(id)`).

- `created_at`, `embedder_id` or `dim` differs: the cube belongs to another store or embedding
  space, so error with a hint (`sage dream --rebuild`).
- `updated_at` differs: **reconcile in memory**.
  - Nodes whose ids are gone get tombstoned. Their edges are ignored and garbage-collected at
    the next dream.
  - Chunks not in the cube become *new nodes*, and their entities are extracted (one pass over
    their text plus a lookup in the sorted entity arena; ~0.1 ms per chunk). Entity bridging
    is the main recall path, so freshly learned material takes part in it immediately, with
    no dream needed ("learn instantly").
  - New nodes get no kNN rows or cells at load. A blocked scan of 100 new rows against 100k is
    3.8·10⁹ MAC, about 160 ms at the measured 24 GMAC/s, which would break the latency budget.
    The next dream computes them.
  - The one exception is new `note:` sources (≤ 20): they get an on-the-fly neighbour scan for
    the correction check in 7.5 (≤ 50 ms in total).
  - When more than 2,000 chunks are new, the CLI says "the cube is N chunks behind; run
    `sage dream`".
  - The reconciled state isn't written: only `sage dream` writes `cube.bin`.

### 5.2 Entity extraction (no model)

Two passes over chunk text, title and heading path (the same fields the BM25 index uses), in
parallel over chunks with rayon:

1. **Case statistics.** For each lower-cased word, count capitalised occurrences that are *not*
   sentence-initial and lower-case occurrences. Case ratio = capitalised / (capitalised + lower).
2. **Candidates per chunk**, with byte offsets:
   - *Capitalised spans:* maximal runs of capitalised words, allowing `of`, `the`, `de`, `van`,
     `von`, `da`, `&` inside, at most 5 words ("Project Kestrel", "Maria Okafor",
     "Northline Clearing"). A one-word span at the start of a sentence counts only if its case
     ratio is ≥ 0.8.
   - *Identifiers:* tokens with both letters and digits (`KST-409`, `v2.3`, `PTG-E409`),
     dotted quads, `NNNN/tcp`, numbers of ≥ 3 digits that aren't years (kind `Number`, weight
     ×0.5).
   - *Header entities* from the title and heading path, flagged "header" (doc-level, weight ×0.7).
3. **Normalise:** NFKC, lower case, strip a trailing possessive `'s`/`’s`, collapse whitespace.
4. **Stop entities:** months, weekdays, single letters, Roman numerals, `Chapter`/`Part`/`Book`
   headings, Gutenberg boilerplate (`project gutenberg`, `gutenberg`), and any entity with
   sdf (number of distinct sources) > max(50, 2% of sources).
5. **Aliases**, built during dreams from corpus-wide counts: for a multi-word entity, its last
   word ("Okafor") and the span without a leading common noun ("Project Kestrel" → "Kestrel")
   become aliases *only if the alias maps to exactly one multi-word entity*. Shared first
   names are never aliased. The dev split has "Maria Okafor" and "Maria Lindqvist" on purpose,
   so "Maria" stays ambiguous.

**Measured on the existing dev split** (a crude regex version over the 14 non-PDF documents,
`/tmp/sage-r1-eng/ents.py`): 475 entity strings, 40 shared by ≥ 2 documents. About 22 of the
40 are real names:

- people: Maria Okafor, Jun Takeda, Desmond Achterberg, Gareth Lyle, Tomas Brennan, Maria
  Lindqvist, Aisha Rahimi, Benedikt Saar, Hollis Grant;
- organisations and systems: Northline Clearing, Ardent Pay, Kestrel API, Flink;
- places: Szeged, Dublin.

About 15 are generic capitalised words ("api", "both", "new", "weekly", "security", "data").
There is also one **coincidental collision**: "Wren" is a fraud service in
`kestrel-runbook.md` and a 9-year-old in `azores-lisbon-itinerary.md`. Three conclusions:

- the case-ratio filter and the stop rules are needed;
- link verification is needed;
- the current dev documents bridge mostly *within* a project family (kestrel-*, ptarmigan-*),
  so the new split must also bridge unrelated documents.

### 5.3 kNN graph (16 neighbours, cosine)

- **First build: IVF through the SOM codebook.** Each node's candidates are the members of
  its 32 nearest top-level cells in 384-d (cell adjacency on the lattice plays no part). That
  is about 100k × (4,096 + ~800) dots ≈ 1.9·10¹¹ multiply-adds (MAC), **8–15 s**. Recall@16
  against exact is measured on a 1,000-node sample and must be ≥ 0.9; otherwise use nprobe 64.
- **Exact (option, and the reference for the recall measurement):** tiled all-pairs with the
  store's 8-accumulator `dot`, using symmetry: 1.9·10¹² MAC. Measured throughput 24 GMAC/s
  (below), so **≈ 80 s** (160 s without symmetry).
- **Incremental:** new nodes are scanned against everything. This is the same scan as
  `KnowledgeStore::novelty_against_others`, about 1.6 s per 1,000 new chunks. An existing
  node's list is updated when a new node beats its 16th neighbour.
- Same-source neighbours are kept but flagged, since the recall path wants cross-document edges.

### 5.4 The 3D map: batch SOM and octree

- **Lattice side** `L = clamp(round(cbrt(N / 24)), 6, 16)`: about 24 chunks per cell (100k → 16,
  17k → 9).
- **Initialisation:** linear, along the top 3 principal components (power iteration on the
  384×384 covariance, ~1 s), so training is deterministic and converges fast. Prototypes are
  unit-normalised (a cosine SOM).
- **Batch SOM:** 20 epochs on a seeded sample of ≤ 20,000 chunks. σ decays from L/2 to 0.75.
  Each epoch:
  1. BMU per sample (blocked dots, 3.1·10¹⁰ MAC ≈ 1.3 s);
  2. per-cell sums S_c and counts n_c;
  3. W_j = Σ_c h(j,c)·S_c / Σ_c h(j,c)·n_c, with a separable Gaussian h on the lattice
     (three 1-D passes, ~75M MAC);
  4. renormalise.

  Then assign all N chunks (1.6·10¹¹ MAC ≈ 7 s).
- **Octree:** a leaf with > 64 members splits into 8 children by seeded k-means (k-means++
  init, 10 iterations). Children take octants by the sign of their centroid's projection on
  the parent's 3 local principal axes, so position keeps meaning locally. Depth ≤ 4 gives a
  16·2⁴ = 256 address range per axis. `pos` is the leaf's coordinate scaled to 0..255.
- **Placement of new chunks:** descend BMUs through the levels (4,096 + 8 dots each). This
  happens during dreams, and at load only with `--cube-arm cell`, the one mode that loads
  the prototypes.
- **Retraining** (during a dream) when N has grown > 25% since training or the mean
  quantisation error has risen > 10%: warm start from the current prototypes, σ₀ = 2,
  5 epochs (~10 s), so positions stay mostly stable. The share of nodes that moved cell is
  reported.
- **Quality metrics** recorded in `cube.bin` and shown by `sage cube status`: quantisation
  error, topographic error, and **neighbourhood preservation**, the share of a node's 10
  exact neighbours that lie in its cell or the 26 cells around it (1,000-node sample).

### 5.5 Learning from use (Hebbian, derived state only)

- An association hit whose answer cites both it and its seed: that link gets `uses += 1`, its
  strength is reset to 1 and it is marked `confirmed`.
- An answer rated bad: each link used in it is halved and flagged. The cited chunks get blame
  (section 8).
- Neither changes the store. Both are read from the access log and the feedback log during
  dreams.

---

## 6. Recall (query time) and how it combines with the v0.7 retriever

### 6.1 Integration without touching the product retriever

```rust
// src/cube/recall.rs (research), called from Sage::search_cube in src/app/cube.rs
let qemb = embedder.embed_query(query)?;                         // as Retriever does
let trace = retriever.retrieve_embedded(query, Some(&qemb), &ro)?;  // v0.7, unchanged
let t0 = Instant::now();
let out = cube.expand_and_merge(store, retriever.lexical_index(), reranker, query, &qemb, trace, &copts)?;
out.result.elapsed_ms += t0.elapsed().as_millis() as u64;        // cube time is counted
```

Everything needed is public: `RetrievalTrace.result.hits` with `rerank_score` (logits) and
`relevance`, `KnowledgeStore::{embedding, chunk, row_of, source_title}`,
`LexicalIndex::query_terms` (IDF), `lexical::for_each_term` (the same tokenizer), and
`Reranker::score`. `cos(q, b)` for an arbitrary candidate is one `dot` with the normalised query
(≤ 2,400 candidates ≈ 0.9M MAC < 0.5 ms), so the retriever's internal dense vector isn't
needed. `Sage::search_cube` sits in a child module `src/app/cube.rs`, which can reach the
private `loaded()`, `embedder()` and `reranker()`.

**Touch points in product files**, each behaviour-preserving or behind
`#[cfg(feature = "research")]`:

1. `knowledge/mod.rs`: `mod vecmath` → `pub(crate) mod vecmath`, so `cube` can use `dot` and
   `l2_normalize`.
2. A `knowledge::fileio` module holding the store's atomic-save and checksum helpers
   (section 9).
3. In `app.rs`: `#[cfg(feature = "research")] mod cube;`; one gated line in `Sage::commit` that
   copies the access-log text into `cube.inbox.jsonl` before folding (7.1); a gated
   `answer_id` in access-log lines (`fold_access_log` ignores unknown fields); and
   `last_answer.json` written by research-build `ask`.
4. CLI flags and subcommands in `src/bin/sage.rs`, gated.

(The only reason to split `Retriever::run` into a stage before reranking and a stage after it
would be option B in 6.4, batching the optional pair check with the head's reranking. That
would be a pure refactor with an equality test on every dev query. It isn't needed for the
minimum version.)

### 6.2 Seeds and one step of spreading activation

```
Q        = lexical_index.query_terms(query)               // unique terms with IDF
seeds    = hits[0..3] with rerank logit ≥ L_seed (0.0, i.e. relevance ≥ medium)
covered  = ∪ terms(s) over seeds                          // text + title + heading terms
U        = Σ_{t∈Q, t∉covered} idf(t) / Σ_{t∈Q} idf(t)     // share of the question left unexplained
if U < U_min (0.15): no association (single-hop guard G2)

for s in seeds:  a0(s) = sigmoid(logit_s)
  entity edges:  for e in ents(s) with e ∉ Q (not all of e's tokens are query terms),
                 df(e) ≤ 64, kind ≠ Number or df(e) ≤ 8:          ≤ 12 per seed, by idf
                   for b in post(e) (≤ 64):  a1[b] += a0(s) · 1.0 · w(e)
                   w(e) = idf(e)/idf_max · (0.7 if header-only in s or b)
  knn edges:     for (b, c) in knn(s) with c ≥ 0.80:          a1[b] += a0(s) · 0.5 · c
  dream links:   for (b, l) in links(s), verified:            a1[b] += a0(s) · 1.2 · l.strength
  (lattice arm, ablation only: members of s's cell and its 26 neighbours,
                 a1[b] += a0(s) · 0.3 · h(d_lattice) · cos(s,b))
  record via[b] = the strongest contributing (seed, edge, entity)

for each candidate b (≤ 2,400; text tokenised only for the 300 best by a1):
  resid(b) = Σ_{t∈Q, t∉covered, t∈terms(b)} idf(t) / Σ_{t∈Q, t∉covered} idf(t)
  zc(b)    = clamp((cos(q,b) − μ_q) / σ_q, 0, 3) / 3   // μ_q, σ_q from a fixed 1,000-row sample
  score(b) = a1[b] · (0.5 + resid(b)) · (0.5 + 0.5·zc(b)) · (1 + γ·prior(b)),   γ = 0.1
```

Bounded work: ≤ 3 × 12 × 64 = 2,304 entity touches, plus 48 kNN and the dream links.
**Estimated 2–5 ms at 100k**, independent of store size apart from the df cap.

2-hop spreading (b → c) is available behind `--cube-hops 2` with decay 0.5. It is off by
default because the split's questions are 2-hop.

### 6.3 The gate (all conditions must hold)

| | condition | default (tuned on dev) |
|---|---|---|
| G1 | the seed is in the top 3 and its logit ≥ `L_seed` | 0.0 |
| G2 | unexplained query mass U ≥ `U_min` | 0.15 |
| G3 | b is from another source than its seed, isn't a hit, isn't a near duplicate of one (Jaccard > 0.6), and isn't superseded | – |
| G4 | the evidence is literal: the bridge entity occurs (word-bounded, case-insensitive, or as an unambiguous alias) in the seed's *and* in b's text or header, **or** the edge is a verified dream link. kNN-only edges need cos(s,b) ≥ 0.85 *and* resid ≥ 0.3 | – |
| G5 | resid(b) ≥ `R_min` **or** zc(b) ≥ `Z_min` | 0.2 / 0.5 |
| G6 | score(b) ≥ θ | tuned |
| G7 | *optional* pair check: logit(q, seed sentence containing e ⊕ b) − logit(q, seed) ≥ δ. The seed sentence is ≤ 60 tokens and b ≤ 300, so the pair fits the reranker's 512-token window | off unless it earns ≥ 3 points |

Thresholds are tuned on assoc-dev plus the v0.7 dev split. The objective is the multi-hop gain
**subject to zero displaced gold hits** on every single-hop question (5-fold CV over questions,
reported).

### 6.4 Merging: slot policies

- **P1 (default): last slot.** If there are fewer than k hits, b* is appended. Otherwise b*
  replaces `hits[k−1]` only if that hit's rerank logit < 0 (relevance `low` or `none`, or
  unjudged). Otherwise b* goes to `related` (not counted).
- P0 (reference arm): never insert. b* goes to `related` only. Regression-free by construction.
- P2 (ablation): replace the lowest-ranked hit whose source already appears higher in the list
  (redundant source), if its logit < 0.
- 2 slots (ablation): the last two, for 3-hop questions.
- Option B (latency ablation): seeds come from the fused head *before* reranking, so the G7
  pair goes into the same parallel run as the head's 10 pairs.

The inserted `Hit` is built from the store chunk:

- `dense_score = cos(q,b)`;
- `rerank_score` = the G7 logit when computed;
- `score = min(score above) − 1e-3`, which keeps the list monotone;
- `relevance = min(seed relevance, Medium)`.

`RetrievalResult.confidence` is **not** recomputed.

### 6.5 Corrections win; priors are tiebreakers

- **Supersession** (from the CONT section, section 7.5; only `verified` records with a
  direction). If both the old chunk and the new one are in the hits and the new one ranks
  lower, move it to just above the old one. If only the old one is a hit and the record's
  confidence is `high` (a correction cue such as "changed to", "now", "no longer", or the new
  chunk is a `remember`ed note), insert the new one directly above the old one, which drops the
  last hit. The old hit is annotated `superseded_by`. This is the one place where the cube may
  reorder by something other than relevance, as the north star requires ("corrections win").
- **Prior tiebreak:** one bubble pass over adjacent hits whose rerank logits differ by < 0.1
  (or which are both unjudged with fused scores within 0.01). Swap when prior(b) > prior(a) + 0.1,
  where prior = 0.6·importance_eff + 0.25·novelty + 0.15·use_recency (section 8). A superseded
  chunk has prior 0. The prior can't move a hit by more than one position, and can't move it
  across any logit gap ≥ 0.1.

### 6.6 Topic queries ("what do you know about X?")

- **Intent**, case-insensitive:
  - `^(what|everything) do (you|i) know about (.+?)\??$`
  - `^tell me (everything )?about (.+)$`
  - `^(summari[sz]e|overview of|give me an overview of|recap) (.+)$`
  - otherwise: the query minus stopwords equals an entity or alias with sdf ≥ 2.
- **Lookup:** binary search of the normalised topic string in the sorted entity arena, then
  aliases. If neither matches: BM25 over the summary titles and sentences, plus cosine with the
  summary centroids. A summary counts only if cos ≥ 0.6 *and* BM25 coverage ≥ 0.5.
- **Output:** the `TopicSheet` (≤ 12 sentences, each with its `[n]` citation to a store chunk
  and byte range) is returned in `cube.topic`. `ask --cube` answers from it:
  - extractive: the sentences in order, numbered citations;
  - with an LLM: the sheet's spans become the numbered sources of the grounded prompt.

  The plain hits remain in `hits`.

### 6.7 Output contract

`CubeResult { result: RetrievalResult, associations: Vec<Association>, related: Vec<Hit>,
superseded: Vec<(u64 /*old*/, u64 /*new*/)>, topic: Option<TopicSheet>, cube_ms: u32 }`. Here
`Association = { rank, chunk_id, seed_chunk_id, via: Entity|Knn|Link|Cell, entity: Option<String>,
score, gate: GateTrace }`.

`Hit` (a shared contract type) is unchanged. `--json` adds a `"cube"` object next to the usual
`search_json` fields. The harness keeps reading `hits[].text`, so an inserted association
counts like any hit.

---

## 7. Dreaming (`sage dream`)

Phases run in order. Each has a share of `--budget-secs` (default 120) and checks the clock
between batches, stopping at a consistent point. The cube lock (`cube.bin.lock`, via
`WriteLock::try_acquire`) is held throughout. The store is read once: its atomic rename
guarantees a consistent snapshot, and its write lock isn't taken, so `learn` and `remember`
keep working. If the store changes during a dream, the next dream reconciles.

### 7.1 Inbox

- **Co-citation.** In the research build, `Sage::commit` appends the access-log text it is
  about to fold to `cube.inbox.jsonl`; folding into `MemoryMeta` loses which chunks were cited
  *together*. Each access line gets an `answer_id`.
- **Feedback.** `sage rate good|bad` appends `{answer_id, rating, at}` to `feedback.jsonl`
  (the cited ids come from `last_answer.json`, written by research-build `ask`).
- The dream consumes both under the cube lock: rename to `.consumed`, then delete after the save.

### 7.2 Replay selection

```
priority(c) = 0.35·importance_eff(c) + 0.20·arousal(c) + 0.15·novelty(c)
            + 0.20·use_recency(c)    + 0.10·(1 − min(1, verified_links(c)/4))
replay set  = every node new since the last dream ("sleep after learning")
            ∪ top B by priority (B = 5,000)
            ∪ a seeded uniform 10% sample of B (coverage)
```

Replaying a chunk means asking "what else that I know relates to this?" (propose, then verify)
and then: `strength ← strength + 0.2·(1 − strength)`, `last_replayed = now`.

### 7.3 Link proposal and verification against the store

Proposals for a replayed node c, cross-source only:

- **entity:** b ∈ post(e) for e ∈ ents(c), 2 ≤ sdf(e), df(e) ≤ 64;
- **kNN:** b ∈ knn(c) with cos ≥ 0.80;
- **co-citation:** b co-cited with c in ≥ 1 answer not rated bad;
- **alias:** like entity, through the alias table.

Keep the best 8 per node by `idf(e) + cos(c,b) + 0.5·cocites`, skipping pairs in REJ from the
last 3 dreams.

Verification (the `verify` bitmask records which checks passed):

| check | what | cost |
|---|---|---|
| V1 literal | the entity (or unambiguous alias) occurs word-bounded in both texts or headers; for kNN-only proposals, a shared rare term (idf ≥ 6) | µs |
| V2 specific | not a stop entity, df ≤ 64, not ambiguous (an alias with 2 or more expansions fails) | µs |
| V3 context | the cross-encoder scores (c's sentence containing e as the query, b's text) with logit ≥ −1.6 (the calibrated `low` boundary). This rejects coincidental collisions like "Wren" | ~37 ms/pair (measured in v0.7 tuning: 10 pairs 372 ms in sequence, 232 ms in parallel) |
| V4 corroboration | ≥ 2 independent proposers (entity + kNN, entity + co-citation, …) | µs |
| V5 (`--llm`, optional) | "Do both passages refer to the same ⟨e⟩? Answer yes/no and quote the words in each that show it." Accepted only if yes *and* both quotes are substrings of the respective texts | LLM call |

Accept if V1 ∧ V2 ∧ (V3 ∨ V4) (and V5 when enabled and reachable). Accepted pairs become
LINK records (`kind`, `entity`, `score` = V3 logit, `created`, `confirmed`). Rejected pairs go
to REJ. At most 2,000 V3 calls per dream (10–20 s with 8 threads). A link to a superseded chunk
is redirected to its superseder.

The deliverable "while you were away I connected X and Y" comes from new links whose two
sources weren't linked before, ranked by `score × importance`.

### 7.4 Consolidation: topic sheets with citations

Topics, best first by `Σ importance + df·idf`, at most 2,000:

- **entity hubs:** sdf ≥ 2, or df ≥ 3 with df ≤ 200, kind ∈ {Name, Header, Identifier};
- **dense cells:** leaves with ≥ 12 members from ≥ 2 sources. Their title is the top 3 terms
  by c-TF-IDF.

For each topic:

1. Members: up to 200 chunks, by `a1`-style centrality (links within the topic plus importance).
2. Sentences: split with the chunker's sentence splitter. For entity topics, keep sentences
   mentioning e. Drop superseded sentences.
3. score(s) = Σ_{w∈s} tfidf_topic(w) / √len(s) + 0.5·[s holds a value: number, date, ID,
   port] + 0.3·importance(chunk).
4. Greedy MMR selection: ≤ 12 sentences, λ = 0.5 on token Jaccard, ≤ 3 per chunk, at least 2
   sources when available.
5. Store the spans `(node, byte_start, byte_len)`, the title and the **centroid** (normalised,
   score-weighted mean of the member chunks' stored embeddings). The centroid costs no embedder
   call. Embedding 2,000 sheets with BGE-small would cost about 60 s at the measured learn rate
   of about 30 ms per chunk.
6. If a contradiction with a direction touches the topic, show the current value with
   "(previously X [n])", both cited.
7. `--llm`: rewrite into ≤ 6 sentences citing `[n]`. Each output sentence must cite at least one
   span, and every number, ID and capitalised token in it must occur in a cited span;
   otherwise the sentence is dropped. The extractive sheet is always kept as the fallback the
   report shows.

A sheet whose member ids vanished is marked stale and rebuilt at the next dream. At query time
unresolvable spans are simply dropped.

### 7.5 Contradictions and staleness

**Value slots.** For every sentence (new nodes, or every node on `--rebuild`):

- values = tokens of type port (`\d{2,5}(/tcp|/udp)?` in a port context), version, date, time,
  money, number with a unit, or identifier;
- skip sentences with 0 values or more than 3.

The key of each value is:

- the entity ids in the sentence and in its chunk's header;
- the attribute words (content words within ±4 tokens of the value, with plural `s` stripped);
- the value type.

The heading path is part of the header, so "Service X > Staging: port 8080" and
"Service Y > Staging: port 8090" have different keys. The dev split plants exactly this trap.

**Candidate contradiction** between sentences from different chunks: same key bucket, context
Jaccard ≥ 0.6, the same value type with different normalised values, **and every other
identifier token equal (exactly one differing slot)**. The single-slot rule rejects templated
facts: "Version 2.2 was released on 17 June" and "Version 2.3 was released on 22 September"
differ in two slots.

**Direction.**

- `new` is the more recent `learned_at`, if the newer sentence carries a correction cue or is a
  `note:` source. Confidence is `high` with a cue and `medium` without.
- With equal `learned_at`, or no cue and different documents, the status is `Conflict` (no
  direction): it is reported and never used for ranking.
- Optional check: reranker logit(s_old, s_new) ≥ 0, meaning they are about the same thing.

**Staleness.** For every file source:

- `stat` the path. If it is missing, report "gone".
- If mtime > `learned_at`, hash the file. If the hash differs from `content_hash`, report
  "changed on disk; run `sage learn <path>`".

`note:` and `legacy:` sources are skipped. Report only: re-learning replaces chunks, and that
is the store's job.

**New notes between dreams.** At reconciliation, a new note's value sentences are compared
against the chunks reachable through its entities and its 16 on-the-fly neighbours. That is
one memory-bound scan: about 15 ms for one note (measured scan time at 100k) and ≤ 50 ms for
20 as a blocked scan. Beyond 20 new notes, the check waits for the next dream. A
`sage remember "the gateway port changed to 9443"` is therefore a correction immediately,
without a dream.

### 7.6 Decay (derived state only, nothing is forgotten)

- **Use-derived importance:**
  `importance_eff = clamp(explicit + Σ_uses 0.1·2^(−age/h) + 0.2·good − 0.3·bad, 0, 1)`.
  Here `explicit` is `MemoryMeta::importance` (remember 0.75, `--important` 1.0) and never
  decays: the user set it. h starts at 30 days and doubles at each cited use that comes ≥ 1 day
  after the previous one (spaced repetition), up to 2 years.
- **Links:** `strength ← strength · 2^(−Δt/90 d)` unless used or re-confirmed. Links below 0.2
  that haven't been confirmed in 3 dreams are pruned. They are derived and can be proposed again.
- **Cell strength** = the mean strength of its members. Activation is per query and never
  persisted (no priming in this design: it would make results depend on query history).

### 7.7 Report

`sage dream` prints the report and appends it to `dreams.jsonl`:

```
Dreamed for 74 s over 100,214 memories (612 new since the last dream).
Connected 37 memories across documents, e.g.:
  "Kestrel incident retro" ↔ "Kestrel runbook" through Northline Clearing (verified)
Summarised 41 topics (3 rebuilt because their sources changed).
Possible contradictions: 2
  port of the Kestrel gateway: 8443 (kestrel-runbook.md) → 9443 (note from 2026-12-01): the newer note wins
Changed on disk since learned: ~/notes/ptarmigan-project.md (run sage learn to update)
Skipped: 12 candidate links rejected by verification (e.g. "Wren": different meanings)
```

In the research build, the first `ask` or `chat` after a dream shows the unseen report once.

---

## 8. Affect

All values are derived from data the store already holds, and stored in NODE. They are never
written into `MemoryMeta` during research, which keeps invariant 2.

| signal | computation | range |
|---|---|---|
| novelty | `MemoryMeta::novelty` (1 − max cosine to other sources at insert time). `None` (migrated) → 0.5 | 0..1 |
| explicit importance | `MemoryMeta::importance` (remember 0.75, `--important` 1.0, `sage rate`) | 0..1 |
| use | cited ids from the access log and inbox, excluding answers rated bad; `use_recency = 2^(−days since last cited use / 30)` | 0..1 |
| importance_eff | section 7.6 | 0..1 |
| valence | `tanh(z/2)` with `z = (e_c·v_val − μ)/σ` over the corpus | −1..1 |
| arousal | `sigmoid((e_c·v_ar − μ)/σ)` | 0..1 |

**Tone directions.** About 32 anchor sentences per pole, written for SAGE and stored in the
source as constants, embedded once per embedder with `embed_documents` and cached in AFFC
(about 4 s).

- positive: "The launch went smoothly and everyone celebrated."
- negative: "The outage lost a day of customer data."
- high arousal: "Urgent: shut the system down immediately."
- low arousal: "Routine weekly check; nothing changed."

`v_val = normalise(mean(pos) − mean(neg))` and `v_ar = normalise(mean(high) − mean(low))`.
Per chunk this costs 2 dots, 77M MAC in total at 100k (< 0.1 s).

**Calibration.** A labelled set of 200 sentences, written for SAGE and including ops and
technical prose, rated 1–5 for valence and arousal. Fit μ and σ on the corpus and report
Spearman ρ on a held-out half. **If ρ < 0.3 for a dimension, that dimension is disabled and
reported as a negative result.** Expectation: BGE-small directions capture topic as much as
tone ("hospital" reads negative), so ρ will be modest (prediction 0.3–0.5 for valence, lower
for arousal).

**Halo:**

- a cell's halo is the mean (importance, valence, arousal, novelty) of its members;
- 2 diffusion steps over the 26 neighbours with λ = 0.2;
- a node's context affect = 0.8·own + 0.2·the halo of its cell.

**Roles** (as decided in the design doc):

- importance and novelty → the tiebreak prior (6.5) and γ in the association score (6.2);
- arousal → replay priority;
- the halo → the replay priority of a node's neighbours and the lattice ablation arm.

None of them can override a logit gap of ≥ 0.1, admit an association by themselves (they
scale score(b) by at most 10%), or change confidence.

---

## 9. Persistence: `cube.bin`

Same principles as `knowledge.bin` (`store.rs`): length-checked before allocating,
checksummed, atomic save. The helpers are shared by making `create_unique_temp`, `sync_dir`,
`resolve_store_target`, `Checksum` and the checksum reader/writer `pub(crate)` in a small
`knowledge::fileio` module (a refactor that doesn't change behaviour).

```text
offset  size     field
0       6        magic b"SAGECB"
6       4        format_version u32 LE (= 1)
10      8        header_len u64
18      …        bincode(CubeHeader { store_created_at, store_updated_at, store_len, id_digest,
                          embedder_id, dim, built_at, dreams, params: CubeParams, lattice_side })
…       4        n_sections u32
…       n·32     directory: { tag [u8;4], offset u64, len u64, checksum u64, pad u32 }
…       …        sections (flat little-endian arrays; strings as arena + offsets)
…       8        file checksum (every preceding byte)
```

- **Tags:** `NODE`, `ENTS`, `ALIA`, `POST`, `KNN_`, `LINK`, `CELL`, `CMEM`, `SUMM`, `CONT`,
  `REJ_`, `AFFC`, `STAT`. `STAT` holds the SOM and kNN quality metrics.
- **Per-section checksums** let `search --cube` read only the sections it needs (seek through
  the directory) and still verify everything it reads.
- **Unknown tags are skipped** (forward compatibility). A newer `format_version` gives the same
  message as the store does ("upgrade SAGE").
- **Writer:** only `sage dream` (and `sage cube rebuild`), holding `cube.bin.lock`. Readers
  don't lock (atomic rename).
- **Files** in `SAGE_HOME`: `cube.bin`, `cube.bin.lock`, `cube.inbox.jsonl`, `feedback.jsonl`,
  `last_answer.json`, `dreams.jsonl`. All paths come from `paths` and `Sage::home()`; nothing
  reads `SAGE_HOME` directly.
- **`sage forget`** doesn't touch the cube. The forgotten ids get tombstoned at the next load
  and garbage-collected at the next dream. Summaries citing them lose those spans immediately,
  because the pointers no longer resolve.

---

## 10. CLI and API (research build)

| command | behaviour |
|---|---|
| `sage dream [--budget-secs 120] [--rebuild] [--llm [--llm-budget 20]] [--dry-run] [--json]` | Runs section 7 and prints the report. `--rebuild` ignores the existing cube. `--llm` prints the same remote notice as `ask` when passages leave the machine. `--dry-run` writes nothing. Exit code 0 with "nothing to do" when the store is empty. |
| `sage search <q> --cube [--cube-slots 0\|1\|2] [--cube-arm entity,knn,link,cell] [--cube-hops 1\|2] [--cube-verify] [--json]` | Section 6. Without `cube.bin`: error with "run `sage dream`". Text output marks an association hit "(related through Northline Clearing)". |
| `sage ask <q> --cube [...]` | The same retrieval. Association hits become numbered sources. Topic questions are answered from the topic sheet. |
| `sage cube status [--json]` | Nodes, staleness, sizes, SOM and kNN quality metrics, number of links/sheets/contradictions, the last dream. |
| `sage cube topic <name>` | Prints a sheet with citations. |
| `sage cube links <source\|chunk-id>` | Verified links with their evidence. |
| `sage cube contradictions` | Open and resolved contradictions. |
| `sage cube explain <q> [--json]` | Seeds, candidates, edge evidence, every gate value. For tuning and oracle runs. |
| `sage cube export-map --out map.json` | Cells (coordinates, counts, halo, top terms) for a viewer. |
| `sage rate good\|bad` | Feedback on the last answer: credits or blames its *cited* chunks. Not `sage feedback`, which is the v0.6 NCA router's command. |

**Library API** (`src/app/cube.rs`, `impl Sage`):

- `search_cube(&self, q, &SearchOptions, &CubeOptions) -> Result<CubeResult, AppError>`
- `ask_cube(...) -> Result<(Answer, CubeResult), AppError>`
- `dream(&mut self, &DreamOptions) -> Result<DreamReport, AppError>`
- `topic(&self, name) -> Result<Option<TopicSheet>, AppError>`
- `cube_status(&self) -> CubeStatus`

The cube is loaded lazily in a `OnceLock`, like the store. MCP isn't changed in this research
phase. A `related` tool can come later if the cube graduates.

**Modules** (`src/cube/`), with lines-of-code estimates:

| module | content | ~LOC |
|---|---|---|
| `mod.rs` | `Cube`, `CubeError`, load and reconcile | 300 |
| `format.rs` | sections, directory, save | 350 |
| `entities.rs` | extractor, `EntityIndex`, aliases | 450 |
| `knn.rs` | IVF, exact tiled build, incremental update | 250 |
| `som.rs` | PCA init, batch SOM, octree, metrics | 400 |
| `recall.rs` | spreading, gate, merge, supersession, tiebreak | 400 |
| `topic.rs` | intent, lookup, sheet rendering | 200 |
| `dream.rs` | inbox, replay, propose and verify, consolidate, contradictions, staleness, decay, report | 900 |
| `affect.rs` | anchors, projection, calibration, halo | 200 |
| CLI | | 300 |
| harness | | 250 (Python) |

---

## 11. Cost model (laptop, 100k chunks)

**Measured micro-benchmark** (`/tmp/sage-r1-eng/bench.rs`, the store's 8-accumulator `dot`,
`rustc 1.99 -O`, default x86-64 target as the project builds it, i.e. no `target-cpu`, so SSE2;
i7-13700KF with **load average ~42** from another project):

- scanning 100,000 × 384 f32 against one vector: **14.5 ms** on 1 thread, 11.4 ms on 4 threads,
  14.7 ms on 8 threads (memory-bound under contention);
- tiled 2,048 × 100,000 pair dots: **24 GMAC/s** on 8 threads, 23 GMAC/s on 4.

Treat these as laptop-class figures, ±2×. The v0.7 perf test bounds 85k-chunk retrieval
(without query embedding) at < 100 ms.

### Memory

| | estimate |
|---|---|
| `cube.bin` on disk | 30–47 MB |
| resident for `search --cube` | ≈ 35 MB |
| resident for `dream` (peak) | ≈ 0.8 GB: store 0.26 GB + cube 0.05 GB + embedder and reranker runtimes 0.3–0.4 GB + buffers |

### Query latency added (per query, in process)

| step | cost |
|---|---|
| query embedding | 0 (shared with retrieval via `retrieve_embedded`) |
| seeds, entity, kNN and link expansion (≤ 2,400 candidates) | < 1 ms |
| cos(q, b) for the candidates, μ/σ sample | < 0.5 ms |
| tokenising the 300 best candidates for resid | 1–3 ms |
| gate, merge, supersession, tiebreak | < 0.5 ms |
| **total without G7** | **≈ 3–8 ms** |
| G7 pair check (1 reranker run, ≤ 512 tokens) | +25–80 ms (option A in sequence); ≈ +0–40 ms batched (option B) |
| topic lookup | < 1 ms |

**Per process:** loading the query-time sections (~30 MB) and the node → row map
(100k `row_of` lookups) plus the inverse CSR is **≈ 25–45 ms**. Reconciling new chunks adds
~0.1 ms per chunk, plus ≤ 50 ms when new notes need the correction check. That is small next
to the existing BM25 index build (≤ 1.5 s at 85k) but shows up in the wall-clock delta, so the
harness reports it separately.

### Dream at 100k (8 threads)

| phase | work | estimate |
|---|---|---|
| entity extraction (2 passes, ~60 MB of text) | | 2–4 s |
| kNN first build, IVF nprobe 32 | 1.9·10¹¹ MAC | 8–15 s |
| kNN exact (option) | 1.9·10¹² MAC | 80–160 s |
| SOM first training + assignment | 20×3.1·10¹⁰ + 1.6·10¹¹ MAC | 25–40 s |
| SOM warm retraining | | 8–12 s |
| octree splits | | 1–3 s |
| affect | 2×10⁵ dots, plus anchors once | < 0.1 s (+4 s once) |
| replay and proposals (≤ 5,500 nodes) | | < 1 s |
| verification (≤ 2,000 reranker runs) | | 10–20 s |
| contradictions (~1M sentences + ≤ 500 checks) | | 5–10 s |
| topic sheets (≤ 2,000, centroids are free) | | 2–5 s |
| staleness (stat per source) | | < 1 s |
| save | | 0.2–0.5 s |
| **first dream** | | **≈ 1.5–2.5 min** |
| **later dreams** (incremental, budget 120 s) | | **≈ 20–60 s** |

`--llm` adds 5–30 s per CPU-LLM call. It is limited by `--llm-budget` (default 20 calls), so
it adds minutes.

---

## 12. Failure modes and mitigations

| # | failure | consequence | mitigation | measured by |
|---|---|---|---|---|
| 1 | hub entities ("Elizabeth" in a novel, "API") | noisy candidates, false fires | df ≤ 64 and sdf caps, stop list, IDF weights | false-fire rate on the v0.7 categories |
| 2 | sentence-initial capitals ("However") | junk entities | case ratio ≥ 0.8 | entity precision on 200 sampled entities |
| 3 | ambiguous names (two Marias), coincidental collisions ("Wren") | wrong bridge | no ambiguous aliases, V3 context check, G4 literal evidence | association-negative category |
| 4 | association displaces a gold single-hop hit | category regression | G2 guard, last slot only, protect logit ≥ 0, P0 reference arm | per-question discordance on all categories |
| 5 | cube stale after learn or forget | dangling pointers, missing edges | id-based nodes, reconcile at load, tombstones, entity extraction for new chunks | test: learn, forget, re-learn, then search with `--cube` |
| 6 | re-learned document | its links are gone until the next dream | entities re-extracted at load, so bridging survives | association recall right after re-learning |
| 7 | false contradictions (templated facts, staging vs production) | wrong "superseded", a correct fact demoted | single differing slot, heading context, a direction only with a cue or a note, `Conflict` never ranks | contradiction precision on a labelled sample; correction category |
| 8 | summary pollution | summaries compete with real chunks | sheets aren't in the store and aren't hits; separate field | – |
| 9 | latency spikes | > 100 ms | hard caps (3 seeds, 12 entities, 64 postings, 2,400 candidates, 300 tokenised); G7 optional | p95 of `elapsed_ms` delta |
| 10 | embedder changed (`reindex`) | kNN, prototypes and anchors invalid | header check → error, `dream --rebuild` | test |
| 11 | runaway reinforcement (rich get richer) | popular chunks always win | priors are tiebreakers only, importance capped, use decays | salience and interference categories |
| 12 | LLM enrichment invents things | false summary or link | quote and substring check, every sentence cited, extractive fallback | sampled audit |
| 13 | privacy | passages leave the machine during a dream | `--llm` opt-in, same remote notice as `ask` | – |
| 14 | eval overfitting | the extractor gets tuned to dev names | split written independently, extractor frozen before test, test run once | – |
| 15 | the 1-point rule with n = 10 | the bar fails on a single question | P1 plus the guard; report discordance and McNemar; P0 as fallback claim | – |
| 16 | description bridges ("the Norwegian office") | not bridged without an LLM | kNN edges plus V3; report per subtype; don't claim it | multihop-description subtype |

---

## 13. Staged experiments, ablations and kill criteria

### Evaluation additions (written first, independently of this design)

**New split `assoc`** (dev in the repo, sealed test in `~/sage-eval-sealed/assoc-test/`, same
rules as `eval/README.md`): 20–24 new fictional documents that interlink naturally across
*unrelated* documents, not only within a project family. One third of the bridges use a full
name, one third an alias, surname or ID, and one third a description. The writer doesn't read
this design.

| category | n per split | metric |
|---|---|---|
| multihop-bridge (name / alias-ID / description) | 60 (20/20/20) | **recall@5 = every evidence group in the top 5**; partial@5; recall@10 (diagnostic); answer accuracy (qwen3.5:4b on CPU, and extractive) |
| multihop-comparison | 10 | same |
| topic | 15, each with 6–12 key facts across ≥ 2 documents | key-fact coverage in the answer; citation precision (the cited span contains the fact) |
| salience | 10 | hit@1 among near-equal memories, one marked important |
| correction | 10 (learn, then `remember` a correction) | new value in the top hit; old value flagged as superseded |
| association-negative | 10 (bridge-looking questions over coincidental collisions) | no collision chunk in the slot |

**Harness** (`eval/run_eval.py`):

- question fields `evidence_groups: [[...], [...]]` and `key_facts: [{fact, aliases}]`;
- `--dream`: run `sage dream --json` after learning (and after the v2 re-learn and the books),
  record the dream time;
- `--search-arg=--cube` already works;
- a paired comparison mode: per-question wins and losses between two result files, exact
  McNemar;
- latency: `elapsed_ms` delta and wall delta p50/p95, plus RSS.

`validate_split.py` checks that a question's evidence groups lie in different documents.

All v0.7 dev categories (and scaled) are rerun with `--cube` for regressions. The v0.7 test
split is run once at S8.

### Stages

| stage | what | arms / ablations | go / kill |
|---|---|---|---|
| **S0** baseline and oracles (no cube code beyond extraction) | plain v0.7 on assoc-dev: recall@5, @10, @20, @50 | **O1** share of bridge questions where A and B share an extracted entity absent from Q; **O2** B among A's 16/50 nearest neighbours; **O3** B's cell within A's cell or its 26 neighbours; **O4** neighbourhood preservation of the 3D SOM (10-NN recall within cell + 26) vs. 2D SOM vs. PCA-3 octree | If O1 and O2 are both < 30%, the +10 bar is out of reach by graph expansion on this split: stop and report. If plain recall@10 − recall@5 ≥ 10 points, the problem is slot allocation (note it). |
| **S1** entity bridge at query time (no dream) | section 6 with entity edges only | slots P0 / P1 / P2 / 2-slot; seeds fused vs. reranked; G7 on/off; entity kinds (names / + IDs / + header); **PRF baseline** (RM3-style second lexical pass from the top 3, same gate and slot): is the graph needed at all? | Continue if the best arm reaches ≥ +10 on dev with 0 lost questions elsewhere. If PRF matches it, ship PRF and say so. |
| **S2** + kNN edges | IVF graph | entity / kNN / both; IVF vs. exact (recall@16 of IVF) | kNN stays only if it adds ≥ 2 points without new losses |
| **S3** dreaming: verified links, aliases, co-citation | one `sage dream`, **no new input** | before vs. after the dream (the north-star claim "dreaming makes it measurably smarter"); verification on vs. off (link precision on 200 hand-labelled proposals); V3 vs. V4 vs. both; LLM V5 on/off | The claim is made only if after > before on dev and test. If the entity edges already did all the work, report "dreaming adds no recall; its value is the sheets and the contradictions". |
| **S4** the 3D cube | SOM + octree | lattice arm vs. kNN arm for association; halo on/off; L = 12/16; depth 2/4 | The lattice joins the recall path only if it beats kNN. Otherwise it stays as map and consolidation, with the O4 number reported. |
| **S5** consolidation | topic sheets | plain top 5 with LLM; **plain top 12 with LLM** (is a sheet better than more hits?); sheet extractive; sheet + LLM; entity hubs vs. cells | report coverage and citation precision |
| **S6** affect | priors and tone | priors on/off (importance, novelty, use, each alone); tone ρ on labelled data; replay priority with and without arousal under a small budget (which links get made first) | A dimension with ρ < 0.3 is dropped; a prior that changes no metric is dropped |
| **S7** scale and interference | 17k (books, plain and with the cube); 100k synthetic (`perf.rs`-style) for latency and memory; 100k real if ~100 more public-domain books can be fetched once into a sandbox (otherwise say that quality at 100k is unmeasured) | false-fire rate and recall of important memories vs. distractor size (1×, 3×, 10×) | latency p95 delta < 100 ms at 100k; no loss in recall of important memories |
| **S8** sealed test | the final configuration, once | – | the success bar |

### Statistics

- Every tuned threshold is reported with 5-fold cross-validation over dev questions.
- Every comparison is paired: wins, losses, exact McNemar p.
- Test is run once per milestone. Test text is never read (quiet mode).

### Predictions, registered before any code

- **S1:** +10 to +25 points multi-hop recall@5 on name and ID bridges, about +0 on description
  bridges; 0 lost questions with P1 on the v0.7 dev split (no rank-5 gold hits there); some
  risk on the scaled run.
- **S2:** kNN adds ≤ 3 points, mostly on description bridges, and adds false fires.
- **S3:** dream links add 0 to +5 points (through aliases). Unverified proposals have precision
  < 60%; verified ≥ 85%.
- **S4:** the lattice arm is no better than the kNN arm. 3D neighbourhood preservation
  (10-NN within cell + 26) is 0.3–0.5. The lattice won't join the recall path.
- **S5:** sheets raise key-fact coverage clearly over top 5, by less over top 12.
- **S6:** priors change ≤ 2 questions in total. Valence ρ 0.3–0.5, arousal lower.
- **Latency:** +3–8 ms in process without G7, +25–45 ms per process for loading.

Every prediction gets a "held / didn't hold" line in the results document.

---

## 14. Implementation order and tests

1. Shared atomic-save and checksum helpers (`knowledge::fileio`): a refactor; all store tests
   still pass.
2. `cube::{format, mod, entities}`, plus `sage cube explain` and an oracle binary
   (`required-features = ["research"]`) that computes O1–O3 from `questions.jsonl`.
   **S0 runs here.**
3. `cube::recall`, `Sage::search_cube`, `--cube`, harness additions. **S1.**
4. `cube::knn`. **S2.**
5. `cube::dream`: inbox, replay, propose and verify, contradictions, staleness, decay, report.
   **S3.**
6. `cube::som`. **S4.**
7. Topic sheets and topic intent. **S5.**
8. `cube::affect`, `sage rate`. **S6.**

Hermetic tests (HashEmbedder or `testing::BowEmbedder`, a scripted reranker, `HomeGuard`
sandboxes):

- dream doesn't change the bytes of `knowledge.bin`;
- every returned hit, span and link resolves in the store;
- `confidence` is identical with and without `--cube`;
- results are identical when no association passes the gate;
- dreams are deterministic for a given store;
- a corrupt or mismatched `cube.bin` is an error;
- reconciliation after learn, forget and re-learn;
- "Wren"-style collisions are rejected by V3;
- staging and production ports aren't a contradiction; "port changed to 9443" is;
- the single-slot rule holds on templated version lines;
- the topic sheet cites only spans that contain its sentences;
- caps bound the work, with a synthetic hub entity of df 10,000.

---

## 15. Open questions

- Will the assoc split's bridges be mostly name and ID bridges (the entity graph wins) or
  description bridges (it can't)? This decides whether the bar is reachable without an LLM.
  O1 answers it on dev before any ranking code exists.
- Is 1 slot of 5 the right product behaviour, or should association hits live only in
  `related` (P0) for users, and in the top 5 only for the eval? The design doc's metric
  needs the top 5. The product choice can wait for the numbers.
- Should derived affect eventually go into `MemoryMeta.valence`/`arousal` (computed at
  learn time, which is cheap) if the cube graduates? Not during research (invariant 2).
- 100k real-text quality needs more distractor text than the 20 books in `~/.sage/corpus`
  (17,455 chunks). Without it, 100k is a cost measurement only.
