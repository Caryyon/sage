# `sage chat`

A conversation with what SAGE has learned. Each question is answered from your documents,
with the sources listed underneath, or with an honest "I haven't learned anything about that
yet." Chat uses the same retrieval, abstention and answer rules as `sage ask`
(it goes through the same app layer, `sage::app::Sage`), plus the last few turns of the
conversation as context for the LLM.

```bash
sage learn ~/notes -r      # teach SAGE something first
sage chat                  # or just `sage`
```

## What happens on each question

1. **Retrieve**: hybrid search over the knowledge store (dense + keyword, calibrated), the
   same retriever `sage ask` and `sage search` use. `-k N` sets how many passages are
   retrieved (default 5).
2. **Answer**:
   - nothing relevant was learned: `I haven't learned anything about that yet.` No LLM is
     asked.
   - with an LLM (see below): the LLM gets the numbered passages, the question, and the last
     three questions and answers; it must answer only from the passages and cite them as
     `[n]`, or say it doesn't know. The reply streams in as it is written.
   - without an LLM: the best-matching sentence from the passages, cited (extractive).
3. **Sources**: every cited passage as `[n] Title › Heading — path`.

```
What port does Heron production listen on?
Production listens on port 7411. [1]
Sources:
  [1] Heron Deployment Guide › Environments › Production — /home/me/notes/heron-deploy-guide.md
```

Chat never writes the conversation into the knowledge store: no brain file, no grid, no
"learning from chat". Only `/learn`, `/remember` and `/forget` change what SAGE knows. Which
passages answers cited is appended to `knowledge.access.jsonl`, exactly as `sage ask` does
(it is folded into the store's metadata on the next write; v0.7 doesn't rank by it).

## Commands

| command | what it does |
|---|---|
| `/sources` | list what SAGE has learned |
| `/learn <path> [-r]` | learn a file or folder (`-r`: with subfolders), like `sage learn` |
| `/remember <text>` | remember a note, like `sage remember` |
| `/forget <source>` | forget a source (a path, a title, or `note:<id>`); asks for a `y` first |
| `/nollm` | turn the LLM off (extractive answers) or back on |
| `/clear` | start the conversation over (the LLM no longer sees earlier turns); what SAGE learned is kept |
| `/help` | the command list |
| `/quit` | leave (also `/exit`, Ctrl-C) |

`/learn`, `/remember` and `/forget` use the same write path as the CLI commands: they take the
store's write lock (a second writer gets "another sage process is writing ..." and nothing
changes), and save atomically.

## Choosing the LLM

SAGE doesn't need an LLM. Without one, chat answers extractively. To have an LLM phrase
the answers, configure `[llm]` in `config.toml` in the data directory (`~/.sage/config.toml`,
or `$SAGE_HOME/config.toml`):

```toml
# A local Ollama (the model must be installed; leave `model` out to let SAGE pick an
# installed chat model such as qwen2.5:7b)
[llm]
provider = "ollama"
model = "qwen2.5:7b"

# Anything that speaks OpenAI's /v1/chat/completions: LM Studio, llama.cpp server, vLLM,
# Jan, or a hosted API (the key is read from the environment variable you name)
[llm]
provider = "openai-compatible"
base_url = "http://localhost:1234/v1"
model = "qwen2.5-7b-instruct"
# api_key_env = "OPENAI_API_KEY"

# Never use an LLM
[llm]
provider = "none"
```

With no `[llm]` section SAGE uses a local Ollama if one is running and has a chat model
installed, and otherwise answers extractively. It never downloads a model. `sage status`
shows what chat would use.

Flags override `[llm]` for one session:

| flag | effect |
|---|---|
| `--ollama` | `provider = "ollama"` |
| `--model M` (`-m`) | the model name |
| `--url U` | the server's base URL (`--ollama-url` still works) |
| `--no-llm` | start with the LLM off (`/nollm` turns it on) |
| `-k N` | passages retrieved per question |
| `--plain` | the line-based chat even on a terminal |

The status line at the start says who writes the answers. When the LLM's base URL isn't
this machine (or the Ollama model is a cloud model), chat prints once per session:
`Note: passages from your knowledge are sent to <host> to generate answers.`

**Errors are errors.** If the configured LLM can't be reached or fails (an HTTP error, a
timeout, an empty reply), chat shows the error and a hint (check `[llm]`, or type `/nollm`).
It never shows a blank reply and never quietly switches to extractive answers. An LLM that
was unavailable is tried again on the next question that needs it.

The embedded SmolLM2 model of v0.6 is not part of this build; `--embedded` says so and
explains how to set up `[llm]`.

## The full-screen chat

When stdin and stdout are a terminal, chat runs full screen:

```
 SAGE chat  answers from what you've taught it, with sources  v0.x
 ◉ Ollama (qwen2.5:7b)  │  knowledge: 4 sources, 19 chunks  │  context: 1 turn
┌──────────────────────────────────────────────────────────────────────────────────┐
│     · SAGE chat: answers come from what you've taught SAGE, with their sources.  │
│     · Knowledge: 4 sources, 19 chunks (embedder fastembed:bge-small-en-v1.5).    │
│                                                                                  │
│you  › What port does Heron production listen on?                                 │
│sage › Production listens on port 7411 [1].                                       │
│       [1] Heron Deployment Guide › Environments › Production —                   │
│       /home/me/notes/heron-deploy-guide.md                                       │
└──────────────────────────────────────────────────────────────────────────────────┘
┌ you ─────────────────────────────────────────────────────────────────────────────┐
│ █                                                                                │
└────── Enter: send · /help · ↑↓: earlier input · PgUp/PgDn: scroll · Ctrl-C: quit ┘
```

- **Status bar**: who writes the answers (the LLM, or "extractive"), how much is learned,
  how many turns go with the next question, and "working…" while SAGE answers or learns.
- **Conversation**: your questions (`you ›`), SAGE's replies (`sage ›`, streamed as they are
  written) with their sources underneath, notices (`·`) and errors (`err ›`).
- **Keys**: Enter sends; ↑/↓ recall earlier input; PgUp/PgDn (or Shift-↑/↓) scroll; Esc
  clears the input; Ctrl-A/Ctrl-E/Home/End move; Ctrl-U clears to the start; Ctrl-C (or
  Ctrl-D on an empty line) quits.

## Line mode (pipes and scripts)

When stdin or stdout isn't a terminal (or with `--plain`), chat reads one line at a time and
prints plain text: the reply (streamed), `Sources:` with one indented line per source, then
a blank line. Commands work the same way, including `/forget`'s confirmation (the next line).
Errors are printed as `error: ...` with the hint on the next line. End of input ends the
chat.

```bash
printf 'What port does Heron production listen on?\n/sources\n' | sage chat
```

## Not in chat any more

The v0.6 chat ran an NCA "brain" grid: it encoded every message into `brain.bin`, ran
spontaneous activation in the background, and drew the grid. That is research code
(`--features research`, see docs/v0.7-learning-design.md, "Quarantine") and is no longer
part of chat. Chat also no longer checks GitHub for updates or offers to start a network
node on exit (`sage update` does the first; the network node was removed in 0.8.1).
