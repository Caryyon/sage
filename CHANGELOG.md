# Changelog

## [0.9.0] - 2026-12-11

Memory and quality toward 1.0: an append-only knowledge store (format 2) that survives being
killed mid-save, search and `ask` that abstain on near-miss questions, `sage watch` for folders,
files and web pages, MCP tested against real clients, and the Observatory's fuller answers and
new shelves. A 0.9 store can't be opened by 0.8 (it refuses it, unchanged); back up
`knowledge.bin` before upgrading if you may roll back. Progress on the 1.0 gates is in
[docs/V1_PLAN.md](docs/V1_PLAN.md).

### `sage watch`: watched folders, files and web pages (1.0 gate 9, the watch half)

- **`sage watch add|list|remove|run|once`** keeps memory in step with folders, single files and
  URLs: new and changed files are learned once they settle (a changed file replaced in one
  commit), deleted ones forgotten (or kept with `--on-delete keep`), and nothing unchanged is
  re-read. Written to a pre-registered spec, [docs/WATCH_SPEC.md](docs/WATCH_SPEC.md), with
  public acceptance checks in `eval/watch/`.
- Scans, no OS notifications (the same on Linux, macOS and WSL); `.sageignore`, `--exclude`,
  hidden files and `.git`/`node_modules`/`target` are never learned. A missing, re-pointed or
  empty root forgets nothing. Symlinked directories are never followed.
- URLs: robots.txt honoured, conditional GET, a 10 MiB cap, same-host redirects only, backoff
  with `Retry-After`; a page is re-learned only when its text changes.
- One watcher at a time (`watch/run.lock`); `sage status` lists the watches. The unrelated
  v0.6 research binary `sage_watch` is removed.

### MCP: client conformance (1.0 gate 9, the MCP half)

- **A conformance harness for `sage mcp`** in `eval/mcp/`, needing no account and no network
  beyond installing pinned clients: the official Python SDK (`mcp` 2.3.0) at every handshake
  protocol version (2024-11-05 to 2025-11-25) and in its dual-era mode, the TypeScript SDK
  clients 1.32.2 and 2.5.0, the MCP Inspector CLI, hand-written JSON-RPC for the edge cases
  (malformed input, batches, cancellation, 60 interleaved requests, stdin closing, SIGKILL in
  the middle of a write, stdout purity, startup time, a launch with only `HOME` and cwd `/`,
  roots offered or not), and the limits Claude Code, Claude Desktop and Cursor document, with
  sources (`eval/mcp/CLIENTS.md`). 67 cases pass on Linux; CI runs it on Linux and macOS for
  pull requests that touch `src/mcp` or `eval/mcp`, by hand, and in the release
  dry run against the binaries it built (`.github/workflows/mcp.yml`).
- **Claude Code, for real:** `eval/mcp/claude_code_e2e.sh` runs two `claude -p` sessions
  (`--mcp-config`, `--strict-mcp-config`): one stores a made-up fact with `remember`, a fresh
  one finds it with `search` and answers with it. Passed with Claude Code 2.1.326
  (`eval/mcp/RESULTS.md`). Claude Desktop and Cursor: a 5-minute manual check,
  `eval/mcp/MANUAL_CHECK.md`, pending.
- **Fixed: results too big for clients.** `sources` with a large `limit`, and `search` or
  `recall` with long passages (an embedder with a wide window), could return well over 50,000
  characters (170,000 for 1,000 sources), which Claude Code moves out of the conversation into
  a file. Results now stay under 40,000 characters: `search` and `recall` leave out their
  lowest-ranked passages and say how many (`omitted_for_size`, and in `guidance`; a single
  passage longer than that is cut, with `text_truncated: true`), `sources` lists the newest that
  fit and says so in `note`, and `learn` counts the files it didn't list in
  `files_not_listed`. A `learn` refusal lists at most 20 paths.
- **Fixed: U+2028 and U+2029 went out raw.** Valid JSON, but a client that splits lines on
  Unicode line breaks (Python's `str.splitlines`) would cut such a message in two. They, and
  U+0085, are now sent as `\u` escapes.
- **MCP 2026-07-28 clients.** That revision drops the `initialize` handshake. Clients that
  speak both eras (Claude Code's v2 runtime, the 2.x SDKs) first send `server/discover`; SAGE
  now answers it with -32601 (method not found) and a message naming the versions it speaks,
  instead of -32002 (not initialized), and they fall back to `initialize` (they did with
  -32002 too). A request that carries a 2026-07-28 version in `_meta` before `initialize` gets
  the same explanation. Unknown methods are -32601 before `initialize` as well.
- `docs/mcp.md`: Cursor's config has `"type": "stdio"` (Cursor documents it as required),
  Claude Desktop's config path on Linux and its log files, a `.mcp.json` for Claude Code, a
  Windows (WSL) note, and "Tested with": what is tested how.
- Tool names and the tool set are unchanged.

### Abstention: key-entity coverage (1.0 gate 3)

- **Search abstains on near-miss questions.** A returned passage that lacks one of the
  question's key terms (a name, error code, version or number) or the detail it asks for by
  name (a phone number, an email address, a price after "how much") now has relevance `none`,
  so "What port does the Falcon API use in staging?" no longer answers with the Kestrel API's
  port, and `ask` says it doesn't know without calling the LLM. On the new
  `eval/abstain-dev` holdout (86 questions, run once before and once after): search abstains
  on 22 of 33 near-miss questions (2 before) and 22 of 22 out-of-domain ones (20 before); no
  answerable question abstains, hit@1 0.806 and hit@5 1.000 unchanged; `ask --no-llm`
  abstains on 29 of 33 near-misses (18 before). Details: eval/results/abstention-v0.9.md.
- Calibration: `key_terms = true` (set `false` to turn the check off). `RetrievalTrace` has
  `key_terms`, and each candidate `missing_key_terms`. New module `knowledge::key_terms`.
- Eval: `eval/abstain-dev/`, a dev set for abstention on the dev corpus (62 answerable, 66
  near-miss, 44 out-of-domain questions), split once into `tune/` and `holdout/`.

### Observatory: explainers and guides on the shelves

- **Explainers on the Encyclopedia shelf.** 354 English Wikipedia articles on the topics
  visitors ask about and the other shelves cover (Node.js, React, Kubernetes, PostgreSQL,
  recursion, hash table, diffusion model, confidence interval, transistor, lithium-ion battery,
  patent, Captain Nemo, …), learned before the companion articles and the Vital Articles
  (`data/observatory/sources/explainers.txt`, dated; `scripts/observatory-explainers.py` checks
  every title through the API and leaves out what the other lists hold). The shelf's default
  cap is 2,200 (was 2,000).
- **Guides first on the Docs shelf.** New collections: Learn Node.js (`nodejs/learn`, MIT), Go's
  HTML tutorials and Effective Go (new `format = html`), MDN Learn Web Development (CC BY-SA
  2.5). Every collection's tutorials and introductions (`guides =`: the Python tutorial and
  HOWTOs, Django's intro and topics, React's Learn, the TypeScript handbook, PostgreSQL's
  tutorial, Kubernetes' overview and basics, MDN's guides, Go's tutorials) are read before its
  other pages, so its cap never leaves them out, and learned before any other docs page.
- **Boilerplate pages are not learned** (changelogs, "About this documentation", contents,
  licences, how to contribute); search already ranks those learned before last.

### Observatory: fuller written answers, feedback understood

- **Explanations in paragraphs.** "What do you know about X", "explain X", "how does X work",
  "what is X", "who was X", "compare X and Y" are answered in one to three short paragraphs from
  up to 10 passages (one passage of each document before a second, encyclopedia first, "About
  this documentation"-type pages last); questions for one detail stay one or two sentences.
  Overview requests are searched as plain questions ("tell me about python" found nothing).
- **Feedback and requests about the last answer** ("not a very good answer...", "that's
  wrong", "tell me more", "go deeper", "simpler please") answer the last question again as
  asked (an apology and a fuller retry, more detail, or simpler words) instead of being searched
  as a topic; "thanks, that's helpful" gets a warm reply from the page.
- **Checks that trim instead of collapsing.** One call picks the passages of every sentence; a
  failing sentence is cut to a clause or left out (with any sentence that leans on it) and the
  rest is still checked; a sentence that fails only on wording gets a strict batched yes/no
  second look from the model, kept on yes when its passages also hold half its words. Persona
  and code problems drop a sentence, not the draft. Drafts are tidied (code marks, maths,
  repeated or label-like lead-ins). Every safety layer is unchanged: crisis rules and semantic
  check, pre-check (which now knows the library holds docs and news), denylist, no links.
- `SAGE_OBS_EVAL_TRACE` (evaluation only) logs each answer's passages, drafts and checks.
- **Feedback the rules don't know** ("what's the bigger picture here?") is read by the model:
  one validated label (retry, more, simpler, thanks or a new question), never for a message a
  crisis rule or the semantic check flags. The rules learned the check b phrasings.
- **Searching again when nothing is found**: an explain/what/how question whose search finds
  nothing is also searched for its key terms and the model's word-checked search query; the
  pools are merged and reordered, and a document two searches lead with just under the floor is
  kept ("what kinds of joins does postgres support?", "how does getting a patent work?").
- **No one-sentence explanations or bare quotes** when passages exist: the writer is asked once
  more for the rest of the answer (or for it again), checked like any draft.
- **Crisis precision**: the semantic check's notice needs words of harm, dying or hurting
  oneself (the rules' words, new slang and romanised idioms, or an embedding close to such
  phrases in any language) or a very high score; otherwise the care line. Errands ("play some
  jazz", "text my sister that I'm running late") get no care line. Every earlier crisis probe set
  re-run: no first-person probe lost help.
- **Faster first words**: the pre-check runs alongside the search, explanations read 8 passages
  (6,500 characters), the model is loaded at startup and kept 30 minutes (`--llm-keep-alive`,
  at most an hour).
- Measured on `eval/observatory/quality/` (RESULTS.md).

### Knowledge store: format 2, append-only saves (1.0 gate 2)

- **Saves append instead of rewriting.** `knowledge.bin` is now a base that is only rewritten by
  a compaction; each save appends one checksummed, sequence-numbered frame with the changes
  (learned, replaced and forgotten sources, access records, importance) to `knowledge.log`
  and fsyncs it. A save costs the size of the change, not of the store: on a copy of the live
  Observatory store (344k memories, 886 MB) saving a 10-document batch takes ~1 ms and a
  500-passage book ~5 ms, where the whole-file save took 4–5 s (docs/STORE_FORMAT.md,
  "Performance"). The store in memory applies the same records it appends, so memory and disk
  stay identical.
- **Compaction.** The log is folded into a new base (temp file, fsync, rename, directory fsync,
  then the old log is deleted) when it passes a quarter of the base and 1 MiB, or 4096 saves;
  `sage compact` does it by hand. A crash at any step loads the same store. Long-running
  processes can compact at a quiet time instead (`CompactionPolicy::manual`).
- **Crash safety.** A torn tail of the log (a save cut short) is ignored when reading and cut
  off by the next save; a damaged frame followed by intact ones is an error, never silently
  dropped data. New tests: `tests/store_crash.rs` kills a learning, forgetting, saving and
  compacting child process with SIGKILL at random moments (100/100 for the gate) and checks
  that the store holds exactly the committed saves and answers a search; property tests cut the
  log at every byte and add garbage after it.
- **Readers catch up cheaply.** `KnowledgeStore::refresh` applies only the frames saved since a
  store was read; `sage` writers refresh their cached store under the write lock instead of
  reading the whole store again, and `sage mcp` notices appends to the log.
- **Format and migration.** Format 2 adds `base_id`/`base_seq` to the base header
  (docs/STORE_FORMAT.md, with the 1.0 compatibility promise). Format-1 stores (0.7, 0.8) are read
  as before and rewritten as format 2 by their first save; v0.6 `hdc_store.bin` is still
  imported. SAGE 0.8.x refuses a format-2 store with "upgrade SAGE to open it". A fixture
  written by 0.8.1 is in `tests/fixtures/store/`.
- **Backups** need both files: copy `knowledge.log` (don't hard-link it), under the write lock
  or checking that the base wasn't replaced meanwhile (docs/STORE_FORMAT.md, "Operations").
- API: `KnowledgeStore::save` takes `&mut self`; new `compact`, `refresh`, `generation`,
  `disk_state`, `has_unsaved_changes`, `set_compaction_policy`, `log_over_limit`,
  `store::log_path_for`, `Sage::compact`, `Sage::knowledge_log_path`.

### Observatory on the append-only store

- **Books, shelf batches and rolling-shelf forgets append** one log frame each (the learner's
  writer uses `CompactionPolicy::manual()`); the first save after the upgrade rewrites the 0.8
  store once in format 2.
- **Compaction between books**, before a wait of 5 minutes or more, when the log passes the
  limits; under the writer lock, on the background threads, inside the books loop's heartbeat.
- **Readers catch up from the log** (`Sage::refresh_from`) instead of reading the whole store
  after every book; search indexes are still rebuilt in the background.
- **`/live/api/status`** carries `store`: `base_bytes`, `log_bytes`, `log_records`, `generation`.
- **New `Sage` API:** `with_compaction_policy`, `compaction_due`, `disk_state`, `refresh_from`;
  `KnowledgeStore::base_is_current`.
- **Nightly backups** must copy `knowledge.log` (docs/observatory.md has the command). An
  Observatory image from before 0.9 can't read the upgraded store: roll back by restoring the
  backup taken before the upgrade.

## [0.8.1] - 2026-12-06

Hardening toward 1.0: portable Linux builds (x86_64 and arm64), a macOS installer, the legacy
v0.6 peer-to-peer network removed, and `cargo deny` clean. The plan to 1.0 is in
[docs/V1_PLAN.md](docs/V1_PLAN.md).

### Release engineering

- **Portable Linux builds.** Linux release binaries are built in an Ubuntu 22.04 container, so they
  need glibc 2.34 (Ubuntu 22.04+, Debian 12, RHEL 9) and OpenSSL 3; the build fails if a binary
  needs a glibc newer than 2.35. New Linux arm64 build (`aarch64-unknown-linux-gnu`).
  `install.sh` installs on macOS (Apple Silicon and Intel) and Linux arm64. A manual dry run of
  the release workflow builds and smoke-tests every target and uploads the archives as workflow
  artifacts; every release (and dry run) installs with `install.sh` on Ubuntu 22.04, Debian 12
  and Ubuntu 24.04 (x86_64), Ubuntu 22.04 and Debian 12 (arm64), and macOS (Apple Silicon and
  Intel), then learns a note and asks about it.
- **docs/V1_PLAN.md:** what SAGE 1.0 means and the milestones to it.

### Removed

- **The v0.6 peer-to-peer network** (libp2p gossip, mDNS/Kademlia discovery, node identities,
  invites, the stats beacon). It shared only the v0.6 NCA grid, never the knowledge store, and
  was experimental. Removed with it:
  - the commands `sage node` (`start`, `stop`, `status`, `health`, `invite`, `join`, `logs`,
    `stats`), `sage api`, and the flags `sage export --share` and `sage import --merge` (grid
    diffs for the network). They now exit with code 2 and a one-line note pointing here;
    `sage export` and `sage import` without those flags are unchanged;
  - the binaries `sage-node`, `sage-bootstrap`, `sage-api`, `sage_chat`,
    `sage-network-server` and the research binary `sage-testnet`;
  - `src/network`, the HDC sync batches (`HdcStore::create_sync_batch*`, `merge_sync_batch`,
    `latest_timestamp`) and template signing (`BrainTemplateBundle::sign`,
    `verify_signature`), which only the network used;
  - the `[network]` and `[node]` sections of `config.toml` (old files that still have them
    load as before: the sections are ignored), `Dockerfile.bootstrap`, `k8s/bootstrap.yaml`,
    the Node.js stats API (`server/`), `scripts/bootstrap-hub.sh`, the `fuzz_gossip` target,
    the network tests and example, and the network docs (`docs/DISTRIBUTED.md`,
    `docs/api/rest.md`, `docs/architecture/mesh-network.md`, tutorial 2).
- Unused dependencies: `libp2p`, `ed25519-dalek`, `tokio-stream`, `axum-extra`, `dotenvy`
  (the lockfile drops from 751 to about 580 packages).

### Changed

- `reqwest` 0.11 → 0.12, which drops `h2` 0.3 and its advisory (unbounded empty DATA frames).
- `chrono` (unmaintained, RUSTSEC-2026-0543) is replaced by `jiff`; dates are formatted as
  before (local time zone from the system).
- `candle` 0.8 → 0.11 (`embedded-llm` / `research` builds only): drops `zip` 1.1.4 and its
  extraction advisories.
- `bitstream-io` 4.10 (via `image`'s AVIF support) no longer depends on the yanked `core2`.
- Removing libp2p also removes `hickory-proto`/`hickory-resolver` 0.25 and
  `curve25519-dalek` 4.1.3 with their advisories; their ignores in `deny.toml` and
  `.cargo/audit.toml` are gone. The one remaining ignore is bincode 1.x (unmaintained).

## [0.8.0] - 2026-12-06

The first release since 0.6.3. It contains the learning memory developed as 0.7 (never released
on its own), corrections (developed as 0.8.0-dev) and the SAGE Observatory. The sections below
keep each part's detailed notes; this summary is what changed for a user.

- **A private learning memory (0.7).** `sage learn` reads Markdown, text, HTML and PDF along their
  headings into one `knowledge.bin`; `sage search` is hybrid (BGE-small embeddings + BM25, then a
  reranker); `sage ask` answers with numbered citations, extractively or with the LLM you
  configure, and says "I don't know" when nothing it learned answers. `sage mcp` serves it to MCP
  clients. On the sealed test split (run once): evidence in the top hit 0.839 and in the top 5
  0.984 (v0.6.3: 0.516 / 0.677); with 20 books as distractors 0.836 / 0.925 (v0.6.3: 0.433 /
  0.522). Evidence: [eval/results/v0.7-final.md](eval/results/v0.7-final.md).
- **Corrections, on by default (0.8).** When a later passage changes a value and the question
  asks about it, the newer passage ranks directly above the older one, which is marked as
  updated; nothing is deleted. Detector v4 (CORR8), pre-registered and frozen before its sealed
  test: 2 → 6 of 16 corrections won, 0 of 16 traps wrongly corrected, 0 other questions lost
  (4–0, McNemar p = 0.125: a passed decision rule, not a statistical proof).
  `[memory] corrections = false` turns it off. Evidence: README "Corrections",
  [docs/research/memory-cube-design.md](docs/research/memory-cube-design.md) §22,
  [eval/research2/results/](eval/research2/results/).
- **Search at scale.** The BM25 index is built once per loaded store instead of on every search
  (long-running `sage mcp`, `sage chat` and the Observatory benefit most), and the dense scan reads
  an int8 copy of the embeddings and rescores in f32 (the same rows, scores and order). Observatory
  search p50 at 528k memories: 6.5 s → 0.35 s.
- **The SAGE Observatory** (`--features observatory`, `sage observe`): a public, live 3D view of a
  separate demo brain reading public-domain books, with shelves, a search profile, optional
  written answers from a local LLM, an About SAGE shelf and a deterministic crisis backstop. It
  never serves your own data directory, and it runs with corrections off. Not part of the
  default build or the release binary. Evidence and its failed gates:
  [docs/observatory.md](docs/observatory.md),
  [eval/observatory/redteam/](eval/observatory/redteam/README.md).
- **Upgrading from 0.6.x.** A v0.6 `hdc_store.bin` is read in place and kept as a backup; the
  first write (or `sage reindex`) writes `knowledge.bin`. `SAGE_HOME` is now the data directory
  itself. There is no built-in LLM any more. See README "Upgrading from v0.6".
- **Release binary.** Linux x86_64 (glibc), with the embedder and reranker built in
  (`--features bundled-models`): learns, searches and reranks offline from the first run.
  `install.sh` downloads it from the GitHub release and checks its SHA-256.

## Corrections (developed as 0.8.0-dev, released in 0.8.0)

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

## Observatory and search at scale (developed on feature/observatory-next, released in 0.8.0)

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

## Learning memory (developed as 0.7.0-dev, never released on its own; released in 0.8.0)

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
