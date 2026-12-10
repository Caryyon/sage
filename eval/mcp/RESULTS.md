# Results

## 2026-12-08: branch feature/mcp-clients (sage-cli 0.8.1), Linux x86_64

### Conformance harness

`conformance.py` with the Python SDK `mcp` 2.3.0, `@modelcontextprotocol/sdk` 1.32.2,
`@modelcontextprotocol/client` 2.5.0 and `@modelcontextprotocol/inspector` 2.18.0, against a
debug and a release build of `sage-cli`: **67 passed, 1 expected failure, 0 failed** (about 22
seconds with the debug build).

| Group | Cases | Passed | What |
|---|---|---|---|
| raw | 15 | 15 | initialize at 2024-11-05, 2025-03-26, 2025-06-18, 2025-11-25 (each kept), an unknown future version and 2026-07-28 (2025-11-25 offered); the `server/discover` probe (-32601 in ~7 ms, then initialize); ping; errors -32700, -32600, -32601, -32602, -32002; batches; ignored notifications and responses |
| lifecycle | 6 | 6 | stdin closed with requests queued (all answered, exit 0); stdin closed right after `remember` (stored); SIGKILL during a 400-file `learn` (store loads, all or nothing); SIGTERM; stdout purity; startup |
| tools | 10 | 10 | every tool's happy and error paths, `learn` inside and outside `learn_roots` (6 escapes refused: outside, relative, hidden, `..`, symlink, /etc/passwd), `forget` disabled by default and enabled |
| robustness | 5 | 5 | cancellation of a running and a queued call; 60 interleaved requests; result sizes; Unicode round trip; U+2028/U+2029 escaped |
| env | 3 | 3 | only `HOME` in the environment and cwd `/`; `SAGE_HOME` from the config with an empty `PATH`; roots offered or not (Claude Code's capabilities included) |
| clients | 10 | 10 | tool names, full-name and combined-name lengths, tool count, input schemas (JSON Schema 2020-12), description lengths, the three config snippets in docs/mcp.md launched as each client would |
| py-sdk | 9 | 8 + 1 expected failure | every handshake version, dual-era auto mode, roots offered, concurrency and cancellation, Unicode; pinned to 2026-07-28 only fails fast (expected) |
| ts-sdk1 | 7 | 7 | every handshake version, 30 concurrent requests, request timeouts racing replies, Unicode |
| ts-sdk2 | 2 | 2 | default (legacy) mode; dual-era auto mode (probe, -32601, initialize) |
| inspector | 1 | 1 | `tools/list` and 8 tool calls |

Measured: `initialize` answered 8-11 ms after the process starts (median of 5, process start
included), the first search 11-14 ms. Biggest results: `sources` with `limit: 1000` over 1,103
sources 39,980 characters (newest that fit, with a note); `search` and `recall` with
`limit: 20` over long passages ~26,000.

### Bugs the harness found (fixed on this branch)

On the base commit (5593fae) the same harness failed:

- `sources` with `limit: 1000` returned 177,205 characters (Claude Code moves text results
  over 50,000 characters to a file); `search`/`recall` with long passages could pass 50,000
  too. Now every result stays under 40,000 characters.
- U+2028/U+2029 went to stdout raw (valid JSON, but a client splitting lines on Unicode line
  breaks would cut the message). Now escaped.
- docs/mcp.md: Cursor's config lacked `"type": "stdio"`, which Cursor documents as required;
  there was no `.mcp.json` example for Claude Code.

And a protocol improvement: `server/discover` (the 2026-07-28 probe) got -32002 "send
initialize before server/discover"; clients fell back anyway, but it now gets -32601 with the
versions SAGE speaks. Regression tests: `tests/cli_mcp.rs`
(`clients_of_the_per_request_era_fall_back_to_initialize`,
`unicode_line_separators_are_escaped_on_the_wire`,
`big_results_stay_under_the_result_budget`) and unit tests in `src/mcp/`; the three
integration tests fail on the base commit.

### Claude Code (real sessions)

`claude_code_e2e.sh` with Claude Code 2.1.326 (two `claude -p` sessions, 13 seconds in all):
**passed, 7 of 7 checks**.

| Check | Result |
|---|---|
| Run 1, init event | `sage` connected; 7 tools offered (`mcp__sage__forget`, `learn`, `recall`, `remember`, `search`, `sources`, `status`); no other MCP server loaded |
| Run 1, tool calls | `mcp__sage__remember` (the note with a random code), no errors; answer "DONE" |
| Store afterwards | the note, titled "Note from 2026-12-08 (via MCP, written by claude-code)" |
| Run 2 (fresh session), init event | `sage` connected |
| Run 2, tool calls | `mcp__sage__search` with the query "Velloran lighthouse storeroom code" |
| Run 2, answer | gave the code, citing the note's source id and SAGE's high confidence |
| Only SAGE tools called | yes (no built-in tools loaded) |

The handshake Claude Code performed, from the recorded traffic (both sessions alike): first
`server/discover` with `_meta` protocol version 2026-07-28 and capabilities `roots`
(listChanged), `elicitation` (form, url) and `extensions` (tasks); SAGE answered -32601; then
`initialize` at 2025-11-25 with `roots` and `elicitation`, negotiated 2025-11-25, then
`notifications/initialized`, `tools/list` and `tools/call`.

### Claude Desktop, Cursor

Not run here (GUI apps). The owner's check: `MANUAL_CHECK.md` (about 5 minutes per client).

## 2026-12-09: re-run on feature/mcp-clients (sage-cli 0.8.1 debug build), Linux x86_64

- Conformance harness, same pinned clients, Python 3.10: **67 passed, 1 expected failure, 0
  failed**. The first try crashed in the runner on Python 3.10 (`BaseExceptionGroup` is only
  builtin from 3.11) when the expected failure was reported; `conformance.py` now imports the
  `exceptiongroup` backport there (already in `requirements.txt` for Python < 3.11).
- `cargo test --test cli_mcp`: 12 passed; `cargo test --lib mcp`: 19 passed. `cargo clippy
  --all-targets`: no warnings in `src/mcp` or `tests/cli_mcp.rs`.
- `claude_code_e2e.sh` with Claude Code 2.1.326 (`claude -p --mcp-config <tmp file>
  --strict-mcp-config`, two sessions, about 10 seconds): **passed, 7 of 7 checks**. Run 1 called
  `mcp__sage__remember` (stored "Note from 2026-12-09 (via MCP, written by claude-code)"),
  run 2 called `mcp__sage__search` and answered with the code, citing the note; no tool
  errors, no other MCP server loaded. Handshake as on 2026-12-08: `server/discover` (-32601),
  then `initialize` at 2025-11-25 (negotiated 2025-11-25, client `claude-code` 2.1.326,
  capabilities `roots`, `elicitation`).
