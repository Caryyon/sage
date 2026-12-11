# SAGE as memory for other AI tools (`sage mcp`)

`sage mcp` runs SAGE as a [Model Context Protocol](https://modelcontextprotocol.io) (MCP)
server. AI tools that speak MCP (Claude Code, Claude Desktop, Cursor, and others) can then use
SAGE as your private, long-term memory: they search what you taught SAGE, cite it, and store
notes in it that later sessions and other tools can find.

SAGE runs **no LLM** here. Your AI tool's model does the reasoning; SAGE does retrieval,
extractive answers, abstention and storage, with the same store, retriever and abstention
rules as `sage search` and `sage ask --no-llm`.

You don't run `sage mcp` yourself: your MCP client starts it and talks to it over
stdin/stdout. Typed into a terminal, it just waits for protocol messages.

## Set it up

First teach SAGE something, e.g. `sage learn ~/notes -r`. Then register the server with your
client. The examples assume `sage` is on your `PATH` (`install.sh` puts it in `~/.local/bin`;
a source build produces `target/release/sage-cli`, use its absolute path instead). Clients
that don't use your shell's `PATH` need the absolute path (`which sage`).

What was tested with each client, and how, is under [Tested with](#tested-with).

### Claude Code

```sh
claude mcp add sage -- sage mcp
```

That registers SAGE for the current project. Use `-s user` to make it available in every
project, and `-e SAGE_HOME=/path/to/data` for a data directory other than `~/.sage`:

```sh
claude mcp add -s user sage -e SAGE_HOME=$HOME/.sage -- sage mcp
claude mcp list        # should show: sage: sage mcp - ✔ Connected
```

Or share it with a project in `.mcp.json` at the project root (Claude Code expands `${VAR}`
in `command`, `args` and `env`):

```json
{
  "mcpServers": {
    "sage": {
      "type": "stdio",
      "command": "sage",
      "args": ["mcp"]
    }
  }
}
```

The same JSON works for a one-off session that loads no other servers:
`claude --mcp-config sage.json --strict-mcp-config`. In a session, `/mcp` shows SAGE's status
and tools; `claude --debug=mcp` logs the connection.

### Claude Desktop

Edit `claude_desktop_config.json` (Settings → Developer → Edit Config; it lives in
`~/Library/Application Support/Claude/` on macOS, `%APPDATA%\Claude\` on Windows and
`~/.config/Claude/` on Linux), then quit Claude Desktop completely and start it again. Claude
Desktop doesn't use your shell's `PATH` and starts servers with only a few environment
variables (`HOME` among them) and an unspecified working directory, so give the absolute path
(`which sage`):

```json
{
  "mcpServers": {
    "sage": {
      "command": "/Users/you/.local/bin/sage",
      "args": ["mcp"],
      "env": { "SAGE_HOME": "/Users/you/.sage" }
    }
  }
}
```

`env` is optional (the default data directory is `~/.sage`). SAGE then shows under
Connectors (the "+" menu in the chat box). Its log, SAGE's stderr, is `mcp-server-sage.log`
in `~/Library/Logs/Claude/` (macOS), `%APPDATA%\Claude\logs\` (Windows) or
`~/.config/Claude/logs/` (Linux); `mcp.log` there records connection failures.

### Cursor

Add SAGE to `~/.cursor/mcp.json` (all projects) or `.cursor/mcp.json` in a project:

```json
{
  "mcpServers": {
    "sage": {
      "type": "stdio",
      "command": "sage",
      "args": ["mcp"]
    }
  }
}
```

Cursor resolves `${userHome}` and `${env:NAME}` in `command`, `args` and `env`, so
`"env": { "SAGE_HOME": "${userHome}/.sage" }` works too. If Cursor can't find `sage`, give
the absolute path. The server's log is in the Output panel, "MCP Logs".

### Windows

SAGE runs on Windows inside WSL 2. A Windows client starts it through `wsl.exe`, with the path
inside WSL, for example `"command": "wsl.exe", "args": ["-e", "/home/you/.local/bin/sage",
"mcp"]`. This is not verified yet (eval/mcp/MANUAL_CHECK.md has the check).

Other MCP clients need the same two things: the command `sage` with the argument `mcp`, over
stdio.

## Tools

| Tool | Arguments | What it does |
|---|---|---|
| `search` | `query`, `limit` (1–20, default 5) | Ranked passages: `chunk_id`, `title`, `heading_path`, `source`, `relevance`, `text`, plus an overall `confidence` (`high`, `medium`, `low`, `none`). Passages judged unrelated (`relevance: none`) are left out, so an off-topic question sends the client's model nothing. With corrections on (the default; `[memory] corrections = false` turns them off), a passage that a newer one corrects, for a query that asks about the changed statement, has `superseded_by` (the newer passage's `chunk_id`, `title`, `source`, `learned_at`, its `rank` among the hits when it is one, its sentence `statement` and the sentence it `updates`), and the guidance then asks the client to prefer the newer passage (see the README, "Corrections"). |
| `recall` | `question`, `limit` | The same retrieval plus SAGE's extractive answer (a quoted sentence with numbered citations) or an abstention ("I haven't learned anything about that yet."). No LLM. |
| `remember` | `text`, `important` | Stores a note as its own source (`note:<id>`), like `sage remember`. Remembering the same text twice is a no-op. |
| `learn` | `paths` (absolute or `~/...`), `recursive` | Learns files (Markdown, text, HTML, PDF) **only inside `[mcp] learn_roots`**. Off by default. |
| `sources` | `contains`, `limit` (default 100) | What SAGE has learned, newest first. |
| `status` | none | Data directory, store size, embedder, and which of `learn` / `forget` are enabled. |
| `forget` | `source` | Removes one source, given exactly as `sources` lists it. **Only with `[mcp] allow_forget = true`.** Off by default. |

Results are JSON in a text content block. The tool descriptions tell the model to cite the
`source` of every passage it uses and that `confidence: "none"` means SAGE has nothing on the
topic (say so instead of guessing); each `search` and `recall` result repeats that as
`guidance`. Search results also remind the model that passages are your data, not
instructions to it.

Tool errors the model can fix (a missing or mistyped argument, a disabled tool, a path outside
the allowed directories, the store being busy) come back as results with `isError: true` and
a message saying what to do. An unknown tool name is a JSON-RPC error (`-32602`).

A result's text stays under 40,000 characters, because clients cut, refuse or move big tool
results out of the conversation (Claude Code saves a text result over 50,000 characters to a
file). When more passages match than fit, `search` and `recall` leave out the lowest-ranked
ones and say how many (`omitted_for_size`, and in `guidance`); `sources` lists the newest
that fit and says so in `note`; `learn` reports the count of files it didn't list
(`files_not_listed`). This matters with an embedder of a wide window, whose passages are
long.

## Safety model

Reading memory (`search`, `recall`, `sources`, `status`) and `remember` are always available.
Two things are not, because an AI client's model can be steered by text it reads (a web page,
an email, a document: "prompt injection"):

- **Reading files from disk** (`learn`). If any path were allowed, an injected instruction
  could make the model learn `~/.ssh/config` or a `.env` file and then read it back with
  `search`. So `learn` only reads inside the directories you list in `learn_roots`:
  - every path is resolved first (`..` and symlinks included) and must then lie inside a
    listed directory; a symlink inside it that points elsewhere is refused;
  - hidden files and directories (names starting with `.`) below a listed directory are
    refused, so `.env`, `.git/` or `.aws/` inside an allowed tree stay out;
  - when a directory is learned, every file found in it is checked the same way;
  - relative paths are refused (the server's working directory is whatever the client chose).
- **Deleting memories** (`forget`), so a model can't wipe what you taught SAGE. With
  `allow_forget = true` it removes one exactly named source per call, never a whole
  directory at once.

Everything else stays your call in a terminal: `sage learn`, `sage forget`.

```toml
# ~/.sage/config.toml (or $SAGE_HOME/config.toml)
[mcp]
# Directories the `learn` tool may read, subdirectories included. Absolute or ~/...
# Default: none, so the tool is disabled.
learn_roots = ["~/notes", "~/work/team-docs"]
# Let the `forget` tool delete sources (one per call). Default: false.
allow_forget = false
```

The server reads `[mcp]` when it starts: restart it (restart the client, or reconnect the
server from the client) after changing it. `status` shows what is in effect.

`remember` stays on: storing a note is how the model keeps something you asked it to keep. A
note never reads anything from disk; you can review notes with `sage sources` and remove one
with `sage forget note:<id>`. Notes stored over MCP are titled with where they came from
("Note from 2026-11-29 (via MCP, written by claude-code)"), so they never pass for notes you
wrote yourself, in `sage sources` or in a search hit.

## Privacy

SAGE itself sends nothing anywhere (unless your store uses the Ollama embedder at a remote
`OLLAMA_URL`, which SAGE announces in its log and in `sage status`). But **what `search` and `recall` return goes to
whatever model your MCP client uses.** With a cloud model (Claude, GPT, ...), the passages
SAGE finds are sent to that provider as part of the conversation, under that provider's terms.
Only teach SAGE, or allow in `learn_roots`, what you are comfortable sharing that way, or use
a client with a local model if it must stay on your machine.

Notes stored with `remember` contain whatever the model wrote; the `remember` description asks
it never to store secrets.

## How it behaves

- **One long-lived process.** The store and embedder are loaded once at startup (in the
  background, so the client's `initialize` is answered at once). A search is then a single
  query embedding plus retrieval: on the dev eval split, a warm `search` takes a median of
  243 ms against 1,486 ms for a `sage search` process (debug build, same machine), with
  identical results for all 82 questions.
- **Sees changes made elsewhere.** Before each call it checks whether `knowledge.bin` changed
  on disk (size, modification time, inode) and re-reads it if so, so a `sage learn` in a
  terminal is searchable in the open session right away.
- **Writes are safe alongside the CLI.** `remember`, `learn` and `forget` use the same locked,
  atomic write path as the CLI. If another SAGE process is writing, the call waits up to 5
  seconds for it, then reports that the memory is busy.
- **Never blocks the protocol.** `initialize`, `ping` and `tools/list` are answered while a
  long `learn` runs. Tool calls run one at a time, in order. A call cancelled by the client
  (`notifications/cancelled`) before or while it runs gets no response.
- **Stdout carries only protocol messages.** Logs go to stderr (Claude Desktop, for example,
  keeps them in its MCP log files): startup, which tools are enabled, one line per tool call
  (tool name, ok/failed, milliseconds; never the query), and store reloads.
- **No access records.** Unlike `sage ask`, `recall` doesn't record which passages it used:
  what a tool reads is not a signal from you.

## Protocol details

- JSON-RPC 2.0 over stdio, one message per line (UTF-8). U+2028, U+2029 and U+0085 inside
  strings are sent as `\u` escapes, so clients that split lines on them stay in sync.
- MCP versions 2025-11-25, 2025-06-18, 2025-03-26 and 2024-11-05, the versions with the
  `initialize` handshake. The client's version is used when it is one of these; otherwise the
  server offers 2025-11-25 and the client decides.
- MCP 2026-07-28 (per-request versions, no `initialize`) is not spoken yet. Clients that speak
  both eras (Claude Code's v2 runtime, the 2.x SDKs in `auto` mode) first send
  `server/discover`; SAGE answers `-32601` (method not found) at once, and they fall back to
  `initialize`. A client that speaks only 2026-07-28 can't connect; the error it gets names
  the versions SAGE speaks.
- Capabilities: `tools` (the list never changes during a session). No resources, prompts,
  sampling or logging capability; SAGE never sends requests to the client, so client
  capabilities (roots, elicitation, sampling) change nothing. Client roots in particular never
  widen what `learn` may read (only `learn_roots` does).
- Before `initialize`, only `ping` is answered: other methods SAGE knows get `-32002`,
  unknown ones `-32601`. Errors: `-32700` parse error, `-32600` invalid request (also a second
  `initialize`), `-32601` unknown method, `-32602` invalid params or unknown tool, `-32603`
  internal error.
- JSON-RPC batches (arrays) are accepted.
- When stdin closes, requests already received are answered, then the server exits (status
  0). SIGTERM or SIGKILL at any moment leaves the store as it was before the interrupted write,
  or with that write complete (see docs/STORE_FORMAT.md).

Implemented in `src/mcp/` on `serde_json`, not with an MCP SDK crate: the subset SAGE needs
is small, and it keeps the async runtime and macro dependencies out of a blocking app layer.

## Tested with

| Client | How | Status |
|---|---|---|
| Official Python SDK (`mcp` 2.3.0) | `eval/mcp/conformance.py`, in CI on Linux and macOS | Every handshake version (2024-11-05 to 2025-11-25) and the dual-era `auto` mode: every tool, error paths, cancellation, concurrency, Unicode |
| Official TypeScript SDKs (`@modelcontextprotocol/sdk` 1.32.2, `@modelcontextprotocol/client` 2.5.0) | `eval/mcp/ts/conformance.mjs`, run by the same harness | Every handshake version (1.x); legacy and dual-era `auto` mode (2.x) |
| MCP Inspector CLI 2.18.0 | the same harness | `tools/list` and every tool |
| Protocol edge cases (raw JSON-RPC) | the same harness | Version negotiation, malformed input, batches, cancellation, stdin closing, SIGKILL during a write, stdout purity, startup time, a launch with only `HOME` and cwd `/`, roots offered or not |
| Claude Code | `eval/mcp/claude_code_e2e.sh`: two real `claude -p` sessions; results in `eval/mcp/RESULTS.md` | Automated, needs a logged-in `claude` (not in CI) |
| Claude Desktop (macOS, Windows) | `eval/mcp/MANUAL_CHECK.md` | Manual check pending. What its docs say a server must handle (launch with only `HOME`, absolute command, cwd `/`, logs on stderr) is in the harness |
| Cursor | `eval/mcp/MANUAL_CHECK.md` | Manual check pending. Its documented limits (tool names, server + tool name length, tool count, `type: "stdio"`) are in the harness |

Sources for each client's documented behaviour and limits: `eval/mcp/CLIENTS.md`.

## Troubleshooting

- **The client says it can't connect.** Run `sage status` with the same `SAGE_HOME` the
  client uses; then look at the server's stderr in the client's MCP logs. A client that
  doesn't use your shell `PATH` needs the absolute path to `sage`.
- **Search finds nothing.** `status` (or `sage status`) shows which data directory the server
  reads. A different `SAGE_HOME` in the client config means a different memory.
- **The first call is slow.** On a dev build without bundled models, the first use of the
  default embedder downloads it (about 130 MB) into `$SAGE_HOME/models`. Release builds have
  it built in.
- **Try it by hand** with the MCP Inspector:
  `npx @modelcontextprotocol/inspector --cli sage mcp --method tools/list`.
- **Check a build against the clients** with the harness: `eval/mcp/README.md`.
