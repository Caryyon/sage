# Troubleshooting (v0.7)

`sage status` is the first thing to run: it shows the data directory, the knowledge store,
the embedder, the reranker and what writes answers, and it never downloads anything. Add
`--json` for the details.

## Building

- **`cargo build` fails on `File::try_lock` or a dependency's `rust-version`.** v0.7 needs
  Rust 1.89 or newer: `rustup update`.
- **`--features bundled-models` fails with "couldn't read .../models/...".** Fetch the model
  files first: `scripts/fetch-models.sh` (see [models/README.md](../models/README.md)).

## Learning

- **`error: embedder 'fastembed:bge-small-en-v1.5' unavailable: downloading ... failed`.**
  A source build downloads the embedding model (about 134 MB) on the first `learn`, and that
  download failed. Check the network connection (or set `HF_ENDPOINT` to a HuggingFace
  mirror) and try again. Without a network: build with `--features bundled-models`, use
  `--lexical-only` on `search` and `ask` (needs no model), or learn with
  `--embedder hash:v1` (no model, weaker search).
- **A file is reported as `skipped ... no text`.** It has no text SAGE can read: an empty
  file, a page that is only scripts, or a scanned PDF without a text layer (SAGE has no OCR).
  The rest of the run continues.
- **`another sage process is writing to the knowledge store`.** Another `sage` (a `learn` in
  another terminal, `sage chat`, `sage mcp`) holds the write lock. Nothing was changed; try
  again when it finishes.
- **`knowledge store ... is damaged`.** SAGE never replaces a store it can't read. Restore a
  backup of `knowledge.bin`, or move it aside and learn your documents again.

## Answers

- **"I haven't learned anything about that yet." for something you taught it.** Check
  `sage sources` (was the file learned?) and `sage search "<your words>"` (what comes back,
  and with which relevance). In a default source build search ranks without the reranker
  (`sage status` says so), which finds fewer paraphrased questions; a `bundled-models` build
  has it.
- **`LLM failed ...` from `ask` or chat.** The LLM in `[llm]` isn't reachable or failed. SAGE
  doesn't switch to something else on its own: fix `[llm]` in `config.toml` (`sage config
  --path` prints where), answer without it with `--no-llm` (`/nollm` in chat), or set
  `provider = "none"`.
- **`Note: passages from your knowledge are sent to <host>`.** `[llm]` points at a server
  that isn't this machine. Only the question and the retrieved passages are sent. Use a
  local server, or `provider = "none"`, to keep everything on your machine.
- **A v0.6 store with `ollama:nomic-embed-text` fails to search.** That embedder needs a
  running Ollama with the model installed (`ollama pull nomic-embed-text`). `sage reindex`
  moves the store to the default embedder, which needs no Ollama and searches better.

## Data directory

- **`warning: SAGE data found in $SAGE_HOME/.sage ... which this version does not read`.**
  v0.6 kept its data in `$SAGE_HOME/.sage`; v0.7 uses `$SAGE_HOME` itself. The warning
  prints the `mv` command that moves it; SAGE never moves anything itself.
- **Trying SAGE without touching your data:** `SAGE_HOME=/tmp/sage-try sage ...` uses that
  directory for everything.

## `sage mcp`

See the troubleshooting section of [mcp.md](mcp.md): the client can't connect, search finds
nothing (a different `SAGE_HOME`), or the first call is slow (the model download).

## v0.6 commands

`sage node`, `export`, `import`, `insights`, `feedback`, `prune` and `api` work on the v0.6
NCA grid (`brain.bin`), not the knowledge store, and are experimental. The v0.6 grid dream
(`sage dream --grid`), the NCA generators and `sage train` need a `--features research` build;
plain `sage dream` is v0.8's consolidation of the knowledge store (see the README).
