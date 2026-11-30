# Memory Cube design: emergent dynamics on a topographic map

> **Appendix C to [`memory-cube-design.md`](memory-cube-design.md)**, kept as written. The
> synthesis takes its map discipline (measured placement, document centring, conductance,
> basins, halo), residual query and bounded prior. Where the two differ, the synthesis wins; its
> §2.2 lists what was changed and why.

Status: research proposal for branch `research/memory-cube` (based on v0.7). Nothing here is
implemented. All of it builds only with `--features research`. The brief is the "North star"
and "Research track: the Memory Cube" sections of
[`docs/v0.7-learning-design.md`](../v0.7-learning-design.md), including the decisions on
where affect comes from and on the success bar.

This document takes one angle: **emergent dynamics**. It asks what local,
cellular-automaton-style rules on a map where position means meaning (activation waves,
attractor basins as concepts, affect diffusion as an "emotional halo", self-organising
placement) can add to SAGE, and how to build them so that they are cheap, stable and
measurable. It also asks how to avoid repeating the v0.6 NCA failure.

## 0. Summary

- **What the cube is.** A 3D self-organising map of *pointers* into the exact knowledge
  store, plus a few fields on its occupied cells:
  - activation, which is transient and exists only during a query;
  - long-term strength;
  - an affect halo;
  - basin labels at three scales;
  - edge conductances.

  Verified long-range links between memories sit on top of the map. The cube never stores
  text or embeddings, and never writes `knowledge.bin`.
- **Recall.** The v0.7 retriever runs unchanged. If it has a confident hit, a 4-step,
  query-conditioned activation wave runs from those hits over the gated map and the links.
  Each candidate it surfaces is re-scored with exact features (cosine, BM25, a residual
  query, bridge terms). At most two associations are inserted into the top 5, and only into
  slots the retriever itself judged `Low`/`None`. The cube never changes `confidence`, so
  abstention behaviour is unchanged by construction. The added latency is a few
  milliseconds.
- **Dreaming (`sage dream`).** One dream runs these steps:
  1. sync with the store;
  2. re-place memories (incremental SOM training);
  3. update affect and strength;
  4. replay salient memories, prioritised by arousal, importance and novelty;
  5. propose cross-document links from the replay waves and from rare shared terms;
  6. verify those links against the store;
  7. find concepts as attractor basins of a smoothed density field (a watershed);
  8. write extractive, cited summaries per basin;
  9. flag contradictions and stale facts;
  10. decay cube-only structures;
  11. report what it found.

  No LLM is needed. If one is configured, it may verify links and polish summaries, and
  every sentence it writes is checked against its citations.
- **The honest core.** A cellular automaton on a lattice *is* message passing on a graph:
  the lattice graph. Nothing here is beyond a graph's expressive power. The useful question
  is which graph to use: the exact kNN graph of the 384-d embeddings, or a 3D lattice that a
  SOM has fitted to that space. The lattice gives:
  - coordinates: fields exist everywhere, including where a new memory or a query lands
    before it has any edges;
  - bounded degree: 26 neighbours, no hubs, fixed cost;
  - nested regions for free (Morton prefixes);
  - stability across dreams;
  - something a person can look at.

  It costs distortion: a 3D map cannot keep the embedding space's neighbourhoods. Hence one
  rule everywhere: **the map proposes; exact embeddings, the store and verification
  decide.**
- **What a pilot measured** (§2.3: 492 real chunks, dev docs plus 2 books):
  - a learned map keeps about 50% of each chunk's 10 nearest neighbours, while v0.6-style
    hash placement keeps 2%, exactly as random placement does;
  - a 2D map did as well as a 3D one;
  - 93% of map neighbours come from the chunk's own document;
  - cross-document "bridge" partners are rarely close, even in the exact embedding space
    (7% within the 10 nearest).

  So document-centred placement is the default, and verified links, not diffusion, carry
  cross-document association.
- **Prediction, stated before any experiment.** If the cube clears the multi-hop bar, most
  of the gain will come from *verified links and bridge terms*, not from map-local
  diffusion. The distinct value of the map is in consolidation (basins as summary units),
  the affect halo, and bounded cost. The experiment plan (§13) is built to falsify this
  either way. It includes graph and pseudo-relevance-feedback baselines, plus hash-placed
  and random-placed maps as negative controls. If the map adds nothing over a graph, we say
  so and ship the simpler thing.

## 1. What failed last time, and the rule each failure gives us

The v0.6 "knowledge grid" lives in `src/grid.rs`, `src/distributed_knowledge/` and
`src/knowledge_loop.rs`. These still compile, but they are off the v0.7 path. The NCA
predictor and the consolidation engine are behind `research`. They failed for structural
reasons, not for lack of tuning. Reading the code:

| # | What the code did | Why it could not work | Rule for the cube |
|---|---|---|---|
| F1 | **Hash placement.** `encoder::feature_to_position` hashes the whole quantised feature vector into `(x, y)`, and `write_knowledge` writes there, probing other hash positions on a collision. `knowledge_loop.rs` says "the encoder uses content-based hashing — similar content maps nearby". | A hash is built to scatter: similar vectors land on unrelated cells. Neighbourhoods were random, so "spreading activation" could only spread noise. The 41×41 "spatial scan" around the *query's* hash position returned memories that were near the query's hash, which says nothing about the query's content. Only the global cosine scan next to it ("Mode 2") depended on what the memories said. | **R1.** Placement is learned (a SOM on the embeddings) and *measured* before any dynamics are tried: kNN preservation, compared against random and hash placement (§2.3, Stage 0 gate). |
| F2 | **Lossy substrate.** `TextStore::insert` overwrote whatever was in a cell and evicted LRU entries above 10 MB. Rule 4 of `consolidate_knowledge_with_params` blended each cell's 48 embedding slots 95/5 with its neighbours on every consolidation. | Memories were lost on collisions and evictions, and the stored meaning drifted towards its neighbours every "dream". Recall could only get worse with use. | **R2.** The cube stores pointers (chunk ids) and derived fields only. It never writes text, embeddings or `knowledge.bin`, and nothing in the store is ever deleted or blended. Deleting `cube.bin` loses learned associations, never knowledge. |
| F3 | **Bounded deltas, unbounded feedback.** NCA updates were `cell += 0.1·tanh(MLP)`, retrieval boosts were ≤ 0.15, neighbourhoods were 3×3, and `step_knowledge` ran 2 consolidation steps per chat turn. The rules strengthened a cell when ≥ 2 neighbours were active and spread to every neighbour, with `clamp(0, 1)` as the only brake. ES-trained parameters were clamped to ≤ 0.2. | *Light cone:* a signal moves at most one cell per step. With random placement, a related memory on the 256² grid (counted as a torus) is within the 20-step cone (±20 cells) with probability (41/256)² ≈ 2.6%, and within one turn's 2 steps with probability (5/256)² ≈ 0.04%. So the dynamics physically could not connect related memories. *Saturation:* positive feedback held back only by a clamp drives dense patches to 1 and everything else to 0, which is a trivial fixed point. The clamp hid the instability instead of removing it. | **R3.** Dynamics are linear and contractive by construction: a mass-conserving restart, so the L1 norm can't grow, and spectral radius < 1. Sparsity comes from k-winners-take-all, not from clamps. The propagation horizon is matched to the geometry: T steps cover the measured relatedness radius, and links cover the rest in one hop. No learned update MLP: a handful of interpretable scalars, set from the pilot and tuned on dev. |
| F4 | **Evaluated on its training set.** The NCA experiments in `TRAINING_RESULTS.md` report top-5 accuracy "on training examples" (30 of them). | We found no held-out measurement showing that the grid or the NCA improved anything. | **R4.** Dev and sealed-test splits, paired comparison with the plain retriever, pre-registered thresholds and stop rules, and ablations that include negative controls (§13). |

## 2. Map or graph: what local dynamics can and cannot add

### 2.1 What the map buys

A CA rule `x'(c) = f(x(c), x(N(c)))` is a message-passing step on the lattice graph. Any
claim that "the map can do X a graph can't" is false in the strict sense. For the same
budget, here is what a fitted 3D lattice gives that the exact kNN graph in embedding space
doesn't:

1. **Coordinates.** Fields exist at every position, including where there are no memories.
   A newly learned memory or a query *lands* somewhere: its BMU (best-matching SOM unit) and
   a sub-unit offset. It inherits context from the fields there (affect halo, basin,
   strength) before any edge to it has been computed or verified. A graph can do the same by
   computing kNN and averaging. The map makes it O(#units), stable and shared.
2. **Bounded degree.** kNN graphs of high-dimensional embeddings have *hubs*: a few points
   are in many lists, and any random-walk or PageRank style spread drifts into them whatever
   the query. The pilot measures this hubness (§2.3). A lattice cell has exactly 26
   neighbours, so topology alone can't concentrate activation.
3. **Superposition.** Waves from several seeds live in one field. Where two waves from
   *different* hits meet (their product, not their sum) is a bridge region between them. On
   a graph this needs one personalised-PageRank vector per seed. That is the same algorithm
   with a heavier data structure.
4. **Nested regions for free.** Memories sorted by the Morton code of their position give
   every coarser region as a contiguous range (a prefix). Basins and summaries can therefore
   live at three scales without community detection.
5. **Continuity over time.** With incremental SOM training, a region keeps its identity
   across dreams, so summaries and basins can be keyed to it.
6. **Inspectability.** "Your Kestrel notes are here, next to the incident retros." This
   matters for trust, not for any metric.

### 2.2 What the map costs

The map costs **distortion**. Folding a 384-d space whose intrinsic dimension is perhaps 10 to
20 into 3D loses neighbours in two ways:

- some true neighbours end up far apart on the map (low continuity);
- some map neighbours are unrelated (low trustworthiness, plus folds where the SOM wraps two
  topics against each other).

Everything below follows from taking this cost seriously:

- conductance between adjacent cells is gated by the *exact* cosine of their member
  centroids, so folds become walls (§5.1);
- every map-derived candidate is re-scored with exact features before it can rank (§6);
- priors (strength, affect) only break ties (§8.4).

### 2.3 Pilot: how much structure does a 3D map keep? (measured)

This is a sanity check run before writing this design. It is **not** evidence that the cube
will work.

#### Setup

- **Store.** A sandbox store built with the v0.7 `sage-cli` (`fastembed:bge-small-en-v1.5`)
  from the 16 dev documents (`eval/dev/docs`, 178 chunks) plus two Gutenberg books as
  distractors (pg5200, pg43: 314 chunks), **492 chunks** in all.
- **Script.** A numpy script read `knowledge.bin` directly. The script isn't committed; it is
  about 250 lines and can be added under `eval/` if wanted.
- **Maps.** Batch spherical SOMs, deterministic: PCA init, 25 epochs, Gaussian neighbourhood
  σ from side/2 down to 0.7. Positions are continuous (soft argmax over the BMU and its
  lattice neighbours, β = 30). Map neighbours are found by Euclidean distance between
  positions.
- **Baselines.** "Hash" reproduces v0.6's idea: a hash of the quantised vector gives a cell of
  a 256³ grid.
- **Bridge pairs.** Chunks from *different* dev documents that share a word of ≥ 4 letters
  occurring in 2 to 8 dev chunks: 2,379 pairs from 685 words. This is a loose proxy for
  entity bridges: it includes ordinary words that happen to be rare in a small corpus.

#### Results

| | kNN@10 kept (all / dev) | map neighbours' median embedding rank (of 491) | embedding 10-NN within map 50-NN | same-source share of map 10-NN | bridge partner within 10 / 50 nearest | random cross-doc dev pair within 50 |
|---|---|---|---|---|---|---|
| exact embedding kNN (reference) | 1 / 1 | ≤ 10 | 1 | **0.93** (dev chunks: **0.81**) | 0.066 / 0.52 | 0.31 |
| 3D SOM 5³ (≈ 4 chunks/unit) | **0.50** / 0.72 | 11 | 0.87 | 0.93 | 0.051 / 0.40 | 0.27 |
| 2D SOM 11² (same unit count) | **0.51** / 0.75 | 10 | 0.85 | 0.93 | 0.042 / 0.35 | 0.25 |
| 3D SOM 3³ (≈ 26/unit: the 100k-on-16³ density) | 0.34 / 0.47 | 22 | 0.83 | 0.83 | 0.076 / 0.41 | 0.29 |
| 3D SOM 5³, document-centred γ = 0.5 | 0.36 vs original kNN | 17 | — | **0.73** | **0.11** / 0.41 | 0.28 |
| 3D SOM 5³, document-centred γ = 0.8 | 0.25 vs original kNN | 37 | — | 0.53 | 0.084 / 0.30 | 0.24 |
| random 3D placement | 0.02 | 248 | 0.10 | 0.21 | 0.024 / 0.12 | 0.13 |
| **hash placement (v0.6)** | **0.02** | 244 | 0.10 | 0.21 | 0.032 / 0.14 | 0.12 |

Other measurements:

- **Cosine distribution** (BGE-small): all pairs 5th / 50th / 95th percentile = 0.37 / 0.51 /
  0.83; a chunk's 10 nearest neighbours median 0.84. The usable range is narrow, so every
  threshold here is a per-store percentile, never a constant.
- **Hubness** of the exact 10-NN graph: k-occurrence skew 2.0, maximum in-degree 64, which is
  6.4× the mean, already at 492 chunks.
- **SOM quality:** topographic error ≈ 1%. Only 72 of 125 units are occupied (the empty ones
  are the space between topics), with at most 23 chunks per unit.

#### What this tells the design

1. **F1 is confirmed quantitatively.** Hash placement keeps 2% of neighbourhoods, exactly as
   random placement does. v0.6's grid carried no information about meaning in its geometry.
   A learned map keeps 50%, and a map neighbour's median true rank is 11 of 491. A
   topographic map is real at this scale.
2. **3D did not beat 2D here** (0.50 vs 0.51 at equal units). The design doc's argument (26
   neighbours vs 8) is unproven: on a 5-unit-wide lattice nearly every unit sits on the
   boundary, so the test is weak. 3D costs nothing extra in this design, so we keep it. But
   we stop treating it as a reason to believe in the map, and Stage 0 re-tests it at scale.
3. **Density matters.** At ≈ 26 chunks/unit (the density of 100k chunks on 16³), kNN
   preservation drops to 0.34. Map size against store size is a Stage 0 measurement
   (16³ vs 24³ vs 32³ at 100k), not an assumption.
4. **Neighbourhoods are documents.** 93% of a chunk's map neighbours, and 81% of a dev
   chunk's *exact* embedding neighbours, come from its own document. Without intervention, a
   wave over the map mostly rediscovers the same document, which `neighbors()` and the
   context window already give. **Document centering at γ = 0.5** cuts the same-source share
   to 73% and doubles the bridge partners found among the 10 nearest (5% → 11%). It costs
   about a quarter of the original neighbourhoods. At γ = 0.8 it loses on both counts. So
   γ = 0.5 becomes the default placement input (§4.1), with γ = 0 as an ablation.
5. **Bridges are not neighbours.** Even in the exact embedding space, only 7% of
   cross-document bridge partners are among a chunk's 10 nearest neighbours (median rank 47
   of 491). On the map it is 5 to 11%. Local diffusion alone will not connect most
   cross-document bridges, whatever the dynamics. **Explicit, verified links** (§7.5) carry
   that job, and the map's own job shrinks to topic regions, the halo and bounded cost.
   That is prediction E3 (§13), now with a first number behind it.
6. **Hubness is real** even in a small store, which supports the bounded-degree argument
   (§2.1) and is a caveat for the kNN-graph baseline B2.

#### Limits

- 492 chunks, 178 of them from the eval world; 100k is the target.
- One embedder.
- The bridge proxy is loose (word-level, not entity-level).
- No query-conditioned dynamics were simulated.
- Nothing here measures retrieval or answer quality.

## 3. Data structures

Module `src/cube/` (`#[cfg(feature = "research")]`). The sizes are for **N = 100,000
chunks**, BGE-small (D = 384), and they're conservative. For scale: the store itself holds
153.6 MB of embeddings plus the text.

```rust
pub struct Cube {
    header: CubeHeader,
    som: Som,            // the map's coordinate system
    mem: MemTable,       // one row per placed memory, sorted by Morton code
    cells: CellTable,    // occupied cells at the operating level ℓ*
    links: LinkTable,    // verified long-range links (CSR)
    basins: BasinTable,  // concepts at three scales
    summaries: Vec<Summary>,
    flags: Vec<Flag>,    // contradictions, supersessions, staleness
    terms: Vec<String>,  // bridge-term table (link evidence)
}
```

### CubeHeader

| field | type | purpose |
|---|---|---|
| `format_version` | u32 | starts at 1 |
| `store_created_at` | u64 | binds the cube to one store (`StoreHeader::created_at`) |
| `store_embedder_id`, `dim` | String, u32 | must match the store, or the cube is ignored with a notice |
| `next_chunk_id_seen` | u64 | the store's `next_id` at the last sync. Ids are never reused, so chunks with id ≥ this are new. |
| `som_epoch` | u32 | incremented on every full re-layout; basins are re-matched across epochs |
| `level` | u8 | operating level ℓ* (see below) |
| `params` | `DynParams` | every constant in §5–§8, recorded so a run is reproducible |
| `last_dream_at`, `dream_seed` | u64 | |
| `quality` | `PlacementQuality` | kNN@10 preservation, topographic error, same-source fraction on a fixed probe sample, plus history |

### Som

The coordinate system is a cubic lattice of L³ units. L = clamp(round((N/6)^{1/3}), 4, 16),
so a small store doesn't get a mostly empty map. For 100k chunks the default is **16³
(U = 4,096)**. The pilot found that kNN preservation falls from 0.50 at about 4 chunks/unit
to 0.34 at about 26/unit, so Stage 0 also measures 24³ and 32³ at 100k. A 32³ map costs
25 MB of f16 prototypes and about 1.3 T multiply-adds per assignment pass; that's affordable
in a dream if the quality gain shows up.

Each unit's prototype is an L2-normalised 384-d vector: f32 in RAM (**6.3 MB** for 16³), f16
on disk (3.1 MB). **Positions** are continuous, p ∈ [0, L)³, rescaled to [0, 1)³ and
quantised to 16 bits per axis. That gives 65,536³ addressable points, so the design doc's
"up to 256³ addressable" fits with room to spare. The Morton-code prefix gives the cell at
level ℓ, which splits each axis into 2^(4+ℓ) cells (16, 32, 64, 128, 256), whatever L is.

"Cells subdivide when crowded" becomes: the dynamics run on the uniform **operating level
ℓ***, the smallest ℓ at which the median occupancy of occupied cells is ≤ 4. We expect
ℓ* = 0 below about 25k chunks, ℓ* = 1 (32³) at 100k and ℓ* = 2 (64³) around 1M. Coarser
prefixes serve basins and display. Per-region adaptive refinement is deliberately left out
of v1: add it only if crowded cells are measured to hurt.

### MemTable

Structure of arrays, sorted by Morton code so that a cell's members at any level form one
contiguous range.

| field | type | bytes | note |
|---|---|---|---|
| `chunk_id` | u64 | 8 | a pointer into `KnowledgeStore` (stable across saves) |
| `morton` | u64 | 8 | 3 × 16-bit interleaved position |
| `strength` | f16 | 2 | long-term strength S ∈ [0, 1] (§5.4) |
| `last_reinforced` | u32 | 4 | Unix days |
| `reinforcements` | u16 | 2 | spaced events, for the spacing effect |
| `seen_access` | u32 | 4 | `MemoryMeta::access_count` at the last dream (the delta = new citations, §7) |
| `affect` | [u8; 4] | 4 | cached point affect: importance, valence (signed, offset), arousal, novelty (§8). Derived, recomputable. |
| `flags` | u8 | 1 | dormant, superseded, contradicted, pinned |

That is 33 B/memory, **3.3 MB**. In RAM it adds an id → row `HashMap` (rebuilt at load,
about 2.5 MB).

### CellTable

Occupied cells at ℓ*. We estimate 30–50k at 100k memories (to be confirmed at scale in
Stage 0).

| field | type | bytes |
|---|---|---|
| `prefix` | u32 | 4 (Morton prefix at ℓ*) |
| `start`, `len` | u32, u16 | 6 (member range in MemTable) |
| `conductance` | [u8; 26] | 26 (G to each lattice neighbour, quantised, computed in the dream; §5.1) |
| `strength` | f16 | 2 (cell S: strength-weighted member mean) |
| `halo` | [u8; 4] | 4 (diffused affect field, §8.3) |
| `basin` | [u32; 3] | 12 (fine / mid / coarse basin ids) |

That is 54 B/cell, **≈ 2.7 MB** at 50k cells. Neighbours are found by binary search on the
sorted prefixes (≤ 16 comparisons), or through a prefix → index `HashMap` built at load
(≈ 1.2 MB). Neighbour indices are not stored.

### LinkTable

CSR by MemTable row, symmetric, with at most 8 links per memory.

| field | type | bytes |
|---|---|---|
| `offsets` | u32 per memory | 0.4 MB |
| `target` | u64 chunk id on disk, u32 row in RAM | 8 |
| `kind` | u8 | 1: `TermBridge`, `CoCited`, `CrossEncoder`, `LlmVerified` |
| `weight` | u8 | 1 (quantised w ∈ (0, 1]) |
| `verified_day` | u16 | 2 (days since the cube epoch) |
| `evidence` | u32 | 4 (index into `terms`, or `u32::MAX`) |

With an expected average of ≤ 2 links per memory (both directions stored), this is about
200k entries × 16 B, **≈ 3.6 MB** with the offsets. The bridge-term table is ≤ 50k strings,
about 0.6 MB.

### BasinTable

Basins are found at three scales: fine (about 2k), mid (about 400) and coarse (about 80) at
100k memories. Each basin record is:
`{ id: u32 (stable), scale: u8, peak_cell: u32, n_mem: u32, mass: f32, label: [u32; 5] (top
distinctive terms), summary: Option<u32>, member_digest: u64, created_day: u16,
updated_day: u16 }`. That is about 50 B, so < 0.2 MB. Membership isn't stored: it is
`cells.basin[scale]`.

### Summaries

Each summary is
`{ basin_id, scale, created_day, sentences: Vec<{ text: String, cites: Vec<u64> }>,
embedding: [f32; 384], cited_digest: u64, state: Fresh | Stale }`. With ≤ 1,000 summaries
of ≤ 8 sentences, this is about **3 MB** including the embeddings.

### Flags

Each flag is
`{ id, kind: Contradiction | Superseded | PossiblyStale, a: u64, b: Option<u64>, key:
String, values: (String, String), detected_day, status: Open | Resolved(KeepNew | KeepOld) |
Dismissed }`.

### Totals at 100k

The file is **≈ 17 MB** on disk: SOM 3.1 + memories 3.3 + cells 2.7 + links 3.6 + terms
0.6 + basins 0.2 + summaries 3 MB. RAM at query time is about 20 MB plus the store, which is
loaded anyway. Transient query state is activation over at most M = 128 cells, a few KB.

## 4. Placement: a self-organising map, measured

### 4.1 Placement input

The input is the stored, normalised embedding `e_i`. Two optional, separately ablated
transforms change *where a memory is placed*, never how it is scored:

- **Document centering** (γ). `x_i = normalise(e_i − γ · μ_src(i))`, where μ_src is the
  mean embedding of the chunk's source. Chunks embed `"{title} > {headings}\n\n{text}"`
  (`chunk::embed_text_for`), so chunks of one document share a strong common component, and
  the map tends to organise by document. Removing part of that component makes placement
  organise by *what the chunk says*. This helps cross-document association, which is the
  whole point of goal 1. A one-chunk source (a note) is unaffected after normalisation.
  **Default γ = 0.5.** In the pilot (§2.3), γ = 0.5 cut the same-document share of map
  neighbours from 93% to 73% and doubled cross-document bridge partners among the 10
  nearest, at the cost of about a quarter of the original neighbourhoods. γ = 0.8 lost on
  both counts. γ = 0 is the ablation.
  The conductances (§5.1), the query relevance ρ_q and every recall feature use the
  *original* embeddings: centering moves memories on the map, never their scores.
- **Association bending** (η). After links exist:
  `x̃_i = normalise((1 − η) x_i + η · Σ_j w_ij x_j / Σ_j w_ij)` over verified links j of i,
  with η = 0.2 and η ≤ 0.3. This is one step of graph smoothing before the SOM. Verified
  associations pull memories towards each other on the map, so local diffusion starts to
  follow learned associations. This is the "self-organising placement" that experience
  shapes. It is bounded, so content still dominates.

### 4.2 Full layout

The full layout is deterministic. It runs in the first dream, with `--relayout`, or when
triggered (§4.4).

1. **PCA initialisation.** Take the top 3 principal components of x over a seeded,
   source-stratified sample of S = min(N, 30k) memories (randomised SVD). Unit (a, b, c)
   gets prototype `normalise(μ + Σ_k ((coord_k/15 − 0.5)·2) · s_k/√S · v_k)`.
2. **Batch spherical SOM.** E = 12 epochs, with a Gaussian neighbourhood on lattice
   coordinates and σ decaying geometrically from 8 to 0.7. Each epoch:
   - BMU = argmax cosine (blocked matmul S × U);
   - per-unit sums;
   - `W = H·Sums / H·counts`;
   - renormalise.

   Replay-salient memories get weight 2 in the sums, so that salient topics receive more map
   area (magnification). The weight is capped so it can't take over.
3. **Assignment.** Assign all N memories: BMU, then a **continuous position**
   `p_i = coord(b) + clip(Σ_{v ∈ {b} ∪ N26(b)} softmax_v(β·cos(x_i, w_v)) · (coord(v) − coord(b)), ±0.5)`
   with β = 30. A memory between two units sits between them, so positions are consistent
   across unit boundaries without fine prototypes.
4. **Sort.** Morton-encode the positions and sort the MemTable.
5. **Cells.** Choose ℓ*, build the CellTable, and compute the conductances (§5.1).
6. **Quality.** Measure placement quality on a fixed probe sample of 2,000 seeded memories
   (§2.3 metrics) and record it.

**Cost at 100k:**

- training on 30k: 12 × 30k × 4,096 × 384 MACs ≈ 0.57 T multiply-adds;
- assignment: 157 G multiply-adds.

With a blocked f32 kernel on 8 cores (the `matrixmultiply` crate, or `rayon` over `dot`
blocks) that is **≈ 30 s to 2 min**. Peak extra RAM is about 100 MB, from the similarity
blocks.

### 4.3 Incremental placement

Incremental placement runs in every dream. It does not happen in `learn`, so the product
path is untouched.

- **New memories** (id ≥ `next_chunk_id_seen`): BMU over 4,096 prototypes (1.6 M MACs,
  < 1 ms each), then a continuous position.
- **Removed memories**: their rows, links and cell memberships are deleted.
- **Re-learned sources** (old ids gone, new ids added): links and strength move to a new
  chunk only if its text hash equals a removed chunk's text hash from the same source.
  Changed text is a new memory, and its links must be re-verified.
- **Online refinement**: one online SOM pass over the replay sample (§7.4), with learning
  rate 0.02 and σ = 1. Then recompute all positions (157 G multiply-adds, a few seconds) and
  measure **drift**: the fraction of memories whose ℓ* cell changed.

### 4.4 Re-layout triggers

A full re-layout runs when any of these holds:

- N ≥ 1.5 × N at the last layout;
- topographic error > 0.2;
- kNN@10 preservation dropped by > 0.05 against the last layout;
- drift > 10%;
- `--relayout`.

A re-layout increments `som_epoch`. Basins are then matched to the old ones by maximum
Jaccard overlap of member sets (≥ 0.5 keeps the id), so summaries survive.

## 5. Field dynamics (the CA rules)

All fields live on occupied cells at ℓ*. Every field update is linear with a contraction
factor < 1; the top-M truncation only removes mass. Basins are a read-out of a field, not a
dynamic. No rule relies on a clamp for stability.

### 5.1 Conductance (computed in the dream, persisted)

For a cell c and each of its 26 lattice neighbours n that is occupied:
`G(c, n) = clip((cos(μ_c, μ_n) − θ_g) / (1 − θ_g), 0, 1)`, quantised to u8.

- μ is the mean of the members' *original* embeddings, computed exactly from the store in
  one pass.
- θ_g is the 30th percentile of `cos(μ_c, μ_n)` over all adjacent occupied pairs. It is
  self-calibrating per store and embedder. BGE-small pair cosines span only 0.37 to 0.83
  (5th to 95th percentile) in the pilot (§2.3), so a fixed threshold would not transfer.

Folds, where the SOM put two unrelated topics side by side, get G ≈ 0 and become walls. The
map proposes adjacency, and the exact centroids decide whether anything flows across it.

### 5.2 Activation wave (query time; truncated personalised PageRank)

The inputs are seeds `x0` (§6.1), the query relevance of each memory `r(m) = cos(q, e_m)`,
and verified links.

The transition out of cell c is:

```
P(c → n)   ∝ G(c, n) · (ε + ρ_q(n))                  for n ∈ N26(c)        (lattice)
P(c → c)   ∝ g_self                                                         (stay)
P(c → n')  ∝ ω · Σ_{m ∈ c, (m→m') ∈ links, m' ∈ n'} w(m, m')               (long range)
ρ_q(n)     = max(0, max_{m ∈ n} r(m) − τ_q)          (query conditioning)
```

Rows are normalised to sum to 1. The parameters are:

- τ_q = the cosine of the 50th dense candidate (the retriever's own dense cutoff), so the
  wave flows towards cells that hold something query-relevant;
- ε = 0.05 keeps pure topical adjacency weakly conductive;
- ω = 1 weights links against the lattice;
- g_self = 1.

The update is:

```
x_{t+1} = α·x0 + (1 − α)·Pᵀ x_t,   t = 0 … T−1,   α = 0.3, T = 4
x_{t+1} = top_M(x_{t+1})                                 (k-winners-take-all, M = 128)
```

**Stability.** Pᵀ is column-stochastic, so `‖x_t‖₁ ≤ ‖x0‖₁` for every t (truncation only
removes mass). The iteration converges geometrically at rate (1 − α) without any clamp. The
result is deterministic: ties break by prefix.

**Light cone.** T = 4 steps at ℓ* reach ±4 cells (±2 SOM units at ℓ* = 1), a window of up
to 9³ cells. In the pilot (§2.3), 83 to 87% of a chunk's true 10 nearest neighbours were
among its 50 nearest map positions. At 2 to 4 memories per cell, that is a radius of about
2 cells, so T = 4 covers the topical neighbourhood with margin. What the cone can't cover
is cross-document bridges, most of which aren't topical neighbours. Links reach those in
one step.

**Bridges (superposition).** For ≤ 3 seeds, run one wave per seed and take the geometric
mean `b(c) = (Π_s (x^(s)(c) + δ))^{1/S} − δ` with δ = 1e-4. This is high only where waves
from different hits overlap. It is used by `sage cube show --between A B` and for dream link
proposals (§7.5). For ordinary recall it is an ablation, not the default.

### 5.3 Density and attractor basins (dream time)

1. **Density.** `ρ0(c) = Σ_{m ∈ c, not dormant} (0.5 + 0.5·S_m)`.
2. **Smoothing.** Run k gated diffusion steps,
   `ρ_{t+1}(c) = ½ρ_t(c) + ½ Σ_n G(c, n) ρ_t(n) / Σ_n G(c, n)`, with k = 1, 4 and 12 for
   the fine, mid and coarse scales. This is a scale space.
3. **Watershed.** Each cell points to its highest-ρ neighbour among conducting neighbours
   (G > 0), if that neighbour is higher than itself. Following the pointers ends at a peak,
   and a **basin** is the set of cells that drain to the same peak. This is an honest
   attractor: the basin of attraction of steepest ascent on a potential. It costs
   O(cells × 26).
4. **Persistence merge**, as in ToMATo-style clustering (Chazal et al., 2013): two adjacent
   basins merge when their saddle exceeds 0.8 × the lower peak. Basins with fewer than 3
   memories join their best-conducting neighbour.
5. **Stable ids.** Basins are matched to the previous dream's by maximum member-set Jaccard
   (≥ 0.5 keeps the id).

Basins are the cube's **concepts**:

- a query landing in a basin tells us the topic;
- basins are the units of consolidation (§7.6);
- they are labelled by their top distinctive terms: TF-IDF of members against the store,
  using `LexicalIndex::doc_freq`.

### 5.4 Strength (dream time, per memory)

Strength decays, with the spacing effect:

```
S ← S · exp(−Δt / τ),  τ = τ0 · (1 + n_spaced)^κ,  τ0 = 30 days, κ = 1.0
```

Here n_spaced counts reinforcements at least 1 day after the previous one. Reinforcement is
saturating:

```
S ← S + a_e·(1 − S),  with a_e = 0.3 for a citation in an answer not marked bad,
                             0.5 for 👍,
                             −0.5·S for 👎 (blame),
                             0.02 for being replayed (it only slows decay)
```

Explicit importance (`MemoryMeta::importance` ≥ 0.75) puts a floor of 0.8 on S. Being merely
retrieved does nothing (design doc).

Strength is used for three things only:

- the tiebreak prior (§8.4);
- consolidation priority;
- dormancy (§7.8).

It never deletes anything.

## 6. Recall: the retriever plus a wave

```
sage search "<q>" --cube   /   Sage::search_cube(q, opts) -> (RetrievalResult, CubeRecall)
```

### 6.1 Seeds

1. Run `Retriever::retrieve_with_features` exactly as today: hybrid, rerank and
   calibration are unchanged. The research build also needs:
   - **the full dense score vector**, which `run` already computes and drops. Add
     `RetrievalTrace::dense_all: Option<Arc<[f32]>>` behind the feature, or recompute it
     (100k × 384 MACs, 2 to 4 ms);
   - the full BM25 vector, which `LexicalIndex::score` already returns for every row.
2. Seeds are the returned hits at ranks 1 to 3 with `relevance ≥ Medium`. Each seed gets
   weight equal to the reranker probability, or the fused score without a reranker. **No
   seeds means the cube does nothing.** Low-confidence and abstained queries are never
   touched.
3. Superseded memories (§7.7) never seed.

### 6.2 Wave and candidates

1. Run the wave (§5.2).
2. Candidates are the non-dormant members of active cells, plus the link targets of seeds.
   Remove the returned hits and anything that duplicates a returned hit under the
   retriever's own Jaccard rule.
3. Cap at 512 candidates by activation share.

### 6.3 Features for each candidate m

All features are exact.

| feature | definition |
|---|---|
| f1 | `cos(q, e_m)` (from `dense_all`) |
| f2 | normalised BM25(q, m) (from the lexical scores) |
| f3 | `cos(q_res, e_m)`, where `q_res = normalise(q − Σ_s π_s⟨q, e_s⟩e_s)` is the *residual query*: the part of the question the first hop hasn't explained |
| f4 | normalised BM25(bridge(q), m). bridge(q) is up to 5 terms from the seed hits with IDF ≥ idf_min that are absent from q (e.g. `kestrel`, `kes-1418`): pseudo-relevance feedback limited to rare terms |
| f5 | `log(x_T(cell m) · share_m)`, the activation reaching m's cell, split among its members by f1 |
| f6 | link weight from a seed to m (0 if there is no link) |
| f7 | whether m shares a source with a seed (same-document context, already reachable through `neighbors()`) |

The score is `z(m) = σ(w · f)`, a logistic model with L2 regularisation. It is fitted on
**dev multi-hop questions only**, with 5-fold cross-validation, and it has 7 weights plus a
bias. Few free parameters is deliberate (§12, overfitting).

### 6.4 Slot policy

The slot policy is what protects every existing category.

- **Protected** hits are the retriever's returned hits with `relevance ≥ Medium`. Their
  order and membership are never changed by an association.
- **Insertion.** A candidate enters if `z(m) ≥ τ_enter`, taking the slot of the
  lowest-ranked unprotected hit, with at most **m_max = 2** insertions. τ_enter is tuned on
  dev so that **displaced gold = 0** on the existing v0.7 categories. A displaced gold is a
  gold-evidence hit pushed out of the top 5 by an insertion.
- **Corrections are the one exception.** A *verified* supersession (§7.7) may place the
  superseding memory directly above the superseded one, even among protected hits. That is
  not an association: it is "corrections win".
- **Inserted hits** get `relevance = Low` and a provenance tag. `confidence` stays the
  retriever's (the max over its own hits), so **abstention is unchanged by construction**.

### 6.5 Output

`CubeRecall { hits: Vec<CubeHit { hit: Hit, via: Option<Via> }>, seeds, landing_basin,
associations_beyond_k: Vec<CubeHit>, elapsed_us }`.

`Via` is one of:

- `{ kind: Link, from: u64, evidence: "kes-1418", weight }`;
- `{ kind: Wave, from: u64, activation }`;
- `{ kind: Supersedes, of: u64 }`.

The product `Hit` type is unchanged. JSON (`--cube --json`) adds `"via"` per hit and a
top-level `"cube"` object, so the eval harness can attribute every gain.

For `ask --cube`, the LLM prompt lists associated passages as "Related memory (connected to
[1] via 'Kestrel')". The extractive answerer is unchanged.

### 6.6 Topic queries

A topic query matches `what do you know about|tell me about|summari[sz]e|overview of`, or
`--topic`. If the best summary by `cos(q, summary.embedding)` lies in the landing basin or
an adjacent one, and its cosine exceeds the 5th best hit's, return the summary as a block:
"Summary of N memories", with its citations resolved to chunks. Its cited chunks fill
unprotected slots.

## 7. Dreaming (`sage dream`)

The dream reads the store without the write lock: saves are atomic renames, so a reader
always sees a whole store. It reads `MemoryMeta`, the pending access log (read-only; folding
stays the product's job, and the cube keeps its own cursor) and `cube.feedback.jsonl`. It
takes `cube.bin.lock`, and writes `cube.bin` and a report atomically, using the store's
temp-file + fsync + rename helper, factored out. It is deterministic given `--seed`.

Spaced repetition needs use *events*, but the product folds the access log into
`MemoryMeta` aggregates (`access_count`, `last_accessed`). So the cube keeps each memory's
last-seen aggregate. Each dream turns the delta, plus any still-pending log lines, into
timestamped events. The product's folding needs no change.

The phases and their budget at 100k chunks on a laptop CPU:

| phase | what | cost |
|---|---|---|
| D0 | sync | ~1 s |
| D1 | placement (incremental / full) | 5–15 s / 30 s–2 min |
| D2 | affect + strength + halo | ~1 s (+2 s to embed anchors on the first run) |
| D3 | replay (prioritised) | ~15 s |
| D4 | link proposal | ~5 s |
| D5 | link verification | ~2 s (+~45 s with the reranker, + LLM time) |
| D6 | basins + summaries | ~20 s |
| D7 | contradictions, staleness | ~10 s |
| D8 | decay, dormancy | <1 s |
| D9 | report | — |

Total: **about 1 to 2 minutes incremental, about 4 minutes with a re-layout**, and under
500 MB of RAM including the store. `--budget SECS` skips the optional reranker and LLM
steps first, then trims replay.

### 7.1 D0 Sync

1. Check the binding (`store_created_at`, embedder, dim). If it doesn't match, rebuild from
   scratch: the store was rebuilt or reindexed.
2. Delete rows whose chunk id is gone.
3. Place new ids (§4.3), and transfer links between re-learned chunks with identical text
   hashes.
4. Mark summaries whose `cited_digest` changed as Stale.
5. Remember what changed, for the report.

### 7.2 D1 Placement

Incremental, or a full layout on a trigger (§4.2 to §4.4). Afterwards, recompute cells,
conductances and placement quality.

### 7.3 D2 Affect and strength

Point affect (§8) is computed per memory, then strength decay and reinforcement (§5.4),
then the halo (§8.3).

### 7.4 D3 Replay

Draw `R = min(2,000, 2% of N)` memories without replacement. The probability is
`∝ (sal_m + 0.05)^0.6`, where
`sal = 0.4·arousal' + 0.3·importance' + 0.2·novelty' + 0.1·recent_use'`. Arousal raises
replay priority, as the design doc decides. The exponent below 1 and the floor keep a few
memories from monopolising replay.

For each replayed m:

- **Re-query.** Run the recall wave seeded at m alone, with q = e_m (what comes to mind
  with m), and collect the active members from *other* sources as link proposals.
- **Bridge scan.** Take m's ≤ 5 rarest entity-like terms (§7.5 V1) and run
  `LexicalIndex::search` on them. Hits from other sources are link proposals. This is the
  path that doesn't depend on the map at all, and it is ablated against the map path.
- **Map shaping.** The online SOM update with m (§4.3). Replay gives salient topics more map
  resolution.
- **Strength.** `S_m += 0.02·(1 − S_m)`.

### 7.5 D4/D5 Link proposal and verification

**Proposals** come from three places:

- re-query and bridge-scan pairs;
- seed pairs whose bridging field b(c) (§5.2) peaks on a cell holding a third memory, which
  proposes (A, C) and (B, C);
- co-citation: two memories cited in the same answer.

Pairs within one source are dropped (`neighbors()` and the context window already cover
them). The cap is 20 proposals per replayed memory and 40k in total.

**Verification** is deterministic and needs no LLM. A proposal is kept if V1 ∧ V2 hold
(∧ V3 when a reranker is available):

- **V1, shared evidence.** The two texts share a term t with
  `df(t) ≤ max(3, 0.002·N)` chunks that is *entity-like*. It is either:
  - an identifier token (letters and digits, or joined by `-._/:`, such as `KES-1418`,
    `v2.3`, `8443/tcp`), or
  - capitalised at a non-sentence-initial position in both texts.

  Common words, bare small numbers and stopwords never qualify. t is recorded as evidence.
  Co-citation links skip V1.
- **V2, coherence.** `cos(e_a, e_b) ≥ θ_link`, where θ_link is a percentile of cosines
  between random cross-source pairs in this store (self-calibrating). This rejects a shared
  common surname in unrelated contexts. Start at the 75th percentile (0.63 in the pilot
  store). The final value comes from the dev link audit: the highest link recall at
  precision ≥ 0.9. Pilot bridge partners sit only modestly above random pairs, so too high a
  floor would throw away real bridges.
- **V3, cross-encoder** (optional, offline). Take the top 2,000 proposals by
  IDF(t)·cos. The jina reranker scores (sentence of a containing t, as query) → b. Keep the
  pair if the logit is ≥ the `Low` threshold already fitted for search (−1.6).
- **V4, LLM** (optional, `--llm`). Take the top 200 remaining. Ask: "Do passages A and B
  refer to the same specific entity, event or object? Answer YES or NO, then name it." Only
  a YES whose named entity appears in both texts is kept, as kind `LlmVerified`.

**Weight.** `w = min(1, IDF(t)/IDF_max) · (cos − θ_link)/(1 − θ_link)`, boosted by
+0.2 for V3 and +0.2 for V4.

**Lifecycle.** A link's weight decays (×exp(−Δt/90 d)) unless it is *used*: its target was
inserted by the cube into a result whose answer cited it and wasn't marked bad. A link is
pruned below 0.1, or when either end is removed or superseded.

**Audit.** Link precision is audited on a labelled dev sample (Stage 3). The target is ≥ 0.9
precision on dev links; if precision falls short, V1 gets stricter before anything else
changes.

### 7.6 D6 Basins and consolidation summaries

1. Recompute basins at three scales (§5.3).
2. **Which basins.** Summarise a basin if it has ≥ 8 non-dormant members and either it is
   new or ≥ 20% of its members changed since its summary. Order by
   `mass · (0.5 + mean arousal' + mean importance')`, so arousal raises consolidation
   priority. Cap at 300 per dream.
3. **Extractive summary** (default, no LLM):
   1. split member chunks into sentences with `answer::extractive::split_sentences`;
   2. score each sentence by: lexical centrality (cosine of its TF-IDF vector with the
      basin's TF-IDF centroid), **fact density** (numbers, dates, IDs, capitalised names:
      +0.1 each, capped at +0.4), and its memory's strength and importance;
   3. select ≤ 8 sentences by MMR (λ = 0.7) for coverage, preferring different chunks, and
      covering ≥ min(3, #sources) sources when the basin spans several;
   4. give every sentence its chunk id as a citation.
4. **LLM polish** (optional). The LLM rewrites the bullets into a short paragraph with [n]
   citations. Each output sentence must have content-token overlap ≥ 0.5 with the
   sentence(s) it cites, or it is dropped. If more than half are dropped, keep the
   extractive version.
5. **Embed and label.** Embed the summary text once with the store's embedder (≤ 300 × one
   embed call) and label the basin.
6. **Storage.** Summaries live in `cube.bin`, **not** in `knowledge.bin`. They are derived,
   they must never outrank or replace the originals in plain search, and every claim in
   them resolves to the original chunks.

### 7.7 D7 Contradictions and staleness

Detection is conservative: a missed contradiction costs less than a false one.

- **Candidates.** Memory pairs in the same fine basin or joined by a link, from different
  sources.
- **Fact extraction.** A handful of patterns per sentence:
  `<subject NP> <relation cue> <value>`.
  - Cues: is, was, are, uses, runs on, listens on, moved to, changed to, costs, starts at,
    port, version, fee, deadline.
  - Values are typed: number+unit, money, time, date, port, version, ID, or a capitalised
    proper noun.
  - The key is the normalised head noun phrase plus the cue, for example
    (`staging port`, `8443`) or (`full plot annual fee`, `45 dollars`).
- **Contradiction.** Same key, same value type, different value, and
  `cos(e_a, e_b) ≥ θ_link`.
- **Supersession** (corrections win). If one side is newer (`learned_at`) and is a
  `note:` source or contains a correction cue ("changed to", "is now", "now uses", "no
  longer", "moved to", "instead of", "updated to", "corrected"), mark the older memory
  `superseded_by` the newer one. The cue list is a starting point, measured on the
  `correction` category. Otherwise flag both as `Contradiction(Open)` for the user (`sage cube flags`,
  `sage cube resolve`).
- **Effect.** The cube *never* modifies the store. A supersession only:
  1. keeps the superseded memory from seeding;
  2. lets the superseding memory be placed directly above it in `--cube` results (§6.4);
  3. annotates the old hit so the answer can report it as superseded.

  An open contradiction changes no ranking; it is reported.
- **Staleness.** A summary is stale if its cited chunks changed or vanished (it is
  regenerated or dropped). A memory is flagged `PossiblyStale` (report only) if it has
  time-bound language whose date has passed ("will be released on 2026-03-01", "this
  quarter" with `learned_at` more than 120 days ago).

### 7.8 D8 Decay and dormancy

Only cube structures decay: strength, link weights, summary priority and basin persistence.
A memory becomes **dormant** if all of these hold:

- S < 0.05;
- no links, and never cited;
- never replayed in the last 5 dreams;
- novelty < 0.05 (a near-duplicate of something else).

A dormant memory doesn't seed waves, isn't a wave candidate and isn't a summary sentence
source. **It stays fully retrievable by the retriever**, so recall can't drop. This is what
"decay what never mattered" means here: it stops cluttering associations, and it is never
forgotten.

### 7.9 D9 Report

The report is written to stdout and to `dream-report.json`, and lists chunk ids for audit.
For example:

> While you were away: placed 1,204 new memories. Connected 37 pairs across documents, e.g.
> *Kestrel runbook › Staging* ↔ *Incident retro, March* via "KES-1418". Wrote 6 topic
> summaries (Kestrel deployment, Elm Hollow plots, …). Found 2 possible contradictions:
> staging port 8443 (runbook, learned 2026-10-02) vs 9443 (note, 2026-11-12). The note
> supersedes the runbook. 3 summaries went stale and were rewritten. 12,034 memories are
> dormant (never used, near-duplicates).

`--json` returns the same data for the eval.

## 8. Affect

Affect is salience, not feeling. User-facing words are "importance" and "tone". Every value
is cached in the cube and recomputed in a dream from the store, the access log and the
feedback log, so the cube never writes `MemoryMeta`.

### 8.1 Point affect per memory

All values are in [0, 1], except valence, which is in [−1, 1].

- **Novelty ν.** `MemoryMeta::novelty`, already computed at insert. It depends on order:
  the first copy is novel and later copies aren't. That is acceptable for a prior. If it is
  `None` (legacy memories), approximate it as 1 − the max cosine among members of the BMU's
  27-cell neighbourhood from other sources. That is cheap, unlike an all-pairs scan.
- **Importance ι.** `max(explicit, use)`:
  - explicit is `MemoryMeta::importance` (0.75 for `remember`, 1.0 for `--important`);
  - `use = max(0, 1 − exp(−Σ_e w_e·exp(−Δt_e/τ_use)))`, where cited-in-answer counts 0.3,
    👍 0.6 and 👎 −0.6, and τ_use grows with spaced repetitions as in §5.4.

  A 👎 can lower use-based importance, but never an explicit mark.

  Retrieval alone never counts. `sage feedback good|bad` (research build) credits or blames
  the chunks the last `ask` cited (from `last_answer.json`). It writes to
  `cube.feedback.jsonl`, not to the product's access log, so v0.7's folding is unaffected.
- **Tone: valence v and arousal a.** These are projections of the stored embedding onto two
  directions in BGE space:
  - *Build the directions.* Use a small hand-written labelled set committed under
    `eval/affect/` (≈ 300 sentences in SAGE's domains: ops notes, incidents, letters,
    recipes, rules), with ratings from −2 to +2 for valence and 0 to 4 for arousal. Embed it
    with the store's embedder. Fit `d = ridge(E, y)` on 200 of the sentences, standardised,
    with λ chosen by CV. Anchor phrases (positive/negative and calm/urgent prototypes) are
    only the fallback initialisation.
  - *Calibrate.* `v = clip(2·Φ((⟨e, d_v⟩ − μ)/s) − 1)`, fitted on the same 200. Arousal is
    calibrated the same way into [0, 1].
  - *Gate (honest).* Use tone only if the held-out 100 give **Spearman ρ ≥ 0.5**. Otherwise
    tone is disabled and the report says so. BGE embeds topic far more than tone, so the
    projection will partly measure topic: "outage" reads as negative and urgent. For
    salience that is roughly what we want, and it is why tone is a prior and never
    evidence.
  - *LLM refinement* (optional). In a dream with `--llm`, re-score tone for at most 200
    high-importance memories.

### 8.2 Roles (from the design doc)

- Importance and novelty are ranking **priors**, used only as tiebreakers (§8.4).
- Arousal raises replay and consolidation priority (§7.4, §7.6).
- Valence is not used for ranking at all. It colours the halo and the report ("these notes
  are mostly about problems"). If no metric moves with it, it stays a display field.

### 8.3 The emotional halo

Cell point affect is the strength-weighted mean of its members' point affect. The halo comes
from 3 Jacobi steps of gated smoothing:

```
H_{t+1}(c) = (1 − β)·H0(c) + β·Σ_n G(c, n) H_t(n) / Σ_n G(c, n),   β = 0.3
```

This is a contraction. Its radius is about 1 to 2 cells, and it is blocked by walls
(G ≈ 0). The halo is affect *around* a memory: the context of the region it lives in.

Its one job that a per-memory value can't do is to give a **prior to newcomers**: a note
that lands in the incident region inherits high arousal and is replayed and linked sooner,
before anyone has used it. This uses the map's coordinates (§2.1 item 1). Ablation: halo off.

### 8.4 The prior as a provable tiebreaker

```
π(m)  = 0.45·ι_m + 0.2·S_m + 0.2·H_ι(cell m) + 0.15·ν_m      ∈ [0, 1]
z'(m) = z(m) + δ·π(m),   δ = 0.02   (tuned over {0, 0.01, 0.02, 0.05} on dev)
```

Since π ∈ [0, 1], `z'(a) − z'(b) ≥ z(a) − z(b) − δ`. So if `z(a) − z(b) > δ`, a ranks
above b whatever their priors. A prior can only reorder near-ties and **can never override
relevance**.

It applies in two places:

- **Among cube candidates**, always. It decides the order of candidates and which one gets
  a slot.
- **Among the retriever's own returned hits**, only with the switch `prior_reorder_hits`.
  Two adjacent hits with the same relevance level whose scores (reranker probability, or
  fused score) differ by < δ may swap.

The second use is what the `salience` category tests: both candidates there come from the
retriever. It can, in principle, move a gold hit down one rank. It is therefore *off* for
the product-bar runs and reported separately, with its own displaced-gold count.

## 9. Persistence

`cube.bin` sits in the data directory next to `knowledge.bin`. It follows the store's
conventions (§ store.rs format docs):

```text
offset  size        field
0       6           magic  b"SAGECB"
6       4           format_version: u32 LE (= 1)
10      8           meta_len: u64 LE
18      meta_len    bincode(CubeHeader, basins, summaries' text and cites, flags, terms)  [DefaultOptions]
…       8+…         som:     u32 L, u64 n, then n f16 (L³ × 384)
…       8+…         mem:     u64 n, then SoA arrays chunk_id[n] u64, morton[n] u64, strength[n] f16,
                             last_reinforced[n] u32, reinforcements[n] u16, seen_access[n] u32, affect[n] [u8;4], flags[n] u8
…       8+…         cells:   u64 n, then SoA prefix u32, start u32, len u16, conductance [u8;26],
                             strength f16, halo [u8;4], basin [u32;3]
…       8+…         links:   u64 n_mem+1 offsets u32, u64 n_links, then target u64, kind u8, weight u8,
                             verified_day u16, evidence u32
…       8+…         summary embeddings: u64 n, n × 384 f32
…       8           checksum: u64 LE over every preceding byte (the store's `Checksum`)
```

- **Writes:** unique temp file, fsync, rename, then fsync the directory, under
  `cube.bin.lock`. Reuse `KnowledgeStore::save`'s helpers by factoring out
  `atomic_write(path, |w| …)`.
- **Validation at load:** magic, version and lengths are checked against the file size
  before allocating, then the checksum. The binding to the store and embedder is checked.
  Members must be sorted by Morton code, and cell ranges must cover the MemTable exactly.
- **Failure modes:** a damaged or foreign `cube.bin` is an error *for `--cube` commands
  only*, with the advice to run `sage dream --rebuild`. Product commands never open it.
- **Side files** (research build only):
  - `cube.feedback.jsonl`: append-only `{store_created, at, ids, verdict}`;
  - `last_answer.json`: the cited ids of the last `ask`;
  - `dream-report.json`: the last report.
- **What is lost if `cube.bin` is deleted:**
  - links, which are re-proposable;
  - summaries, which are regenerable;
  - strength history, which is partly recoverable from `MemoryMeta` and the logs.

  Feedback survives in its own log.

## 10. CLI and API (research build)

```text
sage dream [--budget SECS] [--relayout] [--rebuild] [--llm] [--no-summaries]
           [--dry-run] [--seed N] [--json]
sage search "<q>" --cube [--json] [--limit N]
sage ask "<q>" --cube [--topic] [--no-llm] [--json]
sage cube status [--json]           # sizes, ℓ*, placement quality + history, counts, last dream
sage cube show <chunk-id|source|"query"> [--between A B]   # position, cell, basin, links+evidence,
                                                             # affect, strength, wave from it
sage cube flags                     # contradictions / supersessions / possibly stale
sage cube resolve <flag-id> keep-new|keep-old|dismiss
sage feedback good|bad              # credits/blames the last answer's cited memories
sage cube export --format json|ply  # optional, for a 3D view
```

```rust
// src/cube/mod.rs
impl Cube {
    pub fn open(path: &Path, store: &KnowledgeStore) -> Result<Option<Cube>, CubeError>;
    pub fn build(store: &KnowledgeStore, p: &CubeParams, seed: u64) -> Cube;
    pub fn save(&self, path: &Path) -> Result<(), CubeError>;
    pub fn recall(&self, store: &KnowledgeStore, trace: &RetrievalTrace, dense: &[f32],
                  lex: &LexicalIndex, opts: &CubeRecallOptions) -> CubeRecall;
    pub fn dream(&mut self, store: &KnowledgeStore, history: &UseHistory, opts: &DreamOptions,
                 llm: Option<&dyn InferenceEngine>, reranker: Option<&dyn Reranker>) -> DreamReport;
    pub fn status(&self) -> CubeStatus;
}
// src/app.rs, #[cfg(feature = "research")]
impl Sage {
    pub fn search_cube(&self, q: &str, o: &SearchOptions) -> Result<(RetrievalResult, CubeRecall), AppError>;
    pub fn ask_cube(&self, q: &str, o: &AskOptions) -> Result<(Answer, CubeRecall), AppError>;
    pub fn dream(&mut self, o: &DreamOptions) -> Result<DreamReport, AppError>;
    pub fn feedback(&mut self, verdict: Verdict) -> Result<usize, AppError>;
}
```

**Product code touched**, all behind the feature or additive:

- `RetrievalTrace::dense_all` (or a `retrieve_with_dense` method);
- `atomic_write` factored out of `KnowledgeStore::save`;
- `store::Checksum` made `pub(crate)`.

`answer::extractive::split_sentences` is already `pub(crate)`. Nothing else changes in the
default build.

## 11. Complexity and latency (100k chunks, laptop CPU)

### Query time, added on top of the retriever

The retriever takes about 111 ms p50 in process, with the reranker, on dev
(`tuning-v0.7.md`).

| step | cost |
|---|---|
| dense vector | 0 if exposed; else 38 M MACs ≈ 2–4 ms |
| seeds → cells | 3 hash lookups |
| wave | T = 4 × M = 128 cells × (26 + links) ≈ 30k edge ops, plus ρ_q over ≤ 640 members (lookups) |
| candidates | ≤ 512 × (f1, f2 lookups, f3 384 MACs) ≈ 0.2 M MACs |
| f4 (bridge-term BM25) | one postings pass over ≤ 5 rare terms: ~1–3 ms |
| scoring, slot merge | µs |
| **total** | **≈ 2–8 ms p50, < 20 ms p95** (budget: < 100 ms) |

Process start adds the load of `cube.bin` (≈ 17 MB read plus checksum, ≈ 15–40 ms cold).
The eval measures per-process wall time, so this counts. If it matters, use `mmap` and skip
the checksum on read-only opens, verifying it in `sage cube status`. Both in-process and
per-process latency are reported.

### Dream time

See §7 (1 to 4 minutes at 100k, < 500 MB of RAM). It scales as O(N·U·D) for placement and
O(R·(M·26 + postings)) for replay, both linear in N.

### Scaling to 1M

1M chunks is not a target, but it is a sanity check:

- placement 1.6 T multiply-adds (≈ 1–3 min);
- ℓ* = 2;
- cube file ≈ 150 MB;
- query time unchanged, because the wave is bounded by M.

## 12. Failure modes and guards

| failure | guard / detection |
|---|---|
| Map distortion: unrelated neighbours, folds | conductance gating by exact centroid cosine; exact re-scoring of every candidate; kNN preservation and topographic error tracked per dream; random/hash-placed negative controls |
| Map organised by document, so the wave just finds same-document chunks | document centering γ; f7 feature; links; same-source fraction tracked (§2.3) |
| Activation floods hubs or the whole map | bounded lattice degree; mass-conserving restart; k-WTA (M); links capped at 8 per memory |
| Runaway reinforcement (rich get richer) | saturating updates; replay ∝ salience^0.6 + floor; decay; monitor the Gini of S and the share of replay held by the top 1% (alarm > 20%) and map-area share per basin |
| Coincidental bridges (common names, "v2") | IDF floor; entity-likeness; cosine floor V2; optional cross-encoder V3; audited link precision ≥ 0.9 |
| Displacing a correct hit (regression) | protected slots; τ_enter set for zero displaced gold on dev; ≤ 2 insertions; displaced-gold count reported on test |
| Changing abstention | the cube never seeds without a Medium+ hit and never changes `confidence`; inserted hits are `Low` |
| Cube out of date with the store | binding check; liveness check for every id at query time (unknown ids skipped); D0 sync. Falls back to the plain retriever, never fails a search |
| A correction overridden by a prior | supersession only from verified, conservative detection; superseded memories never seed; priors are δ-bounded tiebreakers |
| Hallucinated summary | extractive by default; LLM sentences kept only if lexically grounded in their citation |
| Layout churn between dreams | incremental training; drift cap; basin re-matching by Jaccard; full re-layout only on triggers |
| Non-determinism | PCA init; seeded sampling; deterministic tie-breaks; `--seed` recorded in the report |
| Overfitting the small multi-hop set | ≤ 8 fitted weights (logistic, L2, 5-fold CV); other constants fixed from the pilot before tuning; sealed test run once |
| Tone that measures topic, not tone | held-out Spearman gate; tone never in ranking |
| Privacy | nothing leaves the machine unless `--llm` names a remote provider; the same remote notice as `ask` |
| Research code harming the product | feature-gated; never writes `knowledge.bin`; product commands never read `cube.bin` |

## 13. Experiment plan (staged, with ablations)

Every stage reports numbers, including negative ones, in `eval/results/cube-*.md`. Tuning
uses dev only. The sealed test runs once at the end.

### Stage 0: earn the right to build dynamics (pilot, no product code)

**Done** (§2.3), on 492 chunks (dev docs plus 2 books):

- kNN preservation, map-neighbour rank, topographic error, same-source share, hubness and
  word-level bridge proximity;
- 3D vs 2D SOM vs random vs hash placement;
- γ ∈ {0, 0.5, 0.8}.

**Still to do:**

- The same measurements on dev docs plus all 20 books (an estimated 16k chunks, from the
  44.9 MB scaled store), using the
  *entity-level* bridge definition of §7.5 V1 (identifiers and mid-sentence capitalised
  terms) instead of rare words.
- 3D vs 2D at map sizes where most units are interior (≥ 12 per side).
- Map size 16³ / 24³ / 32³ at 100k. Embeddings for a 100k store take hours on CPU, so use the
  books plus a synthetic store from `knowledge::perf` (85k × 384), for cost only: placement
  time, RAM and ℓ*. Synthetic vectors say nothing about quality.

**Gate G0.** Map-local dynamics are worth building only if both hold at the 16k scale:

- (a) the SOM keeps ≥ 10× random placement's kNN@10 *and* ≥ 0.25 absolute at the 100k
  density. The pilot gave 0.34 at about 26 chunks/unit.
- (b) entity-bridge partners are within the 50 nearest on the map ≥ 1.3× as often as random
  cross-document pairs of the same documents. On the word-level proxy the pilot gave 0.40 vs
  0.27, i.e. 1.5×.

If (b) fails for every γ, the map-wave path is dropped: the cube becomes links plus basins
plus halo, and we record why.

### Stage 1: build the eval first

The eval is written independently of the cube code, as a dev split and a sealed test split,
on the same 16-document worlds plus extra documents written to create cross-document
bridges.

**`multi-hop`** (dev n ≥ 80, test n ≥ 80). Each question needs two evidence spans in two
documents. Rules:

- the question shares no distinctive word with the second span;
- the question doesn't name the bridge entity;
- validity is checked linguistically by `validate_split.py`, **never by the system's
  behaviour**, to avoid selection bias.

There are three subtypes: bridge entity (A → entity → B), comparison (same attribute, two
docs) and chain (event in A, consequence in B). The metrics are:

- **both@5** (primary): both spans in the top 5;
- any@5;
- answer accuracy with an LLM;
- for the cube, the share of gains attributable to each `via` kind.

**`topic-summary`** (dev n ≥ 15). "What do you know about X?" Each has 5 to 10 reference
key facts (with evidence spans) across ≥ 2 documents. The metrics are fact coverage (an
evidence span in the summary or its cited chunks), citation precision, and hallucinated
facts in LLM mode (target: 0).

**`correction`** (dev n ≥ 12). A `remember`ed note contradicts a learned doc fact ("Kestrel
staging moved to port 9443"). The metrics are: the new value is in the top 5 and above the
old; the answer uses the new value; the old value is reported as superseded.

**`salience`** (dev n ≥ 12). Two near-equivalent candidates, one of which was marked
important or 👍'd in a scripted session. The metric is whether the important one ranks
higher. The expected effect is small, because it is a tiebreaker.

**`interference`**. The existing categories plus the salience set, at 1×, 3× and 10×
distractors (the books). An **important memory recall** curve is reported against store
size.

**Power.** With n = 80, +10 points is 8 net questions. With ≤ 2 regressions among ≥ 12
discordant pairs, exact McNemar gives p ≈ 0.04. Report a paired bootstrap 95% CI and
McNemar for every comparison.

**Pre-registration.** Before any cube tuning, commit the primary metric, the thresholds, the
ablation list and these stop rules to `eval/results/cube-preregistration.md`.

### Stage 2: baselines without a cube

These run before any claim that the cube helps. All use the same scorer (§6.3) and slot
policy (§6.4), so only the *candidate generator* differs:

- **B0**: the plain v0.7 retriever.
- **B1, PRF-2hop**: candidates = BM25 top 50 for q ∪ bridge(q), plus dense top 50 for
  q_res.
- **B2, kNN-graph spreading activation**: personalised PageRank on the exact 10-NN graph
  (computed in the dream: 100k² × 384 ≈ 3.8 T MACs blocked, a few minutes), seeded like the
  cube.
- **B3, links only**: the dream's verified links, with no map.
- **B4** (reference, needs an LLM): LLM question decomposition into two retrievals. This
  shows what an LLM route gets; it is not a competitor for the no-LLM claim.

### Stage 3: cube recall, with placement and links but no consolidation yet

The full system is **C1**: wave + links + residual + bridge features, γ and η as set in
Stage 0.

**Ablations**, one factor at a time:

- −links (map wave only);
- −map (= B3);
- −query conditioning (ρ_q off);
- −conductance gating (θ_g = −1);
- −residual query;
- −bridge feature f4;
- γ = 0;
- η = 0;
- T ∈ {1, 2, 4, 8};
- M ∈ {32, 128, 512};
- seeds top 1 vs top 3;
- multi-seed bridge mode on/off.

**Placement controls:** random placement, hash placement (the v0.6 method), and a 2D SOM
with the same number of units. These must lose to the SOM for the map to have meant
anything.

**Link precision audit.** Label 200 dev links as correct or incorrect. Target precision
≥ 0.9.

**Product bar** (from the design doc), C1 vs B0:

- ≥ +10 points multi-hop both@5 on dev (CV);
- no existing category −1 point, which in practice means 0 displaced gold;
- added latency < 100 ms (in-process p95 and per-process p50).

**Scientific bar** (separate): C1 vs max(B1, B2, B3). Does the map add anything beyond a
graph or PRF? This is reported whatever it shows. If the map doesn't beat the best baseline
by ≥ 3 points, recommend shipping the simplest configuration that clears the product bar,
and keep the map only for what it is measured to help (consolidation, halo).

### Stage 4: "dreaming makes it measurably smarter" (the North-star claim)

**Protocol:** learn → measure (no dream) → `sage dream` with **no new input** → measure.
The metrics are multi-hop both@5, topic-summary coverage, correction, and all existing
categories (as guards).

**Ablations:**

- no replay (links only from a one-pass bridge-term scan);
- **no verification**: accept every proposal. We expect worse precision and more
  regressions; this shows verification is load-bearing;
- no summaries;
- LLM polish on vs off;
- salience-prioritised vs uniform replay;
- 1, 3 and 10 consecutive dreams.

The repeated-dream test is the stability check. Metrics must not degrade, and placement
drift, link count and strength Gini must level off rather than trend.

**The claim needs** a gain after dreaming, with no new input, on the sealed test.

### Stage 5: growth (staying sharp)

- Scaled runs at 1×, 3× and 10× distractors: cube vs plain on the existing categories,
  salience and multi-hop.
- A synthetic 100k store for latency, dream time and RAM. Synthetic text says nothing about
  quality, so only cost is read from it.

### Stage 6: affect

- Tone validity: held-out Spearman.
- Halo on/off.
- δ ∈ {0, 0.01, 0.02, 0.05} on the salience set.
- Arousal-weighted replay vs uniform.

Expected result, stated now: **no measurable effect on the multi-hop or summary metrics**, a
small effect on salience. If that's what we see, affect stays a tiebreaker and a report
field, and we say so.

### Stage 7: sealed test, once

Run the final configuration chosen on dev, with the B0 to B3 baselines, on the sealed split.
Report everything: aggregates, per-category results, displaced gold and latency.

### Stop rules (pre-registered)

1. **G0 fails on bridge proximity for every γ.** Drop the map-wave path; continue with links
   and basins only.
2. **No configuration reaches +10 both@5 on dev CV** after the planned ablations, with no
   further tuning loops. Report a negative result, and don't touch the sealed test.
3. **Clearing the bar would need the cube to change abstention or displace protected hits.**
   Not allowed, and reported as a failure of the approach.
4. **The repeated-dream test shows drift or degradation.** Fix the dynamics before any
   further eval.

### Expectations, written down before the data

E1 and E2 were written before the pilot. The pilot supports both on 492 chunks (§2.3), but
they still need checking at scale. E3 to E5 come before any retrieval experiment.

- E1: the 3D SOM keeps a minority of each memory's 10 true neighbours, but far more than
  random or hash placement. Pilot: 0.34 to 0.50 vs 0.02.
- E2: without centering, map neighbourhoods are dominated by same-document chunks. Pilot:
  93%.
- E3: on bridge-entity multi-hop, B1 (PRF) and B3 (links) each capture most of C1's gain;
  map-only diffusion adds ≤ 2 points over links.
- E4: basin summaries beat "top-k chunks for the topic query" on fact coverage only for
  multi-document topics.
- E5: affect has no measurable effect outside the salience category.

## 14. Open questions

- **Placement input.** Is the stored, title-prefixed embedding the right input, or should
  the dream embed each chunk's body without its header for placement only? That costs a
  full re-embed, hours on CPU at 100k, so it only makes sense if γ-centering doesn't get
  close.
- **Map dimension.** Does a 3D map beat a 2D map of the same size? In the pilot it didn't
  (0.50 vs 0.51 kNN@10 at 125 vs 121 units, §2.3). On such a small lattice that is weak
  evidence either way. 3D stays because it costs nothing extra here. Stage 0 at scale and
  Stage 3's placement controls decide whether it is worth keeping at all.
- **Map size.** How should the map grow with the store? Preservation fell from 0.50 to 0.34
  as the density rose from about 4 to about 26 chunks per unit. Whether a 32³ map at 100k is
  worth its dream-time cost is a Stage 0 measurement.
- **A second link source.** The multi-hop eval will show whether entity-like term bridges
  cover most real bridges, or whether an LLM-free entity normaliser is needed (aliases such
  as "M. Okafor" vs "Maria Okafor").
- **Pointers or the store.** Should basins and summaries become first-class objects in
  `knowledge.bin` if they prove themselves? Not before Stage 7, and only with a format
  version bump.
