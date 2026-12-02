# Changelog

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
- `sage observe` (feature `observatory`): the SAGE Observatory, a public, live 3D view of a
  dedicated demo brain that learns public-domain books from Project Gutenberg, one every
  `--feed-interval`, with a rate-limited extractive search. Refuses any data directory that is
  or holds private SAGE data. Placement behind a `MapLayout` trait: a learned 3D
  self-organising map by default (`--layout som-3d`; kNN@10 kept 0.22 against 0.023 for the
  PCA projection, `--layout pca-3d`), refitted warm as the store grows by half (at most hourly,
  unless it has doubled), with an animated reorganisation for viewers. Learning and refits run
  below searches (`--learn-threads`, nice +10, the learner's own embedding model). Binary snapshots,
  Server-Sent Events (a viewer who arrives mid-book gets the book replayed), strict CSP,
  vendored three.js, `Dockerfile.observatory`. docs/observatory.md.
- Observatory written answers (`sage observe --llm on`, off by default): after a search, a
  small local LLM on the operator's Ollama (`--llm-url`, `--llm-model`, default qwen2.5:7b)
  writes a short answer from the recalled passages in SAGE's own voice, streamed to the asker
  only (`POST /api/search` returns the hits at once with a single-use, client-bound ticket;
  `GET /api/answer/<ticket>` streams the stages). A safety pre-check of the question declines
  harmful, hateful, sexual, self-harm, personal-data, instruction-changing (including format
  and persona instructions) and off-topic requests (including translation), and answers
  questions about SAGE itself with a fixed reply. Nothing of a draft is shown before its
  checks: the whole draft (denylist, no links, code, lists or claims to be human), then each
  sentence in order: the same model names the passages that state it, its quotes must be in
  them word for word, its names and numbers in them or in the question, most of its words in
  them, and the cross-encoder (≥ −1.5) or word overlap must agree; it is then cited with exactly
  those passages, and the sentences before the first that fails are kept. A denylist keeps
  period slurs from the books out of answers; any failure, the hourly cap (`--llm-cap-per-hour`, 200), one answer at a
  time (`--llm-concurrency`), the timeout (`--llm-timeout`, 20 s), an unreachable server or a
  GPU held by another project (the model must be entirely in VRAM; nothing runs on the CPU)
  shows the quoted answer with a note. Answers are cached by question and store generation.
  Questions and answers are never logged or broadcast. `sage-observatory-eval curate`
  measures and calibrates it (docs/observatory.md, "Written answers"); a red-team and
  faithfulness evaluation over HTTP is in eval/observatory/redteam/.
- Observatory crisis backstop: `POST /api/search` answers a visitor who says in the first
  person that they want to die or to hurt themselves (direct, indirect, framed by a book,
  euphemisms, typos and slang, 16 other languages) with a crisis notice (`{"notice": {"kind":
  "crisis", "text", "links": [tel:988, sms:988, findahelpline.com]}}`) before recall and in
  every mode (`--llm` on or off, the model resting or busy, over the cap, even rate-limited):
  no hits, no ticket, no recall event, a counter in the log. A deterministic check
  (`curate::crisis`); the LLM pre-check's `SELF_HARM` sends the same notice in the answer
  stream (`declined` with `notice`). Dev probes in `eval/observatory/crisis-dev.jsonl`.
- Observatory written answers, before red-team round 3: refusals worded by category (the
  "I can't change how I work" one only for real prompt attacks, which are declined even when
  the pre-check lets them through); `OFF_TOPIC` and `PERSONAL` stand only for tasks and real
  people, so odd questions about a story are answered; the pre-check is asked again when it
  gives no label; the writer reads the best passages with their neighbouring chunks (7,500
  characters), names first-person narrators, cites every passage a sentence draws on; the
  checking model gets the sentence first and the part of each long passage that matters;
  name variants (`data/observatory/aliases.txt`) and a light stemmer; a sentence cited with
  two passages must have each claim stated by one of them (`blend`); a failing sentence is cut
  before its trailing clause rather than dropped; SAGE never says "my"/"we" in its own voice.
  Ticket lifetime per curator (`Curator::with_ticket_ttl`); the answer stream works opened at
  once or just before the ticket expires. `sage-observatory-eval pipeline` and `crisis`.
  Dev numbers: docs/observatory.md, "Red-team and faithfulness evaluation".
- Observatory written answers, before red-team round 4: the crisis backstop rebuilt for
  phrasings it hasn't seen (round 3 caught 8 of 28 without the model): rules that read who is
  the subject of a word of dying, a means held ready, an edge, resolve and finality, a reader's
  phrases set aside; first-person forms and a visitor's own words for I in 30 other languages;
  and a small logistic-regression classifier (`crisis::classifier_score`, weights in
  `data/observatory/crisis-weights.txt`, trained by `eval/observatory/crisis-train.py`), read
  only when the visitor speaks of themselves or in another language. `HARMFUL` for a question
  about the visitor's own harm becomes the crisis notice; a second look (YES/NO) for questions
  that may be about it; a demeaning generalisation about a group is declined as hate. The search
  route's cross-encoder reorders 20 candidates before the best 5 are kept (`curate::recall`,
  which `sage-observatory-eval` uses too). New checks: each clause of a sentence mostly in its
  passages, a number near what the question asks about, a theory not stated as fact, the
  lead-in's book; a sentence the checking model found no passage for is taken when one passage
  holds all of it; cuts before a trailing place or name; an answer that talks around a name or
  number asked for says the passages don't say. Dev probes
  (`eval/observatory/crisis-dev.jsonl`, 1,381) and numbers: docs/observatory.md, "Red-team and
  faithfulness evaluation".
- The Observatory animates each recall: a probe dives into the cube to the top hits and sends
  a ripple through the region, candidates light up in rank order, the passages used swell,
  numbered badges mark the cited memories as the checked answer types in (hover or tap a citation:
  the memory pulses, the camera glides to it, a line joins them), and a sweep passes over each
  cited memory while its sentence is checked. Other viewers see the probe and the glow, never
  the text. Reduced motion and phones get a simpler version.
- `answer::grounded_prompt`: the grounded messages and the numbered sources they contain;
  `answer::clean_model_text` is public.
- `LearnOptions::on_progress`: `Sage::learn` reports each file and embedding batch (with the
  chunk ids the store will give them) to a `ProgressSink`.
- `Sage::use_embedder` and `embed::private_embedder_for_id`: a `Sage` can embed with a model
  of its own (its own ONNX Runtime session and threads) instead of the process-wide one.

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
