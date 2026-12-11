# Getting started with SAGE v0.9

SAGE is a private learning memory: it learns your files, answers questions from them with
citations, and says "I haven't learned anything about that yet." when they don't contain the
answer. Everything runs on your machine; no LLM, account or API key is needed.

This guide is for v0.9 (0.9.0): v0.7's learning memory plus corrections, on by default (the
README's [Corrections](../README.md#corrections)), crash-safe append-only saves, abstention on
near-miss questions and `sage watch` ([What's new in v0.9](../README.md#whats-new-in-v09)).
Coming from v0.6? See the README's [Upgrading from v0.6](../README.md#upgrading-from-v06).

## 1. Install it

On Linux x86_64, install the release binary (embedder and reranker built in, offline from the
first run). The script downloads it from the GitHub release, checks its SHA-256 and installs
`sage` to `~/.local/bin` without sudo (`--prefix DIR` installs to `DIR/bin`):

```bash
curl -fsSL https://raw.githubusercontent.com/Caryyon/sage/v0.9.0/install.sh | sh
sage version
```

Elsewhere (macOS, Windows, other CPUs), build it from source with current stable Rust
(`rustup update`; Rust 1.89 or newer):

```bash
git clone https://github.com/Caryyon/sage.git
cd sage
cargo build --release
cp target/release/sage-cli ~/.local/bin/sage     # or anywhere on your PATH
sage version
```

That build downloads the embedding model (BGE-small-en-v1.5, about 134 MB) the first time you
`learn`, and ranks search results without the reranker. To build what release archives
contain, both models compiled in and fully offline from the first run (the binary is about
174 MB larger):

```bash
scripts/fetch-models.sh                          # pinned files, SHA-256 checked
cargo build --release --features bundled-models
```

## 2. Teach it your files

```bash
sage learn ~/notes -r            # a folder and its subfolders; also single files
```

```text
  added      /home/you/notes/heron-deploy-guide.md (Heron Deployment Guide): 5 chunks
  added      /home/you/notes/oven-care-guide.pdf (Harbour Light Bakery Oven Care Guide): 7 chunks
Learned with fastembed:bge-small-en-v1.5: 2 added. Knowledge: 2 sources, 12 chunks.
```

Markdown, plain text, HTML and PDF (with a text layer) are read. Learning an unchanged file
again does nothing; a changed file replaces its old version. `sage sources` lists what SAGE
knows, `sage forget <source>` removes a file, folder, title or note, and
`sage remember "<text>"` keeps a note of its own.

## 3. Ask

```bash
sage ask "Which port does Heron staging listen on?"
```

```text
Staging listens on port 7311 and deploys automatically from the main branch. [1]

Sources:
  [1] Heron Deployment Guide › Environments › Staging — /home/you/notes/heron-deploy-guide.md
```

- `sage search "staging port"` shows the ranked passages behind an answer.
- `--json` on `ask` and `search` gives machine-readable output; `-k N` (ask) and `-n N`
  (search) set how many passages are used.
- `--no-llm` makes `ask` quote the best sentence even when an LLM is configured.
- `--lexical-only` uses keyword search alone, with no embedding model at all.

`sage status` shows the data directory, what is learned, the embedder, whether search
reranks, and what writes the answers. It never downloads anything:

```text
SAGE v0.9.0
  Data directory:   /home/you/.sage
  Knowledge:        /home/you/.sage/knowledge.bin (22.59 KB)
                    2 sources, 12 chunks; updated 2026-11-29 18:09
  Embedder:         fastembed:bge-small-en-v1.5 (384-dim) — available offline
  Reranker:         fastembed:jina-reranker-v1-turbo-en — built in; reranks the best 10 hybrid search candidates
  Answers:          extractive, no LLM (no local Ollama chat model found; set [llm] in config.toml to use one)
  Corrections:      on — 0 supersessions recorded (newer passages ranked above the ones they update); no dream yet
  Usage records:    1 answer waiting to be folded into the store on the next write
```

(That is a release-style build. In a default build the reranker line says it is not bundled
and search ranks by fused dense + keyword scores only.)

## 4. Optional: let an LLM write the answers

Without an LLM, answers are the best sentence from your files, cited. To have your own LLM
write them (still only from the retrieved passages, still cited), add `[llm]` to
`config.toml` in the data directory (`sage config --path` prints where):

```toml
[llm]
provider = "ollama"            # or "openai-compatible" (LM Studio, llama.cpp, vLLM, a hosted API)
model = "qwen2.5:7b"           # optional for Ollama
```

[`config.example.toml`](../config.example.toml) has every option. If the LLM fails, `ask`
stops with the error and says how to answer without it; it never quietly switches.

## 5. More ways to use it

- **Chat**: `sage chat` (or just `sage`). Every question is answered like `ask`, with the
  sources underneath; `/learn`, `/remember`, `/forget`, `/sources` and `/nollm` work inside
  it. See [chat.md](chat.md).
- **As the memory of another AI**: `claude mcp add sage -- sage mcp` registers SAGE with
  Claude Code; Claude Desktop, Cursor and other MCP clients work too. See [mcp.md](mcp.md).
- **Specialists**: ready-made knowledge packs of curated facts about one field.
  `sage specialist list`, `sage specialist hire accounting`, then
  `sage specialist ask accounting "What is a trial balance?"`. See
  [specialists.md](specialists.md).

## Where your data lives

Everything is in one directory: `$SAGE_HOME` if set, else `~/.sage`. The knowledge store is
`knowledge.bin` with its log `knowledge.log`; settings are in `config.toml`; source builds keep downloaded models in
`models/`. To try SAGE without touching your real data, point `SAGE_HOME` at another
directory:

```bash
SAGE_HOME=/tmp/sage-try sage learn ~/notes -r
```

Problems? See [troubleshooting.md](troubleshooting.md).
