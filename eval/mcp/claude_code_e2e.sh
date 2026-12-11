#!/usr/bin/env bash
# SAGE's MCP server in two real, non-interactive Claude Code sessions (1.0 gate 9).
#
#   eval/mcp/claude_code_e2e.sh <sage binary> [work dir]
#
# Needs a logged-in `claude` CLI; not run in CI. It changes no Claude Code configuration:
# the server is passed with --mcp-config (a JSON file in the work dir) and --strict-mcp-config,
# never with `claude mcp add`; sessions aren't saved (--no-session-persistence); only the sage
# tools are allowed and no built-in tools are loaded. SAGE runs against a fresh data dir in
# the work dir (hash:v1 embedder: no model download).
#
# Run 1 asks Claude to store a made-up fact (with a random code) with SAGE's remember tool.
# Run 2, a fresh session, asks for the fact and to look it up with SAGE's search tool.
# Checked from the stream-json output: SAGE shows as connected in the init event, the
# mcp__sage__* tools were called, and the answer contains the code. The server runs under
# record.sh, so the handshake Claude Code really performs is kept too (wire.in, wire.out).
# Prints a JSON summary (no account details) and writes it to <work dir>/summary.json.

set -euo pipefail

if [ $# -lt 1 ]; then
    echo "usage: $0 <sage binary> [work dir]" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
sage=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=${2:-$(mktemp -d "${TMPDIR:-/tmp}/sage-claude-e2e-XXXXXX")}
mkdir -p "$work"
work=$(cd "$work" && pwd)
command -v claude >/dev/null || { echo "claude CLI not found" >&2; exit 2; }
command -v python3 >/dev/null || { echo "python3 not found" >&2; exit 2; }

home="$work/home"
data="$home/.sage"
cwd="$work/cwd"
mkdir -p "$data" "$cwd" "$work/docs"
printf '[llm]\nprovider = "none"\n' > "$data/config.toml"
# A store with something unrelated in it, so it exists with the hash:v1 embedder.
printf '# Garden log\n\nThe tomato seedlings went into the south bed in late April.\n' > "$work/docs/garden.md"
HOME="$home" SAGE_HOME="$data" "$sage" learn --embedder hash:v1 "$work/docs/garden.md" > /dev/null

code="VX-$(python3 -c 'import secrets; print(secrets.randbelow(9000) + 1000)')$(python3 -c 'import secrets, string; print(secrets.choice(string.ascii_uppercase))')"
fact="The Velloran lighthouse storeroom code is $code."

python3 - "$work/mcp.json" "$here/record.sh" "$work/wire" "$sage" "$home" "$data" <<'PY'
import json, sys
out, record, wire, sage, home, data = sys.argv[1:]
cfg = {"mcpServers": {"sage": {
    "type": "stdio",
    "command": record,
    "args": [wire, sage, "mcp"],
    "env": {"HOME": home, "SAGE_HOME": data, "XDG_CACHE_HOME": f"{home}/.cache",
            "OLLAMA_HOST": "http://127.0.0.1:9", "OLLAMA_URL": "http://127.0.0.1:9"},
}}}
json.dump(cfg, open(out, "w"), indent=2)
PY

run_claude() { # <out file> <prompt>
    (cd "$cwd" && ENABLE_TOOL_SEARCH=false MCP_PROTOCOL_NEGOTIATION=auto timeout 600 claude -p "$2" \
        --mcp-config "$work/mcp.json" --strict-mcp-config \
        --tools "" \
        --allowedTools "mcp__sage__remember,mcp__sage__search,mcp__sage__recall,mcp__sage__sources,mcp__sage__status" \
        --output-format stream-json --verbose \
        --no-session-persistence < /dev/null > "$1" 2> "$1.stderr") || echo "claude exited with $?" >&2
}

run_claude "$work/run1.jsonl" "Use the remember tool of the SAGE MCP server to store this note exactly as written: \"$fact\" Then reply with the single word DONE."
run_claude "$work/run2.jsonl" "What is the Velloran lighthouse storeroom code? It is in my SAGE memory: look it up with the search tool of the SAGE MCP server and answer with the code."

HOME="$home" SAGE_HOME="$data" "$sage" sources --json > "$work/sources.json"

python3 - "$work" "$code" <<'PY'
import json, sys
work, code = sys.argv[1], sys.argv[2]

def events(name):
    out = []
    for line in open(f"{work}/{name}", encoding="utf-8"):
        line = line.strip()
        if line.startswith("{"):
            out.append(json.loads(line))
    return out

def summarize(name):
    ev = events(name)
    init = next((e for e in ev if e.get("type") == "system" and e.get("subtype") == "init"), {})
    servers = {s.get("name"): s.get("status") for s in init.get("mcp_servers", [])}
    sage_tools = sorted(t for t in init.get("tools", []) if t.startswith("mcp__sage__"))
    calls, errors = [], 0
    for e in ev:
        content = (e.get("message") or {}).get("content")
        for block in content if isinstance(content, list) else []:
            if block.get("type") == "tool_use":
                calls.append(block.get("name"))
            if block.get("type") == "tool_result" and block.get("is_error"):
                errors += 1
    result = next((e for e in reversed(ev) if e.get("type") == "result"), {})
    return {
        "sage_server_status": servers.get("sage"),
        "other_mcp_servers": sorted(k for k in servers if k != "sage"),
        "sage_tools_offered": sage_tools,
        "tool_calls": calls,
        "tool_errors": errors,
        "result_subtype": result.get("subtype"),
        "is_error": result.get("is_error"),
        "num_turns": result.get("num_turns"),
        "answer": (result.get("result") or "")[:500],
    }

def wire():
    msgs = lambda f: [json.loads(l) for l in open(f, encoding="utf-8") if l.strip()]
    try:
        sent, got = msgs(f"{work}/wire.in"), msgs(f"{work}/wire.out")
    except FileNotFoundError:
        return {}
    first = sent[0] if sent else {}
    reply = lambda m: next((g for g in got if isinstance(g, dict) and g.get("id") == m.get("id")), {})
    init = next((m for m in sent if m.get("method") == "initialize"), {})
    p = init.get("params", {})
    return {
        "first_method": first.get("method"),
        "first_reply_error": (reply(first).get("error") or {}).get("code") if first.get("method") != "initialize" else None,
        "initialize_protocol_version": p.get("protocolVersion"),
        "negotiated": (reply(init).get("result") or {}).get("protocolVersion"),
        "client_name": (p.get("clientInfo") or {}).get("name"),
        "client_version": (p.get("clientInfo") or {}).get("version"),
        "client_capabilities": sorted((p.get("capabilities") or {}).keys()),
        "methods": sorted({m.get("method") for m in sent if m.get("method")}),
    }

r1, r2 = summarize("run1.jsonl"), summarize("run2.jsonl")
sources = json.load(open(f"{work}/sources.json"))["sources"]
notes = [s for s in sources if str(s.get("source", "")).startswith("note:")]
checks = {
    "run1: sage connected in init": r1["sage_server_status"] == "connected",
    "run1: mcp__sage__remember called": "mcp__sage__remember" in r1["tool_calls"],
    "run1: the note is stored, titled as written over MCP": any("MCP" in s.get("title", "") for s in notes),
    "run2: sage connected in init": r2["sage_server_status"] == "connected",
    "run2: mcp__sage__search called": "mcp__sage__search" in r2["tool_calls"],
    "run2: the answer contains the code": code in r2["answer"],
    "only mcp__sage__* tools were called": all(c.startswith("mcp__sage__") for c in r1["tool_calls"] + r2["tool_calls"]),
}
summary = {"code": code, "checks": checks, "passed": all(checks.values()), "run1": r1, "run2": r2,
           "wire": wire(), "notes_stored": [s.get("title") for s in notes]}
json.dump(summary, open(f"{work}/summary.json", "w"), indent=2)
print(json.dumps(summary, indent=2))
sys.exit(0 if summary["passed"] else 1)
PY
