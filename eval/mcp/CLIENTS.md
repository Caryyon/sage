# What MCP clients document, and what the harness checks

Researched 2026-12-08 from public documentation, the SDKs' published source, and (for Claude
Code) the traffic of a real session. Each claim names its source (numbers refer to
[Sources](#sources)); "checked by" names the case in `conformance.py` (group: case) that
turns it into a test. Claims we couldn't verify are marked as such and are on the manual
checklist (`MANUAL_CHECK.md`).

## Summary

| | Claude Code | Claude Desktop | Cursor |
|---|---|---|---|
| Config | `claude mcp add`, `.mcp.json` (project), `~/.claude.json` (local/user), `--mcp-config` [7] | `claude_desktop_config.json`: macOS `~/Library/Application Support/Claude/`, Windows `%APPDATA%\Claude\`, Linux `~/.config/Claude/` [4] | `~/.cursor/mcp.json` (global), `.cursor/mcp.json` (project) [8] |
| Server entry | `type`, `command`, `args`, `env`; `${VAR}` and `${VAR:-default}` expanded in command, args, env [7] | `command`, `args`, `env` [4] | `type: "stdio"` (required), `command`, `args`, `env`, `envFile`; `${env:NAME}`, `${userHome}`, `${workspaceFolder}` expanded [8] |
| Launch environment | the server inherits Claude Code's environment, plus `env` | "only a limited subset of environment variables", platform-dependent; working directory may be undefined ("like `/` on macOS"); use absolute paths [3] | `command` "must be available on your system path or contain its full path" [8] |
| Protocol | v2 runtime (default): probes `server/discover` at 2026-07-28, falls back to `initialize` at 2025-11-25 (observed, `RESULTS.md`; [7]) | not documented | not documented |
| Client capabilities | `roots` (listChanged), `elicitation` (form, url) at initialize; also `extensions` (tasks) in the probe (observed; [7]) | not documented | roots, elicitation, MCP Apps listed as supported features [8] |
| Tool name | full name `mcp__<server>__<tool>`, characters outside `A-Za-z0-9_-` replaced; tools whose full name is over 128 characters are left out [7] | API rule `^[a-zA-Z0-9_-]{1,128}$` [6] | server name + tool name at most 60 characters (Cursor staff, forum) [9] |
| Tool count | no fixed cap; tool search defers definitions [7] | not documented | formerly only the first 40 tools were sent to the model [10]; since January 2026 "dynamic context discovery" [11] |
| Result size | text over 50,000 characters is saved to a file and replaced by its path; warning over 10,000 tokens; `MAX_MCP_OUTPUT_TOKENS` default 25,000; error text over ~11,000 characters is cut to its first and last 5,000 [7] | not documented (user reports of a 1 MB cap, unverified [12]) | not documented |
| Descriptions | server instructions and upfront tool descriptions cut at 4,096 characters (2,048 before v2.1.296) [7] | not documented | not documented |
| Input schema | valid JSON Schema 2020-12; top-level property names 1-64 of `A-Za-z0-9_.-`; no root `anyOf`/`oneOf`/`allOf` (flattened) [7] | (same API) | not documented |
| Logs | `claude --debug=mcp`, `/mcp` [7] | `mcp.log` and `mcp-server-<name>.log` (the server's stderr) in `~/Library/Logs/Claude/`, `%APPDATA%\Claude\logs\`, `~/.config/Claude/logs/` [4] | Output panel, "MCP Logs" [8] |
| Approval | `--allowedTools`, permission rules [7] | asks before each tool call [4] | asks by default; allowlisted tools run in auto-review mode [8] |
| Timeouts | `MCP_TIMEOUT` (startup), `MCP_TOOL_TIMEOUT` / per-server `timeout`; stdio servers taking over 3 s to start miss the protocol probe [7] | not documented | not documented |

## What the harness checks, by client

### Claude Code

- Real sessions: `claude_code_e2e.sh` (see `RESULTS.md`): `--mcp-config` + `--strict-mcp-config`,
  connected in the `system/init` event, `mcp__sage__remember` then (new session)
  `mcp__sage__search`, the answer contains the fact.
- The v2 runtime's probe: a `server/discover` request carrying `_meta` with
  `io.modelcontextprotocol/protocolVersion: 2026-07-28`, sent before anything else; any error
  but -32022 (UnsupportedProtocolVersion) means "legacy server, fall back to initialize"
  [1, 2, 7]. Checked by: raw: server/discover probe; py-sdk: dual-era auto mode; ts-sdk2:
  dual-era auto mode; Rust `clients_of_the_per_request_era_fall_back_to_initialize`. The
  answer comes within milliseconds (startup case: initialize answered in ~10 ms), well inside
  the ~3 s a stdio server gets [7].
- Full tool names `mcp__sage__<tool>` fit the old 64-character API limit, so they fit 128
  [6, 7] (clients: Claude Code full names).
- Input schemas valid 2020-12, object type, no root combinators, property names in range [7]
  (clients: input schemas). The arguments the harness sends are valid exactly when SAGE
  accepts them (clients: arguments validate).
- Descriptions and server instructions at most 2,048 characters (the stricter, older cut) [7]
  (clients: descriptions). Longest today: 816 (`learn`, which lists the allowed directories)
  and 494.
- Results stay under 40,000 characters, below the 50,000 at which Claude Code moves a result
  to a file [7] (robustness: large results; Rust `big_results_stay_under_the_result_budget`).
  Errors are short; a `learn` refusal lists at most 20 paths.
- The capabilities Claude Code sends (roots with listChanged, elicitation form+url,
  extensions) change nothing: SAGE sends no requests and offering roots never widens `learn`
  (env: roots capability offered vs not; py-sdk: offering roots).

### Claude Desktop

- The documented config snippet in `docs/mcp.md` parses, uses an absolute `command`, and
  launches SAGE with only `HOME` plus the snippet's `env`, working directory `/`; `tools/list`
  and `search` work through it (clients: docs/mcp.md Claude Desktop config).
- Launch with nothing but `HOME` in the environment (no `PATH`, no `SAGE_HOME`), cwd `/`:
  SAGE finds `~/.sage`, searches and remembers (env: only HOME); with `SAGE_HOME` from `env`
  and an empty `PATH` (env: SAGE_HOME from the client config) [3].
- Logs go to stderr, which Claude Desktop keeps in `mcp-server-sage.log`; stdout carries only
  protocol messages (lifecycle: stdout purity, and every session's stdout is checked) [2, 3].
- Shutdown: stdin closing makes SAGE answer what it already received and exit 0; SIGTERM ends
  it at once; SIGKILL in the middle of a write leaves a store that loads (lifecycle cases) [2].
- Claude Desktop is an Electron app; the protocol version and capabilities it sends aren't
  documented. Both TypeScript SDK generations, at every handshake version, are in the harness
  (ts-sdk1, ts-sdk2). The real app is on the manual checklist.

### Cursor

- The documented config snippet parses, has `type: "stdio"` (documented as required [8];
  `docs/mcp.md` lacked it before this change) and launches `sage` found on `PATH`
  (clients: docs/mcp.md Cursor config).
- Tool names match `^[a-zA-Z0-9_-]{1,64}$` (the SEP-986 length [5] with the Claude API's
  character set [6], so every client accepts them) and `sage` + the longest tool name is 12
  characters, far below 60 [9] (clients: tool names; Cursor). 7 tools, below the former cap of
  40 [10] (clients: tool count).
- The real app is on the manual checklist.

### All clients

- Protocol versions 2024-11-05, 2025-03-26, 2025-06-18 and 2025-11-25 negotiate to themselves;
  an unknown version gets 2025-11-25 (raw, py-sdk and ts-sdk1 at each version).
- JSON-RPC errors: -32700 for malformed JSON or invalid UTF-8, -32600 for invalid messages,
  -32601 for unknown methods, -32602 for bad params and unknown tools, -32002 before
  initialize; the server keeps serving after each (raw cases).
- Batches, cancellation (running and queued calls get no reply), 60 interleaved requests,
  Unicode round trips, U+2028/U+2029 escaped on the wire so line splitters that treat them as
  line breaks (Python's `str.splitlines`) stay in sync.

## MCP 2026-07-28

The 2026-07-28 revision drops the `initialize` handshake: every request carries its protocol
version, client info and capabilities in `_meta`, and `ping` is removed [1, 2]. SAGE speaks
the handshake versions only. Per the spec's compatibility matrix [1]:

- dual-era clients (Claude Code's v2 runtime; the Python SDK 2.x in its default `auto` mode;
  the TypeScript client 2.x with `versionNegotiation: { mode: "auto" }`) probe with
  `server/discover`, get -32601 and fall back to `initialize`: works (verified);
- a client that speaks only 2026-07-28 fails. SAGE fails it fast, with a message naming the
  versions it speaks (py-sdk: pinned to 2026-07-28, an expected failure).

Supporting 2026-07-28 (a dual-era server) is follow-up work, not needed by any client tested
here.

## Not checkable here

- Claude Desktop and Cursor themselves (GUI apps, accounts): `MANUAL_CHECK.md`.
- Windows: SAGE runs in WSL 2, so a Windows client would start it through `wsl.exe`; no one
  has tried that yet (`MANUAL_CHECK.md`).
- Claude Desktop's undocumented limits (tool result size, request size; see the unverified
  reports in [12]): the manual check stores a note over 1 KB and lists sources.

## Sources

1. MCP specification 2026-07-28, Versioning and Compatibility (protocol version negotiation,
   backward compatibility with initialization-based versions, compatibility matrix):
   https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle
2. MCP specification 2026-07-28, stdio transport (framing, stdout only for MCP messages,
   stderr for logs, shutdown by closing stdin then SIGTERM/SIGKILL, the `server/discover`
   probe and fallback): https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio
3. MCP docs, Debugging (Claude Desktop: working directory "may be undefined (like `/` on
   macOS)", "inherit only a limited subset of environment variables", `env` key, log
   locations): https://modelcontextprotocol.io/docs/tools/debugging
4. MCP docs, Connect to local MCP servers (Claude Desktop config locations on macOS, Windows
   and Linux, restart, Connectors menu, approval, `mcp.log` and `mcp-server-NAME.log`):
   https://modelcontextprotocol.io/docs/develop/connect-local-servers
5. SEP-986, Specify Format for Tool Names (1-64 characters; letters, digits, `_`, `-`, `.`,
   `/`): https://modelcontextprotocol.io/community/seps/986-specify-format-for-tool-names
6. Claude API, Define tools (`name` must match `^[a-zA-Z0-9_-]{1,128}$`):
   https://platform.claude.com/docs/en/agents-and-tools/tool-use/define-tools
7. Claude Code docs, Connect Claude Code to tools via MCP (scopes and files, `${VAR}`
   expansion, `--mcp-config`/`--strict-mcp-config`, MCP client runtimes and the 2026-07-28
   probe, `MCP_PROTOCOL_NEGOTIATION`, output limits and warnings, 128-character tool names,
   input schema rules, description limits, elicitation modes declared, timeouts):
   https://code.claude.com/docs/en/mcp
8. Cursor docs, Model Context Protocol: https://cursor.com/docs/mcp, which on 2026-12-08
   redirects (308) to https://docs.grok.com/build/agents-window/mcp, a page that calls the
   product "Grok Build" and keeps the `.cursor/mcp.json` paths (config locations, the stdio
   fields table with `type` required, `envFile`, variable interpolation, supported features,
   "MCP Logs" in the Output panel, approvals and run modes).
9. Cursor forum, "Google GWS CLI tool names too long?" (March 2026; reply: "The combined
   length of the server name plus the tool name can't be more than 60 characters", "a Cursor
   limitation ... not an MCP protocol limit"):
   https://forum.cursor.com/t/google-gws-cli-tool-names-too-long/153918
10. Cursor forum, "Tools limited to 40 total" (quotes the then docs: Cursor sends only the
    first 40 tools to the agent): https://forum.cursor.com/t/tools-limited-to-40-total/67976
11. Cursor blog, Dynamic context discovery (January 2026; MCP tool descriptions synced to a
    folder and loaded when needed): https://cursor.com/blog/dynamic-context-discovery
12. Unverified user reports about Claude Desktop (a "Tool result is too large. Maximum size is
    1MB" message; stdio tool calls with arguments over ~1 KB dropped):
    https://claudeissues.com/issue/66519-bug-keep-omn-getting-the-message-tool-result-is-too-large-maximum-size-is-1mb,
    https://claudeissues.com/issue/36319-bug-claude-desktop-silently-drops-mcp-stdio-tool-calls-when-argument-payload-exc
13. The SDKs' published source: Python `mcp` 2.3.0 (`mcp/client/_probe.py`: the `auto` mode
    probe and fallback; `mcp_types/version.py`: handshake versions 2024-11-05 to 2025-11-25,
    modern 2026-07-28; `mcp/client/stdio.py`: lines split on `\n` only);
    `@modelcontextprotocol/client` 2.5.0 (default `versionNegotiation` mode `legacy`; probe
    classification; stdio read buffer 10 MiB); `@modelcontextprotocol/sdk` 1.32.2 (offers
    2025-11-25, accepts 2024-10-07 to 2025-11-25).
