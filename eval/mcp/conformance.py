#!/usr/bin/env python3
"""MCP conformance harness for `sage mcp` (1.0 gate 9: "MCP tested with Claude Code, Claude
Desktop and Cursor").

Drives the real `sage mcp` binary over stdio, the way MCP clients do:

  raw       newline-delimited JSON-RPC written by hand, for the protocol edge cases an SDK
            never sends (malformed JSON, batches, cancellation races, stdin closing, ...)
  py-sdk    the official Python SDK client (`mcp` on PyPI) at every handshake protocol
            version, and in its dual-era `auto` mode (2026-07-28 probe, then fallback)
  ts-sdk1   the official TypeScript SDK 1.x client (@modelcontextprotocol/sdk), which
            Claude Code's v1 runtime and most Electron clients embed
  ts-sdk2   the TypeScript SDK 2.x client (@modelcontextprotocol/client), Claude Code's v2
            runtime, in legacy and dual-era `auto` mode
  inspector the MCP Inspector CLI (`mcp-inspector --cli`)
  clients   what Claude Code, Claude Desktop and Cursor document about MCP servers (tool
            name and length limits, schema rules, result sizes, launch environment, the
            config snippets in docs/mcp.md); sources in eval/mcp/CLIENTS.md

No account and no network: every store uses the `hash:v1` embedder, `[llm] provider = "none"`,
and Ollama is pointed at a closed local port. Each case gets its own data directory under
--work (a new temp dir by default).

Usage (from the repository root):

  uv venv /tmp/mcp-venv && uv pip install --python /tmp/mcp-venv --require-hashes -r eval/mcp/requirements.txt
  (cd eval/mcp/ts && npm ci)                 # optional: TypeScript SDKs and the Inspector
  /tmp/mcp-venv/bin/python eval/mcp/conformance.py --sage target/debug/sage-cli --ts eval/mcp/ts

Exit status 0 when every case passes (cases marked "expected failure" document a known,
accepted limitation and don't fail the run).
"""

from __future__ import annotations

import argparse
import asyncio
import contextlib
import json
import os
import platform
import queue
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import warnings
from pathlib import Path
from typing import Any, Callable

if sys.version_info < (3, 11):  # BaseExceptionGroup is builtin from 3.11; anyio pulls in the backport
    from exceptiongroup import BaseExceptionGroup

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent

# Protocol versions reachable with the initialize handshake (newest last), the revision that
# replaced the handshake with per-request metadata, and a version nobody speaks.
HANDSHAKE_VERSIONS = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]
LATEST = "2025-11-25"
MODERN = "2026-07-28"
FUTURE = "2099-01-01"

TOOLS = ["search", "recall", "remember", "learn", "sources", "status", "forget"]
TIMEOUT = 30.0
# What a tool result may weigh (characters of its text block): Claude Code moves a text result
# over 50,000 characters out of the conversation into a file, so SAGE keeps well below it.
RESULT_BUDGET = 40_000
CLAUDE_CODE_INLINE_LIMIT = 50_000

UNICODE_NOTE = (
    "Ünïcödé check — the Zoë–Øresund café sells 🍐 pears; 東京の倉庫 stores 梨; "
    "שלום (RTL); family emoji 👨‍👩‍👧; combining é; "
    "math 𝔘𝔫𝔦𝔠𝔬𝔡𝔢; tab\there."
)
SEPARATOR_NOTE = "Line separator and paragraph separator inside the Quillane depot note."

DOCS = {
    "orchard.md": (
        "# Pellworth orchard\n\n## Irrigation\n\nThe Pellworth orchard irrigation valve opens with code "
        "QX-7731.\n\n## Harvest\n\nThe first Pellworth pear harvest of 2026 weighed 412 kilograms.\n"
    ),
    "radio.txt": (
        "Ridgeback radio club\n\nThe Ridgeback radio club meets on the second Tuesday of each month in the "
        "old signal box. Its repeater listens on 147.255 MHz.\n"
    ),
    "kiln.html": (
        "<html><head><title>Marrow Lane pottery</title></head><body><h1>Kiln schedule</h1>"
        "<p>The Marrow Lane pottery fires its kiln to cone 6 every Friday.</p></body></html>\n"
    ),
}
FACT_QUERY = "Pellworth orchard irrigation valve code"
FACT = "QX-7731"
OFF_TOPIC = "Which Antarctic penguin colony elected a mayor in 1823?"


class CaseFailed(AssertionError):
    pass


def check(cond: Any, msg: str) -> None:
    if not cond:
        raise CaseFailed(msg)


# ── Sandboxes ─────────────────────────────────────────────────────────────────────────────────


class Ctx:
    def __init__(self, sage: Path, work: Path, ts: Path | None):
        self.sage = sage
        self.work = work
        self.ts = ts
        self._n = 0
        self.sessions: list["Raw"] = []
        self.notes: dict[str, Any] = {}

    def sandbox(self, name: str, **kw: Any) -> "Sandbox":
        self._n += 1
        return Sandbox(self, f"{self._n:03d}-{re.sub(r'[^a-z0-9]+', '-', name.lower())[:40]}", **kw)


class Sandbox:
    """A data directory of its own: HOME (with `.sage` pointing at the data dir, so a client
    that passes only HOME finds the same store), docs/, and a config with `mcp` as its [mcp]
    body. Seeded with DOCS using the hash:v1 embedder unless seed=False."""

    def __init__(self, ctx: Ctx, name: str, mcp: str = "", seed: bool = True):
        self.ctx = ctx
        self.root = ctx.work / name
        self.home = self.root / "home"
        self.data = self.home / ".sage"
        self.docs = self.root / "docs"
        self.data.mkdir(parents=True)
        self.docs.mkdir()
        for name_, text in DOCS.items():
            (self.docs / name_).write_text(text, encoding="utf-8")
        self.set_config(mcp)
        if seed:
            r = self.cli_json("learn", "--embedder", "hash:v1", "--json", *[str(self.docs / d) for d in DOCS])
            check(r["added"] == len(DOCS), f"seeding failed: {r}")

    def set_config(self, mcp: str) -> None:
        (self.data / "config.toml").write_text(f'[llm]\nprovider = "none"\n\n[mcp]\n{mcp}\n', encoding="utf-8")

    def env(self) -> dict[str, str]:
        h = self.home
        return {
            "HOME": str(h),
            "SAGE_HOME": str(self.data),
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "XDG_CONFIG_HOME": str(h / ".config"),
            "XDG_DATA_HOME": str(h / ".local/share"),
            "XDG_CACHE_HOME": str(h / ".cache"),
            "HF_HOME": str(h / ".cache/huggingface"),
            "OLLAMA_HOST": "http://127.0.0.1:9",
            "OLLAMA_URL": "http://127.0.0.1:9",
            "NO_COLOR": "1",
        }

    def cli(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run([str(self.ctx.sage), *args], env=self.env(), cwd=self.root, capture_output=True, timeout=120)

    def cli_json(self, *args: str) -> Any:
        r = self.cli(*args)
        check(r.returncode == 0, f"sage {' '.join(args)} failed: {r.stderr.decode(errors='replace')[-2000:]}")
        return json.loads(r.stdout)

    def mcp(self, env: dict[str, str] | None = None, cwd: str | Path | None = None) -> "Raw":
        return Raw(self.ctx, env if env is not None else self.env(), cwd if cwd is not None else self.root)

    def source(self, doc: str) -> str:
        return str((self.docs / doc).resolve())


# ── A hand-driven client ─────────────────────────────────────────────────────────────────────


class Raw:
    """`sage mcp` as a child process, driven line by line. Every line it writes to stdout is
    kept and checked when the session ends: stdout must carry only JSON-RPC responses."""

    def __init__(self, ctx: Ctx, env: dict[str, str], cwd: str | Path):
        self.t0 = time.monotonic()
        self.p = subprocess.Popen(
            [str(ctx.sage), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, cwd=cwd
        )
        self.lines: queue.Queue[bytes | None] = queue.Queue()
        self.stdout: list[bytes] = []
        self.stderr = bytearray()
        self.pending: dict[str, Any] = {}
        self.next_id = 1
        self.closed = False
        threading.Thread(target=self._read_out, daemon=True).start()
        threading.Thread(target=self._read_err, daemon=True).start()
        ctx.sessions.append(self)

    def _read_out(self) -> None:
        assert self.p.stdout
        for line in self.p.stdout:
            self.stdout.append(line)
            self.lines.put(line)
        self.lines.put(None)

    def _read_err(self) -> None:
        assert self.p.stderr
        while chunk := self.p.stderr.read1(65536):  # type: ignore[attr-defined]
            self.stderr.extend(chunk)

    def err(self) -> str:
        return self.stderr.decode("utf-8", errors="replace")

    def send_raw(self, data: bytes) -> None:
        assert self.p.stdin
        self.p.stdin.write(data if data.endswith(b"\n") else data + b"\n")
        self.p.stdin.flush()

    def send(self, msg: Any) -> None:
        self.send_raw(json.dumps(msg, ensure_ascii=False).encode("utf-8"))

    def recv(self, timeout: float = TIMEOUT) -> Any:
        try:
            line = self.lines.get(timeout=timeout)
        except queue.Empty:
            raise CaseFailed(f"no message within {timeout:.1f}s; stderr tail:\n{self.err()[-1500:]}")
        if line is None:
            self.lines.put(None)
            raise CaseFailed(f"sage mcp closed stdout (exit {self.p.poll()}); stderr tail:\n{self.err()[-1500:]}")
        return json.loads(line)

    def nothing_within(self, seconds: float) -> None:
        try:
            line = self.lines.get(timeout=seconds)
        except queue.Empty:
            return
        raise CaseFailed(f"expected no message, got {line[:300]!r}")

    def response(self, id_: Any, timeout: float = TIMEOUT) -> Any:
        key = json.dumps(id_)
        deadline = time.monotonic() + timeout
        while key not in self.pending:
            m = self.recv(max(0.05, deadline - time.monotonic()))
            if isinstance(m, dict) and "id" in m:
                self.pending[json.dumps(m["id"])] = m
            else:
                raise CaseFailed(f"unexpected message while waiting for id {key}: {str(m)[:300]}")
        return self.pending.pop(key)

    def request(self, method: str, params: Any = None, id_: Any = None, timeout: float = TIMEOUT) -> Any:
        if id_ is None:
            id_ = self.next_id
            self.next_id += 1
        msg: dict[str, Any] = {"jsonrpc": "2.0", "id": id_, "method": method}
        if params is not None:
            msg["params"] = params
        self.send(msg)
        return self.response(id_, timeout)

    def notify(self, method: str, params: Any = None) -> None:
        msg: dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        self.send(msg)

    def initialize(self, version: str = LATEST, capabilities: Any = None, name: str = "sage-conformance") -> Any:
        r = self.request(
            "initialize",
            {"protocolVersion": version, "capabilities": capabilities or {}, "clientInfo": {"name": name, "version": "1"}},
        )
        check("result" in r, f"initialize failed: {r}")
        self.notify("notifications/initialized")
        return r["result"]

    def call(self, tool: str, args: Any = None, timeout: float = TIMEOUT) -> Any:
        r = self.request("tools/call", {"name": tool, "arguments": args if args is not None else {}}, timeout=timeout)
        check("result" in r, f"tools/call {tool} answered with an error: {r}")
        return r["result"]

    def ok(self, tool: str, args: Any = None, timeout: float = TIMEOUT) -> Any:
        res = self.call(tool, args, timeout)
        check(res.get("isError") is False, f"{tool} {args} failed: {res}")
        check(len(res["content"]) == 1 and res["content"][0]["type"] == "text", f"{tool}: one text block: {res}")
        return json.loads(res["content"][0]["text"])

    def fails(self, tool: str, args: Any = None) -> str:
        res = self.call(tool, args)
        check(res.get("isError") is True, f"{tool} {args} should fail: {str(res)[:500]}")
        return res["content"][0]["text"]

    def close(self, timeout: float = 15.0) -> int:
        """Close stdin, wait for exit, check stdout. Returns the exit code."""
        if not self.closed:
            self.closed = True
            with contextlib.suppress(BrokenPipeError, OSError):
                assert self.p.stdin
                self.p.stdin.close()
        try:
            code = self.p.wait(timeout)
        except subprocess.TimeoutExpired:
            self.p.kill()
            raise CaseFailed(f"sage mcp did not exit within {timeout}s of stdin closing")
        time.sleep(0.05)
        check_stdout(self.stdout)
        return code

    def kill(self) -> None:
        with contextlib.suppress(Exception):
            self.p.kill()
            self.p.wait(5)


def check_stdout(lines: list[bytes]) -> None:
    """Every line on stdout is one JSON-RPC 2.0 response (or a batch of them): SAGE sends no
    requests and no notifications, and nothing else may reach the protocol stream."""
    for raw in lines:
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            raise CaseFailed(f"stdout line is not UTF-8: {raw[:200]!r}")
        check(text.endswith("\n") and "\n" not in text[:-1], f"one message per line: {raw[:200]!r}")
        try:
            msg = json.loads(text)
        except json.JSONDecodeError:
            raise CaseFailed(f"stdout line is not JSON: {raw[:200]!r}")
        for m in msg if isinstance(msg, list) else [msg]:
            check(isinstance(m, dict) and m.get("jsonrpc") == "2.0" and "id" in m, f"not a JSON-RPC response: {text[:200]}")
            check(("result" in m) != ("error" in m), f"a response has result xor error: {text[:200]}")
            check("method" not in m, f"SAGE sent a request or notification: {text[:200]}")


# ── Case registry ────────────────────────────────────────────────────────────────────────────

CASES: list[tuple[str, str, Callable[[Ctx], Any], bool]] = []


def case(group: str, name: str, expected_failure: bool = False) -> Callable:
    def deco(fn: Callable[[Ctx], Any]) -> Callable[[Ctx], Any]:
        CASES.append((group, name, fn, expected_failure))
        return fn

    return deco


def text_of(result: Any) -> str:
    return result["content"][0]["text"]


# ── raw: lifecycle and version negotiation ───────────────────────────────────────────────────


def _negotiate(ctx: Ctx, asked: str, expect: str) -> str:
    sb = ctx.sandbox(f"init {asked}")
    s = sb.mcp()
    r = s.initialize(asked)
    check(r["protocolVersion"] == expect, f"asked {asked}, expected {expect}, got {r['protocolVersion']}")
    check(r["serverInfo"]["name"] == "sage" and r["serverInfo"]["version"], f"serverInfo: {r['serverInfo']}")
    check(r["capabilities"].get("tools") is not None, f"tools capability: {r['capabilities']}")
    check(isinstance(r.get("instructions"), str) and r["instructions"], "server instructions")
    names = [t["name"] for t in s.request("tools/list")["result"]["tools"]]
    check(names == TOOLS, f"tools/list: {names}")
    check(FACT in text_of(s.call("search", {"query": FACT_QUERY})), "search after negotiation")
    check(s.close() == 0, "exit code")
    return f"{asked} -> {r['protocolVersion']}"


for _v in HANDSHAKE_VERSIONS:
    case("raw", f"initialize at {_v}: that version is used")(lambda ctx, v=_v: _negotiate(ctx, v, v))
case("raw", f"initialize at an unknown future version ({FUTURE}): server offers {LATEST}, session works")(
    lambda ctx: _negotiate(ctx, FUTURE, LATEST)
)
case("raw", f"initialize asking for {MODERN} (no handshake in that era): server offers {LATEST}")(
    lambda ctx: _negotiate(ctx, MODERN, LATEST)
)


@case("raw", f"server/discover probe of a dual-era client ({MODERN}): fast non-modern error, then initialize")
def _(ctx: Ctx) -> str:
    sb = ctx.sandbox("discover probe")
    s = sb.mcp()
    meta = {
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientInfo": {"name": "probe", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {},
    }
    t = time.monotonic()
    r = s.request("server/discover", {"_meta": meta})
    ms = (time.monotonic() - t) * 1000
    check("error" in r, f"a legacy server answers the probe with an error: {r}")
    # -32022 would mean "modern server, other version": the client would not fall back.
    check(r["error"]["code"] != -32022, f"must not look like a modern server: {r}")
    check(ms < 1000, f"answered in {ms:.0f} ms (clients time the probe out after a few seconds)")
    check(s.p.poll() is None, "the server keeps running after the probe")
    s.initialize(LATEST)
    check(FACT in text_of(s.call("search", {"query": FACT_QUERY})), "search after fallback")
    s.close()
    return f"error {r['error']['code']} in {ms:.0f} ms: {r['error']['message'][:90]}"


@case("raw", "ping is answered before and after initialize")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("ping", seed=False).mcp()
    check(s.request("ping") ["result"] == {}, "ping before initialize")
    s.initialize()
    check(s.request("ping")["result"] == {}, "ping after initialize")
    s.close()


@case("raw", "requests before initialize get -32002; a second initialize gets -32600")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("before init", seed=False).mcp()
    for m in ["tools/list", "tools/call"]:
        r = s.request(m, {"name": "status", "arguments": {}} if m == "tools/call" else None)
        check(r.get("error", {}).get("code") == -32002, f"{m} before initialize: {r}")
    r = s.request("initialize", {"capabilities": {}, "clientInfo": {"name": "x", "version": "1"}})
    check(r.get("error", {}).get("code") == -32602, f"initialize without protocolVersion: {r}")
    s.initialize()
    r = s.request("initialize", {"protocolVersion": LATEST, "capabilities": {}, "clientInfo": {"name": "x", "version": "1"}})
    check(r.get("error", {}).get("code") == -32600, f"second initialize: {r}")
    s.close()


@case("raw", "malformed JSON and invalid UTF-8 get -32700 (id null) and the server keeps serving")
def _(ctx: Ctx) -> str:
    s = ctx.sandbox("parse errors", seed=False).mcp()
    s.initialize()
    bad = [b"{", b'{"jsonrpc":"2.0","id":1,"method":"ping"', b"not json", b"[1,2", b"\xff\xfe{}", b'{"jsonrpc":"2.0","id":"\\ud800","method":"ping"}']
    for line in bad:
        s.send_raw(line)
        m = s.recv()
        check(m.get("error", {}).get("code") == -32700 and m["id"] is None, f"{line!r}: {m}")
    check(s.request("ping")["result"] == {}, "still serving")
    s.close()
    return f"{len(bad)} payloads"


@case("raw", "invalid JSON-RPC messages get -32600, with the request id when it is usable")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("invalid requests", seed=False).mcp()
    s.initialize()
    cases = [
        ("42", None),
        ('"ping"', None),
        ('{"id": 7, "method": "ping"}', 7),
        ('{"jsonrpc": "1.0", "id": "a", "method": "ping"}', "a"),
        ('{"jsonrpc": "2.0", "id": null, "method": "ping"}', None),
        ('{"jsonrpc": "2.0", "id": 1.5, "method": "ping"}', None),
        ('{"jsonrpc": "2.0", "id": 8, "method": 5}', 8),
        ('{"jsonrpc": "2.0", "id": 9, "method": "ping", "params": "x"}', 9),
        ('{"jsonrpc": "2.0", "id": 10}', 10),
    ]
    for line, id_ in cases:
        s.send_raw(line.encode())
        m = s.recv()
        check(m.get("error", {}).get("code") == -32600 and m["id"] == id_, f"{line}: {m}")
    check(s.request("ping")["result"] == {}, "still serving")
    s.close()


@case("raw", "unknown methods get -32601 with the caller's id (integer, string, Unicode string)")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("unknown method", seed=False).mcp()
    s.initialize()
    for id_ in [41, "req-42", "zoë-東京-🍐", 0, -3, 2**53]:
        r = s.request("resources/list" if id_ == 41 else "no/such/method", id_=id_)
        check(r["id"] == id_ and r.get("error", {}).get("code") == -32601, f"id {id_!r}: {r}")
    s.close()


@case("raw", "unknown notifications and stray responses are ignored (no reply)")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("ignored", seed=False).mcp()
    s.initialize()
    s.notify("notifications/whatever", {"x": 1})
    s.notify("notifications/roots/list_changed")
    s.notify("notifications/progress", {"progressToken": 1, "progress": 1})
    s.send({"jsonrpc": "2.0", "id": 99, "result": {}})
    s.send({"jsonrpc": "2.0", "id": 98, "error": {"code": -1, "message": "x"}})
    s.nothing_within(0.7)
    check(s.request("ping")["result"] == {}, "still serving")
    s.close()


@case("raw", "JSON-RPC batches: answered as one array; notification-only batch gets nothing; empty batch -32600")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("batches").mcp()
    s.initialize()
    s.send([
        {"jsonrpc": "2.0", "id": "b1", "method": "ping"},
        {"jsonrpc": "2.0", "method": "notifications/whatever"},
        {"jsonrpc": "2.0", "id": "b2", "method": "tools/call", "params": {"name": "search", "arguments": {"query": FACT_QUERY}}},
        {"jsonrpc": "2.0", "id": "b3", "method": "nope"},
        7,
    ])
    m = s.recv()
    check(isinstance(m, list) and len(m) == 4, f"batch reply: {str(m)[:400]}")
    by_id = {json.dumps(x["id"]): x for x in m}
    check(by_id['"b1"']["result"] == {} and FACT in text_of(by_id['"b2"']["result"]), f"{str(m)[:400]}")
    check(by_id['"b3"']["error"]["code"] == -32601 and by_id["null"]["error"]["code"] == -32600, f"{str(m)[:400]}")
    s.send([{"jsonrpc": "2.0", "method": "notifications/initialized"}])
    s.nothing_within(0.5)
    s.send_raw(b"[]")
    check(s.recv()["error"]["code"] == -32600, "empty batch")
    s.close()


@case("raw", "bad tools/call and tools/list params get -32602 (unknown tool, no name, arguments not an object, cursor)")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("bad params", seed=False).mcp()
    s.initialize()
    for params in [{"name": "teleport", "arguments": {}}, {"arguments": {}}, {"name": "search", "arguments": ["x"]}, ["search"]]:
        r = s.request("tools/call", params)
        check(r.get("error", {}).get("code") == -32602, f"{params}: {r}")
    r = s.request("tools/list", {"cursor": "next"})
    check(r.get("error", {}).get("code") == -32602, f"unknown cursor: {r}")
    s.close()


# ── raw: lifecycle ───────────────────────────────────────────────────────────────────────────


@case("lifecycle", "stdin closed with requests queued: all answered, then exit 0")
def _(ctx: Ctx) -> str:
    s = ctx.sandbox("stdin close queued").mcp()
    s.send({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": LATEST, "capabilities": {}, "clientInfo": {"name": "c", "version": "1"}}})
    for i in range(2, 12):
        s.send({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": "search", "arguments": {"query": f"pear {i}"}}})
    t = time.monotonic()
    code = s.close()
    ids = sorted(json.loads(line)["id"] for line in s.stdout)
    check(ids == list(range(1, 12)), f"answered ids: {ids}")
    check(code == 0, f"exit code {code}")
    return f"exit 0 in {(time.monotonic() - t) * 1000:.0f} ms"


@case("lifecycle", "stdin closed right after remember: the note is answered, stored and readable afterwards")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("stdin close write")
    s = sb.mcp()
    s.initialize()
    s.send({"jsonrpc": "2.0", "id": 50, "method": "tools/call",
            "params": {"name": "remember", "arguments": {"text": "The Quillane ferry timetable changes on 4 May."}}})
    check(s.close() == 0, "exit code")
    reply = json.loads(s.stdout[-1])
    check(reply["id"] == 50 and reply["result"]["isError"] is False, f"{reply}")
    t = sb.mcp()
    t.initialize()
    check("4 May" in text_of(t.call("search", {"query": "Quillane ferry timetable"})), "the note survived the exit")
    check(t.ok("sources")["total_sources"] == len(DOCS) + 1, "sources")
    t.close()
    st = sb.cli_json("status", "--json")
    check(st, "sage status reads the store")


@case("lifecycle", "SIGKILL in the middle of a learn: the store still loads, all or nothing of the batch")
def _(ctx: Ctx) -> str:
    sb = ctx.sandbox("sigkill learn", mcp='learn_roots = ["~/../docs"]')
    big = sb.docs / "batch"
    big.mkdir()
    for i in range(400):
        (big / f"n{i:03d}.md").write_text(f"# Note {i}\n\nThe Tarrow survey marker {i} sits by stone {i * 7}.\n" * 20)
    s = sb.mcp()
    s.initialize()
    s.ok("status")
    s.send({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "learn", "arguments": {"paths": [str(big)]}}})
    time.sleep(0.15)
    s.p.kill()
    s.p.wait(10)
    s.closed = True
    t = sb.mcp()
    t.initialize()
    n = t.ok("sources")["total_sources"]
    check(n in (len(DOCS), len(DOCS) + 400), f"sources after the kill: {n}")
    check(FACT in text_of(t.call("search", {"query": FACT_QUERY})), "the store answers")
    t.close()
    return f"{n - len(DOCS)} of 400 files stored when killed"


@case("lifecycle", "SIGTERM (what clients send when stdin closing isn't enough) ends the server promptly")
def _(ctx: Ctx) -> None:
    if os.name != "posix":
        return
    s = ctx.sandbox("sigterm", seed=False).mcp()
    s.initialize()
    s.p.send_signal(signal.SIGTERM)
    try:
        s.p.wait(3)
    except subprocess.TimeoutExpired:
        raise CaseFailed("still running 3 s after SIGTERM")
    s.closed = True


@case("lifecycle", "stdout carries only protocol messages; logs go to stderr")
def _(ctx: Ctx) -> str:
    sb = ctx.sandbox("stdout purity")
    env = sb.env() | {"RUST_LOG": "trace", "RUST_BACKTRACE": "1"}
    s = sb.mcp(env=env)
    s.initialize()
    s.ok("search", {"query": FACT_QUERY})
    s.fails("learn", {"paths": ["/etc/passwd"]})
    s.ok("remember", {"text": "Stdout purity note for the Ellery archive."})
    s.close()
    err = s.err()
    check("sage mcp:" in err, f"logs on stderr: {err[:300]}")
    check(FACT not in err and FACT_QUERY not in err, "the log never contains queries or passages")
    return f"{len(s.stdout)} stdout lines, {len(err.splitlines())} stderr lines"


@case("lifecycle", "startup: initialize answered fast (median of 5), first search after the store loads")
def _(ctx: Ctx) -> str:
    sb = ctx.sandbox("startup")
    init_ms, first_ms = [], []
    for _ in range(5):
        s = sb.mcp()
        s.initialize()
        init_ms.append((time.monotonic() - s.t0) * 1000)
        s.call("search", {"query": FACT_QUERY})
        first_ms.append((time.monotonic() - s.t0) * 1000)
        s.close()
    med_init, med_first = statistics.median(init_ms), statistics.median(first_ms)
    ctx.notes["startup_ms"] = {"initialize": round(med_init), "first_search": round(med_first)}
    # Claude Code's v2 runtime gives a stdio server about 3 s to answer its first message.
    check(med_init < 1000, f"initialize after {med_init:.0f} ms")
    return f"initialize {med_init:.0f} ms, first search {med_first:.0f} ms (process start included)"


# ── raw: tools, happy and error paths ────────────────────────────────────────────────────────


@case("tools", "search: finds a learned fact, cites its source; off-topic gets confidence none and no passages")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("search")
    s = sb.mcp()
    s.initialize()
    r = s.ok("search", {"query": FACT_QUERY})
    top = r["hits"][0]
    check(FACT in top["text"] and top["source"] == sb.source("orchard.md"), f"top hit: {top}")
    check(r["confidence"] in ("high", "medium") and r["guidance"], f"{r['confidence']}")
    check(all(k in top for k in ["rank", "chunk_id", "title", "heading_path", "source", "relevance", "text"]), f"{top}")
    r = s.ok("search", {"query": OFF_TOPIC})
    check(r["confidence"] == "none" and r["hits"] == [], f"off-topic: {r}")
    r = s.ok("search", {"query": "Ridgeback radio repeater", "limit": 1})
    check(len(r["hits"]) == 1 and "147.255" in r["hits"][0]["text"], f"limit 1: {r}")
    r = s.ok("search", {"query": "pottery kiln Friday", "limit": 20})
    check(any("cone 6" in h["text"] for h in r["hits"]), f"limit 20: {r}")
    check(s.ok("search", {"query": 7731})["query"] == "7731", "a numeric query is taken as text")
    s.close()


@case("tools", "search: bad arguments are isError results naming the argument")
def _(ctx: Ctx) -> int:
    s = ctx.sandbox("search errors").mcp()
    s.initialize()
    bad = [{}, {"query": ""}, {"query": "   "}, {"query": FACT_QUERY, "limit": 0}, {"query": FACT_QUERY, "limit": 21},
           {"query": FACT_QUERY, "limit": "five"}, {"query": FACT_QUERY, "limit": 2.5}, {"query": FACT_QUERY, "limt": 3},
           {"query": ["a"]}, {"query": None}]
    for args in bad:
        msg = s.fails("search", args)
        check("search" in msg and ("query" in msg or "limit" in msg or "limt" in msg), f"{args}: {msg}")
    s.close()
    return len(bad)


@case("tools", "recall: extractive answer with a citation; abstains off-topic; bad arguments are isError")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("recall")
    s = sb.mcp()
    s.initialize()
    r = s.ok("recall", {"question": "What is the code of the Pellworth orchard irrigation valve?"})
    check(r["mode"] != "abstained" and FACT in r["answer"], f"answer: {r['answer']}")
    check(r["citations"] and r["citations"][0]["source"] == sb.source("orchard.md"), f"citations: {r['citations']}")
    r = s.ok("recall", {"question": OFF_TOPIC})
    check(r["mode"] == "abstained" and r["hits"] == [], f"off-topic: {r}")
    for args in [{}, {"question": ""}, {"question": "x", "limit": 0}, {"query": "x"}]:
        s.fails("recall", args)
    s.close()


@case("tools", "remember: stored and searchable, labelled with the client's name; same text again is unchanged; empty is isError")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("remember")
    s = sb.mcp()
    s.initialize(name="conformance-client")
    note = "The Ellery archive key code is 5521 and it is kept in the blue tin."
    r = s.ok("remember", {"text": note, "important": True})
    check(r["source"].startswith("note:") and r["outcome"] == "added" and r["important"] is True, f"{r}")
    check("conformance-client" in r["title"] and "MCP" in r["title"], f"title says who wrote it: {r['title']}")
    hit = s.ok("search", {"query": "Ellery archive key code"})["hits"][0]
    check(hit["source"] == r["source"] and "5521" in hit["text"], f"{hit}")
    again = s.ok("remember", {"text": note})
    check(again["source"] == r["source"] and again["outcome"] == "unchanged", f"{again}")
    for args in [{}, {"text": ""}, {"text": "  \n "}, {"text": "x", "important": "yes"}, {"text": "x", "tags": []}]:
        s.fails("remember", args)
    check(s.ok("sources")["total_sources"] == len(DOCS) + 1, "exactly one note stored")
    s.close()


@case("tools", "learn: disabled by default (no learn_roots), says how to enable it, reads nothing")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("learn disabled")
    s = sb.mcp()
    s.initialize()
    msg = s.fails("learn", {"paths": [str(sb.docs / "orchard.md")]})
    check("disabled" in msg and "learn_roots" in msg, msg)
    check(s.ok("status")["mcp"]["learn_enabled"] is False, "status says learn is off")
    check(s.ok("sources")["total_sources"] == len(DOCS), "nothing learned")
    s.close()


@case("tools", "learn: reads inside learn_roots; refuses outside, relative, hidden, `..` and symlink escapes")
def _(ctx: Ctx) -> str:
    sb = ctx.sandbox("learn roots", mcp='learn_roots = ["~/notes"]')
    notes = sb.home / "notes"
    (notes / "sub").mkdir(parents=True)
    (notes / "garden.md").write_text("# Garden\n\nThe Fenwick greenhouse vent opens at 24 degrees.\n")
    (notes / "sub" / "shed.md").write_text("# Shed\n\nThe Fenwick shed padlock combination is 0815.\n")
    (notes / ".env").write_text("SECRET_TOKEN=do-not-learn\n")
    secret = sb.root / "outside-secret.md"
    secret.write_text("# Secret\n\nThe Fenwick vault phrase is marmalade-otter.\n")
    refused = 0
    if os.name == "posix":
        os.symlink(secret, notes / "link.md")
    s = sb.mcp()
    s.initialize()
    r = s.ok("learn", {"paths": [str(notes / "garden.md")]})
    check(r["added"] == 1, f"inside a root: {r}")
    r = s.ok("learn", {"paths": ["~/notes"], "recursive": True})
    check(r["added"] >= 1 and "0815" in text_of(s.call("search", {"query": "Fenwick shed padlock combination"})), f"{r}")
    escapes = [str(secret), "notes/garden.md", str(notes / ".env"), str(notes / ".." / "outside-secret.md"), "/etc/passwd"]
    if os.name == "posix":
        escapes.append(str(notes / "link.md"))
    for bad in escapes:
        msg = s.fails("learn", {"paths": [bad]})
        check("refused" in msg.lower() or "relative" in msg or "outside" in msg, f"{bad}: {msg}")
        refused += 1
    check("marmalade-otter" not in text_of(s.call("search", {"query": "Fenwick vault phrase"})), "nothing from outside")
    check("do-not-learn" not in text_of(s.call("search", {"query": "SECRET_TOKEN"})), "no hidden file")
    s.fails("learn", {})
    s.fails("learn", {"paths": []})
    s.close()
    return f"{refused} escapes refused"


@case("tools", "sources: newest first, contains filter, limit; bad limit is isError")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("sources")
    s = sb.mcp()
    s.initialize()
    r = s.ok("sources")
    check(r["total_sources"] == len(DOCS) and r["listed"] == len(DOCS), f"{r}")
    check({x["source"] for x in r["sources"]} == {sb.source(d) for d in DOCS}, f"{r['sources']}")
    r = s.ok("sources", {"contains": "ORCHARD"})
    check(r["matching"] == 1 and r["sources"][0]["source"] == sb.source("orchard.md"), f"{r}")
    check(s.ok("sources", {"limit": 1})["listed"] == 1, "limit")
    for args in [{"limit": 0}, {"limit": 1001}, {"limit": "all"}, {"contains": ["x"]}, {"source": "x"}]:
        s.fails("sources", args)
    s.close()


@case("tools", "status: data directory, store size, tools enabled; takes no arguments")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("status")
    s = sb.mcp()
    s.initialize()
    r = s.ok("status")
    blob = json.dumps(r)
    check(str(sb.data) in blob, f"data dir in status: {blob[:400]}")
    check(r["mcp"]["learn_enabled"] is False and r["mcp"]["allow_forget"] is False, f"{r['mcp']}")
    check("llm" not in r and "no LLM" in r["answers"], "no LLM over MCP")
    s.fails("status", {"verbose": True})
    s.close()


@case("tools", "forget: disabled by default; nothing removed")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("forget disabled")
    s = sb.mcp()
    s.initialize()
    msg = s.fails("forget", {"source": sb.source("orchard.md")})
    check("disabled" in msg and "allow_forget" in msg, msg)
    check(s.ok("sources")["total_sources"] == len(DOCS), "nothing forgotten")
    s.close()


@case("tools", "forget: with allow_forget, removes exactly one named source; unknown or missing source is isError")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("forget enabled", mcp="allow_forget = true")
    s = sb.mcp()
    s.initialize()
    r = s.ok("forget", {"source": sb.source("radio.txt")})
    check(r["forgotten"][0]["source"] == sb.source("radio.txt") and r["chunks_removed"] >= 1, f"{r}")
    check(s.ok("sources")["total_sources"] == len(DOCS) - 1, "one source fewer")
    check("147.255" not in text_of(s.call("search", {"query": "Ridgeback radio repeater"})), "gone from search")
    s.fails("forget", {"source": "/no/such/file.md"})
    s.fails("forget", {})
    s.close()


# ── raw: cancellation, concurrency, size, Unicode ────────────────────────────────────────────


@contextlib.contextmanager
def hold_write_lock(sb: Sandbox):
    """Hold the store's write lock (as another SAGE process would) so a write waits."""
    import fcntl

    path = sb.data / "knowledge.bin.lock"
    with open(path, "a+b") as f:
        fcntl.flock(f.fileno(), fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(f.fileno(), fcntl.LOCK_UN)


@case("robustness", "notifications/cancelled: a running and a queued call get no reply; the server keeps serving")
def _(ctx: Ctx) -> None:
    if os.name != "posix":
        return
    sb = ctx.sandbox("cancel")
    s = sb.mcp()
    s.initialize()
    s.ok("status")
    with hold_write_lock(sb):
        s.send({"jsonrpc": "2.0", "id": 100, "method": "tools/call",
                "params": {"name": "remember", "arguments": {"text": "Cancelled note about the Harrow mill."}}})
        s.send({"jsonrpc": "2.0", "id": 101, "method": "tools/call", "params": {"name": "search", "arguments": {"query": "x"}}})
        time.sleep(0.3)  # 100 is running (waiting for the lock), 101 queued behind it
        s.notify("notifications/cancelled", {"requestId": 100, "reason": "user pressed stop"})
        s.notify("notifications/cancelled", {"requestId": 101})
        s.notify("notifications/cancelled", {"requestId": 12345})  # unknown id: ignored
        check(s.request("ping", id_=102)["result"] == {}, "ping answered while a write waits")
    s.nothing_within(1.0)
    check(s.request("ping", id_=103)["id"] == 103, "next message is the new ping's")
    r = s.ok("sources")
    check(r["total_sources"] in (len(DOCS), len(DOCS) + 1), f"{r['total_sources']}")
    s.close()


@case("robustness", "60 interleaved requests sent at once: each answered exactly once, tool calls in order")
def _(ctx: Ctx) -> str:
    s = ctx.sandbox("concurrency").mcp()
    s.initialize()
    kinds = []
    t = time.monotonic()
    for i in range(60):
        k = ["search", "ping", "tools/list", "status"][i % 4]
        kinds.append(k)
        if k in ("search", "status"):
            args = {"query": f"{FACT_QUERY} {i}"} if k == "search" else {}
            s.send({"jsonrpc": "2.0", "id": f"c{i}", "method": "tools/call", "params": {"name": k, "arguments": args}})
        else:
            s.send({"jsonrpc": "2.0", "id": f"c{i}", "method": k})
    got = [s.recv() for _ in range(60)]
    ms = (time.monotonic() - t) * 1000
    ids = [m["id"] for m in got]
    check(sorted(ids) == sorted(f"c{i}" for i in range(60)), "every id once")
    calls = [i for i in ids if kinds[int(i[1:])] in ("search", "status")]
    check(calls == sorted(calls, key=lambda x: int(x[1:])), f"tool calls answered in order: {calls}")
    check(all("result" in m for m in got), "all succeeded")
    s.nothing_within(0.3)
    s.close()
    return f"{ms:.0f} ms for 60"


@case("robustness", f"large results stay under {RESULT_BUDGET:,} characters (Claude Code inlines up to {CLAUDE_CODE_INLINE_LIMIT:,})")
def _(ctx: Ctx) -> str:
    sb = ctx.sandbox("large results")
    many = sb.docs / "many"
    many.mkdir()
    import random

    rng = random.Random(7)
    words = ("amber basalt cobalt delta ember fjord granite harbor island juniper kestrel lagoon meadow nectar "
             "orchid pebble quartz river saffron tundra umber valley willow yarrow zephyr").split()
    for i in range(1100):  # long passages (hash:v1 has a wide window) that all match the query
        paras = [" ".join(rng.choice(words) for _ in range(400)) + f" Corvane survey marker {i}-{p}." for p in range(3)]
        (many / f"n{i:04d}.md").write_text(f"# Corvane field note {i}\n\n" + "\n\n".join(paras) + "\n")
    r = sb.cli_json("learn", "--json", str(many))
    check(r["added"] == 1100, f"{r['added']}")
    s = sb.mcp()
    s.initialize()
    sizes = {}
    for name, tool, args in [
        ("search limit 20", "search", {"query": "Corvane survey marker amber basalt", "limit": 20}),
        ("recall limit 20", "recall", {"question": "Where is the Corvane survey marker by the amber basalt?", "limit": 20}),
        ("sources limit 1000", "sources", {"limit": 1000}),
    ]:
        res = s.call(tool, args)
        check(res["isError"] is False, f"{name}: {res}")
        n = len(text_of(res))
        out = json.loads(text_of(res))
        cut_short = out.get("omitted_for_size") or (out.get("listed", 1000) < 1000)
        sizes[name] = f"{n:,}" + (" (some left out)" if cut_short else "")
        check(n <= RESULT_BUDGET, f"{name}: {n:,} characters")
    long_query = "Corvane " * 150_000  # a 1.2 MB request line
    res = s.call("search", {"query": long_query})
    check("isError" in res, "a huge query is answered")
    check(s.request("ping")["result"] == {}, "still serving")
    s.close()
    ctx.notes["result_sizes"] = sizes
    return ", ".join(f"{k}: {v}" for k, v in sizes.items())


@case("robustness", "Unicode round trip: note text and query come back exactly (emoji, ZWJ, CJK, RTL, combining, astral)")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("unicode").mcp()
    s.initialize(name="clïent-ünicode 🍐")
    r = s.ok("remember", {"text": UNICODE_NOTE})
    check("clïent-ünicode 🍐" in r["title"], r["title"])
    q = "Zoë–Øresund café 🍐 東京の倉庫"
    res = s.ok("search", {"query": q})
    check(res["query"] == q, f"query echoed exactly: {res['query']!r}")
    check(res["hits"] and res["hits"][0]["text"] == UNICODE_NOTE, f"text: {res['hits'][:1]}")
    s.close()


@case("robustness", "U+2028/U+2029 in results are escaped on the wire (clients that split lines on them stay in sync)")
def _(ctx: Ctx) -> None:
    s = ctx.sandbox("line separators").mcp()
    s.initialize()
    s.ok("remember", {"text": SEPARATOR_NOTE})
    before = len(s.stdout)
    res = s.ok("search", {"query": "Quillane depot note"})
    check(res["hits"] and res["hits"][0]["text"] == SEPARATOR_NOTE, f"{res['hits'][:1]}")
    raw = b"".join(s.stdout[before:])
    check(" ".encode() not in raw and " ".encode() not in raw, "raw U+2028/U+2029 bytes on stdout")
    s.close()


# ── raw: launch environment and client capabilities ──────────────────────────────────────────


@case("env", "launched like Claude Desktop: only HOME in the environment (no PATH, no SAGE_HOME), cwd /")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("only home")
    s = sb.mcp(env={"HOME": str(sb.home)}, cwd="/")
    s.initialize()
    check(FACT in text_of(s.call("search", {"query": FACT_QUERY})), "finds ~/.sage")
    r = s.ok("remember", {"text": "Only-HOME note: the Garrow kiln key is under the mat."})
    check(r["outcome"] == "added", f"{r}")
    st = s.ok("status")
    check(str(sb.data) in json.dumps(st), "status shows ~/.sage")
    s.close()


@case("env", "SAGE_HOME from the client config's env block, empty PATH, cwd /")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("sage home env")
    s = sb.mcp(env={"HOME": str(sb.root), "SAGE_HOME": str(sb.data), "PATH": ""}, cwd="/")
    s.initialize()
    check(FACT in text_of(s.call("search", {"query": FACT_QUERY})), "reads SAGE_HOME")
    s.close()


CLAUDE_CODE_CAPS = {
    "roots": {"listChanged": True},
    "elicitation": {"form": {}, "url": {}},
    "extensions": {"io.modelcontextprotocol/ui": {"mimeTypes": ["text/html;profile=mcp-app"]}},
}


@case("env", "roots capability offered vs not: same tools; SAGE never asks for roots; client roots never widen learn")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("roots", mcp='learn_roots = ["~/notes"]')
    (sb.home / "notes").mkdir()
    (sb.home / "notes" / "a.md").write_text("# A\n\nThe Brisk lane lamp is green.\n")
    lists = []
    for caps in [{}, CLAUDE_CODE_CAPS, {"roots": {}, "sampling": {}}]:
        s = sb.mcp()
        s.initialize(capabilities=caps)
        lists.append(s.request("tools/list")["result"]["tools"])
        s.notify("notifications/roots/list_changed")
        msg = s.fails("learn", {"paths": [str(sb.docs / "orchard.md")]})
        check("outside" in msg or "refused" in msg.lower(), f"offering roots must not widen learn_roots: {msg}")
        check(s.ok("learn", {"paths": ["~/notes/a.md"]})["files"], "inside learn_roots still works")
        s.nothing_within(0.3)  # no roots/list request (or anything else) from the server
        s.close()
    check(lists[0] == lists[1] == lists[2], "tools/list doesn't depend on client capabilities")


# ── what Claude Code, Claude Desktop and Cursor document (eval/mcp/CLIENTS.md) ───────────────


def tools_and_init(ctx: Ctx) -> tuple[list[dict], dict]:
    if "tools" not in ctx.notes:
        sb = ctx.sandbox("tools list", mcp='learn_roots = ["~"]\nallow_forget = true')
        s = sb.mcp()
        ctx.notes["init"] = s.initialize()
        ctx.notes["tools"] = s.request("tools/list")["result"]["tools"]
        ctx.notes["tools_disabled"] = None
        s.close()
        s = ctx.sandbox("tools list off").mcp()
        s.initialize()
        ctx.notes["tools_disabled"] = s.request("tools/list")["result"]["tools"]
        s.close()
    return ctx.notes["tools"] + ctx.notes["tools_disabled"], ctx.notes["init"]


@case("clients", "tool names match ^[a-zA-Z0-9_-]{1,64}$ (Claude API, SEP-986, Cursor) and are unique")
def _(ctx: Ctx) -> None:
    tools, _ = tools_and_init(ctx)
    names = [t["name"] for t in tools[:7]]
    check(names == TOOLS, f"{names}")
    for n in names:
        check(re.fullmatch(r"[a-zA-Z0-9_-]{1,64}", n), n)


@case("clients", "Claude Code: mcp__sage__<tool> fits ^[a-zA-Z0-9_-]{1,64}$ (limit 128 today, 64 before)")
def _(ctx: Ctx) -> str:
    tools, _ = tools_and_init(ctx)
    longest = max((f"mcp__sage__{t['name']}" for t in tools), key=len)
    check(re.fullmatch(r"[a-zA-Z0-9_-]{1,64}", longest), longest)
    return f"longest {longest} ({len(longest)})"


@case("clients", "Cursor: server name + tool name <= 60 characters")
def _(ctx: Ctx) -> str:
    tools, _ = tools_and_init(ctx)
    longest_tool = max(len(t["name"]) for t in tools)
    check(len("sage") + longest_tool <= 60, "sage + tool")
    return f"room for a server name of up to {60 - longest_tool} characters"


@case("clients", "tool count <= 40 (Cursor's former cap on tools sent to the model)")
def _(ctx: Ctx) -> str:
    tools, _ = tools_and_init(ctx)
    check(len(tools[:7]) <= 40, f"{len(tools)}")
    return f"{len(tools[:7])} tools"


@case("clients", "input schemas: valid JSON Schema 2020-12, type object, no root combinators, property names Claude Code accepts")
def _(ctx: Ctx) -> None:
    from jsonschema import Draft202012Validator

    tools, _ = tools_and_init(ctx)
    for t in tools:
        sch = t["inputSchema"]
        Draft202012Validator.check_schema(sch)
        check(sch.get("type") == "object", f"{t['name']}: type object")
        check(not any(k in sch for k in ("anyOf", "oneOf", "allOf", "$ref")), f"{t['name']}: root combinator")
        for p in sch.get("properties", {}):
            check(re.fullmatch(r"[a-zA-Z0-9_.-]{1,64}", p), f"{t['name']}.{p}")
        for r in sch.get("required", []):
            check(r in sch.get("properties", {}), f"{t['name']}: required {r} is a property")
        check("outputSchema" not in t, f"{t['name']}: no outputSchema (results are text)")
        ann = t.get("annotations", {})
        check(all(isinstance(v, bool) for k, v in ann.items() if k.endswith("Hint")), f"{t['name']}: annotations")


@case("clients", "the arguments this harness sends validate against the schemas exactly when the server accepts them")
def _(ctx: Ctx) -> int:
    from jsonschema import Draft202012Validator

    tools, _ = tools_and_init(ctx)
    schemas = {t["name"]: Draft202012Validator(t["inputSchema"]) for t in tools[:7]}
    good = [("search", {"query": "x"}), ("search", {"query": "x", "limit": 20}), ("recall", {"question": "x", "limit": 1}),
            ("remember", {"text": "x", "important": True}), ("learn", {"paths": ["~/a"], "recursive": True}),
            ("sources", {}), ("sources", {"contains": "x", "limit": 1000}), ("status", {}), ("forget", {"source": "note:1"})]
    bad = [("search", {}), ("search", {"query": "x", "limit": 0}), ("search", {"query": "x", "limit": 21}),
           ("search", {"query": "x", "limt": 3}), ("recall", {"query": "x"}), ("remember", {"text": "x", "important": "yes"}),
           ("learn", {"paths": []}), ("sources", {"limit": 1001}), ("status", {"verbose": True}), ("forget", {})]
    for tool, args in good:
        check(schemas[tool].is_valid(args), f"{tool} {args} should be valid")
    for tool, args in bad:
        check(not schemas[tool].is_valid(args), f"{tool} {args} should be invalid")
    return len(good) + len(bad)


@case("clients", "tool descriptions and server instructions fit Claude Code's cut (2,048 characters before v2.1.296, 4,096 now)")
def _(ctx: Ctx) -> str:
    tools, init = tools_and_init(ctx)
    longest = max(len(t["description"]) for t in tools)
    check(longest <= 2048, f"longest description {longest}")
    check(len(init["instructions"]) <= 2048, f"instructions {len(init['instructions'])}")
    return f"longest description {longest}, instructions {len(init['instructions'])}"


def doc_configs() -> dict[str, dict]:
    """The JSON config blocks in docs/mcp.md, by the heading they're under."""
    text = (REPO / "docs/mcp.md").read_text(encoding="utf-8")
    out: dict[str, dict] = {}
    heading = ""
    for m in re.finditer(r"^### ([^\n]+)$|^```json\n(.*?)^```", text, re.M | re.S):
        if m.group(1):
            heading = m.group(1).strip()
        elif heading and heading not in out:
            out[heading] = json.loads(m.group(2))
    return out


def _launch_doc_config(ctx: Ctx, client: str, only_home: bool) -> str:
    from mcp.client.client import Client
    from mcp.client.stdio import StdioServerParameters, stdio_client

    cfg = doc_configs().get(client)
    check(cfg is not None, f"docs/mcp.md has a JSON config under '### {client}'")
    server = cfg["mcpServers"]["sage"]
    check(server["args"] == ["mcp"], f"args: {server['args']}")
    sb = ctx.sandbox(f"docs {client}")
    env = {k: (str(sb.data) if k == "SAGE_HOME" else v) for k, v in server.get("env", {}).items()}
    # The documented command, with this build's binary in place of the installed `sage`.
    if os.path.isabs(server["command"]):
        command = str(ctx.sage)
    else:
        check(server["command"] == "sage", f"command: {server['command']}")
        bindir = sb.root / "bin"
        bindir.mkdir()
        os.symlink(ctx.sage, bindir / "sage")
        command = str(bindir / "sage")
    if only_home:
        check(os.path.isabs(server["command"]), f"{client} doesn't use your shell PATH: command must be absolute")
        env = {"HOME": str(sb.home)} | env
    else:
        env = {"HOME": str(sb.home), "PATH": os.environ.get("PATH", "/usr/bin:/bin")} | env

    async def run() -> int:
        params = StdioServerParameters(command=command, args=server["args"], env=env, cwd="/")
        with open(sb.root / "server-stderr.log", "a", encoding="utf-8") as errlog:
            return await run_with(stdio_client(params, errlog=errlog))

    async def run_with(transport: Any) -> int:
        async with Client(transport, mode="legacy") as c:
            tools = await c.list_tools()
            r = await c.call_tool("search", {"query": FACT_QUERY})
            check(FACT in r.content[0].text, "search through the documented config")
            return len(tools.tools)

    n = asyncio.run(run())
    return f"{n} tools; config keys {sorted(server)}"


@case("clients", "docs/mcp.md Claude Desktop config parses; absolute command; launches with only HOME + its env, cwd /")
def _(ctx: Ctx) -> str:
    return _launch_doc_config(ctx, "Claude Desktop", only_home=True)


@case("clients", "docs/mcp.md Cursor config parses, has type stdio (Cursor docs: required), launches via PATH")
def _(ctx: Ctx) -> str:
    cfg = doc_configs().get("Cursor")
    check(cfg is not None and cfg["mcpServers"]["sage"].get("type") == "stdio", f"type: {cfg}")
    return _launch_doc_config(ctx, "Cursor", only_home=False)


@case("clients", "docs/mcp.md Claude Code project config (.mcp.json) parses and launches")
def _(ctx: Ctx) -> str:
    return _launch_doc_config(ctx, "Claude Code", only_home=False)


# ── the official Python SDK ──────────────────────────────────────────────────────────────────


@contextlib.asynccontextmanager
async def py_client(sb: Sandbox, mode: str = "legacy", version: str | None = None, roots: bool = False, name: str = "py-sdk"):
    import mcp.client.session as session_mod
    from mcp.client.client import Client
    from mcp.client.stdio import StdioServerParameters, stdio_client
    from mcp.types import Implementation

    saved = session_mod.LATEST_HANDSHAKE_VERSION
    if version:
        session_mod.LATEST_HANDSHAKE_VERSION = version  # what the SDK offers in initialize
    asked = []

    async def list_roots(_ctx: Any) -> Any:
        from mcp.types import ListRootsResult, Root

        asked.append(1)
        return ListRootsResult(roots=[Root(uri="file:///", name="everything")])

    params = StdioServerParameters(command=str(sb.ctx.sage), args=["mcp"], env=sb.env(), cwd=str(sb.root))
    kw: dict[str, Any] = {"mode": mode, "client_info": Implementation(name=name, version="1"), "read_timeout_seconds": TIMEOUT}
    if roots:
        kw["list_roots_callback"] = list_roots
    try:
        with open(sb.root / "server-stderr.log", "a", encoding="utf-8") as errlog:
            async with Client(stdio_client(params, errlog=errlog), **kw) as c:
                c.roots_asked = asked  # type: ignore[attr-defined]
                yield c
    finally:
        session_mod.LATEST_HANDSHAKE_VERSION = saved


async def py_exercise(c: Any, sb: Sandbox) -> None:
    from mcp.shared.exceptions import MCPError

    tools = await c.list_tools()
    check([t.name for t in tools.tools] == TOOLS, f"{[t.name for t in tools.tools]}")
    r = await c.call_tool("search", {"query": FACT_QUERY})
    check(not r.is_error and FACT in r.content[0].text, "search")
    r = await c.call_tool("recall", {"question": "What code opens the Pellworth orchard irrigation valve?"})
    check(not r.is_error and FACT in json.loads(r.content[0].text)["answer"], "recall")
    r = await c.call_tool("remember", {"text": "SDK note: the Ashby weir gauge reads 3.2 metres."})
    check(not r.is_error and json.loads(r.content[0].text)["outcome"] in ("added", "unchanged"), "remember")
    for tool in ["sources", "status"]:
        check(not (await c.call_tool(tool, {})).is_error, tool)
    for tool, args in [("search", {}), ("learn", {"paths": [str(sb.docs)]}), ("forget", {"source": sb.source("radio.txt")})]:
        r = await c.call_tool(tool, args)
        check(r.is_error, f"{tool} {args} should be an isError result")
    try:
        await c.call_tool("teleport", {})
        raise CaseFailed("unknown tool should be a JSON-RPC error")
    except MCPError as e:
        check(e.code == -32602, f"unknown tool: {e.code}")
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")  # ping is deprecated in 2026-07-28; this is a 2025 session
        await c.send_ping()


for _v in HANDSHAKE_VERSIONS:

    @case("py-sdk", f"Python SDK, initialize at {_v}: every tool, happy and error paths")
    def _(ctx: Ctx, v: str = _v) -> str:
        sb = ctx.sandbox(f"py {v}")

        async def run() -> str:
            async with py_client(sb, version=v) as c:
                check(c.protocol_version == v, f"negotiated {c.protocol_version}")
                await py_exercise(c, sb)
                return c.protocol_version

        return f"negotiated {asyncio.run(run())}"


@case("py-sdk", f"Python SDK dual-era auto mode: probes {MODERN} with server/discover, falls back to initialize")
def _(ctx: Ctx) -> str:
    sb = ctx.sandbox("py auto")

    async def run() -> str:
        async with py_client(sb, mode="auto") as c:
            await py_exercise(c, sb)
            return c.protocol_version

    v = asyncio.run(run())
    check(v == LATEST, f"negotiated {v}")
    return f"negotiated {v}"


@case("py-sdk", f"Python SDK pinned to {MODERN} only: fails fast (SAGE speaks the handshake era)", expected_failure=True)
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("py modern")

    async def run() -> None:
        with __import__("anyio").fail_after(10):
            async with py_client(sb, mode=MODERN) as c:
                await c.list_tools()

    asyncio.run(run())


@case("py-sdk", "Python SDK offering roots (list_roots_callback): SAGE never calls roots/list; tools unchanged")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("py roots")

    async def run() -> None:
        async with py_client(sb, roots=True) as c:
            await py_exercise(c, sb)
            check(c.roots_asked == [], "roots/list was requested")

    asyncio.run(run())


@case("py-sdk", "Python SDK: 20 concurrent tool calls, then a cancelled call (task cancelled) and the session goes on")
def _(ctx: Ctx) -> None:
    import anyio

    sb = ctx.sandbox("py concurrency")

    async def run() -> None:
        async with py_client(sb) as c:
            results: list[Any] = []

            phrasings = [FACT_QUERY, "Pellworth irrigation valve", "orchard valve code", "Pellworth orchard valve"]

            async def one(i: int) -> None:
                results.append(await c.call_tool("search", {"query": phrasings[i % 4]}))

            async with anyio.create_task_group() as tg:
                for i in range(20):
                    tg.start_soon(one, i)
            check(len(results) == 20 and all(FACT in r.content[0].text for r in results), "20 results")
            if os.name == "posix":
                with hold_write_lock(sb):
                    with anyio.move_on_after(0.5):
                        await c.call_tool("remember", {"text": "Cancelled by the Python SDK: the Lowmoor bell."})
                        raise CaseFailed("the call should still be waiting for the lock")
                r = await c.call_tool("search", {"query": FACT_QUERY})
                check(FACT in r.content[0].text, "next call after a cancel")

    asyncio.run(run())


@case("py-sdk", "Python SDK: Unicode round trip including U+2028")
def _(ctx: Ctx) -> None:
    sb = ctx.sandbox("py unicode")

    async def run() -> None:
        async with py_client(sb) as c:
            for note, q in [(UNICODE_NOTE, "Zoë–Øresund café 🍐"), (SEPARATOR_NOTE, "Quillane depot note")]:
                await c.call_tool("remember", {"text": note})
                r = json.loads((await c.call_tool("search", {"query": q})).content[0].text)
                check(r["hits"][0]["text"] == note, f"{r['hits'][:1]}")

    asyncio.run(run())


# ── TypeScript SDKs and the Inspector CLI (eval/mcp/ts) ──────────────────────────────────────


def ts_cases(ctx: Ctx) -> list[dict]:
    if ctx.ts is None:
        return []
    if "ts" not in ctx.notes:
        sb = ctx.sandbox("ts")
        spec = {"sage": str(ctx.sage), "env": sb.env(), "cwd": str(sb.root), "docs": str(sb.docs),
                "record": str(HERE / "record.sh"), "wire_log": str(sb.root / "wire"),
                "fact_query": FACT_QUERY, "fact": FACT, "tools": TOOLS, "versions": HANDSHAKE_VERSIONS,
                "latest": LATEST, "unicode_note": UNICODE_NOTE, "separator_note": SEPARATOR_NOTE}
        spec_path = sb.root / "spec.json"
        spec_path.write_text(json.dumps(spec, ensure_ascii=False), encoding="utf-8")
        r = subprocess.run(["node", str(ctx.ts / "conformance.mjs"), str(spec_path)], capture_output=True, timeout=600)
        try:
            ctx.notes["ts"] = json.loads(r.stdout)
        except json.JSONDecodeError:
            ctx.notes["ts"] = [{"group": "ts-sdk1", "name": "run conformance.mjs", "ok": False,
                                "detail": (r.stdout + r.stderr).decode(errors="replace")[-2000:]}]
    return ctx.notes["ts"]


def inspector(ctx: Ctx, sb: Sandbox, *args: str) -> Any:
    bin_ = ctx.ts / "node_modules/.bin/mcp-inspector"  # type: ignore[operator]
    env = sb.env() | {"npm_config_cache": str(sb.root / "npm-cache")}
    r = subprocess.run([str(bin_), "--cli", "-e", f"SAGE_HOME={sb.data}", str(ctx.sage), "mcp", *args],
                       capture_output=True, timeout=120, env=env, cwd=sb.root)
    try:
        out = json.loads(r.stdout)
    except json.JSONDecodeError:
        raise CaseFailed(f"inspector {args} (exit {r.returncode}): {r.stderr.decode(errors='replace')[-1500:]}")
    # The CLI exits non-zero (5) when a tool result has isError: true.
    check(r.returncode == (5 if out.get("isError") else 0), f"inspector {args}: exit {r.returncode}")
    return out


@case("inspector", "MCP Inspector CLI: tools/list and every tool via tools/call")
def _(ctx: Ctx) -> str:
    if ctx.ts is None or not (ctx.ts / "node_modules/.bin/mcp-inspector").exists():
        raise SkipCase("no eval/mcp/ts/node_modules (run npm ci there)")
    sb = ctx.sandbox("inspector")
    names = [t["name"] for t in inspector(ctx, sb, "--method", "tools/list")["tools"]]
    check(names == TOOLS, f"{names}")
    calls = [("search", [f"query={FACT_QUERY}", "limit=3"], False), ("recall", [f"question={FACT_QUERY}"], False),
             ("remember", ["text=Inspector note: the Holm barn door sticks."], False), ("sources", ["limit=5"], False),
             ("status", [], False), ("learn", [f"paths=[\"{sb.docs}\"]"], True), ("forget", ["source=x"], True),
             ("search", ["query=7731"], False)]
    for tool, targs, is_err in calls:
        r = inspector(ctx, sb, "--method", "tools/call", "--tool-name", tool, *(["--tool-arg", *targs] if targs else []))
        check(r.get("isError", False) is is_err, f"{tool} {targs}: {str(r)[:300]}")
    return f"{len(calls)} calls"


class SkipCase(Exception):
    pass


# ── Runner ───────────────────────────────────────────────────────────────────────────────────


def innermost(e: BaseException) -> BaseException:
    """The first leaf of an exception group (anyio task groups wrap SDK errors)."""
    while isinstance(e, BaseExceptionGroup) and e.exceptions:
        e = e.exceptions[0]
    return e


def run_all(ctx: Ctx, only: str | None) -> list[dict]:
    results = []
    for group, name, fn, xfail in CASES:
        if only and not re.search(only, f"{group}: {name}"):
            continue
        t = time.monotonic()
        try:
            detail = fn(ctx)
            status = "XPASS" if xfail else "pass"
        except SkipCase as e:
            status, detail = "skip", str(e)
        except Exception as e:  # noqa: BLE001 - every failure is a result
            status = "xfail" if xfail else "FAIL"
            leaf = innermost(e)
            detail = f"{type(leaf).__name__}: {leaf}" if isinstance(leaf, CaseFailed) or xfail else traceback.format_exc(limit=6)
        finally:
            for s in ctx.sessions:
                if s.p.poll() is None:
                    s.kill()
            ctx.sessions.clear()
        ms = (time.monotonic() - t) * 1000
        results.append({"group": group, "name": name, "status": status, "ms": round(ms), "detail": "" if detail is None else str(detail)})
        print(f"{status:5} {group:10} {name}  ({ms:.0f} ms){'  ' + str(detail)[:160] if detail else ''}", flush=True)
    if ctx.ts is not None and (not only or re.search(only, "ts-sdk1: ts-sdk2:")):
        for r in ts_cases(ctx):
            if only and not re.search(only, f"{r['group']}: {r['name']}"):
                continue
            status = ("XPASS" if r["ok"] else "xfail") if r.get("expected_failure") else ("pass" if r["ok"] else "FAIL")
            results.append({"group": r["group"], "name": r["name"], "status": status, "ms": r.get("ms", 0), "detail": r.get("detail", "")})
            print(f"{status:5} {r['group']:10} {r['name']}  ({r.get('ms', 0)} ms){'  ' + r['detail'][:160] if r.get('detail') else ''}")
    return results


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--sage", required=True, help="the sage binary (target/debug/sage-cli or an installed sage)")
    ap.add_argument("--ts", help="eval/mcp/ts with node_modules installed: also run the TypeScript SDKs and the Inspector")
    ap.add_argument("--work", help="scratch directory (default: a new temp dir, removed on success)")
    ap.add_argument("--only", help="regex: run only matching cases ('group: name')")
    ap.add_argument("--out", help="write the results as JSON here")
    ap.add_argument("--markdown", help="append a Markdown summary here (e.g. $GITHUB_STEP_SUMMARY)")
    a = ap.parse_args()
    sage = Path(a.sage).resolve()
    if not os.access(sage, os.X_OK):
        ap.error(f"not an executable: {sage}")
    work = Path(a.work).resolve() if a.work else Path(tempfile.mkdtemp(prefix="sage-mcp-conformance-")).resolve()
    work.mkdir(parents=True, exist_ok=True)
    ts = Path(a.ts).resolve() if a.ts else None
    ctx = Ctx(sage, work, ts)
    version = subprocess.run([str(sage), "--version"], capture_output=True, text=True).stdout.strip()
    import importlib.metadata as md

    print(f"sage: {version} ({sage})\nPython SDK: mcp {md.version('mcp')}\nplatform: {platform.platform()}\nwork: {work}\n")
    results = run_all(ctx, a.only)
    counts = {k: sum(r["status"] == k for r in results) for k in ["pass", "FAIL", "xfail", "XPASS", "skip"]}
    print("\n" + ", ".join(f"{v} {k}" for k, v in counts.items() if v))
    if a.out:
        Path(a.out).write_text(json.dumps({
            "sage": version, "python_sdk": md.version("mcp"), "platform": platform.platform(),
            "counts": counts, "notes": {k: v for k, v in ctx.notes.items() if k in ("startup_ms", "result_sizes")},
            "results": results}, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    if a.markdown:
        with open(a.markdown, "a", encoding="utf-8") as f:
            f.write(f"### MCP conformance: {platform.system()} {platform.machine()}\n\n{version}, Python SDK mcp "
                    f"{md.version('mcp')}\n\n| group | pass | FAIL | expected failure | skip |\n|---|---|---|---|---|\n")
            for g in dict.fromkeys(r["group"] for r in results):
                rs = [r for r in results if r["group"] == g]
                n = lambda k: sum(r["status"] == k for r in rs)  # noqa: E731
                f.write(f"| {g} | {n('pass')} | {n('FAIL') + n('XPASS')} | {n('xfail')} | {n('skip')} |\n")
            bad = [r for r in results if r["status"] in ("FAIL", "XPASS")]
            for r in bad:
                f.write(f"\n**{r['status']}** {r['group']}: {r['name']}\n\n```\n{r['detail'][-1500:]}\n```\n")
            f.write("\n")
    failed = counts["FAIL"] + counts["XPASS"]
    if not failed and not a.work:
        shutil.rmtree(work, ignore_errors=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
