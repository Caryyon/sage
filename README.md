# SAGE

<img src="https://raw.githubusercontent.com/Caryyon/sage/main/sage-logo.svg" alt="SAGE Logo" width="160" height="160">

**A private learning memory.** Point SAGE at your files. Ask it questions. It answers from
those files and cites them, and when they don't contain the answer it says so instead of
guessing. It runs on your machine and needs no LLM, no account and no API key.

> **Status:** v0.7 is in development (`0.7.0-dev`). The latest published release is v0.6,
> which worked differently; see [Upgrading from v0.6](#upgrading-from-v06).

## What SAGE is

- **It learns your files.** Markdown, plain text, HTML and PDF. Documents are split along
  their headings, embedded on your machine and kept in one file. Learning an unchanged file
  again does nothing; a changed file replaces its old version.
- **It answers with citations.** Search combines meaning (embeddings) with exact keywords, so
  names, IDs, ports and version numbers match; a reranker then reorders the best candidates
  (when its model is in the build, see below). An answer is either the sentence from your
  files that best answers the question, or (if you connect an LLM) an answer written from the
  retrieved passages only. Either way you see numbered sources.
- **It says when it doesn't know.** If nothing it has learned is relevant, you get
  "I haven't learned anything about that yet.", and no LLM is asked to make something up.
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
| `sage remember "<text>"` | Keep a note as a source of its own (`note:…`). |
| `sage sources` | List everything SAGE has learned. |
| `sage forget <source>` | Forget a file, a folder, a title or a note. |
| `sage reindex [--embedder ID]` | Re-embed everything with another embedder, for example to move a v0.6 store to the default one. |
| `sage status` | Data directory, knowledge store, embedder, reranker and answer engine. Never downloads anything. `--json`. |
| `sage chat` | Chat in the terminal (also plain `sage`): every question is answered like `ask`, with citations or "I don't know". See [docs/chat.md](docs/chat.md). |
| `sage mcp` | Serve SAGE's memory to AI tools (Claude Code, Claude Desktop, Cursor, ...) over stdio. See [docs/mcp.md](docs/mcp.md). |
| `sage specialist list\|hire\|ask\|info\|fire` | Ready-made knowledge packs of curated facts about one field (accounting, software-engineer, ...), built on your machine and answered like `ask`. See [docs/specialists.md](docs/specialists.md). |
| `sage config [--path]` | Show the config file (or where it is). |
| `sage version` | Version and the build features of this binary. |

Commands kept from v0.6 (`node`, `export`, `import`, `dream`, `insights`, `feedback`,
`prune`, `api`) work on the v0.6 NCA grid (`brain.bin`), not on the knowledge store above.
They are experimental. `sage update` replaces the running `sage` binary with the latest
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
| `config.toml` | Settings, including `[llm]`. |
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
| Research | `cargo build --release --features research` | Adds the NCA / reservoir / KAN research code and its binaries (implies `embedded-llm`). |
| Observatory | `cargo build --release --features observatory` | Adds `sage observe`: the public, live 3D view of a demo brain reading public-domain books ([docs/observatory.md](docs/observatory.md)). It never serves your own data directory. |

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
The plan is in [docs/v0.7-learning-design.md](docs/v0.7-learning-design.md).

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
