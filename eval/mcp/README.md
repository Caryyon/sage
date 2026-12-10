# eval/mcp: SAGE's MCP server against real MCP clients (1.0 gate 9)

Gate 9 asks for "MCP tested with Claude Code, Claude Desktop and Cursor". This directory is
how:

| File | What |
|---|---|
| `conformance.py` | The account-free harness: `sage mcp` driven over stdio by hand-written JSON-RPC, the official Python SDK client, the TypeScript SDK clients and the MCP Inspector CLI (through `ts/`), plus the limits Claude Code, Claude Desktop and Cursor document. Runs in CI (`.github/workflows/mcp.yml`). |
| `ts/` | `conformance.mjs` (the TypeScript SDK 1.x and 2.x cases) and the pinned clients (`package.json`, `package-lock.json`). |
| `requirements.txt` | The Python SDK and a JSON Schema validator, pinned with hashes (from `requirements.in`). |
| `claude_code_e2e.sh` | Two real `claude -p` sessions: one stores a made-up fact with SAGE, a fresh one finds it. Needs a logged-in Claude Code; not in CI. |
| `record.sh` | Runs a stdio server and keeps a copy of the protocol traffic (used to see the handshake a client really performs). |
| `CLIENTS.md` | What each client documents (config, environment, protocol, limits), with sources, and which case checks it. |
| `RESULTS.md` | The latest results, including the Claude Code sessions. |
| `MANUAL_CHECK.md` | The 5-minute check with the real Claude Desktop and Cursor. |

## Run it

From the repository root, with a built `sage` (`cargo build --bin sage-cli`):

```sh
uv venv /tmp/mcp-venv
uv pip install --python /tmp/mcp-venv --require-hashes -r eval/mcp/requirements.txt
(cd eval/mcp/ts && npm ci --ignore-scripts)        # optional: TypeScript SDKs and the Inspector
/tmp/mcp-venv/bin/python -I eval/mcp/conformance.py --sage target/debug/sage-cli --ts eval/mcp/ts
```

(`python3 -m venv` and `pip install --require-hashes --no-deps -r ...` work too; Python 3.10
or newer, Node 22 or newer.) It takes about half a minute. `--only <regex>` runs some cases,
`--out results.json` keeps the results, `--work <dir>` keeps every case's data directory and
logs. Each case runs `sage mcp` on a data directory of its own (hash:v1 embedder,
`[llm] provider = "none"`, Ollama pointed at a closed port), so nothing is downloaded and
`~/.sage` is never touched.

Exit status 0 means every case passed. One case is an expected failure: a client that speaks
only MCP 2026-07-28 can't connect, because SAGE speaks the handshake versions (2024-11-05 to
2025-11-25; see `CLIENTS.md`). If it ever passes, the run fails, so the expectation gets
updated.

The Claude Code check (it changes no Claude Code configuration; see the script's header):

```sh
eval/mcp/claude_code_e2e.sh target/debug/sage-cli /tmp/sage-claude-e2e
```

## Updating the pinned clients

```sh
cd eval/mcp && uv pip compile --universal --python-version 3.10 --generate-hashes requirements.in -o requirements.txt
cd eval/mcp/ts && npm install --ignore-scripts @modelcontextprotocol/sdk@<v> @modelcontextprotocol/client@<v> @modelcontextprotocol/inspector@<v> --save-exact
```

Then rerun the harness and update the versions in `RESULTS.md` and docs/mcp.md ("Tested
with").
