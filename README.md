# SAGE

<img src="https://raw.githubusercontent.com/Caryyon/sage/main/sage-logo.svg" alt="SAGE Logo" width="160" height="160">

**A private learning memory.** Point SAGE at your files. Ask it questions. It answers from
those files and cites them, and when they don't contain the answer it says so instead of
guessing. It runs on your machine and needs no LLM, no account and no API key.

> **Status:** v0.9.0 is the current release: an append-only store that survives a crash
> mid-save, abstention on near-miss questions, `sage watch` for folders, files and web pages,
> and MCP tested with real clients; see [What's new in v0.9](#whats-new-in-v09). v0.8.0 was
> the first release since v0.6.3, which worked differently; see
> [What's new in v0.8](#whats-new-in-v08) and [Upgrading from v0.6](#upgrading-from-v06).

## What SAGE is

- **It learns your files.** Markdown, plain text, HTML and PDF. Documents are split along
  their headings, embedded on your machine and kept in one file. Learning an unchanged file
  again does nothing; a changed file replaces its old version. When two different files hold
  nearly the same passage (a newer edition of a price list or a guide), search shows the
  passage of the file learned more recently, not the older copy.
- **It answers with citations.** Search combines meaning (embeddings) with exact keywords, so
  names, IDs, ports and version numbers match; a reranker then reorders the best candidates
  (when its model is in the build, see below). An answer is either the sentence from your
  files that best answers the question, or (if you connect an LLM) an answer written from the
  retrieved passages only. Either way you see numbered sources.
- **It says when it doesn't know.** If nothing it has learned is relevant, you get
  "I haven't learned anything about that yet.", and no LLM is asked to make something up.
- **It notices corrections.** When something you teach it later says a value changed ("the
  console is now on port 7643"), and you ask about that value, search ranks the newer passage
  directly above the older one and marks the older one as updated. Nothing is deleted or
  hidden. It is on by default; `[memory] corrections = false` turns it off. See
  [Corrections](#corrections).
- **It works with whatever AI you have, or none.** No LLM at all; your own LLM (Ollama, LM
  Studio, llama.cpp, vLLM, a hosted API); or as the memory of another AI tool through
  `sage mcp`.

What it is not: a general chatbot. SAGE doesn't write essays or code or answer from world
knowledge. That is the job of the LLM you connect, if you connect one.

## Quick start

Install the release binary (Linux x86_64 and arm64 with glibc 2.34 or newer, macOS on Apple
Silicon and Intel; the embedder and reranker are built in, so it works offline from the first
run). The installer downloads `sage` from the
[GitHub release](https://github.com/Caryyon/sage/releases/tag/v0.9.0), checks its SHA-256 and
puts it in `~/.local/bin` (no sudo; `--prefix DIR` installs to `DIR/bin` instead):

```bash
curl -fsSL https://raw.githubusercontent.com/Caryyon/sage/v0.9.0/install.sh | sh
```

Or download the archive for your system (`sage-v0.9.0-<target>.tar.gz`) and `SHA256SUMS` from
the release yourself (`sha256sum -c --ignore-missing SHA256SUMS`, or `shasum -a 256 -c` on
macOS). The macOS binaries are ad-hoc signed, not notarized: installed with the script (curl)
they run as is; an archive downloaded with a browser is quarantined, so after checking its
checksum run `xattr -d com.apple.quarantine sage`. On Windows, use WSL 2 (Ubuntu 22.04 or newer)
and the Linux installer. On another CPU or an older glibc, build from source (Rust 1.89 or
newer):

```bash
git clone https://github.com/Caryyon/sage.git && cd sage
cargo build --release
cp target/release/sage-cli ~/.local/bin/sage     # or anywhere on your PATH
```

Then:

```bash
sage learn ~/notes -r                    # learn a folder and its subfolders
sage ask "Which port does staging use?"  # an answer with citations, or "I don't know"
sage search "staging port"               # the matching passages, ranked
sage status                              # what SAGE knows and how it answers
```

```text
$ sage ask "Which port does Heron staging listen on?"
Staging listens on port 7311 and deploys automatically from the main branch. [1]

Sources:
  [1] Heron Deployment Guide › Environments › Staging — /home/you/docs/heron-deploy-guide.md

$ sage ask "What is the capital of Mongolia?"
I haven't learned anything about that yet.
```

SAGE says it doesn't know in two ways. "I haven't learned anything about that yet." means
nothing it learned is relevant. "I don't know based on what I've learned." means it found
related passages but none of them answers the question; without an LLM, `ask` then names the
closest passage, and `sage search` shows them all.

The first `learn` of a source build downloads the embedding model (BGE-small-en-v1.5,
about 134 MB) once into the data directory. `--lexical-only` on `search` and `ask` uses
keyword search alone and needs no model at all.

Search also uses a reranker, jina-reranker-v1-turbo-en (about 38 MB): a model that reads the
question together with each of the 10 best candidates and reorders them. SAGE never downloads
it on its own, so a plain `cargo build` ranks without it, by the combined meaning and keyword
scores alone (`sage status` says which). Release builds have both models built in and work
offline from the first run (for new stores; a v0.6 store built with `--fastembed` uses
all-MiniLM-L6-v2, which isn't built in: run `sage reindex`, which works offline, or let it
download once); to build that yourself, see [Builds](#builds).

## What's new in v0.9

- **Crash-safe, append-only saves.** `knowledge.bin` is now a base plus `knowledge.log`: each
  save appends one checksummed frame and fsyncs it, so saving costs the size of the change,
  and a process killed mid-save loses at most that save. A 0.7/0.8 store is read as before and
  rewritten once in the new format (format 2) on its first save; SAGE 0.8 refuses a format-2
  store without touching it, so back up `knowledge.bin` first if you may roll back
  ([docs/STORE_FORMAT.md](docs/STORE_FORMAT.md)). Back up `knowledge.log` along with it.
- **Abstains on near-misses.** A passage that lacks one of the question's key terms (a name, a
  code, a version, the detail asked for) no longer counts as an answer, so "the Falcon API's
  port" isn't answered with the Kestrel API's (`key_terms = false` in a calibration file turns
  it off).
- **`sage watch`** keeps memory in step with folders, files and web pages: added files are
  learned, changed ones replaced, deleted ones forgotten ([docs/WATCH_SPEC.md](docs/WATCH_SPEC.md)).
- **MCP tested with real clients**: a conformance harness over the official SDKs and the MCP
  Inspector, and Claude Code end to end; results stay under client size limits
  ([docs/mcp.md](docs/mcp.md)).
- **Observatory**: fuller written answers, feedback understood, and new shelves.

Full notes: [CHANGELOG.md](CHANGELOG.md).

## What's new in v0.8

v0.8.0 is the first release since v0.6.3. Compared with v0.6:

- **A new memory.** v0.6's HDC store and NCA grid are replaced by a passage store with hybrid
  search (embeddings + keywords, then a reranker), citations, and "I don't know" when nothing
  learned answers. On the sealed test split, evidence in the top hit went from 0.516 to 0.839
  and in the top 5 from 0.677 to 0.984 ([Evaluation](#evaluation)).
- **Corrections, on by default.** A later passage that changes a value ranks directly above the
  older one when you ask about that value, and the older one is marked as updated
  ([Corrections](#corrections)).
- **Faster search on big stores.** Long-running processes (`sage mcp`, `sage chat`) build the
  keyword index once, and the dense scan uses an int8 copy of the embeddings with exact
  rescoring.
- **Any LLM or none.** No built-in LLM download; answers are extractive, or written by the LLM
  you configure (Ollama, an OpenAI-compatible server, a hosted API), and `sage mcp` serves SAGE
  to MCP clients.
- **The SAGE Observatory** (a separate build, `--features observatory`): the public live view at
  [whatssage.ai/live](https://whatssage.ai/live) ([docs/observatory.md](docs/observatory.md)).

Full notes: [CHANGELOG.md](CHANGELOG.md).

## Commands

| Command | What it does |
|---|---|
| `sage learn <paths…> [-r]` | Learn files and folders (`-r`: subfolders too). Reports each file: added, replaced, unchanged, skipped (unsupported, too large, or no text in it, like an empty file or a scanned PDF) or failed. `--important` marks what it learns. |
| `sage ask "<question>"` | Answer from what SAGE learned, with citations, or say it doesn't know. `--no-llm` (quote the best sentence), `-k N` (passages to use), `--json`. |
| `sage search "<query>"` | Ranked passages with source, heading and a snippet around your terms. `-n N`, `--json`, `--lexical-only`. |
| `sage remember "<text>"` | Keep a note as a source of its own (`note:…`), shown as "Note from <date>". The date is not embedded or indexed, so what search finds doesn't depend on the day you remembered something. |
| `sage sources` | List everything SAGE has learned. |
| `sage watch add\|list\|remove\|run\|once` | Keep memory in step with folders, files and web pages: new and changed files are learned, deleted ones forgotten, unchanged ones never re-read. `sage watch run` keeps watching; `once` does one pass. See [docs/WATCH_SPEC.md](docs/WATCH_SPEC.md). |
| `sage forget <source>` | Forget a file, a folder, a title or a note. |
| `sage reindex [--embedder ID]` | Re-embed everything with another embedder, for example to move a v0.6 store to the default one. With the store's own embedder, it re-embeds only the notes remembered before 0.8, which still carry their date in their embedding (`sage status` says when there are any). |
| `sage status` | Data directory, knowledge store, embedder, reranker, answer engine and corrections. Never downloads anything. `--json`. |
| `sage dream` | Offline consolidation: checks everything learned for corrections and reports what it found (as candidates while corrections are off; they are on by default). Never changes what was learned. `--json`. See [`sage dream`](#sage-dream). |
| `sage chat` | Chat in the terminal (also plain `sage`): every question is answered like `ask`, with citations or "I don't know". See [docs/chat.md](docs/chat.md). |
| `sage mcp` | Serve SAGE's memory to AI tools (Claude Code, Claude Desktop, Cursor, ...) over stdio. See [docs/mcp.md](docs/mcp.md). |
| `sage specialist list\|hire\|ask\|info\|fire` | Ready-made knowledge packs of curated facts about one field (accounting, software-engineer, ...), built on your machine and answered like `ask`. See [docs/specialists.md](docs/specialists.md). |
| `sage config [--path]` | Show the config file (or where it is). |
| `sage version` | Version and the build features of this binary. |

Commands kept from v0.6 (`node`, `export`, `import`, `insights`, `feedback`, `prune`, `api`)
work on the v0.6 NCA grid (`brain.bin`), not on the knowledge store above. They are
experimental. The v0.6 grid dream is research code now: `sage dream --grid` in a build with
`--features research`. `sage update` replaces the running `sage` binary with the latest
release (it needs permission to write where that binary is).

## Answers: three ways to use an LLM (or not)

SAGE is the memory; the reasoning comes from whatever LLM you already use. It never
requires a model of its own.

1. **No LLM.** `ask` quotes the sentence that answers the question, with its source, or
   abstains. This is what you get when no LLM is configured or reachable, or with `--no-llm`.
2. **Your own LLM** answers from the passages SAGE retrieves and cites them as `[n]`.
   Configure it in `config.toml` in the data directory (`sage config --path` prints where):

   ```toml
   [llm]
   # "none": never use an LLM. "ollama": an Ollama server. "openai-compatible": LM Studio,
   # llama.cpp server, vLLM, Jan or a hosted API. Without an [llm] section ("auto"), SAGE uses
   # a local Ollama if one is running with a chat model installed, and no LLM otherwise.
   provider = "ollama"
   model = "qwen2.5:7b"          # optional for Ollama: SAGE picks an installed chat model

   # provider = "openai-compatible"
   # base_url = "http://localhost:1234/v1"
   # model = "qwen2.5-7b-instruct"
   # api_key_env = "OPENAI_API_KEY"   # the NAME of the variable that holds the key

   # temperature = 0.2    max_tokens = 400    timeout_secs = 120   (the defaults)
   # timeout_secs: for `ask` and specialists, the whole answer (they don't stream); for
   # `chat`, the wait for the first token and between streamed chunks.
   ```

   A `base_url` without a scheme gets `https://` for a hosted API and `http://` for this
   machine or your LAN. SAGE refuses to send an API key over plain `http://` to a host on the
   internet unless you set `allow_insecure_http = true`.

   If the LLM fails (not running, out of memory, too slow), `ask` stops with the error and
   tells you how to answer without it: `--no-llm`, a smaller model, or `provider = "none"`.
   It never quietly switches to something else. `sage status` shows which engine `ask` uses.
3. **SAGE as the memory of another AI** (`sage mcp`). Claude Code, Claude Desktop, Cursor or
   any MCP client calls SAGE's memory tools (`search`, `recall`, `remember`, `sources`,
   `status`; `learn` only inside the folders you list in `[mcp] learn_roots`, and `forget`
   only with `[mcp] allow_forget = true`) and does the reasoning itself. SAGE runs no LLM
   there. See [docs/mcp.md](docs/mcp.md).

## Corrections

Information changes: a meeting moves, a port is reassigned, a price is revised. When you teach
SAGE something that corrects what it learned earlier, it keeps both and tells you which is newer.
**Corrections are on by default** since amendment A8 of the research track passed its single
sealed test ([evidence](#evidence) below). To turn them off, add this to `config.toml` in the
data directory (`sage config --path` prints where):

```toml
[memory]
corrections = false    # the default is true
```

`sage status` shows which it is:

```console
  Corrections:      on — 1 supersession recorded (newer passages ranked above the ones they update); no dream yet
```

An example:

```console
$ sage learn docs/obsidian-gateway-spec.md
$ sage learn later/obsidian-console-port.txt     # later: a change notice
$ sage search "Which port is the Obsidian admin console on?" -n 2
 1. obsidian-console-port    [relevance: medium, score 0.8299]
    later/obsidian-console-port.txt
    … CN-41: gateway management access Issued 25 November 2026 by the gateway team. From firmware 3.2 onwards the Obsidian admin console is served on port 7643, so that it no longer clashes with the customer VPN appliances some schools and water …
    ↑ newer: updates [2] and is ranked above it

 2. Obsidian gateway: technical specification › Management    [relevance: medium, score 0.8731]
    docs/obsidian-gateway-spec.md
    The admin console listens on port 7443 and is reachable only from the management VPN. Telemetry goes out over MQTT on port 8883. SSH is disabled in production images; support staff use the console's diagnostics page instead.
    ↳ newer information in [1] obsidian-console-port, learned 2026-11-30, updates this: “From firmware 3.2 onwards the Obsidian admin console is served on port 7643, so that it no longer clashes with the customer VPN appliances…”
```

(With corrections off the older passage comes first: the plain search ranks it higher, 0.8731
against 0.8299. Scores stay the plain ones; only the order changes.)

**What it does.** Each time you `learn` or `remember` something, SAGE checks the new passages
against what earlier commands taught it. This runs offline and without an LLM, using the
embeddings it already stored. Detector v4 records a *supersession* when a newer sentence and an
older one meet all of these conditions:

- **Exactly one value differs.** The two sentences state one different value of the same kind (a
  port, a date, a time, a price, a duration, a weekday, a number, a name, …), and every other value
  they share is the same.
- **They speak of the same thing:**
  - a common word next to the two values (the attribute);
  - a shared subject;
  - the newer sentence's names occur in the older sentence, or in its document's title or
    section heading.
- **They don't differ in a qualifier.**
  - Environment: staging, production, test, …
  - Days: "on Sundays", "weekdays", …
  - Conditions: "if", holidays, peak or off-peak, …
  - Seasons, and audiences (adult, junior, …).
  - Journey legs (outward, return, …).
  - Two different named things of one kind: "the Willow Room" and "the Cedar Room".
- **The newer sentence signals a change.** It carries a correction cue ("now", "changed to", "no
  longer", "moved", "gone up", "instead", "retired", "from 1 March", …), or names the old value as
  replaced. The cue can also be in its document's title or section heading ("Price list (from 1
  March 2027)"). A note's date doesn't count: the detector never sees it.
- **It isn't a plan, an addition, an exception or the past** ("may", "proposed", "as well", "this
  Saturday only", "in 2019", …).
- **The two sentences mean nearly the same:** their cosine is at least 0.75.

A search applies a supersession only when two things hold:

- both passages are among its results;
- the question asks about the statement that changed: its answer type fits the changed value ("how
  long", "which port", "when", …), and it is at least as close to the changed sentence as to the
  passage's other sentences.

Then the newer passage is ranked directly above the older one, and the older one is marked:

- `sage search` and `sage ask` print "↳ newer information in [n] … updates this: “…”" under
  the older passage, quoting the newer sentence, when the newer passage is among the results
  too (and "↑ newer: updates [n]" on the newer one);
- `--json` hits carry `superseded_by` (`chunk_id`, `source`, `title`, `learned_at`, the newer
  hit's `rank` when it is returned, the newer sentence `statement` and the older sentence
  `updates`); every hit has its `chunk_id`, with corrections on or off;
- when an LLM writes the answer, the prompt says which numbered source is newer and that it
  updates the older one ("Source [1] (learned 2026-11-30) is newer than source [2] and updates
  it; where they disagree, use [1].");
- `sage chat` and the MCP tools (`search`, `recall`) carry the same marks, and MCP's guidance
  tells the client to prefer the newer passage.

A question about another fact in the same older passage gets the plain order and no mark.

**What it doesn't do.**

- It never deletes, hides or rewrites a memory, and never inserts a passage into the results.
- It never changes which passages a search returns or how confident the search is. Only the order
  inside the results changes, and only when both passages are returned and the question asks
  about the change.
- It only compares values of the kinds above. A change from something that isn't a value ("in the
  canteen" → "in the back room of the Railway Arms") isn't recognised.
- A correction needs a cue. Two passages that just disagree are never treated as one replacing the
  other.

**With corrections off** (`[memory] corrections = false`):

- `learn`, `remember` and `forget` do no corrections work at all: no concept index, no check,
  nothing written.
- Search is v0.7's plain retrieval: the same passages in the same order, no notes, no
  `superseded_by`.
- `sage dream` still checks everything and reports what it finds as *candidates* ("SAGE noticed …
  places where newer information may update older information"). Search doesn't change.

#### Evidence

This is detector v4 (CORR8) of the Memory Cube research track. Its rules and every parameter were
pre-registered before any code and frozen before the test
([docs/research/memory-cube-design.md](docs/research/memory-cube-design.md) §22). Its results as
tested, before v0.8's two search fixes (below), counting the questions whose newer fact ranked
above the stale one in the top 5:

| split | corrections won (plain search → CORR8) | trap questions where a correction was wrongly applied | questions of other kinds lost |
|---|---|---|---|
| development split (`eval/research2/dev`) | 5 → 8 of 16 | 0 of 16 | 0 |
| research development split | 5 → 9 of 10 | – | 0 |
| sealed test split, run once | **2 → 6 of 16** (4 gained, 0 lost) | **0 of 16** | **0** |

On the sealed test split, still-true facts in corrected passages kept their top spot (11 of 12, as
without corrections). v0.8's detector (CORR5) on the same split won one more correction (7 of 16),
but at a cost: it wrongly applied a correction on 4 trap questions, and pushed 4 still-true facts
from the top spot.

That is a pre-registered decision rule passed on 16 correction questions, not a statistical
proof: 4–0 has a McNemar p of 0.125. Those test splits were written to contain corrections and
traps, and the detector's rules were written after reading the development split's failures.
Ordinary notes may produce false supersessions more easily, as below.

**With v0.8's two search fixes.** The product combines CORR8 with two fixes made after its sealed
test:

- of two near-duplicate passages from different files, search returns the newer edition's;
- a note's date is not embedded or indexed.

That combination was checked on the development splits only, because the sealed split is spent:

| split | corrections won (plain search with the fixes → corrections on) | traps wrongly superseded | still-true facts at the top | questions lost |
|---|---|---|---|---|
| development split | 7 → 10 of 16 | 0 of 16 | 11 of 12 (as without) | 0 |
| research development split | 5 → 9 of 10 | – | – | 0 |
| v0.7 development split | no supersession; every list as without corrections | – | – | 0 |

- **The same corrections are won as without the fixes.** The newer-edition fix wins two more for
  plain search and corrections alike, so 5 → 8 becomes 7 → 10.
- **Two records changed,** both because a note's date is no longer in what the detector reads:
  - the wrong birthday supersession below is gone;
  - one right supersession is no longer found. Its cosine fell below 0.75 without the date. It
    changed no question: plain search already ranks that note first.

The sealed result is CORR8's alone: the combination wasn't, and can't be, tested there.

The notes are
[eval/research2/results/corrections-v4-dev.md](eval/research2/results/corrections-v4-dev.md),
[eval/research2/results/corrections-v4-sealed.md](eval/research2/results/corrections-v4-sealed.md)
and, for the combination with the fixes,
[eval/research2/results/corrections-v4-combined.md](eval/research2/results/corrections-v4-combined.md).

#### Known failure modes

- **Wrong supersessions are still possible.** On the research development split, CORR8 as
  sealed-tested recorded "Mum's birthday is on 23 March." as updating "Aunt Hester's birthday is
  on 9 March.". Three things let it through:
  - both are dates next to "birthday";
  - "Mum" isn't recognised as a name;
  - the note's title then held its date, "Note from <date>", and "from <date>" counts as a
    correction cue.

  The date also lifted the two notes' cosine over the threshold: 0.795 with "Note from <date>" in
  both passages, 0.729 without it. It changed nothing there, because the question asked *whose*
  birthday is in March. Since the note fix, the detector doesn't see a note's date, and that
  record is gone. A cue in the newer note's own sentence doesn't bring it back, because the
  cosine stays under 0.75 (0.71–0.73): "Mum's birthday is now on 23 March", "… has changed to 23 March", "…
  is now 23 March", "… has moved to 23 March" and "Correction: Mum's birthday is on 23 March" were
  each checked, in the research development store and in a store of the two notes alone, and none
  is recorded ("Hester's birthday is now on 23 March", at 0.829, is, as it should be). The first
  two weaknesses are still in the detector, so a pair of that shape whose sentences are closer may
  get through. If one does, a question asking *when* the older fact holds gets the newer passage
  first, with a mark on the older one.
- **A supersession marks a whole passage.** If a question asks about the changed statement, the
  mark shows on the older passage even when that passage also holds other facts that are still
  right.
- **Misses.** Some real changes are not recorded:
  - a newer edition of a document that doesn't say anything changed (no cue). Search itself
    returns the newer edition's passage instead of a near-duplicate older one, but an older
    passage that differs more isn't marked;
  - a sentence that differs from the older one in two values at once;
  - an unqualified correction of a qualified statement ("The API now listens on 9443" doesn't
    update "The staging API listens on 8443": precision comes first);
  - a correction learned in the same `learn` command as what it corrects (one `learn` has no
    internal order). Learn the correction afterwards, or `remember` it;
  - a remembered note without a cue of its own: its date is not a cue;
  - a pair just under the 0.75 cosine. Small changes of wording move it: taking the date out of
    note passages moved one right supersession from 0.772 to below the threshold, and another from
    0.776 to 0.757.

  Possible conflicts without a cue are reported by `sage dream`, never used.

**Settings and files.**

- `[memory] corrections = false` turns corrections off; `true` is the default. Each command reads
  it when it starts: restart a running `sage mcp` or `sage chat` to change it there.
- `[memory] corrections_detector = "v2"` selects v0.8's detector instead. It is kept for the
  evaluation's reference arm and isn't recommended.
- The check's results live next to the store:
  - `cube.index.bin`: the concept index, the supersessions found while learning, the order of the
    writes and the vectors of the corrected sentences;
  - `cube.bin`: the supersessions `sage dream` found.

  Both are derived from `knowledge.bin`: deleting them loses nothing that `sage dream` can't
  rebuild.
- `sage status` says whether corrections are on and how many supersessions are recorded.
- A store learned before v0.8, with corrections off, or with v0.8's detector is checked again by
  the next `learn` or `remember` (when at most 2,000 passages are unchecked), or by `sage dream`
  (any size). Search, ask, chat and MCP never build the index.
- Supersessions and sentence vectors belong to the embedder that found them, and both files
  record it. `sage reindex` to another embedder (corrections on) checks the store again with the
  new one in the same command, and dreams again if there was a dream. Files of another embedder
  (moved with corrections off, or by an earlier build) or that don't name theirs (written before
  this was recorded) are out of date: search uses none of their supersessions, `sage status` says
  so, and the next `learn`, `sage dream` or `sage reindex` to the store's own embedder rebuilds
  them.

### `sage dream`

`sage dream` is SAGE's offline consolidation. It works with corrections on or off, and does the
same work either way:

- it rebuilds the concept index and checks the saved one against it;
- it brings the index up to date if the store was learned before SAGE kept one, or with
  corrections off, by checking every passage not yet checked;
- it compares every pair of passages from different sources that name the same thing (a name, an
  identifier) and mean nearly the same, to find corrections that learning one document at a time
  can miss.

With corrections off it reports them as candidates. With corrections on, search uses them, and
the dream prints (research development split):

```console
$ sage dream
Dream 1: 0.6 s over 178 passages from 63 sources (178 new since the last dream).
Concept index: up to date (387 concepts; every passage checked for corrections).
Corrections: 6 newer passages each update an older one; search ranks each above the passage it updates and marks the older one.
  - feldspar-price-revision (learned 2026-12-01) updates Feldspar: river-level radar: “The Feldspar list price is revised to £1,320 per unit, still including the mounting bracket and a t…” (was “The list price is £1,450 per unit, including the mounting bracket and a two-yea…”)
  - Malachite 2.4: release notes (learned 2026-12-01) updates Malachite dashboard: README: “- Dashboards now refresh every 5 minutes, after the move to the new time-series cluster.” (was “The dashboard refreshes every 15 minutes.”)
  - Note from 2026-12-01 (learned 2026-12-01) updates Household notes: “Council letter: our bin collection day has changed to Thursday.” (was “Bin collection is on Tuesday.”)
  …
```

The digest quotes both sentences of each supersession, so you can check every one. A note is shown
with the day it was remembered, though the detector doesn't read that date.

`--json` prints one JSON object with the same digest and every record: both passages, their
sentences, the value type, the cue and the cosine. `corrections.enabled` says whether search uses
them. `sage dream --list --json` prints every record without dreaming (read-only).

A dream is:

- **offline:** no network, no LLM;
- **deterministic:** the same store gives the same records, byte for byte;
- **idempotent:** dreaming again with nothing new finds the same.

It never changes or deletes what you learned: `knowledge.bin` is not written. It writes
`cube.index.bin` (only when it was missing or behind), `cube.bin` and `cube.dreams.jsonl`.

The research build's dream also links sentences across documents ("bridges"). That is not in the
product, because it didn't pass its evaluation.

### Corrections performance

Detector v4 finds its candidates among the embeddings already stored, and embeds only the
sentences it compares, so the check costs little. Measured on the research build's machine, before
the two search fixes (Intel i7-13700KF, 24 threads, shared with other jobs: 1-minute load 28 to 56
during these runs), release builds with the bundled models:

| | v0.7 | v0.8, corrections on (detector v4) |
|---|---:|---:|
| Research dev: 25 documents, then 38 notes and files one at a time | 20.8–24.9 s | 21.2–22.9 s |
| The same plus 20 Project Gutenberg books (17,277 passages) in one `learn` | 771–1,231 s | 501–506 s, of which 3.5–3.7 s corrections |

v0.8 learns faster than v0.7 because it embeds several batches at once. The corrections check on
the 20 books:

- looked at 16,836 candidate passages through the stored vectors;
- embedded 424 sentences;
- recorded nothing: no book corrects another document.

A search reads the records and reorders at most the returned hits. On the sealed test split,
`search -n 5` took 119 ms (p50) with corrections and 117 ms without. On the development split, at
higher machine load, it took 19 and 37 ms more in two paired runs.

`sage learn --json` reports where the time went (`corrections.timings_ms`).

## Supported files

| Format | Extensions | Notes |
|---|---|---|
| Markdown | `.md`, `.markdown` | Headings become the passage's heading path. |
| Plain text | `.txt`, `.text` | Project Gutenberg books: title and author from the header, licence text removed, chapters as sections. |
| HTML | `.html`, `.htm` | Visible text only; navigation, scripts and styles are dropped. |
| PDF | `.pdf` | Needs a text layer: scanned PDFs are skipped (SAGE has no OCR). |

Files over 50 MB, binary files, hidden folders, `target/` and `node_modules/` are skipped.
Text that isn't UTF-8 is decoded when its encoding can be recognised.

## Where your data lives

Everything is in one directory: `$SAGE_HOME` if set, else `~/.sage`.

| Path | What |
|---|---|
| `knowledge.bin`, `knowledge.log` | The knowledge store: every passage, its source and heading, its vector. `knowledge.bin` is the base; each save appends its changes to `knowledge.log`, folded into the base by a compaction ([docs/STORE_FORMAT.md](docs/STORE_FORMAT.md)). Back up both. |
| `knowledge.access.jsonl` | Which passages answers cited; folded into the store on the next write. |
| `cube.index.bin` | Corrections: the concept index and the supersessions found while learning (with corrections on) or by `sage dream`. Derived from `knowledge.bin`; `sage dream` rebuilds it. Not written by `learn` with corrections off. |
| `cube.bin`, `cube.dreams.jsonl` | Corrections `sage dream` found, and the last 100 dream digests. Derived; safe to delete. |
| `config.toml` | Settings, including `[llm]` and `[memory]` (corrections). |
| `models/` | Models downloaded by source builds (the embedder; nothing else unless you opt in). |
| `watch/` | `sage watch`: the watch definitions (`watches.toml`), per-file state and the watcher's lock ([docs/WATCH_SPEC.md](docs/WATCH_SPEC.md)). |
| `specialists/` | Knowledge packs of the specialists you hired (`sage specialist hire`). |
| `hdc_store.bin` | A v0.6 store, if you had one: read in place, kept as a backup after the upgrade. |

Writes are locked, and either append a checksummed, fsynced frame to `knowledge.log` or
replace a file atomically (a temporary file, then a rename), so a crash or a second `sage`
process can't leave a half-written store: a torn last frame is ignored on the next read. A
store SAGE can't read is reported as an error and never replaced. To start over, delete
`knowledge.bin` and `knowledge.log`; to remove everything, delete the directory.

## Privacy

- **Local by default.** Reading files, embedding, search and extractive answers all run on
  your machine. The exception is a store that uses the Ollama embedder
  (`ollama:nomic-embed-text`, what a v0.6 store built through Ollama keeps): its documents
  and questions go to the Ollama at `OLLAMA_URL` / `[chat] ollama_url`, and when that isn't
  this machine SAGE says so (`Note: your documents and questions are sent to <host> ...`, also
  in `sage status`).
- **Remote LLMs are your choice, and SAGE tells you.** When `[llm]` points at a server that
  isn't on this machine (or at an Ollama cloud model, under any name), `ask` prints
  `Note: passages from your knowledge are sent to <host> to generate answers.` Only the
  question and the passages retrieved for it are sent, not the whole store. Without an
  `[llm]` section SAGE only looks for an Ollama on this machine; it ignores an
  `$OLLAMA_HOST` that points elsewhere unless you set `provider = "ollama"`.
- **Keys stay out of files.** `api_key_env` names an environment variable; SAGE never
  stores a key, and warns if it finds one in `config.toml`.
- **No telemetry.** SAGE sends nothing about you or your files on its own. The network
  requests it can make are: the one-time embedder download (source builds without bundled
  models), the LLM you configure (or a probe for a local Ollama on `localhost`), the Ollama
  embedder for stores that use one (above), GitHub when you run `sage update`. Specialists are built from facts shipped
  inside SAGE; hiring one downloads nothing but the embedder, as `learn` does. With
  `sage mcp`, what `search` and `recall` return goes to the model your MCP client uses.

## Upgrading from v0.6

- **Your knowledge carries over.** A v0.6 `hdc_store.bin` is read in place and never
  modified. The first `learn`, `remember` or `forget` writes `knowledge.bin` and keeps
  `hdc_store.bin` as a backup. `sage reindex` upgrades it straight away and moves it to the
  default embedder, which searches better. With a release build it is also what keeps a v0.6
  `--fastembed` store offline: that store's model (all-MiniLM-L6-v2) isn't built in and would
  otherwise download (about 91 MB) on first use.
- **`SAGE_HOME` is the data directory itself.** v0.6 kept data in `$SAGE_HOME/.sage`. SAGE
  warns if it finds data there and prints the `mv` command; it never moves anything itself.
- **No built-in LLM.** v0.6 downloaded SmolLM2-1.7B (about 1 GB, roughly 50 seconds per
  answer on a CPU) on first use. v0.7 answers without an LLM or with yours. The old model is
  still available in a build with `--features embedded-llm` (`sage model`); `ask`, `chat`,
  specialists and `mcp` never use it.
- **Claims withdrawn.** v0.6 advertised knowledge syncing between machines and "trained
  specialists". Neither held up: the node never synced your documents, and the specialist
  brains didn't answer reliably. v0.7 makes only claims the evaluation backs. Specialists are
  now knowledge packs: a few dozen curated facts per field, shipped inside SAGE, built into a
  knowledge store on your machine by `sage specialist hire` and answered like `ask`, with
  citations and "I don't know" ([docs/specialists.md](docs/specialists.md)). v0.6
  specialist and template files are never read or removed.
- **Reindex when you can.** `sage reindex` moves an upgraded store to the default embedder
  (BGE-small) in one go, offline with the release binary; without it, a v0.6 `--fastembed`
  store keeps all-MiniLM-L6-v2, which downloads once (about 91 MB) and searches worse.
- **Corrections on stores learned before v0.8.** New passages are checked as you learn them.
  Run `sage dream` once to check what you learned earlier (it builds `cube.index.bin` next to the
  store; `knowledge.bin` is never written by a dream). `[memory] corrections = false` in
  `config.toml` turns corrections off.
- **From v0.7 or v0.8.** `knowledge.bin` is read as it is; the first save rewrites it once in
  format 2 (append-only, [docs/STORE_FORMAT.md](docs/STORE_FORMAT.md)), which 0.8 can't open:
  copy `knowledge.bin` first if you may go back.
- `--fastembed` and `--chunk-size` are no longer needed: each store records its embedder, and
  documents are split along their headings.

## Evaluation

SAGE's claims are measured. [`eval/`](eval/README.md) holds a development split (16
fictional documents in Markdown, text, HTML and PDF; 82 questions: lookups, answers that only
a heading identifies, paraphrases, exact IDs, disambiguation between similar documents,
re-learning a changed document, and 15 questions the documents can't answer) and a harness
that drives the real CLI in a sandbox. A second, sealed test split with different documents
lives outside the repository; nothing is tuned on it. The harness reports retrieval hit@1 and
hit@5, abstention accuracy, answer accuracy with citations, re-learning, latency, and a
scaled run with 20 Project Gutenberg books loaded as distractors.

### v0.7 on the sealed test split

Each configuration ran once on the sealed test split (commit `8d8fea5`, release build with the
bundled embedder and reranker, top 5 results), next to v0.6.3 on the same questions. Full
tables, the dev numbers and the exact commands are in
[eval/results/v0.7-final.md](eval/results/v0.7-final.md).

| | v0.6.3 | v0.7 |
|---|---:|---:|
| Search: evidence in the top hit / top 5 (62 answerable questions) | 0.516 / 0.677 | 0.839 / 0.984 |
| Search: evidence in the top 5, counting only hits of at most 600 words | 0.258 | 0.984 |
| Search with 20 books loaded as distractors: top hit / top 5 (67 questions) | 0.433 / 0.522 | 0.836 / 0.925 |
| Re-learning a changed document (4 questions) | 0 of 4 | 4 of 4 |
| Search abstains: near-miss (10) / out-of-domain (5) questions | 0 / 2 | 0 / 4 |
| Search abstains on an answerable question | 3 of 62 | 4 of 62 |
| `sage ask` correct and cited, extractive (no LLM) | - | 0.565 |
| `sage ask` correct and cited, qwen3.5:4b through Ollama | - | 0.919 |
| `sage ask` abstains: near-miss / out-of-domain, extractive | - | 4 of 10 / 5 of 5 |
| `sage ask` abstains: near-miss / out-of-domain, qwen3.5:4b | - | 6 of 10 / 5 of 5 |

Search now finds the passage rather than the whole document, reads PDFs (v0.6.3 failed on
both), and returns the new version of a re-learned document. The weak spots: search
never abstains on near-miss questions (an unstated attribute of a real entity, like a phone
number), so only `ask` catches some of them; without an LLM, `ask` answers 35 of 62 correctly
and abstains on 24 answerable questions; paraphrased questions are the hardest category (top
hit 5 of 10; 6 of 10 answered correctly with the LLM, none extractively); and with the books
loaded, search abstains on only 1 of 5 out-of-domain questions. Extractive answers and
near-miss abstention came out lower on test than on dev (dev: 0.629 correct, 7 of 10
near-misses abstained), and with 62 answerable questions one question is 1.6 points.

Conditions: Intel Core i7-13700KF (24 threads), 46 GB RAM, shared with other heavy jobs (load
average 8 to 27 during the test runs); the GPU was busy, so qwen3.5:4b (Ollama 0.21.0) ran on
the CPU. One `sage search` command takes 0.61 s at the median, process start-up included
(0.71 s with the books loaded; v0.6.3: 0.25 s); `sage ask` takes 0.61 s extractive and 15 s at the median (35 s at p95)
with qwen3.5:4b. Learning the 16 test documents takes about 2 s, re-learning them unchanged
6 ms, and learning the 20 books 525 s (v0.6.3: 156 s).

## Builds

| Build | Command | What's in it |
|---|---|---|
| Default | `cargo build --release` | The product. The embedder downloads on first use; search ranks without the reranker. |
| Release | `scripts/fetch-models.sh && cargo build --release --features bundled-models` | The embedder and the reranker built into the binary (about 174 MB more): learns, searches and reranks offline from the first run (a v0.6 `--fastembed` store needs `sage reindex` first, which also works offline). This is what release archives contain. |
| Embedded LLM | `cargo build --release --features embedded-llm` | Adds the v0.6 SmolLM2 model (candle; about 1 GB download on first use) and `sage model`. `ask`, `chat`, specialists and `mcp` don't use it. |
| Research | `cargo build --release --features research` | Adds the NCA / reservoir / KAN research code and its binaries (implies `embedded-llm`), and `sage dream --grid`, the v0.6 NCA-grid dream. |
| Memory Cube research | `cargo build --release --features cube,bundled-models` | Adds the Memory Cube research parts (bridges, the research dream, the `--cube*` flags) used by `eval/research/`. |
| Observatory | `cargo build --release --features observatory` | Adds `sage observe`: the public, live 3D view of a demo brain reading public-domain books ([docs/observatory.md](docs/observatory.md)). It never serves your own data directory. |

`sage version` lists the features a binary was built with. The v0.9.0 release ships binaries
for Linux x86_64 and arm64 (glibc 2.34 or newer) and macOS (Apple Silicon and Intel); other
platforms build from source.

## Research

SAGE v0.6 was built around a neural cellular automaton (NCA) grid as its memory and language
model. That code is still in the repository, but only in the research build: it stays out of
the product until it beats the plain retriever on the evaluation.

The next research track is the **Memory Cube**: a sparse 3D map of memories laid over the
exact knowledge store, where position means meaning, so related memories sit next to each
other. Its goals are connecting ideas across documents, summarising what SAGE knows about a
topic, and staying accurate as the store grows. It joins the product only if it measurably
beats plain retrieval on new evaluation categories without making the existing ones worse.
The plan is in [docs/v0.7-learning-design.md](docs/v0.7-learning-design.md) and
[docs/research/memory-cube-design.md](docs/research/memory-cube-design.md).

What SAGE 1.0 means (twelve gates, each checked by something you can rerun) and the milestones
to it are in [docs/V1_PLAN.md](docs/V1_PLAN.md).

So far one part has: [corrections](#corrections).

- v0.8 first shipped detector v2 (CORR5) as an experimental opt-in, after it passed the research
  dev split and, once, a sealed test split. It was off by default because of the wrong
  supersessions ordinary use runs into.
- Detector v4 (CORR8, amendment A8) passed the research evaluation v2 dev split and, once, its
  sealed split, with no wrong supersession and no lost question. Corrections are on by default
  with it.

Linking ideas across documents ("bridges") did not pass its evaluation and stays in the research
build (`cargo build --features cube`), as do the map and the research dream.

Research runs pin their arms with `--config`:

- `eval/research/corrections-off.toml` for v0.7's plain arm (A0);
- `eval/research/corrections-on.toml` for v0.8's detector v2 (CORR5);
- `eval/research2/corrections-v4.toml` for the default, CORR8.

The **Observatory** (`sage observe`, [docs/observatory.md](docs/observatory.md)) shows a
public demo brain learning public-domain books live, placed on the cube research's 3D
self-organising map (nearby points tend to be similar passages; SAGE doesn't answer with it).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Tests are hermetic: they never touch your real data
directory, call Ollama or download models (`scripts/check-hermetic.sh` checks this).

## License

MIT

## Community

- Discord: https://discord.gg/U999zZUuUV
- Website: https://whatssage.ai
- GitHub: https://github.com/Caryyon/sage
