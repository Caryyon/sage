# Changelog

## [0.8.0-dev] - unreleased

Corrections are **on by default**, with detector v4 (CORR8, amendment A8 of the Memory Cube
research track, `docs/research/memory-cube-design.md` §22).

- **What changed.** Detector v4 is a stricter detector than v0.8's first, opt-in one (CORR5,
  detector v2).
  - A supersession now needs the two sentences to agree on their qualifiers: environment, days,
    conditions, seasons, audiences, journey legs, and named things of one kind.
  - A correction acts on a search only when the question asks about the changed statement.
  - Writes are ordered by a write sequence.
  - Candidates come from the stored embeddings, so a bulk import costs a few seconds of
    corrections work instead of doubling its time.
- **The test.** It passed a pre-registered dev bar (`eval/research2/results/corrections-v4-dev.md`)
  and, once, the sealed split of the research evaluation v2
  (`eval/research2/results/corrections-v4-sealed.md`): corrections won rose from 2 to 6 of 16 (4
  gained, 0 lost), with 0 of 16 traps wrongly superseded and no question of any kind lost.
- **How to turn it off.** `[memory] corrections = false`. The research configurations pin their
  arms: `eval/research/corrections-on.toml` now names `corrections_detector = "v2"` (CORR5).
- **Status and digests.** The status line and the dream's digest no longer call corrections
  experimental.
- **Corrections with the two fixes** (see "Fixed" below; merged at 1b41dea). Detector v4 reads a
  source's index title, as everything else that embeds or indexes a title does since the note
  fix: the title cue, the header terms, the sentence passages and statement vectors, and the past
  veto's years never see a note's date. Before, "Note from <date>" matched detector v4's "from
  <date>" cue, so every note carried change evidence in its title. Now a note needs a cue of its
  own, as a file does (a file's title keeps its cue).
  - Checked on the dev splits only, because the sealed splits are spent
    (`eval/research2/results/corrections-v4-combined.md`). The release build of the merge:
    - with corrections off, and on detector v2, it reproduces the fixed build's lists hit for hit
      (eval v2 dev 198 of 198, research dev 182 of 182; v0.7 dev 77 of 77);
    - the default equals `corrections-v4.toml` (lists and records; `params_hash`
      `c66b924fc88f790d`).
  - Against its own A0:
    - eval v2 dev: correction-true win@5 7 → 10 of 16 (+3/−0: c01, c13, c15, the same three as
      without the fixes); 0 false supersessions at K = 5 and 10; still-true hit@1 11 of 12 with
      retention 11 of 11 and none marked; no lost question;
    - research dev: win@5 5 → 9 of 10 (+4/−0, the same four); no lost question;
    - v0.7 dev: no record, every list as A0's.
  - Against the frozen CORR8 runs, every differing list (132 of 198 on eval v2 dev, 76 of 182 on
    research dev, 0 of 77 on v0.7 dev) is either the fixes acting on plain retrieval, or one of two
    record changes. Both record changes come from the note's date leaving the sentence passages
    and the title:
    - the false research-dev record (two birthdays) is gone: its cue was the note title's "from
      <date>", and the date in both notes' passages also lifted their cosine over 0.75 (0.795;
      0.729 without the date, measured afterwards);
    - one true eval v2 dev record is gone (c10, a note found at cosine 0.772 with the date in its
      passage, 0.730 without it). c10 is won by plain search either way; only its mark is lost.
  - CORR8's sealed pass was measured without the fixes. The size of its win@5 gain is the one
    property the combination could plausibly change: on dev, the cosines of pairs with a note moved
    by −0.066 to +0.004 (−0.025 to +0.004 for the records that remain, −0.042 for c10's, −0.066
    for the birthday notes'), and the newer-edition fix also lets plain search win edition changes.
    That can't be measured again.

### Fixed
- Corrections no longer compare vectors of two embedders. The corrections files (`cube.index.bin`,
  `cube.bin`) now record the embedder their supersessions and sentence vectors were computed with
  (cube format 4). Before, `sage reindex` to an embedder of the same dimension (a v0.6 store moved
  from all-MiniLM-L6-v2 to the default BGE-small, both 384-dim) kept the old embedder's records and
  sentence vectors, and the query-aware application compared them with the new embedder's query
  vectors. Now `sage reindex` with corrections on checks the store again with the new embedder in
  the same write (and dreams again when there was a dream). Files of another embedder, or that
  don't name theirs (format 3), are out of date: search uses none of their records, `sage status`
  says so, and the next `sage learn` or `sage dream` rebuilds them, as does `sage reindex` to the
  store's own embedder (which used to say "nothing to do"). Detector v2 still writes format 2,
  which names the embedder in its header.
- A newer edition of a document is no longer hidden behind the older one. Near-duplicate
  suppression kept whichever copy ranked first, so a newer edition that repeats most of the
  older one (a price list with one price changed) lost its changed passage to the older copy.
  Of near duplicates from different sources, search now returns the one from the most recently
  learned source (later `learned_at`, then learning order), in the place of the best ranked
  copy. Within one source the best ranked copy stays, and which candidates count as duplicates
  is unchanged.
- Notes no longer make search depend on the calendar date. `sage remember` put "Note from
  <today>" in the title, which is embedded and indexed with the note (and read by the reranker
  and by corrections), so the same notes searched differently on another day: the unchanged
  build's research-dev lists differ from the frozen references of the day before in 74 of 182,
  every one through a note hit. A note's stored title is now "Note" (or "Note (<origin>)") and is
  shown as "Note from <date>", the date taken from when it was learned; no note date is embedded
  or indexed. Existing stores are not re-embedded on read (their lexical index, reranker input and
  corrections leave the date out at once); `sage status` counts the notes still embedded with
  their date, and `sage reindex` with the store's own embedder re-embeds only those, without it.

Evaluation of both fixes (dev splits only; release builds with `--features bundled-models`: before
= 769bb56, fix 1 alone = 1c6e451, after = 6f83a01; all run on 2026-12-01; paired by question;
search lists). These builds predate detector v4: "corrections on" below is v0.8's first detector
(CORR5). For detector v4 with the fixes, see "Corrections with the two fixes" above.

- Eval v2 dev (`eval/research2`, 99 questions; on the research/r4 branch). Fix 1: c05 (sourdough
  loaf £4.20 → £4.60) and c12 (Saturday pitch fee £22 → £24), the two newer-edition corrections,
  now return the newer passage at rank 1 and the older one not at all, in both arms:
  correction-true win@5 5/16 → 7/16 with corrections off and 7/16 → 9/16 on (+2/−0, exact
  McNemar p = 0.5, 95% CI of the difference [0, 0.31]); nothing else moved (14 of 198 lists
  changed, each swapping 2026-edition passages for the same passages of the 2027 edition).
  Fix 2 changed 66 of 198 lists in A0 (38 questions), 65 of them through a note hit and one
  through the lexical statistics (the notes' date terms left the index), and three questions in
  both arms, all losses: o05 (one-shot) lost rank 1 (the gold note from 1 to 4, all five hits at relevance "none", the search
  abstains either way); a24 (association) lost its anchor from the top 5 (rank 5 → 6, search
  abstains either way); u06 (unanswerable) is no longer abstained on (a note's reranker score
  0.163 → 0.202, over the "low" threshold). With corrections on, also c10's correct supersession
  is no longer recorded (it was found at cosine 0.772, 0.02 over the 0.75 threshold, with "Note
  from 2026-12-01" in the note's sentence passage; without the date the pair no longer passes
  the detector), so c10's mark is gone (c10 is won by retrieval either way) and s08, the
  unchanged fact in that passage, is back at rank 1.
- Research dev (91 questions): fix 1 changes nothing (182 of 182 lists equal, hit for hit). Fix 2
  changes 44 lists (25 questions, each through a note hit) and three questions, all gains, in
  both arms: rd-a24 (association, all hops in the top 5), rd-o06 (one-shot, rank 2 → 1) and
  rd-u13 (unanswerable, now abstained). The 8 confirmed supersessions with corrections on are
  unchanged.
- v0.7 dev (77 questions): 77 of 77 lists equal in both arms, hit for hit (no notes, no
  duplicates across sources).
- Fix 2 over both splits: +3/−3 questions (one-shot, association and unanswerable each +1/−1;
  exact McNemar p = 1.0), plus s08 +1 and c10's mark −1 with corrections on. Every one of them
  is a note whose score moved near a rank or threshold when the date words left its text. It
  ships, because the old scores were themselves a function of the day: the unchanged build run
  with the date 2026-12-02 (`TZ=Pacific/Kiritimati`) changes 30 of 198 eval v2 lists (A0) and
  loses o05's rank 1 as well (a24, u06 and c10 stay as on 2026-12-01: those three follow from
  removing the date, not from which date), and 6 of 182 research-dev lists; against the
  references run on 2026-11-30 it differs in 74 of 182 research-dev lists and one outcome
  (rd-p09, salience). The fixed build gives the same lists, hit for hit, on 2026-12-01
  and 2026-12-02 (eval v2 and research dev, both arms; only the shown date and `learned_at` of a
  note named in `superseded_by` differ).

The entries below describe v0.8's first, opt-in corrections (detector v2), as they shipped.

Corrections, experimental and opt-in: with `[memory] corrections = true`, when SAGE learns
something that corrects what it learned earlier, search ranks the newer passage above the older
one and marks the older one as updated, without hiding or deleting it. This is the Memory Cube
research track's CORR5 mechanism (corrections detector v2), moved into the product with its
parameters frozen after it passed the research dev split (correction win@5 5/10 → 9/10) and,
once, the sealed test split (6/10 → 9/10, no question of any kind lost):
`eval/research/results/cube-A5.md`, `cube-A5-sealed.md`. It ships off by default because wrong
supersessions are easy to trigger in ordinary use (in a seven-passage ferry example, a booking
rule was taken as updating the crossing time at cosine 0.754, moving the right answer from rank
1 to rank 3 under a misleading "newer information" note), and because it about doubles the time
of a bulk import. With corrections off, v0.8 learns and searches exactly as v0.7 did. See the
README, "Corrections (experimental, opt-in)".

### Added
- Corrections, experimental and off by default (`[memory] corrections = true` turns them on;
  documented in `config.example.toml`). On: `learn`, `remember` and `forget` keep a concept
  index and the supersession records (`cube.index.bin`) up to date; `search` (and with it `ask`,
  `chat`, MCP `search` and `recall`) moves a newer passage directly above an older one it
  corrects when both are returned and marks the older one. Nothing is inserted, deleted or
  hidden, and a search's set of passages and confidence never change. Off: none of that runs
  (no index, no check, nothing written), and search is v0.7's plain retrieval.
- `superseded_by` on search hits with corrections on (`--json`, MCP): the newer passage's
  `chunk_id`, `source`, `title`, `learned_at`, its `rank` when returned, its sentence
  (`statement`) and the older sentence it updates (`updates`). Every hit now also carries its
  `chunk_id`, with corrections on or off.
- Human output with corrections on: "↳ newer information in [n] … updates this: “…”" under a
  superseded passage in `search`, under a cited source in `ask` and `chat`, when the newer
  passage was retrieved too; "↑ newer: updates [n]" on the newer one.
- A Corrections line in `status`: "off (experimental) — enable with [memory] corrections = true
  in <config path>", or on, with the supersessions recorded, the passages not checked yet and
  the dreams.
- LLM answers with corrections on: when the sources include a superseded pair, the grounded
  prompt says which numbered source is newer and that it updates the other (one line per pair;
  the prompt is unchanged otherwise).
- `sage dream`: offline consolidation of the knowledge store, with corrections on or off (the
  same work and files either way). Rebuilds and checks the concept index (bringing a store
  learned before v0.8, or with corrections off, up to date), runs the store-wide supersession
  pass, and reports what it found (`--json`: one object with every record and
  `corrections.enabled`). With corrections off the findings are candidates: "SAGE noticed N
  places where newer information may update older information", with both sentences of each
  pair, and a line saying they don't affect search until `[memory] corrections = true` is set.
  Offline, deterministic, idempotent; never writes `knowledge.bin`.
- `eval/research/frozen_corrections_check.py`: compares a product run's search lists with the
  frozen research runs, hit by hit. `eval/research/corrections-on.toml`: the product's
  corrections arm for research runs.

### Changed
- The v0.6 NCA-grid dream moved behind `--features research` (`sage dream --grid`).
- The concept index, detectors and supersession records moved from the research-only `cube`
  feature to `src/corrections`; bridges, the bridge gate, the research dream and the `--cube*`
  flags stay research-only. A plain run of a v0.8 binary is v0.7's plain arm (A0); research
  runs use `eval/research/corrections-on.toml` for CORR5 and keep pinning A0 with
  `corrections-off.toml`.
- The online correction check's plain candidate route runs without the reranker (the same
  candidates: the reranker only reorders the 10 it is given) and is skipped when no older
  source exists; retrievals and sentence-embedding batches run several at a time; V2's pair test
  reuses per-sentence work. Embedding runs go several at a time everywhere (bit-identical
  vectors). With corrections on, learning research dev takes about 1.3× v0.7's time (the
  research build: 4×), a bulk import of 20 Gutenberg books 2.0× (the check embeds each new
  passage once more as a query, and the sentences it compares), one small note into a
  17,456-passage store +0.4 s. With corrections off, learning research dev takes v0.7's time
  (15.4–16.0 s against 15.7–16.5 s, interleaved runs). See the README, "Corrections
  performance".

### Known problems (corrections, experimental)
- Wrong supersessions: two values of the same kind about different things, in passages that
  share a subject term, at a cosine just over the 0.75 threshold, with a cue such as "now". The
  ferry example above; 4 of 11 supersessions on the sealed split (cosine 0.756–0.789); one more
  among 20 novels learned as distractors. A supersession marks a whole passage, so a fact in it
  that didn't change loses rank too (one direct question on the sealed split).
- Misses: a correction whose values overlap the old ones (fares "£16 for adults and £7 for
  children" against "£14 … and £7 …") is not recorded, and neither is a weekday change of the
  lighthouse tours ("on Sundays instead of Saturdays") in any of five wordings tried.
- Learning costs about 1.3× (research dev) to 2× (bulk import) v0.7's time with corrections on.
- A stricter detector is research in progress.

### Frozen behaviour
- With corrections on, the release build's search lists equal the frozen CORR5 lists on
  research dev (182 of 182) and v0.7 dev (77 of 77), and its confirmed supersessions equal A5's
  field for field (8 on research dev, 0 on v0.7 dev; `params_hash` `f19d411e95325ef6`). The
  `Suspect` records (never used) vary with learning speed, as they did between A5's own runs:
  a source is "older" only if it was learned in an earlier second. With corrections off (the
  default) the lists equal v0.7's (A0): research dev 182 of 182, v0.7 dev 77 of 77.
- That held on the day the references were run (2026-11-30): their notes are titled and
  embedded with that date. On 2026-12-01 the same build differs from them in 74 of 182 research
  dev lists, each through a note hit. Since the note fix above no note date is embedded or
  indexed: the research-dev lists differ from the references in 76 of 182 (both arms), no longer
  depend on the day, and keep the same 8 confirmed supersessions; v0.7 dev (no notes) still
  equals them, 77 of 77.
- After the merge with detector v4 (1b41dea), `corrections-off.toml` and `corrections-on.toml`
  reproduce the fixed build's runs (6f83a01, 2026-12-01) hit for hit: eval v2 dev 198 of 198 and
  research dev 182 of 182, in both arms. On v0.7 dev they reproduce the references, 77 of 77. So
  the reference for these arms is now that fixed build's runs.

## [0.7.0-dev] - unreleased

SAGE becomes a private learning memory: learn your files, ask with citations, and get an
honest "I don't know" when your documents don't say. Design: docs/v0.7-learning-design.md.
Evaluation (sealed test split, run once): eval/results/v0.7-final.md.

### Added
- `sage learn <paths…> [-r]` for Markdown, text, HTML, PDF and Project Gutenberg books;
  heading-aware chunking; re-learning a changed file replaces it, unchanged files are skipped.
- `sage ask` (cited answers; extractive without an LLM), `search`, `remember`, `sources`,
  `forget`, `reindex`, `status`.
- Hybrid retrieval: BGE-small embeddings + BM25, score fusion, a jina cross-encoder reranker,
  calibrated confidence and abstention.
- LLM-agnostic answering via `[llm]`: none, Ollama, or any OpenAI-compatible server; remote
  hosts are announced, API keys come from env vars only.
- `sage mcp`: SAGE's memory as an MCP server (search, recall, remember, sources, status;
  learn limited to `[mcp] learn_roots`, forget off unless `allow_forget`).
- `sage chat` rebuilt on the same pipeline: streamed, cited, nothing written to memory unless asked.
- Specialists as knowledge packs built locally from bundled curricula.
- Release builds bundle the embedder and reranker (`--features bundled-models`): one download,
  works offline.
- Evaluation harness with a dev split and a sealed test split (`eval/`).

### Changed
- v0.6 stores (`hdc_store.bin`) are migrated on first write; the old file is kept untouched.
- `SAGE_HOME` is the data directory itself everywhere.
- NCA/reservoir research code builds only with `--features research`; the in-process
  SmolLM2 only with `--features embedded-llm`. The default build no longer picks an NCA model.
- The `sage node` stats beacon is opt-in (`--beacon`).

### Fixed
- An unreadable store, brain or text store is an error and is never replaced by an empty one.
- Atomic saves with a write lock; `sage import` now keeps imported text.
- Tests are hermetic (`scripts/check-hermetic.sh`) and assertions weakened in July were restored.

## [0.5.2] - 2026-05-21

### Added
- **Reservoir Computing Benchmark Command** — New `sage-reservoir bench` command
  provides structured benchmark comparing:
  - Random NCA + linear readout (tests if topology alone provides signal)
  - Random NCA + spatial stats features (alternative feature extraction)
  - Trained NCA + linear readout (baseline for comparison)
  
  Outputs JSON results to `~/.sage/reservoir_bench.json` with verdict:
  - `nca_viable`: Random NCA + readout beats baseline by 1.5× or more
  - `nca_requires_training`: Trained NCA works but random doesn't
  - `nca_not_viable`: Neither provides significant signal
  
  This gives researchers concrete data to evaluate whether NCA topology
  provides useful signal for token prediction, informing the Phase 3→4
  decision (whether to invest in NCA research or pivot to attention-only).

## [0.5.1] - 2026-05-21

### Fixed
- **Aggregation Threshold Enforcement in Sync Loop** — Privacy fix that
  defers knowledge sync until minimum conversations accumulated. Previously,
  every chat message immediately broadcast knowledge diffs to peers, leaking
  user data and enabling reconstruction attacks. Now enforces the
  `min_conversations_before_sync` threshold (default: 5) before any sync.

  This completes the privacy infrastructure started in v0.5.0. The
  NetworkManager's `AggregationTracker` now integrates with the periodic
  sync loop, ensuring privacy-preserving knowledge sharing.

## [0.5.0] - 2026-05-14

### Added
- **NCA-Style Knowledge Consolidation** — Implements principled dream cycle for
  knowledge channels (26-33) using local NCA update rules:
  - Hebbian reinforcement: frequently accessed cells strengthen over time
  - Decay: inactive cells fade, preventing stale knowledge accumulation
  - Spreading activation: neighbors gain activation (association formation)
  - Embedding diffusion: semantic vectors spread locally for clustering

  This replaces the disabled dream cycle that attempted to blend the token-
  prediction NCA with knowledge channels (architecturally incoherent). The new
  `consolidate_knowledge()` function operates directly on knowledge channels
  with grounded, local 3x3 neighborhood rules.

### Changed
- `step_knowledge()` now calls `consolidate_knowledge(2)` instead of being
  disabled entirely. Knowledge grids now have real NCA dynamics.

### Tests
- 5 new integration tests verify consolidation preserves recall, survives
  persistence, respects thresholds, and converges over multiple rounds.

This release addresses the sage-ml-engineer recommendation to design knowledge
update rules that modify activation/confidence channels based on usage, decay,
and Hebbian-like spreading.

## [0.4.1] - 2026-05-07

### Fixed
- **Direct Protocol Peer ID Registration** — PeerAnnounce messages received via the
  direct protocol now register the SAGE node ID → libp2p PeerId mapping, ensuring
  subsequent send_to() calls route directly instead of falling back to broadcast.
  This was already working for GossipSub-delivered PeerAnnounce, but was missing
  from the direct protocol handler.

## [0.4.0] - 2026-05-04

### Added
- **User Feedback System** — Track query patterns, routing decisions, and satisfaction
  - New module: `src/feedback.rs`
  - CLI commands: `sage feedback stats/submit/export`
  - Data persists to `~/.sage/feedback.json`
  - Tracks NCA vs LLM routing outcomes
- **Router Learning Loop** — Self-improving query routing
  - Router syncs with feedback data before each query
  - Pattern-specific satisfaction tracking
  - Preferences evolve based on actual usage
- **Multi-Node Sync Validation** — Verified knowledge propagation
  - 14 integration tests passing
  - Knowledge diffs propagate correctly between nodes
  - Cross-grid-size sync works
- **Demo Script** — Interactive walkthrough (`./demo.sh`)
  - Shows personal knowledge store
  - Demonstrates contextual retrieval
  - Displays feedback statistics
  - Shows decentralized sync

### Changed
- Updated README with clearer value proposition
- Focus on user benefits rather than technical implementation

### Fixed
- Clippy warnings in feedback module
- Unused variable in query_router_intelligent

**Total: 262 tests passing (248 lib + 14 integration)**

---

## [0.3.8] - 2026-04-30

### Added
- Bootstrap peer configuration via `~/.sage/config.toml` — users can now set
  WAN bootstrap peers without editing source code or managing separate files.
  Config merges: hardcoded defaults → config.toml → bootstrap_peers.txt.
- Example config with documentation (`config.example.toml`)

### Fixed
- Removed unused imports in query_router_intelligent
- Removed unreachable pattern match arm in QueryPattern

This completes the Phase 2 network configuration ergonomics milestone.

## [0.3.7] - 2026-04-25

### Added
- Query routing: Simple→NCA, Complex→LLM
- NCA predictor training scripts
- Integration tests for routing
- Docker support
- CI/CD via GitHub Actions
- Multi-platform builds (Linux, macOS, Windows, ARM)
- Comprehensive documentation
- Tutorials and examples

### Changed
- Logo simplified to green S on dark background
- Version bumped from 0.3.4 → 0.3.7
- Build now clean (0 warnings)

### Fixed
- Dead code warnings in integration tests
- Compiler warnings across codebase

## [0.3.5] - 2026-04-24

### Added
- Install script (curl | bash)
- GitHub Actions release workflow
- MANIFESTO.md
- Brain API endpoint

## [0.3.4] - 2026-04-23

### Added
- Signed knowledge diffs (Ed25519)
- Network observability dashboard
- LinearProjection for retrieval
- COCONUT continuous thought layer
