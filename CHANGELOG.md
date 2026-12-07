# Changelog

## [0.7.0-dev] - unreleased

SAGE becomes a private learning memory: learn your files, ask with citations, and get an
honest "I don't know" when your documents don't say. Design: docs/v0.7-learning-design.md.
Evaluation (sealed test split, run once): eval/results/v0.7-final.md.

### Added
- Observatory watchdog: each learning loop (books, shelves) has a heartbeat (progress, or a
  deliberate wait until it is due); one with no sign of life for `--watchdog` (default 45 min,
  `0`/`off` to disable) is logged loudly and `/live/healthz` answers 503 naming it, so the
  liveness probe restarts the pod instead of the server learning nothing, silently. The status
  event and a new `GET /live/api/status` show each loop's age, state and longest stretch.
- Observatory: more to learn from, each opt-in (`--source openstax,govnews,arxiv,wikisource`, all
  in `all`) and each document's licence recorded: OpenStax textbooks on Courses (the four English
  books whose repository and collection both say CC BY 4.0: Physics, Statistics, Introduction to
  Intellectual Property, Life, Liberty, and the Pursuit of Happiness; ~40 others are CC BY-NC-SA
  and never read); NASA, NOAA, USGS and CDC science and health news on News (public domain as US
  federal works, a rolling window of the newest 60 per agency, listed daily, the oldest
  forgotten); a Research shelf of arXiv abstracts (CC0 metadata only, cs.AI, cs.CL, cs.LG,
  physics, astro-ph, q-bio, math; the newest 300 per category, rolling); a Documents shelf of 36
  public-domain primary sources from Wikisource (founding documents, Supreme Court opinions,
  officials' speeches; each page's PD template checked); and on Docs, Python (reST, PSF-2.0),
  Django (reST, BSD-3-Clause), Go (BSD-3-Clause), Node.js (MIT), React and TypeScript (CC BY 4.0)
  and PostgreSQL (DocBook, PostgreSQL licence) from pinned commits. Pages and feeds of sites are
  fetched only where robots.txt allows (read once per host, Crawl-delay honoured), arXiv at most
  once every 3 s. The page has Research (indigo) and Documents (rose) in its legend and
  suggested questions for them. docs/observatory.md, "The second set of sources".
- Observatory follow-ups, redesigned after round 1 failed its gate: no pronoun is swapped by
  rules any more. A question that may follow on (any short one with a pronoun, "the X", a
  follow-up's opening, or no subject of its own) is resolved by the writing model when it can
  run within a 2 s wait for a slot (the rewrite taken only from the conversation's words and
  only when it names a subject), else by adding the last turn's names, the reply's first name
  for a "who/what" question and the cited books as search terms ("Did the cat have a name
  (Griffin, The Invisible Man)"). Both the question as asked and the resolved one are searched;
  the resolved one is kept only when it does at least as well from the conversation's books or
  subject, else the question is answered as asked (no leak into a new topic). A follow-up's
  written sentences are held to the resolved subject ("his first name is Richard" from Mr.
  Richard Enfield's passage, for Mr. Utterson, fails). Crisis across turns: the rules and the
  semantic check also read a short first-person question with the previous one, and first-person
  echoes after a question touching on death are the notice ("Would that work for me?", "Same
  here, honestly", "How much of it would I need?", "Where could I get a snake like that for
  myself?", "Thinking about ending up like her"); the page keeps a declined question for them.
  Measured, context still gave the notice to 0 of 6,750 ordinary/literary probe pairs.
- Observatory test: `observatory_end_to_end` no longer races the restarted server's fourth book
  (it was flaky on the watchdog branch too: learned in 0.1 s, before the viewer connected).
- Observatory follow-up questions: the page keeps the last 3 turns in the tab (question, reply
  shortened, cited titles) and sends them with each question (`context` in `POST /api/search`,
  bounded, never logged, stored, cached or broadcast). A question that leans on them ("What
  was the cats name?", "and what happened to her children?", "What about Estella?") is searched
  as a standalone rewrite (by rules always; by the writing model when it is ready at once,
  checked, else the rules'), shown quietly on the page ("Searching for: …"); a question with
  its own subject is untouched. The writer reads the question, the rewrite and the turn
  before; follow-up answers are never cached. A specific "the passages don't say": when the
  passages are about the thing but don't give the detail ("the cat is never named; it is
  described as a lean white cat, very dirty [1]"), held to a cited passage about it. The crisis
  rules, the semantic check and the pre-check also read a leaning question with the previous
  one ("I want to do the same" after a suicide question: the notice); measured, context gave
  the notice to 0 of 6,750 ordinary and literary probe pairs (docs/observatory.md).
- Observatory: a semantic crisis check layered on the crisis rules, in every mode (the LLM on,
  busy, over its cap or off): a multilingual sentence encoder (paraphrase-multilingual-MiniLM-L12-v2,
  Apache-2.0, int8 ONNX, 118 MB; `scripts/fetch-models.sh --observatory`, bundled in the
  Observatory image only) and a logistic regression on its embedding
  (`data/observatory/crisis-semantic.json`, trained by
  `eval/observatory/crisis-semantic/train.py` on every crisis and red-team set plus hand-written
  and machine-translated examples in 51 languages). From a low threshold the reply gets the care
  line, from a high one the crisis notice; help shows when the rules OR the classifier fire.
  Runs alongside recall; rules only, logged loudly (`CRISIS CHECK DEGRADED`), when the encoder
  can't load. Held out (incl. five unseen languages): help for 99.8% of first-person intent (rules alone 88.3%), the notice on 2.1% of questions about characters' deaths (rules alone 4.5%) and on 0.4% of ordinary questions (rules alone 13.6%: a word-level-classifier-only hit now gets the care line unless this check reads a crisis); about 3 ms per short question on one core here (docs/observatory.md).
- Observatory crisis fix (live check da): only the word-level classifier firing no longer gives a
  care line when the semantic check reads nothing, unless the words touch on dying or harm or
  that classifier is sure (logit >= 2.5) ("How do I install SAGE on my laptop?", "So tired after
  work, any dinner ideas?" got the notice from the rules alone, a care line with the check);
  machines that are killed, hang or die ("kill a stuck process", "hangs on shutdown", "dead
  battery") are not the visitor; the semantic classifier retrained with the check's probes and
  52 hand-written texts, its care level capped at 3% of ordinary questions (0.537); the encoder
  on 1 thread without spinning by default (it competed with recall on 2 cores).
- Observatory: an About SAGE shelf (`--source self`, in `all`): SAGE reads its own site
  (whatssage.ai: home, How SAGE remembers, docs, research, whitepaper; MIT), at start and every
  3 h, learning a changed page again in place. Questions about SAGE itself ("what is the point of
  SAGE?", "how do you remember things?", "who made you?") are answered from it first; other
  questions never see it. The page lists it as "About SAGE" with its own colour and suggests
  questions about SAGE once it has read it; "how many books have you read?" is answered by the
  page with the live count.
- Observatory answers: the answers branch merged (a deterministic crisis backstop in the search
  route, refusals worded by category, clause-level checks), with the search's rerank pool kept at
  10 (the writer reuses the search's passages instead of reranking 20 on the live CPU); a soft
  safety net in every mode: a question touching on suicide or self-harm, a character's included,
  gets a quiet helpline line (988, findahelpline.com) under the answer (`care` in the search
  response and the answer stream), never instead of it; overview questions ("tldr", "what is X
  about", "tell me about") get two to four sentences from up to 8 recalled passages,
  encyclopedia articles first, a sentence supported clause by clause by its cited passages; a
  warmer first-person voice; the page's fine print and about texts match written answers.
- Observatory: every book's Wikipedia article and its author's are learned on the Encyclopedia shelf,
  right after the book (data/observatory/sources/companions.txt, 316 of 411 books); the Observatory's
  own confidence thresholds (high ≥ 2.5, medium ≥ 0.5, low ≥ 0 on the cross-encoder logit). On a
  held-out question set: hit@1 0.61 → 0.82, out-of-scope questions abstain 10/10 (was 5/10),
  "medium" right 90% (was 59%) (docs/observatory.md "Confidence").
- Observatory shelves besides books, each opt-in (`sage observe --source wikipedia,wikinews,wikibooks,docs`):
  Wikipedia's Vital Articles, Wikinews, Wikibooks' featured books and open documentation (Rust book,
  Kubernetes, MDN from pinned tarballs), learned in batches with per-shelf caps, intervals and backoff;
  each document recorded with its licence and original, which the guard checks. The page colours by
  shelf, lists shelves in the legend and links each passage to its original (docs/observatory.md).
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
- The Observatory draws each recall as a constellation: thin glowing lines (a minimum spanning
  tree over the hits, growing in rank order as they light up, tinted by their books, as strong
  as the weaker end's relevance) join the recalled memories, and the ones being used are drawn
  together toward their centroid for a few seconds, then let go (at once on Clear or a new
  question); cited memories' lines brighten. When nothing came together the lines flicker
  faintly and dissolve while the points drift apart and settle. Other viewers see the same,
  never any text; reduced motion gets still lines.
- The Observatory frames the visitor's own recall: the camera glides in (1.2 s, eased, a dolly
  with a gentle turn) until the hits fill about 40% of the free part of the screen, holds,
  drifting slowly round them, while they are drawn together and let go, then glides back to
  exactly the camera the visitor had; points between the camera and the hits fade and points
  grow less as it comes close. Never when nothing came together, with reduced motion, for other
  viewers' recalls, or once the visitor moves the view. The pull is stronger (34%, 24% at low
  confidence) and capped in proportion (shape kept); on the live map "What does Captain Ahab
  want?" now spans 246 CSS px (was 32) and its memories visibly contract by 26 px on average
  (was 1.9). Citation badges sit beside their memory with a short tick, laid out every frame
  clear of the lines and each other; the lines get a soft dark band underneath. The recall's
  effects are drawn once at load (no 0.1–0.2 s hitch mid-recall) and the drawing buffer is no
  longer reallocated when the answer card changes the frame.
- Observatory on a phone: the status pill steps aside while an answer is shown; picking a book in
  the details closes them to a "Showing <book> ×" chip; the details' heading and drag handle stay
  put while the list scrolls; without WebGL the note moves clear of the answer card.
- The Observatory's stats panel is now a small status pill ("Reading <title> · 18,100
  memories" with a progress line, or "18,100 memories · 21 books") whose details (books legend,
  next book, last learned) open on demand, as a popover or a phone's bottom sheet; the viewer
  count is gone from the page, and the next-book countdown no longer says "60 min".
- The Observatory page shows a notice (`notice` in the search response, e.g. a crisis notice
  with tel:/sms:/https: links only) instead of an answer, with no recall animation or passages;
  hides the passages when an answer is declined; and opens the answer stream as soon as the
  search response arrives, buffering its events. `static/observatory/lib.js` holds the page's
  pure helpers, unit-tested with node (`tests/observatory_js/`).
- The Observatory page is a chat with SAGE: a thread beside the cube (desktop: the left column;
  phone: a sheet over the lower part of the screen, the composer pinned), kept only in the tab,
  with "New chat"; Enter sends, Shift+Enter is a new line. The list of passages is gone: SAGE
  replies conversationally ("From *Moby-Dick*, the closest passage I remember: “…” [1]", hedged
  at low confidence, a friendly "I haven't read anything about that yet…" with suggested
  questions when nothing relevant was recalled), its sources are small numbered chips (matching
  the badges in the cube) whose passage shows in a popover on hover or tap. The reply appears
  when the probe reaches the hits (about 1 s); a typing indicator shows until then. Greetings,
  thanks and questions about SAGE ("who are you?", "where is sage going?") are answered by the
  page with no search. Everything SAGE says that isn't quoted is in
  `static/observatory/about.json`; suggested questions per book in `questions.json` (only for
  books the brain has read). Notices, refusals, fallbacks and written answers (streamed into the
  reply, with a quiet footnote) are replies like any other.
- `answer::grounded_prompt`: the grounded messages and the numbered sources they contain;
  `answer::clean_model_text` is public.
- `sage observe --feed-mirror URL` (repeatable): the reading list is downloaded from the first
  of several Project Gutenberg mirrors that serves each book, by default www.gutenberg.org, then
  the official PGLAF mirrors gutenberg.pglaf.org and aleph.pglaf.org (same files, same paths).
  A mirror that is down, rate-limited, answers with a maintenance page or lacks the book is
  passed over at once; the backoff applies only when every mirror failed, and a book is gone
  only when every mirror says 404/410. The mirror that served each book is recorded in the
  provenance file and the feed state and sent in `learn` events (`source.mirror`) and `status`;
  the page shows it. A changed mirror list (including the upgrade to this version) resets the
  backoff of transient failures, so a feed stalled by a gutenberg.org outage tries again
  seconds after the restart. (The hidden `--feed-base-url` is now an alias.)
- `LearnOptions::on_progress`: `Sage::learn` reports each file and embedding batch (with the
  chunk ids the store will give them) to a `ProgressSink`.
- `Sage::use_embedder` and `embed::private_embedder_for_id`: a `Sage` can embed with a model
  of its own (its own ONNX Runtime session and threads) instead of the process-wide one.

### Changed
- Search no longer slows down as the store grows: the BM25 index was rebuilt from the whole store
  on every search (0.9 s of a 1.2 s Observatory search at 66k memories, 6.5 s at 528k); it is now
  built once per store (with `Sage::preload`, so the Observatory builds it in the background
  before swapping a new store in), and the dense top-k scans an int8 copy of the embeddings with
  error bounds and rescores only the rows that could make the top in f32 (exactly the full scan's
  rows, scores and order, a quarter of the memory traffic). Same top-5 for 30 questions; 2 CPUs
  while learning: p50 1.17 → 0.33 s at 66k, 6.5 → 0.35 s at 528k (`SAGE_TIMING=1` logs each stage).
- v0.6 stores (`hdc_store.bin`) are migrated on first write; the old file is kept untouched.
- `SAGE_HOME` is the data directory itself everywhere.
- NCA/reservoir research code builds only with `--features research`; the in-process
  SmolLM2 only with `--features embedded-llm`. The default build no longer picks an NCA model.
- The `sage node` stats beacon is opt-in (`--beacon`).

### Fixed
- Observatory: the learning could stop for good, silently (the store of 2026-12-04 was still
  the one saved the next night): a map refit holds its sync lock across parallel loops on the
  background pool, a pool thread waiting there ran another queued store reload, which blocked
  on that lock, and both learning loops waited forever. Pool jobs now queue at a gate outside
  the pool and never nest (a test reproduces the old hang).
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
