# SAGE

<img src="https://raw.githubusercontent.com/Caryyon/sage/main/sage-logo.svg" alt="SAGE Logo" width="160" height="160">

**A private learning memory.** Point SAGE at your files. Ask it questions. It answers from
those files and cites them, and when they don't contain the answer it says so instead of
guessing. It runs on your machine and needs no LLM, no account and no API key.

> **Status:** v0.8 is in development (`0.8.0-dev`): v0.7 plus
> [corrections](#corrections-experimental-opt-in), experimental and off by default.
> The latest published release is v0.6, which worked differently; see
> [Upgrading from v0.6](#upgrading-from-v06).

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
- **It can notice corrections (experimental, opt-in).** With `[memory] corrections = true`,
  when something you teach it later says a value changed ("the console is now on port 7643"),
  search ranks the newer passage directly above the older one and marks the older one as
  updated. Nothing is deleted or hidden. It is off by default because it still makes mistakes
  that are easy to run into. See [Corrections](#corrections-experimental-opt-in).
- **It works with whatever AI you have, or none.** No LLM at all; your own LLM (Ollama, LM
  Studio, llama.cpp, vLLM, a hosted API); or as the memory of another AI tool through
  `sage mcp`.

What it is not: a general chatbot. SAGE doesn't write essays or code or answer from world
knowledge. That is the job of the LLM you connect, if you connect one.

## Quick start

v0.7 has no release build yet, so build it from source (Rust stable):

```bash
git clone https://github.com/Caryyon/sage.git
cd sage
cargo build --release
cp target/release/sage-cli ~/.local/bin/sage     # or anywhere on your PATH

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

## Commands

| Command | What it does |
|---|---|
| `sage learn <paths…> [-r]` | Learn files and folders (`-r`: subfolders too). Reports each file: added, replaced, unchanged, skipped (unsupported, too large, or no text in it, like an empty file or a scanned PDF) or failed. `--important` marks what it learns. |
| `sage ask "<question>"` | Answer from what SAGE learned, with citations, or say it doesn't know. `--no-llm` (quote the best sentence), `-k N` (passages to use), `--json`. |
| `sage search "<query>"` | Ranked passages with source, heading and a snippet around your terms. `-n N`, `--json`, `--lexical-only`. |
| `sage remember "<text>"` | Keep a note as a source of its own (`note:…`), shown as "Note from <date>". The date is not embedded or indexed, so what search finds doesn't depend on the day you remembered something. |
| `sage sources` | List everything SAGE has learned. |
| `sage forget <source>` | Forget a file, a folder, a title or a note. |
| `sage reindex [--embedder ID]` | Re-embed everything with another embedder, for example to move a v0.6 store to the default one. With the store's own embedder, it re-embeds only the notes remembered before 0.8, which still carry their date in their embedding (`sage status` says when there are any). |
| `sage status` | Data directory, knowledge store, embedder, reranker, answer engine and corrections. Never downloads anything. `--json`. |
| `sage dream` | Offline consolidation: checks everything learned for corrections and reports what it found (as candidates while corrections are off, the default). Never changes what was learned. `--json`. See [`sage dream`](#sage-dream). |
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

## Corrections (experimental, opt-in)

Information changes: a meeting moves, a port is reassigned, a price is revised. With corrections
on, when you teach SAGE something that corrects what it learned earlier, it keeps both and tells
you which is newer. **Corrections are experimental and off by default in v0.8.** They helped on
the evaluation (below), but a wrong correction is easy to run into in ordinary use (see
[known failure modes](#known-failure-modes)), and they about double the time of a bulk import.
To try them, add this to `config.toml` in the data directory (`sage config --path` prints
where):

```toml
[memory]
corrections = true    # experimental; the default is false
```

`sage status` shows which it is:

```console
  Corrections:      off (experimental) — enable with [memory] corrections = true in /home/you/.sage/config.toml
```

With corrections on:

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

(Without corrections the older passage comes first: the plain search ranks it higher, 0.8731
against 0.8299. Scores stay the plain ones; only the order changes.)

**What it does.** With corrections on, each time you `learn` or `remember` something, SAGE
checks the new passages against everything it learned earlier, offline and without an LLM. It
records a *supersession* when a newer sentence and an older one state different values of the
same kind (a port, a date, a time, a price, a duration, a weekday, a number, a name, …) about
the same thing (they share a subject term and mean nearly the same, cosine ≥ 0.75), and the
newer sentence carries a correction cue ("now", "changed to", "no longer", "moved to",
"revised", "rescheduled", "instead of", …). Then, whenever both passages are among a search's
results, the newer one is ranked directly above the older one, and the older one is marked:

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

**What it doesn't do.** It never deletes, hides or rewrites a memory, never inserts a passage
into the results, and never changes which passages a search returns or how confident it is:
only the order inside the results changes, and only when both passages are returned. It only
compares values of the kinds above: a change from something that isn't a value ("in the
canteen" → "in the back room of the Railway Arms") isn't recognised. A correction needs a cue:
two passages that just disagree (a guest and a workshop wifi password) are never treated as one
replacing the other.

**With corrections off (the default)** `learn`, `remember` and `forget` do no corrections work
at all (no concept index, no check, nothing written: learning takes v0.7's time), and search is
v0.7's plain retrieval: the same passages in the same order, no notes, no `superseded_by`.
`sage dream` still checks everything and reports what it finds as *candidates*, so you can see
what corrections would do on your own files before turning them on; search doesn't change:

```console
$ sage dream
Dream 1: 0.4 s over 7 passages from 5 sources (7 new since the last dream).
Concept index: rebuilt (missing; 5 concepts); checked 7 passages for corrections now.
SAGE noticed 3 places where newer information may update older information:
  - Note from 2026-11-30 (learned 2026-11-30) may update Skerra Island ferry: operations guide: “Harbourline notice: because of the new tide tables, the Skerra Island ferry now leaves Harbourline…” (earlier: “The Skerra Island ferry leaves Harbourline quay at 07:45 on weekdays.”)
  - Skerra ferry: vehicle booking change (learned 2026-11-30) may update Skerra Island ferry: operations guide: “Vehicle bookings must now be made at least 48 hours in advance by phone.” (earlier: “Vehicle bookings must be made at least 24 hours in advance by phone.”)
  - Skerra ferry: vehicle booking change (learned 2026-11-30) may update Skerra Island ferry: operations guide: “Vehicle bookings must now be made at least 48 hours in advance by phone.” (earlier: “The crossing takes 40 minutes in calm weather, and the return sailing leaves th…”)
Corrections are off (experimental): these candidates don't affect search until you set [memory] corrections = true in /home/you/.sage/config.toml.
```

(The third candidate is wrong; see the ferry example below.)

**Evidence.** This is the "corrections win" mechanism of the Memory Cube research track (CORR5,
detector v2), frozen and moved into the product unchanged. On the research development split,
the newer fact ranked above the stale one in the top 5 for 9 of 10 correction questions (5 of 10
without it). It was then run once, with its parameters frozen beforehand, on a sealed test
split nothing had been tuned on: 9 of 10 instead of 6 of 10 (3 gained, 0 lost), and not one
question of any other kind lost on either sealed split (the research test split and v0.7's)
([eval/research/results/cube-A5-sealed.md](eval/research/results/cube-A5-sealed.md)). That is
a pre-registered decision rule passed on ten correction questions, not a statistical proof: 3–0
has a McNemar p of 0.25. And those test splits were written to contain corrections; ordinary
notes produce false ones more easily, as below.

#### Known failure modes

These are why corrections are opt-in:

- **Wrong supersessions, easy to trigger.** The check accepts two values of the same kind about
  different things when the sentences share a subject term, mean nearly the same (cosine ≥ 0.75)
  and the newer one has a cue. Seven passages about a ferry (an operations guide with a timetable, tickets and vehicles; a lighthouse page;
  and three later notices: a fare revision, a vehicle-booking change and a new departure time):
  the booking change ("Vehicle bookings must now be made at least 48 hours in advance") is
  recorded as updating the crossing time ("The crossing takes 40 minutes in calm weather"), at
  cosine 0.754: two durations, a shared subject term, the cue "now". Asked "How long does the
  crossing take?", plain search ranks the timetable passage, the right answer, first; with
  corrections it is ranked third, under a note that names the booking change as newer
  information that updates it:

  ```console
  $ sage search "How long does the crossing take?" -n 5      # corrections on
   1. Skerra ferry: vehicle booking change    [relevance: none, score 0.1082]
      later/vehicle-booking-change.md
      Vehicle bookings must now be made at least 48 hours in advance by phone.
      ↑ newer: updates [3], [4] and is ranked above them

   2. Note from 2026-11-30    [relevance: low, score 0.1699]
      note:cfa1ee6b0bd0
      Harbourline notice: because of the new tide tables, the Skerra Island ferry now leaves Harbourline quay at 08:15 on weekdays.

   3. Skerra Island ferry: operations guide › Timetable    [relevance: low, score 0.2561]
      docs/skerra-ferry.md
      The Skerra Island ferry leaves Harbourline quay at 07:45 on weekdays. The crossing takes 40 minutes in calm weather, and the return sailing leaves the island at 17:10.
      ↳ newer information in [1] Skerra ferry: vehicle booking change, learned 2026-11-30, updates this: “Vehicle bookings must now be made at least 48 hours in advance by phone.”
   …
  ```

  On the sealed split, 4 of 11 supersessions were wrong (cosine 0.756–0.789, just over the
  0.75 threshold): they marked still-true passages of the same old document, in
  15 of 91 questions' results, without changing an outcome there. Learning 20 novels as
  distractors added one more (the "now" of "Up to now I never quite knew…" in *Dracula* taken as
  a cue against a line of *The Picture of Dorian Gray*).
- **A supersession marks a whole passage** although only one statement in it changed. In the
  ferry example the departure-time notice is a right supersession of the timetable passage (07:45
  became 08:15), and it too moves above the crossing time, which didn't change. A question about
  a fact that did *not* change, in a passage that also holds one that did, can lose its top spot
  (one direct question on the sealed split, d03 on dev).
- **Misses.** Some real changes are not recorded, so search doesn't change for them. In the
  ferry example, the fare revision ("a return ticket now costs £16 for adults and £7 for
  children under 12" against "£14 for adults and £7 for children under 12") is not: the check
  wants the changed kind of value to have nothing in common between the two sentences, and both
  name £7 (with £8 for children it is recorded). Nor is a note added to it that the lighthouse
  tours "run on Sundays instead of Saturdays" (against "Guided tours … run on Saturdays from
  April to October"), in any of five wordings tried, including the old sentence with only the
  day changed and "now" added.
- **Learning costs more.** SAGE checks each new passage against the older ones: on research dev
  that is about 1.3× v0.7's learning time, and a bulk import of 20 long books takes 2× (see
  [performance](#corrections-performance)).
- A newer passage only counts as newer if it was learned in a later second (learning times have
  a resolution of one second), so a correction learned within the same second as what it
  corrects isn't found. Possible conflicts without a cue are recorded but never used.

A stricter detector, aimed at the wrong supersessions above, is research in progress.

**Settings and files.** `[memory] corrections = true` turns corrections on, `false` (the
default) off. Each command reads it when it starts (restart a running `sage mcp` or `sage chat`
to change it there). The check's results live next to the store: `cube.index.bin` (the concept
index and the supersessions found while learning) and `cube.bin` (those `sage dream` found).
Both are derived from `knowledge.bin`: deleting them loses nothing that `sage dream` can't
rebuild. With corrections off they are neither written by `learn`, `remember` or `forget` nor
read by search; only `sage dream` writes them and `sage status` reads them. `sage status` says
whether corrections are on and, when they are, how many supersessions are recorded. A store
learned before v0.8, or with corrections off, is brought up to date by the next `learn` or
`remember` with corrections on (when at most 2,000 passages are unchecked) or by `sage dream`
(any size). Search, ask, chat and MCP never build the index.

### `sage dream`

`sage dream` is SAGE's offline consolidation; it works with corrections on or off and does the
same work either way. It rebuilds the concept index and checks the saved one against it, brings
it up to date if the store was learned before SAGE kept one or with corrections off (checking
every passage not yet checked), then compares every pair of passages from different sources that
name the same thing (a name, an identifier) and mean nearly the same, to find corrections that
learning one document at a time can miss. With corrections off it reports them as candidates
(above); with corrections on, search uses them, and it prints:

```console
$ sage dream
Dream 1: 0.5 s over 178 passages from 63 sources (178 new since the last dream).
Concept index: up to date (387 concepts; every passage checked for corrections).
Corrections: 8 newer passages each update an older one; search ranks each above the passage it updates and marks the older one.
  - feldspar-price-revision (learned 2026-11-30) updates Feldspar: river-level radar: “The Feldspar list price is revised to £1,320 per unit, still including the mounting bracket and a t…” (was “The list price is £1,450 per unit, including the mounting bracket and a two-yea…”)
  - Note from 2026-11-30 (learned 2026-11-30) updates Household notes: “Council letter: our bin collection day has changed to Thursday.” (was “Bin collection is on Tuesday.”)
  - obsidian-console-port (learned 2026-11-30) updates Obsidian gateway: technical specification: “CHANGE NOTICE CN-41: gateway management access Issued 25 November 2026 by the gateway team.” (was “- 4.x: certificate renewal rewrite, LTE fallback improvements, lower idle draw.”)
  …
9 possible conflicts without a correction cue ("now", "changed to", …) are not used: two values that may both be true.
```

(The third line is one of the wrong supersessions described above: a change notice about the
console port, matched to an unrelated line of the old specification. The digest quotes both
sentences so you can see that.)

`--json` prints one JSON object with the same digest and every record (both passages, their
sentences, the value type, the cue, the cosine); `corrections.enabled` says whether search uses
them. A dream is offline (no network, no LLM), deterministic (the same store gives the same
records, byte for byte) and idempotent (dreaming again with nothing new finds the same). It
never changes or deletes what you learned (`knowledge.bin` is not written); it writes
`cube.index.bin` (only when it was missing or behind), `cube.bin` and `cube.dreams.jsonl`. The
research build's dream also links sentences across documents ("bridges"); that is not in the
product, because it didn't pass its evaluation.

### Corrections performance

With corrections off (the default) learning and search do no corrections work. Learning
research dev (the first row below) took 15.4–16.0 s with v0.8 and corrections off, against
15.7–16.5 s with v0.7, in four interleaved runs each on the same machine (1-minute load 9 to
17); one run with corrections on took 19.4 s.

With corrections on, search costs little: it reads the records and reorders at most the
returned hits (a `sage search` on the 17,456-passage store below took 0.72–0.76 s with
corrections, 0.69–0.71 s without, process start included; on research dev the research build
measured p50 within ±10 ms). Learning does more work, because each new passage is compared with
older ones: SAGE retrieves the passages most like it (one more embedding of its text, as a query)
and embeds the sentences it compares (V2(d)). Measured on the research build's machine (Intel
i7-13700KF, 24 threads, shared with other jobs: 1-minute load 8 to 37 during these runs),
release builds with the bundled models:

| | v0.7 | v0.8, corrections on |
|---|---:|---:|
| Research dev: 25 documents, then 38 notes and files one at a time | 15.6–18.0 s | 19.5–21.4 s (about 1.3×) |
| The same plus 20 Project Gutenberg books (17,277 passages) in one `learn` | 546 s | 1,080 s (2.0×) |
| One small note learned into that 17,456-passage store | 0.63–0.69 s | 1.06–1.16 s |
| One small document into an 85,000-passage synthetic store (library test) | 0.9–1.7 s (save) | + 1.4–1.9 s |

For comparison, the research build's corrections took 65 s on research dev (4×), and on the 20
books it had not finished checking them after 17 minutes. The product finds the same records
(checked on both dev splits, field for field) with less work: the research check also ran the cross-encoder over 10 candidates per
new passage, although with 10 results the reranker only reorders them; the product skips it,
checks several passages at once, and reuses per-sentence work. Embedding runs now also go
several at a time when learning (bit-identical vectors), which makes plain learning faster too.

Bulk learning of long books is where the cost shows: learning the 20 books took 419 s, and
checking them 610 s, of which 382 s went to retrieving each new passage's most similar ones
(16,802 retrievals: the query embedding is about 90% of each) and most of the rest to embedding
49,280 sentences. That work is what the frozen mechanism does; cutting it further would change
which supersessions are found, which the sealed test didn't measure. A learn into a large
store also rebuilds the concept index (0.3 s at 17,000 passages, about 1.1 s at 85,000). A
`sage dream` of the 17,455-passage store took 24 s.
`sage learn --json` reports where the time went (`corrections.timings_ms`). With corrections on,
to defer the cost of a large import, learn it with `[memory] corrections = false` for that
command: its passages stay unchecked (`sage status` counts them once corrections are back on)
until `sage dream` checks them, which does the same work later (comparing them with the store
as it is then).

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
| `knowledge.bin` | The knowledge store: every passage, its source and heading, its vector. |
| `knowledge.access.jsonl` | Which passages answers cited; folded into the store on the next write. |
| `cube.index.bin` | Corrections: the concept index and the supersessions found while learning (with corrections on) or by `sage dream`. Derived from `knowledge.bin`; `sage dream` rebuilds it. Not written by `learn` with corrections off. |
| `cube.bin`, `cube.dreams.jsonl` | Corrections `sage dream` found, and the last 100 dream digests. Derived; safe to delete. |
| `config.toml` | Settings, including `[llm]` and `[memory]` (corrections). |
| `models/` | Models downloaded by source builds (the embedder; nothing else unless you opt in). |
| `specialists/` | Knowledge packs of the specialists you hired (`sage specialist hire`). |
| `hdc_store.bin` | A v0.6 store, if you had one: read in place, kept as a backup after the upgrade. |

Writes are atomic (a temporary file, then a rename) and locked, so a crash or a second
`sage` process can't leave a half-written store. A store SAGE can't read is reported as an
error and never replaced. To start over, delete `knowledge.bin`; to remove everything,
delete the directory.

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
  embedder for stores that use one (above), GitHub when you run `sage update`, and
  `sage node`, below. Specialists are built from facts shipped
  inside SAGE; hiring one downloads nothing but the embedder, as `learn` does. With
  `sage mcp`, what `search` and `recall` return goes to the model your MCP client uses.
- **`sage node` (v0.6, experimental)** joins a peer-to-peer network on your LAN (mDNS) or
  through peers you configure, and listens on all interfaces: gossip on port 4001, and a
  chat port (19175) that anyone who can reach it can talk to. Nodes exchange at most changes
  to the v0.6 NCA grid, never your knowledge store or your files. The node's stats beacon
  (node name and id, version, uptime, peer counts) is posted to whatssage.ai only if you
  start it with `--beacon`.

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
  still available in a build with `--features embedded-llm` (`sage model`), where only the
  v0.6 `sage node` chat uses it: `ask`, `chat`, specialists and `mcp` never do.
- **Claims withdrawn.** v0.6 advertised knowledge syncing between machines and "trained
  specialists". Neither held up: the node never synced your documents, and the specialist
  brains didn't answer reliably. v0.7 makes only claims the evaluation backs. Specialists are
  now knowledge packs: a few dozen curated facts per field, shipped inside SAGE, built into a
  knowledge store on your machine by `sage specialist hire` and answered like `ask`, with
  citations and "I don't know" ([docs/specialists.md](docs/specialists.md)). v0.6
  specialist and template files are never read or removed.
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
| Embedded LLM | `cargo build --release --features embedded-llm` | Adds the v0.6 SmolLM2 model (candle; about 1 GB download on first use) and `sage model`. Only the v0.6 `sage node` chat uses it. |
| Research | `cargo build --release --features research` | Adds the NCA / reservoir / KAN research code and its binaries (implies `embedded-llm`), and `sage dream --grid`, the v0.6 NCA-grid dream. |
| Memory Cube research | `cargo build --release --features cube,bundled-models` | Adds the Memory Cube research parts (bridges, the research dream, the `--cube*` flags) used by `eval/research/`. |

`sage version` lists the features a binary was built with. Release archives are built for
Linux x86_64 and macOS (Intel and Apple Silicon); other platforms build from source.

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

So far one part has: [corrections](#corrections-experimental-opt-in) passed the research dev
split and, once, a sealed test split, and are in the product since v0.8, frozen, as an
experimental opt-in (`[memory] corrections = true`) because of the wrong supersessions ordinary
use runs into; a stricter detector is research in progress. Linking ideas across documents
("bridges") did not pass its evaluation and stays in the research build
(`cargo build --features cube`), as do the map and the research dream. Research runs of a v0.8
binary use `--config eval/research/corrections-on.toml` for the product's corrections arm and
`--config eval/research/corrections-off.toml` to pin v0.7's plain arm (now also the default).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Tests are hermetic: they never touch your real data
directory, call Ollama or download models (`scripts/check-hermetic.sh` checks this).

## License

MIT

## Community

- Discord: https://discord.gg/U999zZUuUV
- Website: https://whatssage.ai
- GitHub: https://github.com/Caryyon/sage
