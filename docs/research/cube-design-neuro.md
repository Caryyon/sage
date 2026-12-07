# Memory Cube and dreaming: a neuroscience-faithful design

> **Appendix B to [`memory-cube-design.md`](memory-cube-design.md)**, kept as written. The
> synthesis grafts its concept cells, bridged cross-encoder, replay, verification, affect roles
> and baselines onto Appendix A. Where the two differ, the synthesis wins; its §2.2 lists what
> was changed and why.

Status: research design, branch `research/memory-cube` (on v0.7, PR #65). No code yet.
Brief: `docs/v0.7-learning-design.md`, "North star" and "Research track: the Memory Cube",
including the two decisions (where affect comes from, what the cube must make SAGE better
at, and the success bar).

This is the design written from one angle: **complementary learning systems (CLS) and
hippocampal indexing theory, made computational**. Every mechanism below is a named
neuroscience principle turned into an algorithm with a measurable prediction. Where the
brain analogy doesn't hold, or where it predicts that the cube *won't* help, this document
says so.

---

## 0. Summary

- **Two systems, one source of truth.** The `KnowledgeStore` is the hippocampus: one-shot,
  episodic (each chunk carries its source, heading, ordinal and time), lossless, recalled by
  pattern completion (hybrid retrieval + reranker). The cube is the neocortex: it learns
  slowly and only offline (in dreams), and holds *structure*: a topographic map, an
  associative link graph between memories, concept hubs and schemas. It holds **chunk ids
  and sentence spans, never text**. Every word SAGE shows still comes from the store at query
  time.
- **What actually carries the multi-hop gain is the link graph, not the map.** A 3D map
  places neighbours by embedding similarity, and dense retrieval already finds memories that
  are similar to each other. Multi-hop needs links between memories that *aren't* similar
  ("server moved to Oslo" ↔ "Maria Okafor leads Kestrel"). Those links come from
  **overlapping replay** (Lewis & Durrant 2011): replaying a memory together with others that
  share a sparse "concept cell" (an entity, ID or name), and keeping the link only after
  checking it against the store. The map's jobs are coarser: it groups memories into regions
  for schemas, generates candidate pairs for contradiction checks, stratifies interleaved
  replay, and carries the affect halo. My prior is that the map adds about 0 points to
  multi-hop recall (hypothesis H5).
- **Recall = plain retrieval + one hop of spreading activation + a conservative gate.** The
  plain v0.7 result is computed unchanged. Its top 3 hits seed activation along verified
  links. The best 3 associates are scored by the existing cross-encoder with a *bridged*
  query (question + the seed sentence that names the shared concept). An associate can
  replace only hit 4 or 5, and only if its two-hop probability beats that hit by a margin.
  If plain confidence is `none`, the cube does nothing, so abstention is unchanged. Added
  cost: about 1 ms of graph work plus 3 short reranker pairs, roughly 30–80 ms (§8.6).
- **Dreaming = prioritised, interleaved replay.** Each cycle replays half prioritised
  memories (need × gain, with arousal, tagging and novelty as multipliers, after Mattar & Daw
  2018 and McGaugh 2004) and half a stratified uniform sample of old ones (CLS
  interleaving). Replay trains the map slowly, proposes links that it then verifies in
  tiers (free lexical-context check, then reranker, then LLM if one is configured), builds
  concept and region schemas with extractive summaries made of pointers, flags
  contradictions and stale facts, applies homeostatic decay to use-based link strength, and
  writes a digest ("while you were away I connected X and Y").
- **Affect is salience and only ever a prior.** Its inputs: novelty (already stored),
  explicit marks, cited use (ACT-R base-level activation from `access_count`, `learned_at`
  and `last_accessed`), and valence/arousal projected from the stored embeddings. Arousal
  changes *what gets replayed first*, not what ranks first. Importance and novelty break ties
  in ranking, and nothing else.
- **The competing theory gets tested.** REMERGE (Kumaran & McClelland 2012) explains
  multi-hop inference by *online* recurrent retrieval over episodes, with no consolidation.
  Its SAGE version is "online bridging": take the top hit's concepts and query again. It is
  the key baseline (A1). If A1 matches the cube, dreaming isn't what helps multi-hop, and the
  write-up will say so.
- **Size at 100k chunks:** `cube.bin` ≈ 24 MB (the store's embeddings alone are 154 MB).
  First full dream at 100k on an 8-core laptop: about 2–4 min of CPU work plus a
  reranker-verification budget (default 10 min, about 20–45k pairs). Nightly increments are
  seconds plus the budget.
- **Invariants:** the store is never written; without `--cube` the output is byte-identical
  to v0.7; deleting `cube.bin` restores v0.7 exactly.

---

## 1. The mapping: what is modelled, and where it is deliberately unfaithful

| brain mechanism | computational principle | SAGE component | faithful? | tested by |
|---|---|---|---|---|
| Hippocampal one-shot episodic encoding; pattern separation (dentate gyrus) | similar episodes get distinct codes, so they don't overwrite each other | `KnowledgeStore`: one chunk per episode with context (source, heading path, ordinal, `learned_at`); exact lexical matching and near-duplicate suppression keep look-alike facts apart | functionally yes; lossless permanent storage is not | existing v0.7 eval |
| CA3 pattern completion | a partial cue recalls the whole episode | hybrid retrieval → reranker (`Retriever`) | yes | existing eval |
| Hippocampal indexing (Teyler & DiScenna 1986; Teyler & Rudy 2007) | memory is an index that *reinstates* distributed content | cube entries are chunk ids and byte spans; recall and summaries reinstate the text from the store | inverted in *where* the content lives (both content and index are in the store; the cube is an index of indices); faithful in "index → reinstatement" | invariant I5 |
| Neocortical slow learning with interleaving (McClelland, McNaughton & O'Reilly 1995; Kumaran, Hassabis & McClelland 2016) | slow learning rate; old and new items interleaved, so new learning doesn't wreck old structure | SOM prototypes change only during dreams, small η, 1:1 prioritised:old replay | yes | H6 |
| Cortical topographic maps | neighbouring units code similar inputs | 3D self-organising map (lattice, octree growth) | yes in form; its *use* to SAGE is uncertain | H5 |
| MTL concept cells (Quian Quiroga et al. 2005), ATL semantic hub (Patterson et al. 2007) | sparse, invariant units bind every episode about one entity | concept vocabulary with a sparsity cap (document frequency ≤ D_max), postings, concept schemas | abstract but yes | H1, H4 |
| Overlapping replay builds schemas (Lewis & Durrant 2011); relational inference improves after sleep (Ellenbogen et al. 2007) | replaying memories that share elements binds them and supports inference across them | a replay event = a focal memory + concept-sharing partners → link proposal → verification | yes | H1, H11 |
| REMERGE (Kumaran & McClelland 2012) | multi-hop by recurrent retrieval at recall time, no consolidation | **baseline A1 (online bridging)** | yes: it is the rival hypothesis | H2 |
| Prioritised replay (Mattar & Daw 2018); sleep triage (Stickgold & Walker 2013) | replay what will be needed, and what replay would change most | priority = need × gain | yes | H7 |
| Amygdala modulation of consolidation (McGaugh 2004) | arousal strengthens consolidation, not what a cue retrieves | arousal multiplies replay priority, never relevance | yes | H7, H10 |
| Novelty → dopamine (Lisman & Grace 2005) | novelty boosts consolidation | novelty in gain | yes | H7 |
| Behavioural tagging (Frey & Morris 1997; Moncada & Viola 2007); retroactive enhancement of related memories (Dunsmoor et al. 2015) | weak memories close in time or meaning to a strong event get consolidated too | temporal tag (same learn session as an important item) and semantic halo (affect diffused over the map) multiply priority | yes | H7 (ablation) |
| Schema-accelerated consolidation (Tse et al. 2007); SLIMM (van Kesteren et al. 2012) | schema-congruent information integrates fast; novel information needs more hippocampal replay | congruence at placement: congruent → joins a schema at once, less replay; incongruent → more replay | yes | exploratory |
| Trace transformation (Winocur & Moscovitch 2011) | consolidation builds a gist version while the detailed episode stays hippocampus-dependent | schema summaries (gist, made of pointers) next to the exact store (detail, forever) | yes | H4 |
| Reconsolidation (Nader, Schafe & LeDoux 2000) | recalled or updated memories become labile and are restabilised | links of a changed source's chunks are re-verified; links used at recall are re-verified in context | loosely | §9.8 |
| Synaptic homeostasis in sleep (Tononi & Cirelli 2014) | sleep scales synapses down and prunes the weakest | per-cycle multiplicative decay of use-strength; pruning of unverified links | yes | H11 |
| Forgetting | memories become inaccessible | **not modelled.** The store is lossless; "dormant" only lowers replay priority | deliberately unfaithful (a product promise) | invariant I1 |

The brain analogy predicts two things that matter for the success bar, and both are
uncomfortable:
1. CLS says the *neocortex* is good at generalisation and gist, while specific facts stay
   hippocampal. So the cube should help *summaries* and *association*, and should not be
   expected to improve plain fact recall. That fits the brief, which makes interference a
   guardrail rather than a feature.
2. REMERGE says multi-hop inference doesn't need consolidation at all. If that holds for
   SAGE, an online second retrieval gets most of the gain. §15 tests it directly.

---

## 2. Pre-registered hypotheses

Primary (the decision): **H1** (success bar) and **H2** (justification). Secondary: H3, H4.
The rest are exploratory and reported either way.

| id | hypothesis | prediction (my prior) | kill / negative-result rule |
|---|---|---|---|
| H1 | One dream + cube recall raises multi-hop joint recall@5 by ≥ 10 points over plain v0.7 on dev and sealed test; no category regresses > 1 point; added p95 in-process latency < 100 ms at 100k chunks | likely: +10 to +25 | below +10 on sealed test → not on the default path |
| H2 | Cube recall ≥ online bridging (A1) on multi-hop, at lower or equal latency | uncertain: within ±3 points of A1 | if A1 ≥ cube − 1, report that dreaming isn't what helps multi-hop; consider shipping A1 instead |
| H3 | Verification matters: unverified links (A6) lower link precision and cause more single-hop regressions; tier-1 link precision ≥ 0.85 | likely | if A6 ≈ A2 at equal regressions, drop tier-1 and keep the cheaper tier 0 |
| H4 | Concept-schema summaries raise topic key-fact coverage by ≥ 10 points at an equal word budget versus plain top-k | likely +5 to +20; region schemas less | below +5 → summaries are a convenience, not a capability |
| H5 | A 3D map preserves embedding neighbourhoods better than 2D (trustworthiness@10 +0.02); spreading over map neighbours adds ≤ 1 point to multi-hop | 3D ≥ 2D by a little; map spreading ≈ 0 | the map stays off the recall path |
| H6 | Without interleaving, adding a new corpus churns old regions (ARI drop ≥ 0.2); with 1:1 interleaving churn ≤ 0.05. Recall unaffected either way | likely (classic CLS result) | if no churn difference, interleaving is dropped as unneeded |
| H7 | Under a budget covering ≤ 25% of verification needs (100k), prioritised replay links the bridges of important or aroused memories ≥ 2× faster (nights to 80% linked) than uniform replay; no difference with an unlimited budget | likely, but only under budget | if no difference under budget, the priority is reduced to "new first" |
| H8 | The importance/use tie-break raises salience-category hit@1 by ≥ 10 points with no change elsewhere | small; tie-breaks rarely fire | report the fire rate either way |
| H9 | Note-based corrections: the new fact ranks above the old one and the old one is marked superseded in ≥ 90% of correction questions; `relearn` stays 1.000 | likely | below 90% → corrections need the online path (§9.6) |
| H10 | Projected valence Spearman ρ ≥ 0.5, arousal ρ ≥ 0.4 on held-out labelled sentences | valence likely, arousal borderline | if arousal < 0.4, arousal is removed from priority (amygdala term off) |
| H11 | Multi-hop recall rises from cycle 0 to cycle 1 and does not fall over 10 more cycles with no new input and no use | likely, because verified links don't decay | any fall → decay is eroding verified knowledge (a bug) |
| H12 | At 17k and ~100k chunks, recall of important memories with the cube ≥ plain (it may not drop more than plain's own drop) | ≈ equal | any extra drop fails the guardrail |

---

## 3. Architecture

```
                       learn / remember (one-shot, unchanged)
files ──▶ KnowledgeStore (knowledge.bin)  ◀──────── "hippocampus": exact, episodic, lossless
             │   chunks, embeddings, MemoryMeta (learned_at, access_count, last_accessed,
             │   novelty, importance)                       never written by the cube
             │
             │ read-only snapshot              access/feedback episodes (cube.episodes.jsonl)
             ▼                                              │
        sage dream  ─── replay (prioritised + interleaved) ─┘
             │   map learning · concept extraction · link proposal → tiered verification
             │   schemas + pointer summaries · contradictions/staleness · decay · digest
             ▼
        cube.bin  ◀───────────────────────────────────── "neocortex": slow, structural, pointers only
             │   TopoMap (3D SOM) · MemRec per chunk · link graph (CSR) · concepts · schemas
             ▼
query ──▶ Retriever (unchanged) ──▶ plain top-k ──▶ CubeRecall: seeds → 1-hop spreading
                                                 → bridged rerank → gate → priors → topic
                                                 ──▶ hits (+ via), associations, schema
```

---

## 4. Data structures

Notation: N chunks, d = 384 (BGE-small), `e_i` = the store's L2-normalised row for chunk i.
The cube refers to memories by **chunk id** (`StoredChunk::id`, a `u64` that is never
reused), never by row: rows move when sources are removed (`remove_rows_of` compacts). A
chunk's text never changes under the same id (a changed file gets new ids), so a pointer
`(chunk_id, byte range)` is valid exactly when the id still exists.

Records are fixed-size little-endian so `cube.bin` loads as a bulk read, like the store's
embedding matrix. Fractions are quantised to `u8` (/255) or `i8` (/127): plenty for priors,
and no `half` dependency in the default dependency set.

```rust
/// One per stored chunk the cube knows about. Sorted by chunk_id. 32 bytes.
#[repr(C)]
struct MemRec {
    chunk_id: u64,
    bmu: u32,               // cell index; u32::MAX = not placed yet
    last_replay_cycle: u32,
    flags: u16,             // PLACED, DORMANT, SUPERSEDED, CONTRA_SUSPECT, STALE_SUSPECT,
                            // LINKS_DIRTY, REMOVED (tombstone until compaction), CONGRUENT, NOTE
    replay_count: u16,
    qerr: u16,              // 1 − cos(e_i, prototype), /65535
    consolidation: u8,      // c_i ∈ [0,1]: how much replay it has had (saturating)
    need: u8,               // last computed need (for reports and tie-breaks)
    importance_eff: u8,     // max(explicit, use), §5.3
    use_strength: u8,       // ACT-R-derived u_i
    valence: i8,            // [−1,1]
    arousal: u8,            // [0,1]
    novelty: u8,            // copy of MemoryMeta::novelty (or the dream's approximation)
    congruence: u8,         // schema congruence at placement, §6.4
    _pad: [u8; 2],
}

/// Map cell (leaf or internal octree node). 32 bytes; prototypes stored separately.
#[repr(C)]
struct CellRec {
    addr: u32,              // level (3 bits, 0..=4) | x | y | z (8 bits each, finest 256-grid corner)
    parent: u32,            // u32::MAX for level-0 cells
    first_child: u32,       // u32::MAX for leaves; 8 consecutive children
    members: u32,           // count (the member lists are rebuilt from MemRec::bmu at load)
    qerr_mean: u16,
    coherence: u16,         // mean cos(member, prototype)
    halo: [u8; 4],          // diffused (importance, arousal, |valence|, novelty)
    region_schema: u32,     // u32::MAX if none
    _pad: [u8; 4],
}

/// Directed link, stored in both directions. CSR: offsets[N+1] (u32) + edges. 12 bytes.
#[repr(C)]
struct EdgeRec {
    dst: u32,               // MemRec index
    concept: u32,           // ConceptRec index of the bridging concept; u32::MAX for none
    kind: u8,               // Bridge, BridgeSameSource, CoUse, Supersedes, SupersededBy,
                            // Contradicts (suspect), MapNeighbor (ablation only)
    level: u8,              // verification tier reached: 0 cheap, 1 reranker, 2 LLM, 3 user
    verified: u8,           // v ∈ [0,1]: verification probability at `level` (static)
    use_strength: u8,       // s ∈ [0,1]: Hebbian credit from co-use (decays)
}

/// A sparse "concept cell". 16 bytes + its string in a blob.
#[repr(C)]
struct ConceptRec {
    str_off: u32, str_len: u16,
    kind: u8,               // Name, Phrase, Identifier, Acronym, Number
    flags: u8,              // HUB (df > D_max), AMBIGUOUS (component of several phrases), GENERIC
    df: u32,                // chunks containing it (text, title or heading)
    n_sources: u32,
}
// Concept postings: CSR over MemRec indices (offsets[n_concepts+1] + u32 list).

struct Schema {
    id: u32,
    kind: SchemaKind,       // Concept(concept_idx) | Region(Vec<cell idx>)
    label: String,          // concept surface form, or the top 3 c-TF-IDF terms of the region
    summary: Vec<SentPtr>,  // extractive gist: pointers only
    llm_summary: Option<LlmSummary>, // optional enrichment: text + per-sentence citations
    built_cycle: u32,
    dirty: bool,            // members changed since built
    coherence: f32,
}
#[repr(C)] struct SentPtr { chunk_id: u64, start: u32, end: u32 }  // byte range in StoredChunk::text
struct LlmSummary { sentences: Vec<(String, Vec<u64 /*chunk ids*/>)>, engine: String, cycle: u32 }

struct Cube {
    header: CubeHeader,
    cells: Vec<CellRec>, prototypes: Vec<f32>,  // n_cells × d, unit rows
    mems: Vec<MemRec>, id_to_mem: FxMap<u64, u32>,
    edge_off: Vec<u32>, edges: Vec<EdgeRec>,
    concepts: Vec<ConceptRec>, concept_str: String, cpost_off: Vec<u32>, cpost: Vec<u32>,
    schemas: Vec<Schema>,
    rejected: FxSet<(u32, u32)>,                // verified-negative pairs, never re-proposed
}
```

### 4.1 Sizes at 100k chunks

Map size follows the SOM rule of thumb U ≈ 5√N (Vesanto & Alhoniemi 2000): 1,581 → a level-0
lattice of 12³ = 1,728 cells, at most about 4,000 after octree splits.

| section | count | bytes |
|---|---:|---:|
| `MEMO` MemRec | 100,000 × 32 B | 3.2 MB |
| `EOFF` + `EDGE` (mean out-degree 8, cap 12) | 800,000 × 12 B + 0.4 MB | 10.0 MB |
| `PROT` prototypes (f32) | ≤ 4,000 × 384 × 4 B | ≤ 6.1 MB (2.7 MB at 1,728) |
| `CELL` | ≤ 4,000 × 32 B | 0.13 MB |
| `CONC` + strings + postings (~40k concepts, ~6 per chunk) | | 3.6 MB |
| `SCHM` (≤ 5,000 concept + ≤ 800 region schemas × ~12 SentPtr) | | 1.2 MB (+0.4 MB optional LLM text) |
| `REJE`, `DREA`, header | | < 1 MB |
| **total `cube.bin`** | | **≈ 24 MB** |

In memory at query time: the same plus `id_to_mem` (≈ 3 MB). Dev split (178 chunks): < 100 KB.
For comparison, the store at 100k holds 154 MB of embeddings plus about 45 MB of text.

---

## 5. Affect (salience): computation

Wording toward users is "importance" and "tone"; SAGE never says it feels anything.

### 5.1 Novelty (encoding novelty, free)
`MemoryMeta::novelty` (1 − max cosine to other sources at insert time) is copied as is: it
describes the *encoding event*, as the hippocampal novelty signal does. For `None` (migrated
memories) the dream computes an approximation: 1 − max cosine over the members of the
memory's cell and its 26 neighbours (other sources only), flagged approximate.

### 5.2 Explicit marks (strongest)
`MemoryMeta::importance` (0.75 for `remember`, 1.0 for `--important`, kept across re-learns
by `app.rs`). In the research build, answer feedback adds episodes (§12): good credits the
cited memories (+1), bad blames them (−1). Feedback decays with a 30-day half-life.

### 5.3 Use (cited, not merely retrieved): ACT-R base-level activation
`access_count` already counts only *citations* in non-abstained answers (`Sage::record_access`),
so "merely retrieved doesn't count" holds. With the standard approximation of ACT-R base-level
activation (Anderson & Schooler 1991; Petrov 2006), decay d = 0.5, n_i = `access_count`,
L_i = days since `learned_at` (≥ 1):

```
B_i = ln((n_i + 1) / (1 − d)) − d · ln(L_i)
u_i = σ(B_i − 1.0)                       # use-derived need ∈ (0,1)
U_i = u_i if n_i > 0 else 0              # a never-cited memory has no use importance
importance_eff_i = clamp(max(I_explicit_i, 0.8·U_i) + 0.2·fb_i⁺ − 0.3·fb_i⁻, 0, 1)
```
Reference points: never cited, 100 days old → u = 0.07; cited 10 times over 30 days → 0.6.
Spaced-repetition behaviour (importance fades unless reinforced) falls out of the `−d·ln L`
term.

### 5.4 Tone: valence and arousal, projected from stored embeddings
No extra model and no per-chunk LLM call.
- **Anchors:** about 40 short phrases per pole, stored in `eval/cube/affect-anchors.json`
  (positive/negative valence; high/low arousal, e.g. "URGENT: production is down, act now" vs
  "a routine, uneventful maintenance note"). They are embedded once per embedder as
  *documents* (no BGE query prefix), cached in the cube header.
- **Direction:** option A, `d = normalise(mean(E⁺) − mean(E⁻))`. Option B, ridge regression of
  the labels on 384-d embeddings (λ by 5-fold CV), whose weight vector is also a direction.
  Pick the one with the higher held-out ρ.
- **Calibration:** `eval/cube/affect-labels.jsonl`: about 300 sentences written for the
  purpose (incident notes, recipes, letters, manuals, minutes; *never* eval documents), rated
  1–9 for valence and arousal by two raters, or by an LLM with a 50-item human audit and the
  agreement reported. Fit an affine map plus clamp (or isotonic) on 70%, report Spearman ρ on
  30% (H10).
- `valence_i = cal_v(e_i · d_v) ∈ [−1,1]`, `arousal_i = cal_a(e_i · d_a) ∈ [0,1]`. Cost: 2 dot
  products per chunk (77M FLOP at 100k).
- With an LLM configured, a dream *may* re-score the 200 highest-importance memories (a
  1–9 rating prompt) and use those values instead. The source is recorded.
- Honest caveat: in technical text, "tone" mostly measures urgency ("outage", "data loss").
  That is useful salience, but it is not importance, which is why tone only reorders replay.

### 5.5 The halo (emotional context around a memory)
Per cell, `A_u` = the mean over members of (importance_eff, arousal, |valence|, novelty).
Diffuse over the lattice three times: `A ← (1−γ)·A + γ·mean_{26-neighbours}(A)`, γ = 0.3.
`halo_i = A_{BMU(i)}`. Use: replay priority only (Dunsmoor-style retroactive enhancement of
semantically related memories). Never ranking.

### 5.6 Roles (from the design doc, made precise)
| signal | replay priority | recall |
|---|---|---|
| importance_eff (explicit + use + feedback) | need term | tie-break prior |
| novelty | gain term | tie-break prior (small weight) |
| arousal (+ halo arousal) | multiplier ("amygdala") | none |
| valence | |valence| a small multiplier | none (shown in `cube show` only) |
| temporal tag (same session as an important item) | multiplier | none |

---

## 6. Placement and map learning (the slow neocortical map)

### 6.1 Geometry
- Level-0 lattice: G³ cells, `G = clamp(round((5·√N)^(1/3)), 3, 16)`: N = 178 → 4³; 17k → 9³;
  100k → 12³. Cell centres sit in a continuous [0,256)³ space, so octree children (level
  1..4, down to 1/256 of the axis) share one coordinate system. That gives the "256³
  addressable, only occupied cells stored" layout of the design doc.
- Neighbourhood: the 26 surrounding cells at the same level; across levels, any leaf whose
  box touches the cell's box.
- Prototypes are unit vectors (a spherical SOM: cosine BMU).

### 6.2 Bootstrap (the first dream, or after a reindex changes the embedder)
1. **Linear initialisation:** the top 3 principal components of a 10k-row sample
   (randomised power iteration, about 1 s). The prototype at lattice coords g is
   `normalise(μ + Σ_k a_k(g)·√λ_k·v_k)`, with `a_k` spanning ±2 (standard SOM linear init,
   deterministic).
2. **Batch SOM**, E = 6 epochs, σ falling linearly from G/3 to 0.7 cells:
   `p_u = normalise(Σ_i h(b_i,u)·e_i / Σ_i h(b_i,u))`, `h = exp(−‖g_b − g_u‖² / 2σ²)`.
   BMU search is **local** after epoch 1 (the previous BMU's neighbourhood within radius 2:
   ≤ 125 cells), with a full search for 2% of rows per epoch to catch jumps.
   Cost at 100k: epoch 1 (full search) 100k × 1,728 × 384 = 66 GFMA; later epochs about
   5 GFMA each. Roughly 30–90 s on 8 cores.

### 6.3 Nightly learning (slow, interleaved)
For each replayed memory x = e_i, in the interleaved batch order (§9.2):
```
b = BMU(x)            # local search around the previous BMU; global for unplaced memories
for u within lattice radius 2σ of b:
    p_u ← normalise(p_u + η·h(b,u)·(x − p_u))
η = max(η_min, η_0 / (1 + cycle/T))      # η_0 = 0.05, η_min = 0.01, T = 10: slow learning
σ = 0.8 cells (fixed after bootstrap)
```
New chunks are **not placed at learn time**. In CLS terms they are hippocampus-only until
replayed. They are fully retrievable (the store has them); they simply have no links yet.
At load, recall gives unplaced memories a *provisional* BMU (nearest prototype, no learning)
only for halo and congruence lookups.

### 6.4 Schema congruence at placement (SLIMM)
`cong_i = max(cos(e_i, centroid(S)) over region schemas S near BMU_i, concept overlap
J(concepts_i, concepts_S))`. If `cong_i ≥ θ_cong` (0.75), the memory joins S immediately
(its summary is marked dirty) and its replay gain is scaled by 0.7. Otherwise the gain is
scaled by 1.3: incongruent material needs more hippocampal replay before it is integrated.
Prediction to check: congruent documents appear in summaries after fewer cycles under a
fixed budget.

### 6.5 Octree growth (Stage 2, only if crowding demands it)
After a cycle, a leaf with `members > C_max = max(64, 4·N/U)` and mean qerr above the 90th
percentile is split into 8 children: k-means (k = 8, 10 iterations) on its members, with
children ordered onto the 2×2×2 sub-lattice by the parent's local top-3 PCs, then 2 local
SOM epochs. Leaves that stay empty for 5 cycles are merged back. Depth ≤ 4. A growing SOM's
magnification already gives dense regions (books) more cells, so this may never be needed.
Stage 2 measures crowding first.

### 6.6 What the map is *for* (and isn't)
- **Is:** the coarse quantiser for all-pairs work at 100k (the candidate pairs for
  contradictions and map-neighbour links are cell + 26 neighbours: about 27 × 60 candidates
  instead of N); region schemas; stratified interleaving; the affect halo; `cube export`
  for a visualiser.
- **Isn't:** a recall path for single-hop. Dense retrieval already finds embedding
  neighbours. Map spreading at recall is ablation A3, off by default, and expected ≈ 0 (H5).

---

## 7. Concepts and the associative link graph

### 7.1 Concept extraction (the dream builds this; no NLP model)
Run over `StoredChunk::text`, the source title and `heading_path`, with **original case**
(the BM25 tokenizer lowercases, so the cube tokenises on its own and leaves `lexical.rs`
untouched).
- Tokens: maximal alphanumeric runs joined by inner `-`, `_`, `.`, `:` (`KES-1418`, `v2.3`,
  `10.0.0.5`).
- Entity-like:
  - **Identifier:** letters + digits (`PTG-E409`).
  - **Acronym:** all caps, length ≥ 2.
  - **Name:** capitalised and not sentence-initial, or sentence-initial when the corpus shows
    that word capitalised in ≥ 90% of its mid-sentence occurrences.
  - **Phrase:** 2–4 consecutive Names (`Maria Okafor`, `Elm Hollow`).
  - **Number:** ≥ 3 digits, not a year 1900–2100 (ports, amounts).
- Stoplist for generic capitalised words: weekdays, months, The/This/I/Mr/Mrs/Dr,
  Chapter/Section/Step/Table/Figure/Note, and so on.
- Flags:
  - `HUB` if df > D_max = max(20, 0.0005·N). The sparsity constraint on concept cells: at
    100k, ≤ 50 chunks.
  - `AMBIGUOUS` for a component of ≥ 2 different phrases. "Maria" is the component of
    "Maria Okafor" and "Maria Lindqvist", exactly the trap in the dev split.
  - `GENERIC` for an acronym with df > D_max/2.
- Concepts are matched lowercased; `surface` keeps the most frequent original form for
  display.
- Occurrences in the title or headings count, so a chunk under "Project Kestrel > Rollback"
  carries "Kestrel" even if its text doesn't (the `heading` category exists because of such
  chunks). To stop title concepts from linking every chunk of A to B, links are capped per
  (concept, source pair) (§7.2).

### 7.2 Link proposal (overlapping replay)
For a replayed focal memory i:
```
for c in concepts(i) where !HUB && !AMBIGUOUS && n_sources(c) ≥ 2:
    for j in postings(c):
        skip if j == i or j superseded/removed or (i,j) ∈ rejected
        kind = Bridge                       if source(j) ≠ source(i)
             = BridgeSameSource             if same source, |ordinal diff| > 2, other section
             = skip                         otherwise (store.neighbors already covers it)
        features f_ij (below) → v0 = σ(w·f + b)                  # tier 0
keep, per (c, source(j)), the best 2 j by v0; keep the top P = 8 per i with v0 ≥ τ0
insert/refresh both directions, level 0; queue the top V = 3 per i for tier 1, keyed by priority P_i·v0
```
Co-use links come from episodes (§9.5), not from proposals.

### 7.3 Verification against the store (tiered)
Each link must be grounded in text that is in the store *now*.
- **Tier 0 (free, every proposal)**, features:
  - concept specificity `idf(c) / max_idf`;
  - concept kind (Phrase/Identifier > Name > Number);
  - **Lesk context overlap**: IDF-weighted Jaccard of the content words within ±12 tokens of
    c in i and in j. This tells "Kestrel API server" from "the kestrel hovered over the
    field" in a distractor book;
  - `cos(e_i, e_j)`;
  - number of shared non-hub concepts;
  - number of non-hub concepts the two *sources* share (document-level relatedness).

  Logistic weights are fitted on `eval/cube/link-labels.jsonl`: about 400 proposed pairs from
  the dev documents + books, labelled "same referent and informative" by a person (or an LLM
  with a human audit). Never eval questions. Threshold τ0 is set for precision ≥ 0.7 on the
  held-out 30%.
- **Tier 1 (cross-encoder, budgeted)**: `r = reranker(q = sentence of i containing c (≤ 48
  tokens; for a title/heading concept, "title > heading" + first sentence), passage =
  embed_text_for(j) truncated to 160 tokens)`. `v1 = σ((r − r0)/T)`, with r0 and T fitted on
  the same labels. Keep if v1 ≥ τ1 (set for precision ≥ 0.85), otherwise delete the edge and
  add the pair to `rejected`. One direction, from the higher-priority side.
- **Tier 2 (LLM, optional, budgeted)**: for edges touching memories with
  importance_eff ≥ 0.75, ask: "Passage A: … Passage B: … Do A and B talk about the same
  '<concept>'? Answer YES or NO." YES/NO sets v to 0.95/0.

Throughput, measured basis: the jina int8 reranker scored 10 full-length pairs in about 232 ms
with per-pair runs in parallel on the 16-core desktop (`tuning-v0.7.md`). Tier-1 inputs are
about half as long, so expect about 80 pairs/s on the desktop and 30–50 pairs/s on an 8-core
laptop: 18k–45k pairs in a 10-minute budget. A user corpus of a few thousand chunks is
covered in one dream. 100k chunks (mostly books) needs several nights, which is exactly where
prioritised replay matters (H7).

### 7.4 Edge weight and its dynamics
`w_ij = max(v_ij, s_ij)`:
- v = verification probability at the highest tier reached. It is static, because it is
  grounded in the store, and it is recomputed only on reconsolidation.
- s = Hebbian use-strength.

Synaptic homeostasis per cycle: `s ← s·(1 − λ_s)`, λ_s = 0.05 (half-life about 14 cycles).
Prune an edge when `w < 0.05` and it is not level 3. So **verified knowledge never decays
away** (H11), and use-derived strength fades unless it is used again. Out-degree is capped at
12 by w (the weakest goes first).

Recall gain per kind: Bridge 1.0, CoUse 0.8, BridgeSameSource 0.6, MapNeighbor 0.3 (ablation
only). Supersedes and Contradicts are never spread along; they annotate.

---

## 8. Recall: how the cube combines with the existing retriever

### 8.1 Algorithm (`sage search --cube`, `sage ask --cube`)
```
plain = retriever.retrieve_with_features(q, RetrieveOptions{ top_k: k, ..default })   # UNCHANGED path
H = plain.result.hits                                     # k hits; rerank logits in Hit::rerank_score
if plain.result.confidence == None or H.is_empty(): return plain (+ cube metadata)     # abstention untouched

# 1. corrections win (confirmed supersessions only, §9.6)
for h in H: if let Some(n) = cube.superseded_by(h) { annotate h; insert n directly above h if absent }

# 2. seeds = hippocampal recall: the top m = 3 hits with relevance ≥ Low, not superseded
# 3. one hop of spreading activation
act = {}
for s in seeds:
    a_s = σ(logit_s)                                  # reranker probability (fused score without one)
    for e in cube.out_edges(s) where e.kind ∈ {Bridge, BridgeSameSource, CoUse}:
        j = e.dst; skip if j ∈ H or superseded(j) or removed(j)
        act[j] = max(act[j], (a_s · w(e) · gain(e.kind), s, e))
C = top A = 3 of act with value ≥ a_min (0.15)

# 4. bridged scoring (P(j | q) ≈ P(s | q) · P(j | q, s): the factorisation two-hop retrievers use)
for (j, s, e) in C:                                    # one parallel reranker call, A pairs
    q_b = q + "\n" + bridge_text(s, e.concept)         # the seed sentence naming the concept, ≤ 48 tokens
    r_b = reranker(q_b, embed_text_for(j) truncated to 160 tokens)
    p2[j] = σ(logit_s) · σ(r_b)

# 5. the gate: displace only the tail, only with a margin
protected = positions 1 ..= k − R_max (R_max = 2), plus any hit with relevance High
for j in C by p2 desc:
    h = the lowest-ranked unprotected, not-yet-displaced hit
    if p2[j] ≥ τ_b and p2[j] ≥ σ(logit_h) + δ:   replace h with j; j.via = {kind, from: s, concept, w, level, p2}
# 6. associations: the other C with p2 ≥ τ_assoc → `associations` (beyond k; never counted as hits)
# 7. priors as tie-breaks: two adjacent hits whose rerank logits differ by < ε_tie = 0.1 are ordered
#    by prior = 0.6·importance_eff + 0.3·U + 0.1·novelty; a swap never crosses the protected boundary
#    (Calibration::rerank_for + Thresholds::level give the calibrated relevance used above)
# 8. topic mode (§8.3) if the query has topic intent or --topic
```
`bridge_text(s, c)`: the first sentence of s's text containing c's surface form (via
`chunk::split_sentences`), at most 48 tokens. If c occurs only in the title or headings:
`context_header(title, heading_path)` + the first sentence.

Relevance of a displaced-in hit: `min(seed relevance, calibrated relevance of r_b)` (with the
existing rerank thresholds). The **overall** confidence stays the plain one, so search
abstention is identical to v0.7 by construction.

Without a reranker (dev builds without the model, `--lexical-only`), there is no bridged
scoring: associations are listed, nothing is displaced, and `status`/JSON say so. No silent
change in behaviour.

### 8.2 Why the gate looks like this
"No category regressing by more than 1 point" is, in practice, **zero losses**: one question
is 1.6 points of the 62 answerable and 10 points of a 10-question category. So the gate puts
precision first:
- hits 1–3 can never move (seeds always sit inside them);
- a hit with `high` relevance is never displaced;
- the associate must beat the displaced hit's *own* plain probability by δ;
- the cube is off when plain retrieval would abstain.

Multi-hop recall improves when hop 2 sat at rank 6+ and is pulled into rank 4–5 by its link
to hop 1 (or the reverse; edges are symmetric). Where the risk lies: a single-hop question
whose gold sits at rank 4–5 with low/medium relevance while a confident top hit has a strongly
linked associate. Tuning (§15.5) maximises dev multi-hop subject to zero losses on every
other dev question, then freezes the values.

### 8.3 Topic mode ("what do you know about X?")
- **Intent:** a regex over the lowercased query (`what do (you|i) know about`,
  `tell me (everything )?about`, `summari[sz]e`, `overview of`, `everything about`) or
  `--topic`.
- **Lookup:** the longest concept phrase in the topic string → its concept schema. Otherwise,
  plain retrieval with k = 20, where each hit votes σ(logit) for its BMU's region schema; take
  the region schema with the most votes.
- **Render:** the summary's SentPtrs grouped by source, each sentence prefixed with its
  `display_title(title, heading_path)` (bare sentences like "It starts at 02:15 UTC" need
  their heading) and cited `[n]`, followed by up to 3 plain hits whose sentences the summary
  doesn't already contain.
- **Validity:** a pointer to a removed or superseded chunk is dropped at render. A summary
  can never show stale text, because text comes only from the store. An LLM summary is shown
  only if none of its cited chunks is gone or superseded; otherwise the extractive one is.
- `ask --cube` in topic mode: extractive → the rendered summary is the answer (cited). With an
  LLM → the summary sentences plus hits are the numbered sources of the grounded prompt.

### 8.4 Corrections at recall
A confirmed `Supersedes(n → o)` (§9.6) makes o carry `superseded_by: n` wherever it appears,
puts n directly above o (the one place the cube may push out a hit without the gate), removes
o from spreading and summaries, and makes the extractive answerer skip sentences of o when n
is present. A *suspected* contradiction is shown (`"contradicts": [...]`) and never reorders
anything.

### 8.5 Output (JSON is a superset of v0.7, so the harness keeps working)
```json
{"query": "...", "confidence": "medium",
 "hits": [{"rank": 1, "...v0.7 fields...": "..."},
          {"rank": 5, "...": "...", "via": {"kind": "bridge", "from": 1042, "concept": "Kestrel",
                                            "link_weight": 0.91, "verified": "reranker", "p2": 0.71}}],
 "associations": [{"chunk_id": 88, "source": "...", "title": "...", "heading_path": [], "text": "...", "via": {}}],
 "schema": null,
 "superseded": [{"chunk_id": 311, "by": 9020}],
 "cube": {"cycle": 7, "memories_since_last_dream": 0, "added_ms": 41}}
```

### 8.6 Latency budget (in process, added to the plain search)
| step | cost | scales with N? |
|---|---|---|
| `cube.bin` load (bulk read + `id_to_mem`) | 100k: 15–25 ms (process wall only; a long-lived MCP/chat process pays it once) | yes, linearly |
| corrections + seeds + spreading (≤ 3 × 12 edges) | < 0.2 ms | no |
| bridged rerank, A = 3 short pairs, run in parallel | about 25–45 ms desktop, 40–80 ms laptop (estimate; extrapolated from 23–37 ms per full-length pair) | no |
| gate, priors, topic lookup | < 1 ms | no |
| **added total** | **≈ 30–80 ms in process (+ load in wall time)** | |

The reranker is the binding cost. Latency knobs, in order: A (3 → 2), the passage truncation,
and overlapping the bridged pairs with the main rerank (seeds from the fused order). The
fallback is a cheap bridged scorer with no extra reranker call: a logistic over
`(a_s·w, cos(e_q, e_j), BM25(q, j), concept idf)`, tuned separately and pre-registered as
variant A2-cheap. This cost doesn't grow with N, whereas online bridging (A1) needs a second
BM25 pass and usually a second query embedding.

---

## 9. Dreaming

### 9.1 One cycle
```
sage dream [--budget 10m | --replay N --verify-pairs M] [--seed S] [--llm|--no-llm]
 0. lock cube.bin.lock (fail fast if another dream runs); read the store snapshot (no store lock:
    saves are atomic renames); check the header (§11); load or create the cube
 1. diff: new chunk ids → MemRec (unplaced, LINKS_DIRTY); vanished ids → REMOVED, their schemas dirty;
    changed sources → reconsolidation mapping (§9.8)
 2. concepts: (re)extract for new/changed chunks; recompute df, flags, postings
 3. affect + need/gain/priority for every memory (§5, §9.2)
 4. replay batch: R_p prioritised + R_i stratified-uniform old (1:1), interleaved order
 5. for each replay event: SOM update; consolidation c ← c + 0.25·(1 − c); link proposal + tier 0;
    contradiction candidates (tier 0); schema membership
 6. tier-1 queue by priority until its budget share is used; tier 2 if an LLM is on
 7. episodes since the last dream → co-use Hebbian updates and feedback credit (§9.5)
 8. homeostasis: s decay, pruning, out-degree caps; dormancy (§9.7)
 9. schemas: (re)build dirty schemas in order of Σ need (§9.4)
10. contradictions/staleness/supersessions (§9.6)
11. compact REMOVED tombstones; halo diffusion; save cube.bin atomically; append the digest to cube.dreams.jsonl
```
Budget split (wall-clock mode): phases 1–5 ≤ 20%, tier 1 ≤ 50%, schemas ≤ 20%, LLM the rest.
When the budget runs out, the dream stops cleanly, saves, and reports what is queued. **For
experiments, budgets are counts (`--replay N --verify-pairs M`), so a dream is
deterministic** for a given (store, cube, seed).

### 9.2 Replay priority (need × gain, modulated)
```
need_i = max(I_explicit_i, U_i, 0.5·halo_importance_i) + 0.05
gain_i = 1                                         if unplaced, LINKS_DIRTY or changed
       = (1 − c_i)·(0.5 + 0.5·novelty_i) + 0.5·[suspect_i]   otherwise
gain_i ×= 0.7 if congruent else 1.3                # placement only (SLIMM)
amyg_i = 1 + κ_a·max(arousal_i, 0.5·halo_arousal_i) + 0.25·|valence_i|      # κ_a = 1
tag_i  = 1 + 0.5·max{ I_explicit_j : |learned_at_j − learned_at_i| ≤ 1 h, j ≠ i }   # behavioural tagging
P_i    = need_i · gain_i · amyg_i · tag_i ;  P_i = 0 if DORMANT
```
- **Batch:** R_p = ⌈R/2⌉ highest P (ties broken by a seeded hash). R_i = R − R_p sampled from
  placed memories not in R_p, stratified by cell (cells ∝ size, members uniform), which
  includes dormant ones. The order *alternates* prio/old: that alternation is the CLS
  interleaving. Default R = min(N, 20,000).
- Ablations: uniform (P ≡ 1), no amygdala term, no tags, no halo, R_i = 0 (no interleaving).

### 9.3 A replay event (what "replaying memory i" means)
1. Map: one online SOM step with e_i (§6.3).
2. Consolidation counter: `c_i ← c_i + 0.25·(1 − c_i)`, `replay_count += 1`.
3. **Overlapping replay** (if i ∈ R_p, LINKS_DIRTY, or last verified > 10 cycles ago):
   link proposal with tier 0 (§7.2), so i is replayed together with its concept-sharing
   partners.
4. Schema membership refresh; contradiction candidates (§9.6).

### 9.4 Schema formation and consolidation summaries
- **Concept schemas** (entity gist, what "what do you know about X" needs): one per
  non-generic concept with ≥ 4 member chunks and df ≤ 400 (the HUB flag doesn't apply here: a
  project mentioned in 60 chunks deserves a summary). Members = the postings.
- **Region schemas** (topical gist): agglomerate lattice-adjacent leaf cells while the merged
  coherence (mean cos to centroid) stays ≥ 0.6 and size ≤ 400. The label is the top 3 terms by
  class-based TF-IDF (members vs the corpus).
- **Extractive summary (pointers only)** for a dirty schema:
  1. Candidate sentences = `split_sentences` over member texts, mapped back to byte ranges;
     drop sentences under 5 words, near-duplicates (token Jaccard > 0.7, which also removes
     the chunker's one-sentence overlaps), and sentences of superseded or stale-suspect
     memories.
  2. Sentence score = informativeness (Σ IDF of content tokens / √length, +0.5 per
     value token: numbers, IDs, times, names) × (1 + 0.5·importance_eff) × topicality (1 if
     the sentence or its heading contains the concept, 0.6 otherwise).
  3. Selection = MMR with TF-IDF sentence vectors (λ = 0.7), first pass round-robin across
     member sources (source coverage), stopping at 12 sentences or 350 words.
  4. Store `Vec<SentPtr>`.
- **LLM enrichment (optional):** the selected sentences, numbered, go to the configured
  `[llm]` with "write a compact summary; cite [n] after every sentence; use only these
  sentences". Then each output sentence is verified:
  - it needs ≥ 1 citation;
  - every number/ID/time in it must appear in the cited sentences;
  - content-word overlap ≥ 0.5, or reranker(sentence, cited text) ≥ τ1.

  Unverified sentences are dropped; if > 30% are dropped, the LLM summary is discarded. The
  `[llm]` remote-provider notice applies, as for `ask`.

### 9.5 Episodes and Hebbian learning from use
`Sage::record_access` today appends cited ids to `knowledge.access.jsonl`, which is folded
into `MemoryMeta` (counts only) at the next store write and then deleted, so *which memories
were cited together* is lost. The research build therefore also appends each answer to
`cube.episodes.jsonl` (`{"store_created","at","ids",["fb": ±1]}`). The dream consumes it from
a cursor kept in the cube header. For each episode with cited set S and feedback f:
- for i ≠ j in S: `s_ij ← s_ij + 0.3·(1 − s_ij)·g(f)` with g(+1) = 1, g(none) = 0.3,
  g(−1) = −1 (anti-Hebbian on bad), creating a CoUse edge if there is none (no verification
  needed: it is grounded in the user's own use);
- feedback credit `fb_i` (§5.2).

Links that recall *used* and the user's answer then cited are re-verified in context: the
bridged score r_b logged with the episode counts as tier-1 evidence (retrieval-induced
reconsolidation). This costs no extra model calls.

### 9.6 Contradictions, supersession, staleness
- **Candidates:** cross-source pairs sharing a non-hub concept with cos ≥ 0.75, plus
  same-cell/neighbour pairs with cos ≥ 0.85.
- **Tier-0 slot conflict** (per sentence pair s ∈ i, t ∈ j that contain the shared concept):
  1. Split tokens into *values* V (numbers including number words, times, dates, money,
     durations, names other than the shared concept) and a *frame* F (the remaining content
     words + the shared concept + *identifier numbers*: a number right after
     version/batch/step/room/route/chapter/platform or after a capitalised noun belongs to
     the frame, so "Version 2.2 released 17 June" vs "Version 2.3 released 22 September" is
     not a conflict).
  2. Conflict if J(F_s, F_t) ≥ 0.6, |F_s ∩ F_t| ≥ 3, both have values of the same type, and
     those values are disjoint. Slot label = the top 3 shared frame words.
- **Direction:** the newer (by `learned_at`) is the candidate correction.
  `Supersedes(new → old)` is **auto-confirmed** only when the newer memory is a user note
  (`note:` source made by the CLI, not by MCP) containing a correction cue (changed, now,
  no longer, instead, moved, updated, correction, actually) with frame J ≥ 0.7. Everything
  else is a *suspect* for `sage dream review`. Tier 2 (LLM) can confirm suspects.
- **Online fast path (hippocampal, immediate):** in the research build, `sage remember` runs
  the same check against the note's top 10 retrieval hits at once and appends a proposal to
  `cube.pending.jsonl` ("This looks like a correction of …"). Recall reads pending
  proposals, so a correction wins *without waiting for a dream*: one-shot correction is a
  north-star claim. The dream merges pending proposals into the cube.
- **Staleness (report only):** superseded memories; sentences with a past absolute date next
  to a plan cue (will, planned, scheduled, deadline, due, next, upcoming, by); a source file
  that is gone or whose hash changed (a `stat` and hash, read-only, outside SAGE_HOME).

### 9.7 Decay ("decay what never mattered")
- Use-strength decays (§7.4).
- **Dormant** = no explicit importance, never cited, ≥ 60 days old, novelty < 0.2, and
  replayed ≥ 3 times. Effects: priority 0 (it is still interleaved), out of summaries unless
  needed for source coverage, CoUse edges decay twice as fast.
- Never: deletion from the store, any change to plain recall, deletion of a verified link.
  The digest calls dormant memories "resting".

### 9.8 Reconsolidation when sources change
`upsert_document` gives a changed file new chunk ids. The dream maps old → new chunks of the
same source (token Jaccard ≥ 0.8, Hungarian-free greedy best match):
- **Matched:** affect, consolidation and edges are re-pointed to the new id; edges are kept
  at their level, but `LINKS_DIRTY` is set so they are re-verified on the next replay
  (labile).
- **Unmatched old:** removed.
- **Unmatched new:** placed fresh.

Summaries citing old ids become dirty; dead pointers are dropped at render until the rebuild.
After `sage reindex` (new embedder, same ids, same text), links, concepts and schemas stay
valid; only the map and affect directions are rebuilt.

### 9.9 The digest
```
Dream 7: 4 min 12 s, 6,210 memories replayed (3,105 prioritised, 3,105 interleaved)
Connected (verified against your documents):
  • Kestrel runbook > Rollback  ↔  Kestrel incident retro > Timeline   via "KES-1418"
  • Ptarmigan project > Team    ↔  Ptarmigan ops log, 14 March          via "Tomas Brennan"
Topics updated: Kestrel (12 facts, 3 sources) · Elm Hollow garden (7 facts, 1 source)
Possible contradiction (review: sage dream review):
  • staging port: 8443 (Kestrel runbook, learned 2 Nov) vs 9443 (your note, 20 Nov), which reads as a correction
Possibly outdated: 3 memories mention dates that have passed ("deadline 1 Oct 2026")
Resting: 1,204 memories haven't mattered in 60 days (still searchable)
```
"Connected" lists only links at level ≥ 1, ordered by w × (novelty of the pair) and
importance. The digest's precision is a measured quantity (§15.2).

---

## 10. Invariants (each one a hermetic test)

- I1: `knowledge.bin` is byte-identical before and after `sage dream`. The cube never takes
  the store's write lock.
- I2: without `--cube`, output is byte-identical to v0.7.
- I3: with `--cube`, if plain confidence is `none`, hits and confidence equal plain.
- I4: with `--cube`, hits 1..k−R_max are plain's hits 1..k−R_max, in plain order except for
  tie-break swaps of adjacent hits whose rerank logits differ by < ε_tie, and except for a
  confirmed supersession insertion. Tie-breaks are part of A5, not A2, so their effect is
  measured separately.
- I5: all text the cube shows is read from the store at that moment (except an optional LLM
  summary, which is labelled, verified and invalidated with its sources).
- I6: no removed chunk id is ever surfaced.
- I7: a superseded memory is never an association or a summary sentence; as a plain hit it
  carries `superseded_by`.
- I8: dreams with count budgets are deterministic for (store, cube, seed).
- I9: an unreadable `cube.bin` is an error, never an empty cube; a cube built for another
  store is an error with a fix hint.
- I10: deleting `cube.bin` (or `sage cube reset`) restores v0.7 behaviour.

---

## 11. Persistence

Files in the data directory (research build; all paths come from `paths`):
- `cube.bin`: the cube.
- `cube.bin.lock`: the dream's write lock (same `WriteLock` pattern as the store).
- `cube.episodes.jsonl`: answer citations + feedback, append-only, consumed by cursor.
- `cube.pending.jsonl`: correction proposals from `remember`, plus review decisions.
- `cube.dreams.jsonl`: one digest per dream, capped at 100 lines.

```
cube.bin, format version 1, little-endian
offset size  field
0      6     magic b"SAGECB"
6      4     format_version u32 = 1
10     8     header_len u64
18     H     bincode(CubeHeader)                     [bincode DefaultOptions, as the store]
…            sections: tag [u8;4] · byte_len u64 · payload
             CELL CellRec[] · PROT f32[n_cells·dim] · MEMO MemRec[] (sorted by chunk_id)
             EOFF u32[n_mem+1] · EDGE EdgeRec[] · CONC ConceptRec[] · CSTR utf-8 blob
             COFF u32[n_concepts+1] · CPOS u32[] · REJE (u32,u32)[] · SCHM bincode · DREA bincode
end    8     checksum u64 over every preceding byte (the store's `Checksum`)
```
```rust
struct CubeHeader {
    embedder_id: String, dim: u32,
    store_created_at: u64,          // must equal StoreHeader::created_at, else ForeignStore error
    store_updated_at: u64,          // store version last dreamt over (lag reporting)
    store_next_id: u64,
    cycles: u32, created_at: u64, updated_at: u64,
    lattice: [u16; 3], max_depth: u8,
    params_hash: u64,               // hash of DreamParams (eval provenance)
    rng_seed: u64,
    affect: Option<AffectDirections>, // d_v, d_a, calibration; valid only for embedder_id
    episodes_cursor: (u64 /*file identity*/, u64 /*offset*/),
}
```
- Section lengths are validated against the file size before allocating; unknown tags are
  skipped (forward compatibility), and the checksum covers them.
- Saves use temp file + fsync + rename + directory fsync (reuse the store's helpers, made
  `pub(crate)`).
- An `embedder_id` mismatch (after `reindex`): recall uses links, concepts and schemas (still
  valid) and prints a notice that the map is rebuilt at the next dream.
- `MemoryMeta::valence/arousal` stay `None` in the store: derived affect lives in the cube, so
  the source of truth is never rewritten for a derived value (and a 200 MB store save is
  avoided). A later `--writeback` is possible once the values have proven useful.

---

## 12. CLI and API surface (research build)

Cargo: a new lean feature `cube = []` (no candle), with `research = ["embedded-llm", "cube"]`,
so the cube can be built and benchmarked without the NCA baggage.

```
sage dream [--budget 10m] [--replay N] [--verify-pairs M] [--seed S] [--llm|--no-llm] [--dry-run] [--json]
sage dream report [--json]             # last digest
sage dream review [--accept ID | --reject ID] [--json]   # supersessions and contradictions
sage cube status [--json]              # cells, placed/unplaced, links by kind and level, schemas, lag behind the store
sage cube show <chunk-id | "query">    # cell, affect, need/priority, links (concept, level, w), schemas
sage cube export --json                # map + links for a visualiser
sage cube reset                        # delete cube.bin and the cube.* logs (store untouched)
sage search "q" --cube [--json] [--trace]
sage ask "q" --cube [--topic] [--json] [--trace]
sage feedback good|bad                 # research: credit/blame the last answer's cited memories
sage remember "..."                    # research build: also runs the correction check (§9.6)
```

Facade (`src/app.rs`, `#[cfg(feature = "cube")]`):
```rust
impl Sage {
    pub fn cube(&self) -> Result<Option<&Cube>, AppError>;                 // lazy, like store()
    pub fn dream(&mut self, opts: &DreamOptions) -> Result<DreamReport, AppError>;
    pub fn search_cube(&self, q: &str, s: &SearchOptions, c: &CubeRecallOptions) -> Result<CubeRetrieval, AppError>;
    pub fn ask_cube(&self, q: &str, a: &AskOptions, c: &CubeRecallOptions) -> Result<(Answer, CubeRetrieval), AppError>;
    pub fn topic(&self, q: &str) -> Result<Option<TopicSummary>, AppError>;
    pub fn review(&mut self, decision: ReviewDecision) -> Result<(), AppError>;
}
pub struct CubeRetrieval {
    pub result: RetrievalResult,           // plain-compatible
    pub associations: Vec<Association>,
    pub schema: Option<TopicSummary>,
    pub superseded: Vec<(u64, u64)>,
    pub trace: Option<CubeTrace>,          // seeds, candidates, p2, gate decisions (for tuning)
}
pub struct CubeRecallOptions { pub seeds: usize /*3*/, pub associates: usize /*3*/, pub r_max: usize /*2*/,
    pub tau_b: f32, pub delta: f32, pub tau_assoc: f32, pub topic: Option<bool>, pub map_spread: bool /*false*/ }
```

Modules: `src/cube/{mod.rs, persist.rs, map.rs, concepts.rs, links.rs, affect.rs, replay.rs,
schema.rs, conflict.rs, recall.rs, dream.rs}`.

Small changes outside `src/cube` (all `pub(crate)` or behind the feature):
1. `Sage::reranker()` becomes `pub(crate)`.
2. The store's `Checksum`, temp-file and directory-sync helpers become `pub(crate)`.
3. `Sage::record_access` also appends to `cube.episodes.jsonl`.
4. `remember` runs the correction check.

`lexical.rs`, `retrieve.rs` and `calibration.rs` need no changes:
- the cube calls `retrieve_with_features` and gets the reranker scores from `Hit::rerank_score`;
- it calls the `Reranker` trait itself, with `chunk::embed_text_for`, `chunk::context_header`
  and `chunk::split_sentences`, which are already public.

---

## 13. Complexity and cost estimates

Reference laptop = 8 cores, AVX2 (emulate with `taskset -c 0-7` on the desktop and record the
load average, since the machine is shared). These are estimates to be replaced by
measurements in Stage 4.

| phase | first dream, 100k | nightly, +1k new chunks, 100k | dev (178) |
|---|---|---|---|
| open store + diff | 1–2 s | 1–2 s | ms |
| concept extraction (case-aware scan) | 2–4 s | < 0.2 s | ms |
| affect (2 dots/chunk) + priorities | < 0.5 s | < 0.5 s | ms |
| SOM bootstrap (PCA + 6 batch epochs, local BMU) | 30–90 s | — | < 0.1 s |
| online SOM on 20k replays (local BMU) | — | 1–3 s | ms |
| proposals + tier 0 (≤ 10 concepts × ≤ 50 postings per chunk) | 10–30 s | 1–3 s | ms |
| tier 1 (budgeted) | 10 min ≈ 20–45k pairs | 10 min | ~600 pairs ≈ 15 s |
| schemas + extractive summaries | 20–60 s | 2–10 s | < 1 s |
| contradictions tier 0 | 10–30 s | 1–3 s | ms |
| save `cube.bin` | < 1 s | < 1 s | ms |
| RAM peak | < 1 GB (store ~200 MB, reranker + ORT arenas ~250 MB, cube 25 MB, working sets) | same | small |

Tier 2 with a local 4B model on CPU (15–30 s per call): about 20–40 calls in a 10-minute share,
reserved for the most important schemas and contradiction suspects.

Recall: §8.6. The cube's online cost is O(m·deg + A·rerank), independent of N.

---

## 14. Failure modes

| failure | consequence | mitigation | monitored by |
|---|---|---|---|
| Hub concepts ("API", a book's hero, the user's own name) link everything | noisy associates, wasted budget | D_max sparsity, GENERIC flag, per-(concept, source-pair) cap, out-degree cap | degree Gini, top-hub list in `cube status` |
| Homonyms (Kestrel project vs a kestrel in a book) | false bridges | Lesk context feature, tier-1 reranker | link precision on held-out labels |
| Shared first names (Maria Okafor / Maria Lindqvist) | wrong-person bridges | AMBIGUOUS components never bridge; phrases do | disambiguation category |
| Bridged rerank rewards the *bridge* rather than the *question* | single-hop regressions | two-hop product p2 (needs seed relevance), protected top 3, margin δ, never displace `high`, off when abstaining | zero-loss dev constraint; sealed test |
| Rich get richer (cited → linked → cited) | the map entrenches early favourites | use-strength decays; priors are tie-breaks only; ε need floor; interleaving samples everything | concentration of `importance_eff`, links per source |
| Map drift / catastrophic interference in the map | summaries and regions churn | slow η, 1:1 stratified interleaving | H6 ARI churn |
| Stale summaries | wrong gist | summaries are pointers; dirty flags; LLM summaries invalidated with their sources | invariant I5–I7 tests |
| Contradiction false alarms on templated facts | annoying digest | frame/value split with identifier numbers in the frame; report-only; review | contradiction precision ≥ 0.8 target |
| Tone ≠ importance | arousal over-replays incidents | arousal only reorders replay; H10 gate | ρ on held-out labels |
| Budget too small at 100k | most links stay tier 0 for weeks | priority order, tier-0 precision floor, in-context verification at recall | nights-to-80%-linked curve |
| Overfitting dev with many knobs | test bar missed | only 4 knobs tuned on eval-dev (τ_b, δ, τ_assoc, A); verifier weights fitted on separate link labels; everything else fixed a priori (§16) | 5-fold CV on dev before the sealed run |
| Store rebuilt / reindexed / replaced | dangling cube | header check (`store_created_at`, `embedder_id`); clear errors | I9 |
| Latency over budget on a laptop | fails the bar | A → 2, truncation, overlap with the main rerank, cheap-scorer variant | Stage 4 |
| Privacy | episodes reveal usage | ids only (no query text); local only; LLM enrichment only with `[llm]` and the remote notice | review |

---

## 15. Experiment plan

### 15.1 Principles
- Pre-register: `eval/cube/PREREG.md` (hypotheses §2, metrics, analysis, frozen-parameter
  list) is committed before any Stage 1 number exists.
- Tune on dev only. Sealed test once, at the end, in `~/sage-eval-sealed/cube-test/`.
- Every run in a sandbox: `HOME=SAGE_HOME=/tmp/sage-r1-<x>` with a `.sage -> .` symlink; books
  copied read-only from `~/.sage/corpus`. Never the live `~/.sage`.
- Dreams in eval use count budgets (deterministic), with seeds recorded.
- Report negative results in the same table format as positive ones.

### 15.2 Eval sets (written independently of this code)
The research split under construction in `eval/research/dev/` (new fictional documents) is
the natural home. Its author must not see the cube code or parameters. It needs:

| category | dev / test | item | metric |
|---|---|---|---|
| `multi-hop` (bridge) | 60 / 60 | question; hop-1 span (doc A), hop-2 span (doc B); bridge entity; answers. Checked by script: the question shares ≤ 1 distinctive content word with the hop-2 sentence and its heading | **joint recall@5** (both spans in the top 5); hop-2 recall@5; LLM answer accuracy |
| `topic` | 20 / 20 | "What do you know about X?" + 6–15 key-fact spans over ≥ 2 docs | key-fact coverage within a 450-word budget; citation precision |
| `salience` | 15 / 15 | the same fact type in several docs; a setup step marks or uses the intended one (`learn --important`, scripted use) | hit@1 |
| `correction` | 10 / 10 | a doc fact, then `remember "… changed to …"` | new value in the top hit/answer; old value marked superseded |
| `contradiction` | 20 true + 20 hard negatives | doc pairs (templated non-conflicts included) | precision / recall of `dream report` |
| `digest` | top 20 "connected" items | — | precision@20 (human or LLM-with-audit judged) |
| existing 82 (v0.7 dev / test) | as is | — | every category within 1 point (in practice: zero losses) |

Scripted use for salience and co-use: about 200 usage questions written by a *different*
author from the documents. Any whose embedding cosine to an eval question is > 0.85, or that
share a 5-gram with one, are discarded (leakage guard).

Harness extensions (later, in `run_eval.py`): `--cube`, `--dream-cycles N --dream-arg ...`,
`evidence_mode: "all"` for joint recall, `setup` steps (remember / important / scripted use),
topic coverage, `dream report --json` scoring. Corpora: (a) the v0.7 dev corpus alone (existing
categories, the zero-regression check), (b) the research corpus + v0.7 dev docs (new
categories, plus the existing 82 re-validated for span uniqueness), (c) (b) + 20 books (17k
chunks), (d) (b) + ~120 public-domain books (~100k chunks), built once and copied as a
prebuilt store per run (learning 100k chunks takes about an hour).

### 15.3 Baselines and ablations (all at k = 5, same corpus, same reranker)
| id | system | what it isolates |
|---|---|---|
| A0 | plain v0.7 | reference |
| A0+ | plain with 13 rerank candidates | "the cube just reranks more candidates" |
| **A1** | **online bridging (REMERGE analogue)**: top-3 hits' concepts → second BM25 + dense pass with the bridge term → bridged rerank of the best 3 new → the same gate. No cube, no dream | whether *dreaming* is needed |
| A1-mmr | online topic mode: MMR over concept postings at query time | whether *consolidated* summaries are needed |
| A2 | cube links only: concepts + tier 0/1 bridges + gate (no map, no affect, uniform replay) | the associative layer |
| A2-cheap | A2 with the cheap bridged scorer (no extra reranker call) | latency/precision trade |
| A3 | A2 + map-neighbour spreading | the map at recall (H5) |
| A4 | A2 + co-use links from scripted use | learning from use |
| A5 | full: + affect priors + prioritised replay + halo + schemas | everything |
| A6 | A5 with every link kept at tier 0 (no verification) | H3 |
| A7 | A5 without interleaving (R_i = 0) | H6 (map churn, summary churn) |
| A8 | A5 with uniform replay under a 25% budget | H7 |
| A9 | A5 + LLM enrichment (summaries, tier 2) | value of the optional LLM |
| A10 | lattice 3D vs 2D (same cell count) vs a kNN graph (no lattice) | H5 topography |
| cycles | A5 after 0, 1, 2, 4, 10 dreams with no new input | "dreaming makes it smarter" (H11) |

### 15.4 Stages and gates
Each stage ends with a short results note in `eval/results/` and a go/no-go.

- **Stage 0: headroom and cheap tests (no product code; a research binary).**
  1. Plain A0 on the new dev categories. If multi-hop joint recall@5 ≥ 0.85, there's no room
     for +10 points; report it. The fix is not to make questions harder for A0 after the
     fact: the spec of "multi-hop" is fixed in advance.
  2. A1 online bridging, which shows how much of the headroom needs no dream at all.
  3. H5 topography: trustworthiness/continuity@10 (Venna & Kaski 2001) and kNN-in-27-cells
     recall for 3D/2D SOM vs random assignment, on dev + books.
  4. H10 affect calibration ρ.
  5. Label the link set; fit tier 0/1; report precision/recall.
- **Stage 1: associative layer (A2, A2-cheap, A6) on dev.** Go if A2 ≥ A0 + 10 on multi-hop
  joint recall@5 with zero losses elsewhere and estimated added p95 < 100 ms. Compare with A1:
  if A2 ≤ A1 + 2, write it up as the main finding (H2 negative) and continue only for
  summaries/corrections.
- **Stage 2: map and schemas (A3, A7, A10, A1-mmr) on dev.** Topic coverage vs A0 and A1-mmr
  at an equal word budget (H4); interleaving churn (H6): learn the research corpus, dream ×3,
  add 20 books, dream ×3 with/without interleaving, measure the ARI of region assignments of
  the *old* memories, summary-sentence churn, and the retained verified links. Octree only if
  crowding (cells > C_max) is measured.
- **Stage 3: affect, use, corrections (A4, A5, A8, H7–H9).** Salience, correction and
  contradiction categories. Budget experiment at 100k: tier-1 budget = 25% of proposals per
  night, 8 nights, priority vs uniform; metric = the fraction of important-tagged multi-hop
  questions answered (joint recall@5) after each night.
- **Stage 4: scale and latency (H12, latency bar).** Corpora (c) and (d): all categories,
  plain vs A5. In-process `elapsed_ms` p50/p95 and wall p50/p95 for plain and `--cube` on the
  reference laptop configuration, including `cube.bin` load. Dream wall time and RAM.
- **Stage 5: freeze and seal.** Freeze parameters (record `params_hash`); one sealed-test run
  each of A0, A1, final; report everything, including categories where the cube lost.

### 15.5 Tuning protocol and statistics
- **Tuned on eval-dev (only these):** τ_b ∈ {0.4, 0.5, 0.6, 0.7}, δ ∈ {0, 0.05, 0.1, 0.2},
  τ_assoc, A ∈ {2, 3}. Objective: maximise dev multi-hop joint recall@5 subject to **zero
  losses** on every other dev question; ties → the more conservative setting. Report 5-fold
  CV over multi-hop questions next to the in-sample number.
- **Fitted on separate label sets:** tier-0 weights, τ0, r0/T/τ1 (link labels), affect
  calibration (affect labels).
- **Fixed a priori:** everything in §16 marked "fixed".
- **Analysis:** per-question paired outcomes (plain vs cube), with discordant counts b (cube
  wins) and c (cube losses), an exact McNemar p, and a bootstrap 95% CI of the difference.
  With n = 60, +10 points = 6 net questions. An expected b ≈ 10, c ≈ 1 gives p ≈ 0.01.
  Categories of 10 are reported as counts.
- **Success bar** (from the design doc, made operational): dev **and** sealed test, multi-hop
  joint recall@5 gain ≥ 10 points; no category of the existing 82 or of the new non-multi-hop
  categories down by > 1 point; added in-process p95 < 100 ms at 100k chunks on the reference
  configuration.

---

## 16. Parameters

| parameter | default | status |
|---|---|---|
| lattice G | clamp(round((5√N)^⅓), 3, 16) | fixed |
| SOM η_0 / η_min / T / σ | 0.05 / 0.01 / 10 / 0.8 cells | fixed |
| bootstrap epochs, σ_0 | 6, G/3 | fixed |
| replay R, prio:old ratio | min(N, 20k), 1:1 | fixed (ratio ablated) |
| consolidation α | 0.25 | fixed |
| ACT-R d, offset | 0.5, 1.0 | fixed (literature) |
| κ_a, valence weight, κ_t, tag window | 1.0, 0.25, 0.5, 1 h | fixed (ablated) |
| halo γ, iterations | 0.3, 3 | fixed |
| θ_cong; congruent/incongruent gain | 0.75; 0.7 / 1.3 | fixed |
| D_max | max(20, 0.0005·N) | fixed |
| per-chunk proposals P, tier-1 queue V, out-degree cap | 8, 3, 12 | fixed |
| tier-0 weights, τ0; r0, T, τ1 | fitted | link labels |
| λ_s (use decay), prune threshold | 0.05/cycle, 0.05 | fixed |
| Hebbian rate, g(f) | 0.3; +1 / 0.3 / −1 | fixed |
| seeds m, R_max, ε_tie, a_min | 3, 2, 0.1, 0.15 | fixed |
| **A, τ_b, δ, τ_assoc** | 3, 0.5, 0.1, 0.4 | **tuned on dev (§15.5)** |
| summary length | 12 sentences / 350 words; MMR λ 0.7 | fixed |
| concept-schema minimum / df cap; region coherence / size | 4 / 400; 0.6 / 400 | fixed |
| contradiction frame J / overlap / cos | 0.6 / 3 / 0.75 (cell 0.85) | fixed |
| dormancy | 60 days, novelty < 0.2, ≥ 3 replays | fixed |
| dream budget | 10 min (eval: counts) | user option |

---

## 17. What would make me abandon parts of this

- **A1 ≈ A2 on multi-hop:** the associative layer earns its place only through use-derived
  links (A4), precision (fewer regressions), latency, or the digest, and the write-up says
  dreaming isn't needed for multi-hop on this eval.
- **A3 ≈ A2 and A10 shows a kNN graph beats the lattice on every downstream measure:** the 3D
  map becomes a visualisation and replay-stratification device, and the claim "a 3D map
  preserves more neighbourhood structure" is reported as measured, whichever way it went.
- **H10 fails:** tone is dropped from replay priority; salience rests on novelty, explicit
  marks and use.
- **The zero-loss gate leaves < 10 points of multi-hop gain:** report the Pareto curve
  (multi-hop gain vs single-hop losses over τ_b and δ). The bar as written can't be met by a
  re-ranker that sometimes displaces, and the honest options are an `associations` field
  outside the top k (no bar) or a renegotiated bar.

## 18. Open questions

- Should a confirmed supersession also be visible *without* `--cube`? It's cheap, orthogonal
  to the cube, and a north-star claim; it might graduate on its own.
- Query text in episodes would allow learning query→memory associations (an "intent" layer),
  but it is a privacy step. Default off; decide with the user.
- Specialist packs have their own stores, so a cube per pack is possible but out of scope.
- Two-hop only: three-hop questions are rare in personal notes, and every extra hop
  multiplies false positives. Revisit only if the eval shows a need.

## References

Anderson & Schooler 1991, Psychological Science (environmental basis of the power law of
forgetting; ACT-R base level) · Dunsmoor, Murty, Davachi & Phelps 2015, Nature (emotional
learning retroactively strengthens related memories) · Ellenbogen, Hu, Payne, Titone & Walker
2007, PNAS (relational memory needs time and sleep) · Frey & Morris 1997, Nature (synaptic
tagging) · Kohonen 1982, Biological Cybernetics (self-organising maps) · Kumaran, Hassabis &
McClelland 2016, TICS (CLS updated) · Kumaran & McClelland 2012, Psychological Review
(REMERGE) · Lewis & Durrant 2011, TICS (overlapping replay builds schemata) · Lisman & Grace
2005, Neuron (hippocampal–VTA novelty loop) · Mattar & Daw 2018, Nature Neuroscience
(prioritised replay) · McClelland, McNaughton & O'Reilly 1995, Psychological Review (CLS) ·
McGaugh 2004, Annual Review of Neuroscience (amygdala modulation of consolidation) · Moncada &
Viola 2007, J. Neuroscience (behavioural tagging) · Nader, Schafe & LeDoux 2000, Nature
(reconsolidation) · Patterson, Nestor & Rogers 2007, Nature Reviews Neuroscience
(hub-and-spoke semantics) · Petrov 2006, ICCM (base-level activation approximation) · Quian
Quiroga, Reddy, Kreiman, Koch & Fried 2005, Nature (concept cells) · Stickgold & Walker 2013,
Nature Neuroscience (sleep-dependent memory triage) · Teyler & DiScenna 1986, Behavioral
Neuroscience; Teyler & Rudy 2007, Hippocampus (indexing theory) · Tononi & Cirelli 2014,
Neuron (synaptic homeostasis) · Tse et al. 2007, Science (schemas and consolidation) ·
van Kesteren, Ruiter, Fernández & Henson 2012, Trends in Neurosciences (SLIMM) · Venna &
Kaski 2001, ICANN (trustworthiness/continuity) · Vesanto & Alhoniemi 2000, IEEE TNN (SOM map
size) · Winocur & Moscovitch 2011, JINS (trace transformation).
