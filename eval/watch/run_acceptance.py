#!/usr/bin/env python3
"""Black-box acceptance scenarios for `sage watch` (docs/WATCH_SPEC.md, eval/watch/ACCEPTANCE.md).

    python3 eval/watch/run_acceptance.py --bin target/release/sage-cli
    python3 eval/watch/run_acceptance.py --bin target/release/sage-cli --only run-live,url-basic
    python3 eval/watch/run_acceptance.py --list

Python 3 standard library only. Every scenario runs in its own sandbox: a new temp directory
holding SAGE_HOME, HOME, the XDG directories and HF_HOME, so nothing outside it is read or
written. Each store is started with the `hash:v1` embedder (no model, no network) and
`[llm] provider = "none"`. URL scenarios start their own HTTP server on 127.0.0.1. Proxy
variables are removed from the environment (one scenario sets them on purpose). Waits poll
with generous deadlines (--scale multiplies them); no oracle depends on a fixed sleep.

Prints one line per scenario, PASS / FAIL / SKIP with the reason, then a total. Exit code 1
if any scenario failed, 2 for a usage error.
"""

import argparse
import fcntl
import hashlib
import http.server
import json
import os
import random
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from collections import namedtuple

SCALE = 1.0
STRACE = None   # path to a working strace, or None
UNSHARE = None  # path to an `unshare` that can make a network namespace, or None
VERBOSE = False

Result = namedtuple("Result", "code out err args")


class Fail(Exception):
    pass


class Skip(Exception):
    pass


def check(cond, msg):
    if not cond:
        raise Fail(msg)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def wait_until(fn, timeout, what, interval=0.2):
    """Poll fn() until it returns something truthy (returned), or fail after timeout*SCALE s."""
    end = time.monotonic() + timeout * SCALE
    while True:
        value = fn()
        if value:
            return value
        if time.monotonic() > end:
            raise Fail(f"timed out after {timeout * SCALE:.0f}s waiting for {what}")
        time.sleep(interval)


def hold(fn, seconds, what, interval=0.2):
    """fn() must stay falsy for a window of `seconds` (a negative check, not a wait)."""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if fn():
            raise Fail(what)
        time.sleep(interval)


def brief(r):
    text = (r.err or "") + "\n" + (r.out or "")
    lines = [l.strip() for l in text.splitlines() if l.strip()]
    pick = next((l for l in lines if "error" in l.lower()), lines[0] if lines else "")
    msg = f"`sage {' '.join(r.args)}` exited {r.code}"
    return msg + (f": {pick[:300]}" if pick else "")


def tail(path, n=3):
    try:
        with open(path, errors="replace") as f:
            lines = [l.rstrip() for l in f if l.strip()]
        return " | ".join(lines[-n:])[:400]
    except OSError:
        return ""


def doc(title, *paras):
    return f"# {title}\n\n" + "\n\n".join(paras) + "\n"


def make_pdf(text):
    """A one-page PDF with `text` in an uncompressed content stream (pdf-extract reads it)."""
    content = ("BT /F1 12 Tf 72 720 Td (%s) Tj ET" % text).encode()
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, o in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for off in offsets:
        out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    return bytes(out)


PNG_BYTES = bytes.fromhex(
    "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c489"
    "0000000d4944415478da63f8cfc0f01f0005000201a0d8c1e50000000049454e44ae426082"
)

# ── Sandbox ──────────────────────────────────────────────────────────────────────────────────

DROP_ENV = {
    "SAGE_HOME", "OLLAMA_URL", "OLLAMA_HOST", "HF_ENDPOINT", "HF_HOME", "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME",
}
PROXY_VARS = ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy")


class Sandbox:
    def __init__(self, workroot, sid, binary):
        self.root = os.path.realpath(tempfile.mkdtemp(prefix=f"{sid}.", dir=workroot))
        self.bin = binary
        self.home = self.p("sage-home")
        self.user_home = self.p("home")
        self.data = self.p("data")
        for d in (self.home, self.user_home, self.data, self.p("cache"), self.p("config"),
                  self.p("share"), self.p("state"), self.p("seed")):
            os.makedirs(d, exist_ok=True)
        with open(os.path.join(self.home, "config.toml"), "w") as f:
            f.write('[llm]\nprovider = "none"\n')
        env = {k: v for k, v in os.environ.items()
               if k not in DROP_ENV and not k.lower().endswith("_proxy")}
        env.update(
            SAGE_HOME=self.home, HOME=self.user_home, XDG_CACHE_HOME=self.p("cache"),
            XDG_CONFIG_HOME=self.p("config"), XDG_DATA_HOME=self.p("share"),
            XDG_STATE_HOME=self.p("state"), HF_HOME=self.p("cache", "hf"), RUST_BACKTRACE="1",
            NO_COLOR="1",
        )
        self.env = env
        self.procs = []
        self.closers = []
        self.chmodded = []
        self.seed_source = None
        self.state_file = os.path.join(self.home, "watch", "state.json")

    def p(self, *parts):
        return os.path.join(self.root, *parts)

    def d(self, *parts):
        return os.path.join(self.data, *parts)

    # ── running sage ──

    def sage(self, *args, timeout=120, env=None, wrap=()):
        args = [str(a) for a in args]
        try:
            cp = subprocess.run(
                [*wrap, self.bin, *args], env=env or self.env, cwd=self.root,
                stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace",
                timeout=timeout * SCALE,
            )
        except subprocess.TimeoutExpired:
            raise Fail(f"`sage {' '.join(args)}` did not finish within {timeout * SCALE:.0f}s")
        return Result(cp.returncode, cp.stdout, cp.stderr, args)

    def ok(self, *args, **kw):
        r = self.sage(*args, **kw)
        check(r.code == 0, brief(r))
        return r

    def json(self, *args, **kw):
        r = self.ok(*args, **kw)
        try:
            return json.loads(r.out)
        except ValueError:
            raise Fail(f"`sage {' '.join(r.args)}` printed no JSON: {r.out[:200]!r}")

    def seed(self):
        """Start the store with the hash:v1 embedder (no model, no network) and one note
        outside every watched directory."""
        path = self.p("seed", "seed.md")
        with open(path, "w") as f:
            f.write(doc("Seed", "The seed note mentions wqseed00q and nothing else."))
        self.ok("learn", "--embedder", "hash:v1", path)
        self.seed_source = path
        return path

    # ── watch commands ──

    def add(self, target, *flags):
        v = self.json("watch", "add", target, *flags, "--json")
        check(isinstance(v, dict) and isinstance(v.get("id"), str),
              f"`watch add --json` printed no watch object: {str(v)[:200]}")
        return v

    def once(self, *flags, timeout=180, env=None, wrap=()):
        v = self.json("watch", "once", *flags, "--json", timeout=timeout, env=env, wrap=wrap)
        check(isinstance(v, dict) and isinstance(v.get("changes"), list),
              f"`watch once --json` printed no report with a 'changes' list: {str(v)[:200]}")
        return v

    def wlist(self):
        v = self.json("watch", "list", "--json")
        check(isinstance(v, dict) and isinstance(v.get("watches"), list),
              f"`watch list --json` has no 'watches' list: {str(v)[:200]}")
        return v

    def watch(self, wid):
        for w in self.wlist()["watches"]:
            if w.get("id") == wid:
                return w
        raise Fail(f"watch {wid} is not in `sage watch list --json`")

    def sources(self):
        v = self.json("sources", "--json")
        return {s["source"]: s for s in v.get("sources") or []}

    def under(self, root, srcs=None):
        srcs = self.sources() if srcs is None else srcs
        return {s for s in srcs if s.startswith(root.rstrip("/") + "/") or s == root}

    def hits(self, token, n=50):
        v = self.json("search", "--lexical-only", "--json", "-n", str(n), token)
        return [h for h in v.get("hits") or [] if token.lower() in (h.get("text") or "").lower()]

    def hit_sources(self, token):
        return {h.get("source") for h in self.hits(token)}

    def store_fp(self):
        out = []
        for name in ("knowledge.bin", "knowledge.log"):
            path = os.path.join(self.home, name)
            out.append(sha256_file(path) if os.path.exists(path) else None)
        return tuple(out)

    def status(self):
        return self.json("status", "--json")

    # ── files ──

    def write(self, rel, content):
        path = rel if os.path.isabs(rel) else self.d(rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        data = content.encode() if isinstance(content, str) else content
        with open(path, "wb") as f:
            f.write(data)
        return path

    def chmod(self, path, mode):
        self.chmodded.append(path)
        os.chmod(path, mode)

    # ── `sage watch run` ──

    def start_run(self, *flags, env=None, wrap=()):
        log = self.p(f"run-{len(self.procs)}.log")
        out = open(log, "wb")
        proc = subprocess.Popen([*wrap, self.bin, "watch", "run", *flags], env=env or self.env,
                                cwd=self.root, stdin=subprocess.DEVNULL, stdout=out,
                                stderr=subprocess.STDOUT)
        out.close()
        proc.logfile = log
        self.procs.append(proc)
        return proc

    def wait_running(self, proc, timeout=30):
        def running():
            if proc.poll() is not None:
                raise Fail(f"`sage watch run` exited {proc.returncode} at start: {tail(proc.logfile)}")
            return (self.wlist().get("watcher") or {}).get("running") is True
        wait_until(running, timeout, "`sage watch list --json` to show the watcher running")

    def alive(self, proc):
        if proc.poll() is not None:
            raise Fail(f"`sage watch run` exited {proc.returncode} on its own: {tail(proc.logfile)}")
        return True

    def stop(self, proc, sig=signal.SIGTERM, timeout=10):
        if proc.poll() is not None:
            raise Fail(f"`sage watch run` had already exited ({proc.returncode}): {tail(proc.logfile)}")
        proc.send_signal(sig)
        try:
            proc.wait(timeout=timeout * SCALE)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise Fail(f"`sage watch run` did not stop within {timeout * SCALE:.0f}s of {sig.name}")
        return proc.returncode

    def cleanup(self, keep):
        for proc in self.procs:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
        for close in self.closers:
            try:
                close()
            except Exception:
                pass
        for path in self.chmodded:
            try:
                os.chmod(path, 0o700)
            except OSError:
                pass
        if not keep:
            shutil.rmtree(self.root, ignore_errors=True)


# ── Network helpers ──────────────────────────────────────────────────────────────────────────

class Site:
    """An HTTP/1.0 server on 127.0.0.1 with scripted routes and a log of every request."""

    def __init__(self):
        self.routes = {}
        self.log = []
        self.lock = threading.Lock()
        site = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.0"

            def log_message(self, *a):
                pass

            def do_GET(self):
                site._serve(self, "GET")

            def do_HEAD(self):
                site._serve(self, "HEAD")

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.httpd.daemon_threads = True
        self.port = self.httpd.server_address[1]
        self.base = f"http://127.0.0.1:{self.port}"
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def url(self, path):
        return self.base + path

    def route(self, path, fn):
        self.routes[path] = fn

    def page(self, path, body, ctype="text/html; charset=utf-8", status=200, headers=None):
        data = body.encode() if isinstance(body, str) else body
        hdrs = {"Content-Type": ctype} if ctype else {}
        hdrs.update(headers or {})
        self.routes[path] = lambda req: (status, dict(hdrs), data)

    def redirect(self, path, location, status=302):
        self.routes[path] = lambda req: (status, {"Location": location, "Content-Type": "text/plain"}, b"moved")

    def requests(self, path=None):
        with self.lock:
            return [r for r in self.log if path is None or r["path"] == path]

    def _serve(self, h, method):
        req = {"method": method, "path": h.path,
               "headers": {k.lower(): v for k, v in h.headers.items()}}
        with self.lock:
            self.log.append(req)
        fn = self.routes.get(h.path) or self.routes.get(h.path.split("?")[0])
        if fn is None:
            status, headers, body = 404, {"Content-Type": "text/plain"}, b"not found"
        else:
            status, headers, body = fn(req)
        try:
            h.send_response(status)
            for k, v in headers.items():
                h.send_header(k, v)
            if isinstance(body, (bytes, bytearray)) and "Content-Length" not in headers:
                h.send_header("Content-Length", str(len(body)))
            h.end_headers()
            if method == "HEAD":
                return
            if isinstance(body, (bytes, bytearray)):
                h.wfile.write(body)
            else:
                for chunk in body:
                    h.wfile.write(chunk)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            pass

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()


class Sentinel:
    """A TCP listener that counts every connection made to it (a proxy that must stay unused)."""

    def __init__(self):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(16)
        self.sock.settimeout(0.2)
        self.port = self.sock.getsockname()[1]
        self.count = 0
        self.stopped = False
        self.thread = threading.Thread(target=self._loop, daemon=True)
        self.thread.start()

    def _loop(self):
        while not self.stopped:
            try:
                conn, _ = self.sock.accept()
            except (socket.timeout, OSError):
                continue
            self.count += 1
            conn.close()

    def close(self):
        self.stopped = True
        self.thread.join(timeout=2)
        self.sock.close()


def strace_wrap(sb, name):
    """(wrap, trace file) to run a command under strace, or ((), None) without strace."""
    if not STRACE:
        return (), None
    out = sb.p(f"strace-{name}.txt")
    return (STRACE, "-f", "-qq", "-e", "trace=connect,sendto,sendmsg", "-o", out), out


INET = re.compile(r"sa_family=AF_INET6?\b")


def inet_calls(trace):
    if not trace or not os.path.exists(trace):
        return []
    with open(trace, errors="replace") as f:
        return [l.strip() for l in f if INET.search(l)]


def probe(cmd):
    exe = shutil.which(cmd[0])
    if not exe:
        return None
    try:
        r = subprocess.run([exe, *cmd[1:]], capture_output=True, timeout=20)
    except Exception:
        return None
    return exe if r.returncode == 0 else None


# ── Scenarios ────────────────────────────────────────────────────────────────────────────────

SCENARIOS = []


def scenario(sid, title):
    def deco(fn):
        SCENARIOS.append((sid, title, fn))
        return fn
    return deco


def actions(report, action):
    return [c for c in report["changes"] if c.get("action") == action]


def problem_paths(w, kind=None):
    return {p.get("path") for p in w.get("problems") or [] if kind is None or p.get("kind") == kind}


@scenario("cli-add-list", "add records watches (canonical paths, normalised URLs, defaults) and touches neither store nor network; list --json shows them")
def s_cli_add_list(sb):
    sb.seed()
    fp0 = sb.store_fp()
    sb.write("notes/a.md", doc("A", "Alpha text wqal0001q."))
    sb.write("other/b.md", doc("B", "Beta text."))
    sb.write("single/one.md", doc("One", "One text."))
    os.symlink(sb.d("single/one.md"), sb.d("link-to-one.md"))

    w1 = sb.add("data/notes")  # relative to the current directory (the sandbox root)
    check(w1["id"] == "w1", f"first id is {w1['id']!r}, expected 'w1'")
    check(w1.get("kind") == "dir", f"kind {w1.get('kind')!r}, expected 'dir'")
    check(w1.get("target") == sb.d("notes"), f"target {w1.get('target')!r}, expected the canonical path {sb.d('notes')!r}")
    check(w1.get("every_secs") == 5, f"default every_secs for a directory is {w1.get('every_secs')!r}, expected 5")
    check(w1.get("on_delete") == "forget", f"default on_delete {w1.get('on_delete')!r}, expected 'forget'")
    check(w1.get("exclude") == [], f"exclude {w1.get('exclude')!r}, expected []")
    check(w1.get("state") == "new", f"state of a new watch is {w1.get('state')!r}, expected 'new'")
    check(w1.get("last_checked") is None, "last_checked of a new watch isn't null")

    w2 = sb.add(sb.d("other") + "/", "--every", "90s", "--exclude", "drafts/", "--exclude", "*.tmp.md",
                "--on-delete", "keep")
    check(w2["id"] == "w2", f"second id is {w2['id']!r}")
    check(w2.get("target") == sb.d("other"), f"target {w2.get('target')!r} (trailing slash not normalised)")
    check(w2.get("every_secs") == 90, f"--every 90s gave every_secs {w2.get('every_secs')!r}")
    check(w2.get("exclude") == ["drafts/", "*.tmp.md"], f"exclude {w2.get('exclude')!r}")
    check(w2.get("on_delete") == "keep", f"on_delete {w2.get('on_delete')!r}, expected 'keep'")

    w3 = sb.add(sb.d("link-to-one.md"))
    check(w3.get("kind") == "file", f"a file watch has kind {w3.get('kind')!r}")
    check(w3.get("target") == sb.d("single/one.md"), f"a file watch through a symlink has target {w3.get('target')!r}, expected the canonical file")

    w4 = sb.add("HTTP://127.0.0.1:80/Docs/Page.html?q=1#section")
    check(w4.get("kind") == "url", f"a URL watch has kind {w4.get('kind')!r}")
    check(w4.get("target") == "http://127.0.0.1/Docs/Page.html?q=1",
          f"URL normalised to {w4.get('target')!r}, expected 'http://127.0.0.1/Docs/Page.html?q=1'")
    check(w4.get("every_secs") == 21600, f"default URL every_secs {w4.get('every_secs')!r}, expected 21600 (6h)")
    check(w4.get("on_delete") is None, f"a URL watch has on_delete {w4.get('on_delete')!r}, expected null")

    w5 = sb.add("https://Example.ORG", "--every", "1d")
    check(w5.get("target") == "https://example.org/", f"URL normalised to {w5.get('target')!r}, expected 'https://example.org/'")
    check(w5.get("every_secs") == 86400, f"--every 1d gave {w5.get('every_secs')!r}")

    lst = sb.wlist()
    ids = [w.get("id") for w in lst["watches"]]
    check(ids == ["w1", "w2", "w3", "w4", "w5"], f"list shows ids {ids}")
    watcher = lst.get("watcher") or {}
    check(watcher.get("running") is False, f"watcher.running is {watcher.get('running')!r} with no watcher")
    check(os.path.isfile(os.path.join(sb.home, "watch", "watches.toml")), "$SAGE_HOME/watch/watches.toml was not written")
    check(sb.store_fp() == fp0, "`watch add` / `watch list` changed the knowledge store")
    text = sb.ok("watch", "list").out
    for i in ids:
        check(i in text, f"`sage watch list` (text) doesn't mention {i}")
    return "5 watches"


@scenario("cli-refusals", "add refuses bad targets, bad intervals, duplicates, $HOME, / and the data directory; nothing is recorded")
def s_cli_refusals(sb):
    sb.seed()
    sb.write("notes/a.md", doc("A", "text"))
    sb.write("notes/data.json", "{}")
    os.makedirs(sb.d("spare"))
    sb.add(sb.d("notes"))
    os.symlink(sb.d("notes"), sb.d("notes-link"))
    inner = os.path.join(sb.home, "inner")
    os.makedirs(inner)
    cases = [
        ("a path that doesn't exist", [sb.d("missing")]),
        ("an ftp: URL", ["ftp://127.0.0.1/file.txt"]),
        ("a file: URL", ["file:///etc/hostname"]),
        ("a URL with credentials", ["http://user:secret@127.0.0.1/page.html"]),
        ("a URL every 5m", ["http://127.0.0.1/page.html", "--every", "5m"]),
        ("a URL every 899 seconds", ["http://127.0.0.1/page.html", "--every", "899"]),
        ("a directory every 0s", [sb.d("spare"), "--every", "0s"]),
        ("a directory every 2d", [sb.d("spare"), "--every", "2d"]),
        ("the same directory again, with a trailing slash", [sb.d("notes") + "/"]),
        ("the same directory through a symlink", [sb.d("notes-link")]),
        ("a file of an unsupported type", [sb.d("notes/data.json")]),
        ("the home directory", [sb.user_home]),
        ("/", ["/"]),
        ("the data directory", [sb.home]),
        ("a directory inside the data directory", [inner]),
        ("--exclude on a URL", ["http://127.0.0.1/x.html", "--exclude", "a/"]),
        ("--on-delete on a URL", ["http://127.0.0.1/x.html", "--on-delete", "keep"]),
        ("--exclude on a file", [sb.d("notes/a.md"), "--exclude", "a/"]),
    ]
    for what, argv in cases:
        r = sb.sage("watch", "add", *argv)
        check(r.code != 0, f"`watch add` of {what} succeeded; expected a refusal")
        check((r.err + r.out).strip(), f"`watch add` of {what} was refused without a message")
    r = sb.sage("watch", "remove", "w99")
    check(r.code == 1, f"`watch remove w99` (no such watch) exited {r.code}, expected 1")
    ids = [w.get("id") for w in sb.wlist()["watches"]]
    check(ids == ["w1"], f"after the refusals, list shows {ids}, expected ['w1']")
    return f"{len(cases)} refusals"


@scenario("cli-remove", "remove by id, path or URL; memories kept unless --forget; ids never reused")
def s_cli_remove(sb):
    sb.seed()
    x = sb.write("d1/x.md", doc("X", "Xenon wqrmx01q."))
    y = sb.write("d2/y.md", doc("Y", "Yttrium wqrmy02q."))
    sb.add(sb.d("d1"))
    sb.add(sb.d("d2"))
    sb.once()
    srcs = sb.sources()
    check(x in srcs and y in srcs, "the two watched files were not learned")
    sb.ok("watch", "remove", "w1")
    check(x in sb.sources(), "`watch remove` without --forget forgot the watch's memories")
    sb.ok("watch", "remove", sb.d("d2") + "/", "--forget")
    srcs = sb.sources()
    check(y not in srcs, "`watch remove <path> --forget` kept the watch's memories")
    check(x in srcs and sb.seed_source in srcs, "`watch remove --forget` forgot sources it doesn't manage")
    check(not sb.hits("wqrmy02q"), "a forgotten file is still found by search")
    sb.add("http://127.0.0.1:9/a/page.html")
    sb.ok("watch", "remove", "HTTP://127.0.0.1:9/a/page.html#frag")
    check(sb.wlist()["watches"] == [], "watches left after removing all three")
    r = sb.sage("watch", "remove", "w1")
    check(r.code == 1, f"removing an already removed watch exited {r.code}, expected 1")
    w4 = sb.add(sb.d("d1"))
    check(w4["id"] == "w4", f"a new watch got id {w4['id']!r}, expected 'w4' (ids are never reused)")


@scenario("once-learns-folder", "one pass learns a nested folder (md, txt, html, pdf, upper-case extension) like `sage learn -r`; list and status report it")
def s_once_learns_folder(sb):
    sb.seed()
    files = {
        "notes/a.md": doc("Alpha notes", "The alpha relay uses wqfa0001q."),
        "notes/b.txt": "Plain text about the beta valve wqfb0002q.\n",
        "notes/c.html": "<html><head><title>Gamma page</title></head><body><nav><a href='/1'>navtoken wqfn0009q</a> "
                        "<a href='/2'>b</a> <a href='/3'>c</a></nav><main><h1>Gamma page</h1>"
                        "<p>The gamma pump code is wqfc0003q.</p></main><footer>footer wqff0008q</footer></body></html>",
        "notes/sub/deeper/d.md": doc("Delta", "Delta depth wqfd0004q."),
        "notes/UPPER.MD": doc("Upper", "Upper case extension wqfu0005q."),
        "notes/e.pdf": make_pdf("The epsilon gauge is wqfe0006q."),
    }
    tokens = {"notes/a.md": "wqfa0001q", "notes/b.txt": "wqfb0002q", "notes/c.html": "wqfc0003q",
              "notes/sub/deeper/d.md": "wqfd0004q", "notes/UPPER.MD": "wqfu0005q", "notes/e.pdf": "wqfe0006q"}
    expected = {}
    for rel, content in files.items():
        path = sb.write(rel, content)
        with open(path, "rb") as f:
            expected[path] = sha256(f.read())
    sb.add(sb.d("notes"))
    rep = sb.once()
    srcs = sb.sources()
    for path, h in expected.items():
        check(path in srcs, f"{path} was not learned")
        check(srcs[path].get("content_hash") == h, f"{path}: content_hash isn't the SHA-256 of the file")
    check(len(sb.under(sb.d("notes"), srcs)) == 6, f"{len(sb.under(sb.d('notes'), srcs))} sources under the watched folder, expected 6")
    for rel, t in tokens.items():
        got = sb.hit_sources(t)
        check(got == {sb.d(rel)}, f"search for {rel}'s token found {sorted(got)}")
    for t in ("wqfn0009q", "wqff0008q"):
        check(not sb.hits(t), f"HTML navigation/footer text ({t}) was learned")
    check(rep.get("added") == 6, f"once --json reports added={rep.get('added')!r}, expected 6")
    check(len(actions(rep, "added")) == 6, f"once --json lists {len(actions(rep, 'added'))} 'added' changes, expected 6")
    w = sb.watch("w1")
    check(w.get("state") == "ok", f"state {w.get('state')!r} after a clean pass, expected 'ok' (error: {w.get('error')!r})")
    check(w.get("error") is None, f"error {w.get('error')!r} after a clean pass")
    for k in ("last_checked", "last_changed", "next_check"):
        check(isinstance(w.get(k), int), f"{k} is {w.get(k)!r} after a pass, expected Unix seconds")
    check(w.get("sources") == 6, f"sources {w.get('sources')!r}, expected 6")
    check((w.get("totals") or {}).get("added") == 6, f"totals {w.get('totals')!r}, expected added 6")
    check(w.get("problems") == [], f"problems {w.get('problems')!r}, expected none")
    st = (sb.status().get("watch") or {})
    check(st.get("watches") == 1 and st.get("errors") == 0 and st.get("running") is False,
          f"`sage status --json` watch block is {st!r}, expected watches 1, errors 0, running false")


@scenario("unchanged-no-rewrite", "nothing changed (again, after touch, after deleting state.json, on a fresh `run`): no store write, nothing re-learned")
def s_unchanged(sb):
    sb.seed()
    for i in range(5):
        sb.write(f"notes/n{i}.md", doc(f"Note {i}", f"Steady note wqun{i:04d}q."))
    sb.add(sb.d("notes"), "--every", "1s")
    sb.once()
    fp = sb.store_fp()
    learned = {s: v.get("learned_at") for s, v in sb.sources().items()}

    def same(step):
        check(sb.store_fp() == fp, f"{step}: the knowledge store was written although nothing changed")
        now = {s: v.get("learned_at") for s, v in sb.sources().items()}
        check(now == learned, f"{step}: sources or their learned_at changed")

    rep = sb.once()
    for k in ("added", "replaced", "moved", "forgotten"):
        check(rep.get(k) == 0, f"a second pass reports {k}={rep.get(k)!r}")
    check(rep.get("unchanged") == 5, f"a second pass reports unchanged={rep.get('unchanged')!r}, expected 5")
    same("a second pass")
    for i in range(5):
        os.utime(sb.d(f"notes/n{i}.md"))
    sb.once()
    same("after touching every file")
    check(os.path.isfile(sb.state_file), f"{sb.state_file} doesn't exist after passes")
    os.remove(sb.state_file)
    sb.once()
    same("after deleting watch/state.json")
    before = sb.watch("w1").get("last_checked") or 0
    proc = sb.start_run()
    sb.wait_running(proc)
    wait_until(lambda: sb.alive(proc) and (sb.watch("w1").get("last_checked") or 0) >= before + 2, 40,
               "`watch run` to complete passes (last_checked to move on)")
    code = sb.stop(proc)
    check(code == 0, f"`watch run` exited {code} on SIGTERM, expected 0")
    same("a fresh `watch run`")


@scenario("adopt-existing", "watching a folder already learned with `sage learn` re-learns nothing; `sage forget` of a watched file is undone by the next pass")
def s_adopt(sb):
    sb.seed()
    paths = [sb.write(f"notes/a{i}.md", doc(f"A{i}", f"Adopted note wqad{i:04d}q.")) for i in range(4)]
    sb.ok("learn", "-r", sb.d("notes"))
    fp = sb.store_fp()
    learned = {s: v.get("learned_at") for s, v in sb.sources().items()}
    sb.add(sb.d("notes"))
    rep = sb.once()
    check(rep.get("added") == 0 and rep.get("replaced") == 0, f"the first pass over learned files reports {rep.get('added')} added, {rep.get('replaced')} replaced")
    check(sb.store_fp() == fp, "the first pass over already learned files wrote the store")
    check({s: v.get("learned_at") for s, v in sb.sources().items()} == learned, "learned_at changed")
    sb.ok("forget", paths[0], "-y")
    check(paths[0] not in sb.sources(), "`sage forget` didn't forget")
    rep = sb.once()
    srcs = sb.sources()
    check(paths[0] in srcs, "a watched file forgotten by hand was not learned again by the next pass")
    with open(paths[0], "rb") as f:
        check(srcs[paths[0]].get("content_hash") == sha256(f.read()), "re-learned with the wrong content")


@scenario("change-replaces", "a changed file replaces every old passage (multi-section doc), including a same-size edit with the mtime put back")
def s_change(sb):
    sb.seed()
    v1 = ("# Pump manual\n\n## Intake\n\nIntake token wqci0101q here.\n\n## Outlet\n\nOutlet token wqco0102q.\n\n"
          "## Seals\n\nSeal token wqcs0103q.\n\n## Motor\n\nMotor token wqcm0104q.\n")
    v2 = "# Pump manual\n\n## Intake\n\nIntake revised wqci0201q.\n\n## Filters\n\nFilter token wqcf0202q.\n"
    path = sb.write("notes/pump.md", v1)
    sb.write("notes/other.md", doc("Other", "Unrelated wqcx0999q."))
    sb.add(sb.d("notes"))
    sb.once()
    for t in ("wqci0101q", "wqco0102q", "wqcs0103q", "wqcm0104q"):
        check(sb.hit_sources(t) == {path}, f"version 1 token {t} not learned")
    sb.write(path, v2)
    rep = sb.once()
    check(rep.get("replaced") == 1, f"once reports replaced={rep.get('replaced')!r}, expected 1")
    check([c.get("source") for c in actions(rep, "replaced")] == [path], f"replaced changes: {actions(rep, 'replaced')}")
    for t in ("wqci0101q", "wqco0102q", "wqcs0103q", "wqcm0104q"):
        check(not sb.hits(t), f"old version's passage ({t}) is still found after the file changed")
    for t in ("wqci0201q", "wqcf0202q"):
        check(sb.hit_sources(t) == {path}, f"new version's token {t} not found")
    check(sb.sources().get(path, {}).get("content_hash") == sha256(v2.encode()), "content_hash isn't the new version's")
    check(sb.hit_sources("wqcx0999q") == {sb.d("notes/other.md")}, "an unrelated file was disturbed")
    # cp -p style: same size, mtime put back; ctime and content still change
    st = os.stat(path)
    v3 = v2.replace("wqcf0202q", "wqcf0303q")
    sb.write(path, v3)
    os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns))
    check(os.stat(path).st_size == st.st_size, "runner: v3 should be the same size")
    sb.once()
    check(sb.sources().get(path, {}).get("content_hash") == sha256(v3.encode()), "a same-size change with the old mtime was not noticed (the cache must include ctime)")
    check(not sb.hits("wqcf0202q") and sb.hit_sources("wqcf0303q") == {path}, "same-size change: wrong passages")


@scenario("delete-policy", "deleted files and directories are forgotten (default); --on-delete keep keeps them; other sources untouched")
def s_delete(sb):
    sb.seed()
    m = {i: sb.write(f"mirror/{'sub/' if i > 2 else ''}m{i}.md", doc(f"M{i}", f"Mirror note wqdm{i:04d}q.")) for i in range(1, 5)}
    k1 = sb.write("archive/k1.md", doc("K1", "Archived note wqdk0001q."))
    k2 = sb.write("archive/k2.md", doc("K2", "Stays in the archive wqdk0002q."))  # the root must not end up empty (§3.7)
    sb.add(sb.d("mirror"))
    sb.add(sb.d("archive"), "--on-delete", "keep")
    sb.once()
    check(all(p in sb.sources() for p in [*m.values(), k1]), "not everything was learned")
    os.remove(m[1])
    shutil.rmtree(sb.d("mirror/sub"))
    os.remove(k1)
    rep = sb.once()
    srcs = sb.sources()
    for i in (1, 3, 4):
        check(m[i] not in srcs, f"deleted {m[i]} was not forgotten")
        check(not sb.hits(f"wqdm{i:04d}q"), f"deleted {m[i]} is still found by search")
    check(m[2] in srcs, "a file that still exists was forgotten")
    check(k1 in srcs and sb.hit_sources("wqdk0001q") == {k1}, "--on-delete keep: the deleted file's memories are gone")
    check(k2 in srcs, "a file that still exists in the archive was forgotten")
    check(sb.seed_source in srcs, "a source outside every watch was forgotten")
    forgotten = {c.get("source") for c in actions(rep, "forgotten")}
    check(forgotten == {m[1], m[3], m[4]}, f"'forgotten' changes: {sorted(forgotten)}")
    check(k1 in {c.get("source") for c in actions(rep, "kept")}, "no 'kept' change for the deletion under --on-delete keep")
    check((sb.watch("w1").get("totals") or {}).get("forgotten") == 3, f"w1 totals {sb.watch('w1').get('totals')!r}, expected forgotten 3")


@scenario("rename-moves", "a renamed or moved file is one 'moved' change: old path gone, new path present, content kept")
def s_rename(sb):
    sb.seed()
    a = sb.write("notes/a.md", doc("Aardvark", "Burrow token wqmv0001q."))
    b = sb.write("notes/b.md", doc("Badger", "Sett token wqmv0002q."))
    sb.add(sb.d("notes"))
    sb.once()
    srcs = sb.sources()
    check(a in srcs and b in srcs, "the files were not learned")
    ha, hb = srcs[a].get("content_hash"), srcs[b].get("content_hash")
    renamed, moved = sb.d("notes/renamed.md"), sb.d("notes/sub/b.md")
    os.rename(a, renamed)
    os.makedirs(sb.d("notes/sub"))
    os.rename(b, moved)
    rep = sb.once()
    got = {(c.get("from"), c.get("source")) for c in actions(rep, "moved")}
    check(got == {(a, renamed), (b, moved)}, f"'moved' changes: {sorted(got)}")
    srcs = sb.sources()
    check(a not in srcs and b not in srcs, "an old path is still a source after the move")
    check(srcs.get(renamed, {}).get("content_hash") == ha and srcs.get(moved, {}).get("content_hash") == hb,
          "the new paths aren't sources with the files' content")
    check(sb.hit_sources("wqmv0001q") == {renamed} and sb.hit_sources("wqmv0002q") == {moved}, "search doesn't find the moved files under their new paths only")
    check((sb.watch("w1").get("totals") or {}).get("moved") == 2, f"totals {sb.watch('w1').get('totals')!r}, expected moved 2")


@scenario("ignore-rules", "hidden, .git, node_modules, target, unsupported, .sageignore and --exclude are never learned; newly ignored files are forgotten")
def s_ignore(sb):
    sb.seed()
    root = sb.d("proj")
    learn = ["keep.md", "sub/top.md", "deep/a/other.md"]
    ignore = [".hidden.md", ".hdir/x.md", ".git/y.md", "node_modules/z.md", "target/t.md", "sub/node_modules/z2.md",
              "drafts/d.md", "sub/drafts/d2.md", "notes/plan.secret.md", "top.md", "deep/a/b/c.md", "scratch1.md",
              "sub/scratch2.md"]
    for i, rel in enumerate(learn + ignore):
        sb.write(f"proj/{rel}", doc(f"Doc {i}", f"Ignore-test token wqig{i:04d}q."))
    sb.write("proj/data.json", '{"k": "wqigjson"}')
    sb.write("proj/image.png", PNG_BYTES)
    sb.write("proj/.sageignore", "# comment line\n\ndrafts/\n*.secret.md\n/top.md\n  deep/**/c.md  \n")
    sb.add(root, "--exclude", "scratch*")
    sb.once()
    got = sb.under(root)
    want = {sb.d("proj", r) for r in learn}
    check(got == want, f"learned {sorted(os.path.relpath(p, root) for p in got)}, expected {sorted(learn)}")
    w = sb.watch("w1")
    check(w.get("problems") == [], f"ignored files are listed as problems: {w.get('problems')}")
    hidden = sb.d("proj/.hidden.md")
    sb.ok("learn", hidden)
    check(hidden in sb.sources(), "runner: `sage learn` of the hidden file by hand failed")
    sb.once()
    check(hidden not in sb.sources(), "a hidden file under a watched root, learned by hand, was not forgotten (ignored means not in memory)")
    with open(sb.d("proj/.sageignore"), "a") as f:
        f.write("keep.md\n")
    sb.once()
    got = sb.under(root)
    check(got == want - {sb.d("proj/keep.md")}, f"after ignoring keep.md the folder's sources are {sorted(os.path.relpath(p, root) for p in got)}")


@scenario("unlearnable-files", "binary, too large (>50 MB), empty and blank files are skipped and reported; a learned file that becomes empty or binary is forgotten")
def s_unlearnable(sb):
    sb.seed()
    binf = sb.write("notes/bin.txt", b"header\x00\x01\x02binary wqulbin1q")
    huge = sb.d("notes/huge.txt")
    with open(huge, "wb") as f:
        block = b"lorem ipsum wqulhug2q " * 4096
        while f.tell() < 51 * 1024 * 1024:
            f.write(block)
    empty = sb.write("notes/empty.md", b"")
    blank = sb.write("notes/blank.md", b"   \n\n  \n")
    ok1 = sb.write("notes/ok1.md", doc("Ok one", "Good file wqulok01q."))
    ok2 = sb.write("notes/ok2.md", doc("Ok two", "Good file wqulok02q."))
    sb.add(sb.d("notes"))
    sb.once()
    srcs = sb.under(sb.d("notes"))
    check(srcs == {ok1, ok2}, f"learned {sorted(srcs)}, expected only ok1.md and ok2.md")
    skipped = problem_paths(sb.watch("w1"), "skipped")
    for p in (binf, huge, empty, blank):
        check(p in skipped, f"{os.path.basename(p)} is not reported as a skipped problem (problems: {sb.watch('w1').get('problems')})")
    os.remove(huge)
    with open(ok1, "wb"):
        pass
    sb.write(ok2, b"\x00\x00\x00now binary")
    sb.once()
    srcs = sb.under(sb.d("notes"))
    check(ok1 not in srcs, "a learned file that became empty kept its old memories")
    check(ok2 not in srcs, "a learned file that became binary kept its old memories")
    check(not sb.hits("wqulok01q") and not sb.hits("wqulok02q"), "old passages of emptied/binary files are still found")
    skipped = problem_paths(sb.watch("w1"), "skipped")
    check(ok1 in skipped and ok2 in skipped, "the emptied/binary files are not reported as skipped")


@scenario("unreadable-kept", "an unreadable file or directory keeps its memories and is reported as an error; fixed, nothing is re-learned")
def s_unreadable(sb):
    if os.geteuid() == 0:
        raise Skip("running as root: permissions can't be taken away")
    sb.seed()
    r1 = sb.write("notes/r1.md", doc("R1", "Readable once wqur0001q."))
    r2 = sb.write("notes/locked/r2.md", doc("R2", "Inside a locked dir wqur0002q."))
    sb.write("notes/ok.md", doc("Ok", "Always fine wqur0003q."))
    sb.add(sb.d("notes"))
    sb.once()
    fp = sb.store_fp()
    sb.chmod(r1, 0)
    sb.chmod(sb.d("notes/locked"), 0)
    sb.once()
    srcs = sb.sources()
    check(r1 in srcs and r2 in srcs, "an unreadable file or directory lost its memories")
    check(sb.hit_sources("wqur0001q") == {r1} and sb.hit_sources("wqur0002q") == {r2}, "unreadable files' passages are gone")
    check(sb.store_fp() == fp, "the store was written although nothing could be read")
    errs = problem_paths(sb.watch("w1"), "error")
    check(r1 in errs, f"the unreadable file is not reported as an error problem (problems: {sb.watch('w1').get('problems')})")
    locked = sb.d("notes/locked")
    check(any(p == locked or (p or "").startswith(locked + "/") for p in errs),
          f"the unlistable directory is not reported as an error problem (problems: {sb.watch('w1').get('problems')})")
    os.chmod(sb.d("notes/locked"), 0o755)
    os.chmod(r1, 0o644)
    sb.once()
    check(sb.watch("w1").get("problems") == [], f"problems remain after fixing permissions: {sb.watch('w1').get('problems')}")
    check(sb.store_fp() == fp, "fixing permissions re-learned unchanged files")


@scenario("symlinks", "symlinked files inside the root are one source; links out of the root, broken links and directory links (loops) are never followed")
def s_symlinks(sb):
    sb.seed()
    root = sb.d("proj")
    real = sb.write("proj/real.md", doc("Real", "Real file wqsy0001q."))
    secret = sb.write("outside/secret.md", doc("Secret", "Outside file wqsy0002q."))
    sb.write("outside/other.md", doc("Other", "Outside other wqsy0003q."))
    os.symlink("real.md", sb.d("proj/link-in.md"))
    os.symlink(secret, sb.d("proj/link-out.md"))
    os.symlink(sb.d("nowhere.md"), sb.d("proj/broken.md"))
    os.symlink(root, sb.d("proj/loop"))
    os.symlink(sb.d("outside"), sb.d("proj/outdir"))
    os.makedirs(sb.d("proj/sub"))
    os.symlink("..", sb.d("proj/sub/up"))
    sb.add(root)
    sb.once(timeout=120)
    srcs = sb.sources()
    check(sb.under(root, srcs) == {real}, f"sources under the root: {sorted(sb.under(root, srcs))}, expected only real.md")
    check(not sb.under(sb.d("outside"), srcs), "a file outside the watched root was learned through a symlink")
    check(not sb.hits("wqsy0002q") and not sb.hits("wqsy0003q"), "outside text is searchable")
    check(len(sb.hits("wqsy0001q")) == 1, "real.md and its link are not one source")
    skipped = problem_paths(sb.watch("w1"), "skipped")
    check(any(p in (sb.d("proj/link-out.md"), secret) for p in skipped), f"the link out of the root is not reported as skipped (problems: {sb.watch('w1').get('problems')})")
    check(sb.d("proj/broken.md") in skipped, f"the broken link is not reported as skipped (problems: {sb.watch('w1').get('problems')})")


@scenario("root-guards", "a watched folder that is missing, moved away or emptied forgets nothing and reports an error; a re-created folder is mirrored")
def s_root(sb):
    sb.seed()
    root = sb.d("notes")
    f = {i: sb.write(f"notes/{'sub/' if i == 3 else ''}f{i}.md", doc(f"F{i}", f"Guarded wqrg{i:04d}q.")) for i in (1, 2, 3)}
    sb.add(root)
    sb.once()
    fp = sb.store_fp()

    def all_kept(step):
        srcs = sb.sources()
        check(all(p in srcs for p in f.values()), f"{step}: memories of the watched folder were forgotten")
        check(sb.store_fp() == fp, f"{step}: the store was written")

    os.rename(root, root + ".away")
    sb.once()
    w = sb.watch("w1")
    check(w.get("state") == "error" and w.get("error"), f"folder moved away: state {w.get('state')!r}, error {w.get('error')!r}")
    all_kept("folder moved away")
    os.rename(root + ".away", root)
    sb.once()
    w = sb.watch("w1")
    check(w.get("state") == "ok" and w.get("error") is None, f"folder back: state {w.get('state')!r}, error {w.get('error')!r}")
    all_kept("folder back")
    for p in (f[1], f[2]):
        os.remove(p)
    shutil.rmtree(sb.d("notes/sub"))
    check(os.listdir(root) == [], "runner: the folder should be empty")
    sb.once()
    w = sb.watch("w1")
    check(w.get("state") == "error" and w.get("error"), f"emptied folder: state {w.get('state')!r}, error {w.get('error')!r}")
    all_kept("emptied folder")
    f4 = sb.write("notes/f4.md", doc("F4", "Fresh wqrg0004q."))
    sb.once()
    srcs = sb.sources()
    check(f4 in srcs, "a new file in the formerly empty folder was not learned")
    check(not any(p in srcs for p in f.values()), "files deleted while the folder was empty were not forgotten once it had content again")
    check(sb.watch("w1").get("state") == "ok", "state not ok again")
    shutil.rmtree(root)
    os.mkdir(root)
    f5 = sb.write("notes/f5.md", doc("F5", "Recreated wqrg0005q."))
    sb.once()
    srcs = sb.sources()
    check(f5 in srcs and f4 not in srcs, "a folder deleted and re-created at the same path is not mirrored")


@scenario("file-watch", "a single-file watch: change replaces, delete forgets, re-create learns, siblings ignored, a missing parent forgets nothing")
def s_file_watch(sb):
    sb.seed()
    single = sb.write("notes/single.md", doc("Single", "Single v1 wqfw0001q."))
    sibling = sb.write("notes/sibling.md", doc("Sibling", "Sibling wqfw0002q."))
    w = sb.add(single)
    check(w.get("kind") == "file", f"kind {w.get('kind')!r}")
    sb.once()
    srcs = sb.sources()
    check(single in srcs and sibling not in srcs, "a file watch learned the wrong files")
    sb.write(single, doc("Single", "Single v2 wqfw0003q."))
    sb.once()
    check(not sb.hits("wqfw0001q") and sb.hit_sources("wqfw0003q") == {single}, "the changed file was not replaced")
    os.remove(single)
    sb.once()
    check(single not in sb.sources(), "the watched file was deleted but not forgotten")
    check([x.get("id") for x in sb.wlist()["watches"]] == ["w1"], "the file watch disappeared with its file")
    sb.write(single, doc("Single", "Single v3 wqfw0004q."))
    sb.once()
    check(sb.hit_sources("wqfw0004q") == {single}, "the re-created file was not learned")
    os.rename(sb.d("notes"), sb.d("notes.away"))
    sb.once()
    check(single in sb.sources(), "the file's directory went missing and its memories were forgotten")
    check(sb.watch("w1").get("state") == "error", "missing parent directory: watch not in error")


@scenario("overlap-nested", "nested watches: a file is learned once; include wins; keep wins on delete; remove --forget spares what another watch manages")
def s_overlap(sb):
    sb.seed()
    a = sb.write("proj/a.md", doc("A", "Parent only wqov0001q."))
    b = sb.write("proj/sub/b.md", doc("B", "In both wqov0002q."))
    p1 = sb.write("proj/sub/private1.md", doc("P", "Excluded by the child wqov0003q."))
    c = sb.write("proj/sub/c.md", doc("C", "Stays wqov0004q."))
    sb.add(sb.d("proj"))
    sb.add(sb.d("proj/sub"), "--on-delete", "keep", "--exclude", "private*")
    sb.once()
    srcs = sb.sources()
    check(all(p in srcs for p in (a, b, p1, c)), "not every file was learned (an exclude of one watch must not hide what another includes)")
    check(len(sb.hits("wqov0002q")) == 1, "a file under two watches was learned twice")
    os.remove(a)
    os.remove(b)
    sb.once()
    srcs = sb.sources()
    check(a not in srcs, "a deleted file managed by the parent only was not forgotten")
    check(b in srcs, "a deleted file under a --on-delete keep watch was forgotten")
    sb.ok("watch", "remove", "w2")
    a2 = sb.write("proj/a2.md", doc("A2", "Parent only again wqov0005q."))
    sb.once()
    srcs = sb.sources()
    check(b not in srcs, "after removing the keep watch, the parent didn't forget the deleted file")
    check(a2 in srcs, "a new file under the parent wasn't learned")
    sb.add(sb.d("proj/sub"))
    sb.ok("watch", "remove", "w1", "--forget")
    srcs = sb.sources()
    check(a2 not in srcs, "remove --forget kept a file only the removed watch managed")
    check(c in srcs and p1 in srcs, "remove --forget forgot files another watch still manages")
    check(sb.seed_source in srcs, "remove --forget forgot an unrelated source")


@scenario("run-live", "`watch run`: changes reach other processes' search; SIGTERM stops it with exit 0; the lock is released")
def s_run_live(sb):
    sb.seed()
    sb.write("notes/base.md", doc("Base", "Base note wqrl0000q."))
    sb.add(sb.d("notes"), "--every", "1s")
    proc = sb.start_run()
    sb.wait_running(proc)
    watcher = sb.wlist().get("watcher") or {}
    check(watcher.get("pid") == proc.pid, f"watcher.pid is {watcher.get('pid')!r}, expected {proc.pid}")
    new = sb.write("notes/new.md", doc("New", "Fresh token wqrl0001q."))
    wait_until(lambda: sb.alive(proc) and sb.hit_sources("wqrl0001q") == {new}, 60, "a new file to be found by `sage search`")
    sb.write(new, doc("New", "Changed token wqrl0002q."))
    wait_until(lambda: sb.alive(proc) and sb.hit_sources("wqrl0002q") == {new} and not sb.hits("wqrl0001q"), 60,
               "the changed file's new passages (and only those)")
    os.remove(new)
    wait_until(lambda: sb.alive(proc) and new not in sb.sources(), 60, "the deleted file to be forgotten")
    check(sb.hit_sources("wqrl0000q") == {sb.d("notes/base.md")}, "the untouched file was disturbed")
    code = sb.stop(proc, signal.SIGTERM)
    check(code == 0, f"`watch run` exited {code} on SIGTERM, expected 0")
    check((sb.wlist().get("watcher") or {}).get("running") is False, "the watcher still shows as running after it stopped")
    r = sb.sage("watch", "once", "--json")
    check(r.code == 0, f"`watch once` after the watcher stopped: {brief(r)}")
    check(sb.status().get("store", {}).get("state") == "ready", "the store isn't ready after the watcher stopped")


@scenario("run-single-instance", "a second `run` or `once` exits 3 while a watcher runs; SIGINT stops the watcher with exit 0")
def s_single(sb):
    sb.seed()
    sb.write("notes/a.md", doc("A", "Only one wqsi0001q."))
    sb.add(sb.d("notes"), "--every", "1s")
    proc = sb.start_run()
    sb.wait_running(proc)
    r = sb.sage("watch", "once", timeout=15)
    check(r.code == 3, f"`watch once` while a watcher runs exited {r.code}, expected 3 ({brief(r)})")
    check(str(proc.pid) in r.err + r.out, f"`watch once` doesn't name the running watcher's pid {proc.pid}: {(r.err + r.out).strip()[:200]!r}")
    second = sb.start_run()
    try:
        second.wait(timeout=15 * SCALE)
    except subprocess.TimeoutExpired:
        raise Fail("a second `watch run` kept running alongside the first")
    check(second.returncode == 3, f"a second `watch run` exited {second.returncode}, expected 3")
    sb.alive(proc)
    code = sb.stop(proc, signal.SIGINT)
    check(code == 0, f"`watch run` exited {code} on SIGINT, expected 0")


@scenario("run-write-lock", "another process holding the store's write lock: `run` waits (alive, reports it) and catches up; `once` waits and succeeds")
def s_lock(sb):
    sb.seed()
    sb.write("notes/a.md", doc("A", "Before the lock wqwl0001q."))
    sb.add(sb.d("notes"), "--every", "1s")
    sb.once()
    lock_path = os.path.join(sb.home, "knowledge.bin.lock")
    fd = os.open(lock_path, os.O_RDWR | os.O_CREAT, 0o644)
    sb.closers.append(lambda: os.close(fd))
    fcntl.flock(fd, fcntl.LOCK_EX)
    proc = sb.start_run()
    sb.wait_running(proc)
    f = sb.write("notes/f.md", doc("F", "Written while locked wqwl0002q."))
    wait_until(lambda: sb.alive(proc) and any("write lock" in (w.get("error") or "") for w in sb.wlist()["watches"]), 40,
               "the watch list to report waiting for the write lock")
    hold(lambda: sb.alive(proc) and f in sb.sources(), 3, "a file was learned while another process held the write lock")
    fcntl.flock(fd, fcntl.LOCK_UN)
    wait_until(lambda: sb.alive(proc) and sb.hit_sources("wqwl0002q") == {f}, 60, "the waiting change to be committed after the lock was released")
    wait_until(lambda: sb.watch("w1").get("state") == "ok", 30, "the lock error to clear")
    check(sb.stop(proc) == 0, "`watch run` didn't exit 0")
    fcntl.flock(fd, fcntl.LOCK_EX)
    g = sb.write("notes/g.md", doc("G", "Once under the lock wqwl0003q."))
    out = open(sb.p("once-locked.log"), "wb")
    once = subprocess.Popen([sb.bin, "watch", "once", "--json"], env=sb.env, cwd=sb.root,
                            stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    out.close()
    sb.procs.append(once)
    hold(lambda: once.poll() is not None, 3, "`watch once` gave up at once instead of waiting for the write lock")
    fcntl.flock(fd, fcntl.LOCK_UN)
    try:
        once.wait(timeout=60 * SCALE)
    except subprocess.TimeoutExpired:
        raise Fail("`watch once` didn't finish after the lock was released")
    check(once.returncode == 0, f"`watch once` exited {once.returncode} after waiting for the lock: {tail(sb.p('once-locked.log'))}")
    check(sb.hit_sources("wqwl0003q") == {g}, "`watch once` didn't learn the file after waiting for the lock")


class Sampler:
    """Polls `sage sources --json` in the background and keeps every snapshot."""

    def __init__(self, sb):
        self.sb = sb
        self.snapshots = []
        self.errors = []
        self.stopped = False
        self.thread = threading.Thread(target=self._loop, daemon=True)
        self.thread.start()

    def _loop(self):
        while not self.stopped:
            try:
                self.snapshots.append(set(self.sb.sources()))
            except Fail as e:
                self.errors.append(str(e))
            time.sleep(0.05)

    def stop(self):
        self.stopped = True
        self.thread.join(timeout=30)


@scenario("run-settle", "bursts are learned once (final content); temp-file and backup-rename saves replace the file without a gap and learn no temp names")
def s_settle(sb):
    sb.seed()
    save = sb.write("notes/save.md", doc("Save", "Saved v1 wqst0001q."))
    sb.add(sb.d("notes"), "--every", "1s")
    sb.once()
    t0 = dict(sb.watch("w1").get("totals") or {})
    proc = sb.start_run()
    sb.wait_running(proc)
    burst = sb.d("notes/burst.md")
    last = None
    for i in range(40):  # a write pattern (one write every 50 ms), not a wait
        last = doc("Burst", f"Burst version wqbu{i:03d}q.")
        sb.write(burst, last)
        time.sleep(0.05)
    final = sha256(last.encode())
    wait_until(lambda: sb.alive(proc) and sb.sources().get(burst, {}).get("content_hash") == final, 60,
               "the burst's final version to be learned")
    t1 = dict(sb.watch("w1").get("totals") or {})
    check(t1.get("added") == t0.get("added", 0) + 1 and t1.get("replaced") == t0.get("replaced", 0),
          f"a 40-write burst on a new file gave totals {t1} (before: {t0}); expected exactly one 'added' and no 'replaced'")
    for i in range(0, 39, 4):
        check(not sb.hits(f"wqbu{i:03d}q"), f"an intermediate burst version (wqbu{i:03d}q) was learned")
    sampler = Sampler(sb)
    try:
        tmp = sb.d("notes/save.tmp.md")
        v2 = doc("Save", "Saved v2 wqst0002q.")
        sb.write(tmp, v2)
        os.rename(tmp, save)
        wait_until(lambda: sb.alive(proc) and sb.sources().get(save, {}).get("content_hash") == sha256(v2.encode()), 60,
                   "the temp-file save to be learned")
        backup = sb.d("notes/save-backup.md")
        v3 = doc("Save", "Saved v3 wqst0003q.")
        os.rename(save, backup)
        sb.write(save, v3)
        os.remove(backup)
        wait_until(lambda: sb.alive(proc) and sb.sources().get(save, {}).get("content_hash") == sha256(v3.encode()), 60,
                   "the backup-rename save to be learned")
    finally:
        sampler.stop()
    check(not sampler.errors, f"`sage sources` failed while the watcher worked: {sampler.errors[:1]}")
    check(len(sampler.snapshots) >= 5, f"only {len(sampler.snapshots)} samples taken")
    gaps = sum(1 for s in sampler.snapshots if save not in s)
    check(gaps == 0, f"save.md was missing from `sage sources` in {gaps} of {len(sampler.snapshots)} samples during editor saves")
    junk = {p for s in sampler.snapshots for p in s if p in (sb.d("notes/save.tmp.md"), sb.d("notes/save-backup.md"))}
    check(not junk, f"temporary names were learned: {sorted(junk)}")
    check(not sb.hits("wqst0001q") and not sb.hits("wqst0002q") and sb.hit_sources("wqst0003q") == {save},
          "after the saves, search doesn't show exactly the last version")
    t2 = dict(sb.watch("w1").get("totals") or {})
    check(t2.get("replaced") == t1.get("replaced", 0) + 2 and t2.get("added") == t1.get("added") and t2.get("forgotten") == t1.get("forgotten"),
          f"two editor saves gave totals {t2} (before: {t1}); expected exactly two 'replaced'")
    check(sb.stop(proc) == 0, "`watch run` didn't exit 0")


@scenario("crash-kill9", "kill -9 of `run` mid-update, four times: each file is its old or new version (never both, never missing), the store reads; a restart finishes")
def s_crash(sb):
    sb.seed()
    n = 300
    root = sb.d("bulk")
    paths = [sb.d("bulk", f"d{i % 10}", f"f{i:03d}.md") for i in range(n)]

    def content(i, v):
        return (f"# File {i}\n\nVersion marker wqk{v}n{i:03d}q for file {i}.\n\n"
                f"## More\n\nFiller text for version {v} of file {i}, wqk{v}m{i:03d}q.\n")

    hashes = {}

    def write_version(v):
        hashes[v] = []
        for i, p in enumerate(paths):
            text = content(i, v)
            sb.write(p, text)
            hashes[v].append(sha256(text.encode()))

    write_version(0)
    sb.add(root, "--every", "1s")
    sb.once(timeout=300)
    stored = [0] * n
    rng = random.Random(20261208)
    for v in range(1, 5):
        write_version(v)
        proc = sb.start_run()
        if v % 2:
            def committed():
                sb.alive(proc)
                srcs = sb.sources()
                return any(srcs.get(p, {}).get("content_hash") == hashes[v][i] for i, p in enumerate(paths))
            wait_until(committed, 90, f"`watch run` to commit some of version {v}", interval=0.02)
        else:
            time.sleep(rng.uniform(0.5, 4.0))  # crash injection at a random moment
        proc.kill()
        proc.wait()
        st = sb.status().get("store", {})
        check(st.get("state") == "ready", f"after kill -9 #{v} the store is {st.get('state')!r}: {st.get('message', '')}")
        srcs = sb.sources()
        check(len(sb.under(root, srcs)) == n, f"after kill -9 #{v}: {len(sb.under(root, srcs))} sources under the folder, expected {n}")
        for i, p in enumerate(paths):
            h = srcs.get(p, {}).get("content_hash")
            allowed = {hashes[stored[i]][i]: stored[i], hashes[v][i]: v}
            check(h in allowed, f"after kill -9 #{v}: {os.path.basename(p)} has a content_hash that is neither its old nor its new version")
            stored[i] = allowed[h]
        for i in rng.sample(range(n), 12):
            cur = stored[i]
            check(sb.hit_sources(f"wqk{cur}n{i:03d}q") == {paths[i]}, f"after kill -9 #{v}: file {i}'s stored version (v{cur}) isn't searchable")
            for old in range(v + 1):
                if old != cur:
                    check(not sb.hits(f"wqk{old}n{i:03d}q"), f"after kill -9 #{v}: file {i} has passages of v{old} and v{cur}")
    sb.once(timeout=300)
    srcs = sb.sources()
    for i, p in enumerate(paths):
        check(srcs.get(p, {}).get("content_hash") == hashes[4][i], f"after the restart {os.path.basename(p)} isn't at the final version")
    for i in rng.sample(range(n), 10):
        for old in range(4):
            check(not sb.hits(f"wqk{old}n{i:03d}q"), f"after the restart, file {i} still has v{old} passages")
    check(len(sb.under(root)) == n, "duplicate or missing sources after the restart")


@scenario("scale-10k", "10,000 files: the first pass learns them all; a pass with nothing changed is quick and writes nothing; then exactly 3 replaced, 2 forgotten, 1 added")
def s_scale(sb):
    sb.seed()
    n = 10000
    root = sb.d("big")
    for i in range(n):
        sb.write(f"big/d{i % 100:02d}/n{i:05d}.md", f"# Note {i}\n\nScale note wqsc{i:05d}q with a little filler text.\n")
    sb.add(root)
    t = time.monotonic()
    sb.once(timeout=900)
    first = time.monotonic() - t
    check(len(sb.under(root)) == n, f"{len(sb.under(root))} of {n} files learned")
    fp = sb.store_fp()
    t = time.monotonic()
    rep = sb.once(timeout=120)
    steady = time.monotonic() - t
    check(rep.get("unchanged") == n, f"the unchanged pass reports unchanged={rep.get('unchanged')!r}")
    check(rep.get("added") == 0 and rep.get("replaced") == 0 and rep.get("forgotten") == 0, f"the unchanged pass changed something: {rep}"[:300])
    check(sb.store_fp() == fp, "the unchanged pass wrote the store")
    check(steady <= 20 * SCALE, f"a pass over 10,000 unchanged files took {steady:.1f}s (bound {20 * SCALE:.0f}s)")
    for i in (5, 6, 7):
        sb.write(f"big/d{i % 100:02d}/n{i:05d}.md", f"# Note {i}\n\nScale note changed wqsz{i:05d}q.\n")
    for i in (8, 9):
        os.remove(sb.d(f"big/d{i % 100:02d}/n{i:05d}.md"))
    sb.write("big/d00/extra.md", "# Extra\n\nOne more wqsx00001q.\n")
    rep = sb.once(timeout=120)
    check((rep.get("replaced"), rep.get("forgotten"), rep.get("added")) == (3, 2, 1),
          f"after 3 edits, 2 deletes, 1 new file: replaced={rep.get('replaced')}, forgotten={rep.get('forgotten')}, added={rep.get('added')}")
    check(len(sb.under(root)) == n - 1, "wrong number of sources after the changes")
    check(not sb.hits("wqsc00005q") and sb.hits("wqsz00005q") and sb.hits("wqsx00001q"), "the changes aren't searchable as expected")
    return f"first pass {first:.1f}s, unchanged pass {steady:.2f}s"


@scenario("no-network", "with only folder and file watches, add / list / once / run open no network connection (proxy sentinel; strace and a network namespace when available)")
def s_no_network(sb):
    sb.seed()
    sentinel = Sentinel()
    sb.closers.append(sentinel.close)
    env = dict(sb.env)
    for k in PROXY_VARS:
        env[k] = f"http://127.0.0.1:{sentinel.port}"
    sb.write("notes/a.md", doc("A", "Offline wqnn0001q."))
    sb.write("single.md", doc("S", "Single offline wqnn0002q."))
    traces = []
    wrap, tr = strace_wrap(sb, "add")
    r = sb.sage("watch", "add", sb.d("notes"), "--json", env=env, wrap=wrap)
    check(r.code == 0, brief(r))
    traces.append(("watch add", tr))
    r = sb.sage("watch", "add", sb.d("single.md"), env=env)
    check(r.code == 0, brief(r))
    wrap, tr = strace_wrap(sb, "list")
    check(sb.sage("watch", "list", "--json", env=env, wrap=wrap).code == 0, "`watch list` failed")
    traces.append(("watch list", tr))
    wrap, tr = strace_wrap(sb, "once")
    sb.once(env=env, wrap=wrap)
    traces.append(("watch once", tr))
    check(sb.hit_sources("wqnn0001q") == {sb.d("notes/a.md")}, "`watch once` didn't learn the folder")
    wrap, tr = strace_wrap(sb, "run")
    proc = sb.start_run(env=env, wrap=wrap)
    sb.wait_running(proc)
    b = sb.write("notes/b.md", doc("B", "Run offline wqnn0003q."))
    wait_until(lambda: sb.alive(proc) and sb.hit_sources("wqnn0003q") == {b}, 60, "`watch run` to learn a new file")
    pid = (sb.wlist().get("watcher") or {}).get("pid")
    check(isinstance(pid, int), "no watcher pid to stop")
    os.kill(pid, signal.SIGTERM)
    try:
        proc.wait(timeout=15 * SCALE)
    except subprocess.TimeoutExpired:
        raise Fail("`watch run` didn't stop on SIGTERM")
    traces.append(("watch run", tr))
    check(sentinel.count == 0, f"{sentinel.count} connection(s) reached the proxy sentinel: something tried the network")
    oracles = ["proxy sentinel"]
    if STRACE:
        oracles.append("strace")
        for what, trace in traces:
            calls = inet_calls(trace)
            if calls:
                raise Fail(f"`sage {what}` made an IP network call: {calls[0][:200]}")
    if UNSHARE:
        oracles.append("network namespace")
        c = sb.write("notes/c.md", doc("C", "No network at all wqnn0004q."))
        r = sb.sage("watch", "once", "--json", wrap=(UNSHARE, "-rn"))
        check(r.code == 0, f"`watch once` in a network namespace with no network: {brief(r)}")
        check(sb.hit_sources("wqnn0004q") == {c}, "`watch once` without any network didn't learn the new file")
    return "oracles: " + ", ".join(oracles)


def ferry_html(stamp, morning="wqfe0001q", spacing=""):
    build = f' data-build="{stamp}"' if spacing else ""
    return (
        "<!DOCTYPE html>\n<html><head><title>Ferry Schedule</title>"
        f"<meta name=\"generated\" content=\"{stamp}\">"
        f"<script>window.built = \"{stamp}\";</script><style>p {{ color: #{stamp[-3:-1]}{stamp[-3:-1]}{stamp[-3:-1]}; }}</style></head>\n"
        "<body>\n<nav><a href=\"/\">Home</a> <a href=\"/about\">About</a> <a href=\"/x\">Timetables</a></nav>\n"
        f"<main{build}>\n{spacing}<h1>Ferry Schedule</h1>\n"
        f"{spacing}<p class=\"lead {stamp[-2:]}\">The morning{spacing and '  '} ferry code is {morning}.</p>\n"
        f"{spacing}<p>The evening ferry code is wqfe0002q.</p>\n</main>\n"
        f"<!-- rendered at {stamp} -->\n<footer>Page generated {stamp}</footer>\n</body></html>\n"
    )


@scenario("url-basic", "a URL watch: add/list fetch nothing; once reads robots.txt then the page (User-Agent sage), learns its text under the normalised URL; not due: no request")
def s_url_basic(sb):
    site = Site()
    sb.closers.append(site.close)
    html = ("<html><head><title>Harbour Notes</title><script>var t='wqub0001q';</script></head><body>"
            "<nav><a href='/a'>navlink wqub0002q</a> <a href='/b'>b</a> <a href='/c'>c</a></nav>"
            "<main><h1>Harbour Notes</h1><p>The harbour gate code is wqub0003q.</p><h2>Tides</h2>"
            "<p>Tide tables mention wqub0004q.</p></main><footer>Footer wqub0005q</footer></body></html>")
    site.page("/page.html", html)
    sb.seed()
    url = site.url("/page.html")
    w = sb.add(url + "#top")
    check(w.get("target") == url, f"target {w.get('target')!r}, expected {url!r}")
    sb.wlist()
    check(site.requests() == [], f"`watch add` / `watch list` made HTTP requests: {[r['path'] for r in site.requests()]}")
    wrap, trace = strace_wrap(sb, "url-once")
    rep = sb.once(wrap=wrap)
    paths = [r["path"] for r in site.requests()]
    check("/robots.txt" in paths and "/page.html" in paths and paths.index("/robots.txt") < paths.index("/page.html"),
          f"requests were {paths}; expected /robots.txt, then /page.html")
    for r in site.requests():
        check("sage" in r["headers"].get("user-agent", "").lower(), f"User-Agent {r['headers'].get('user-agent')!r} doesn't name sage")
    srcs = sb.sources()
    check(url in srcs, f"the page isn't a source under {url!r} (sources: {sorted(s for s in srcs if s.startswith('http'))})")
    check(srcs[url].get("title") == "Harbour Notes", f"title {srcs[url].get('title')!r}, expected 'Harbour Notes'")
    check(srcs[url].get("format") == "html", f"format {srcs[url].get('format')!r}, expected 'html'")
    check(sb.hit_sources("wqub0003q") == {url} and sb.hit_sources("wqub0004q") == {url}, "the page's text isn't searchable under its URL")
    for t in ("wqub0001q", "wqub0002q", "wqub0005q"):
        check(not sb.hits(t), f"script/navigation/footer text {t} was learned")
    check(rep.get("urls_checked") == 1, f"once reports urls_checked={rep.get('urls_checked')!r}")
    w = sb.watch("w1")
    http_ = w.get("http") or {}
    check(w.get("state") == "ok", f"state {w.get('state')!r}, error {w.get('error')!r}")
    check(http_.get("status") == 200 and http_.get("failures") == 0 and http_.get("robots") == "allowed",
          f"http block {http_}")
    check(isinstance(w.get("last_checked"), int) and isinstance(w.get("next_check"), int)
          and abs(w["next_check"] - w["last_checked"] - 21600) <= 2,
          f"next_check {w.get('next_check')} isn't last_checked {w.get('last_checked')} + 6h")
    check(w.get("sources") == 1 and (w.get("totals") or {}).get("added") == 1, f"sources {w.get('sources')}, totals {w.get('totals')}")
    count, fp = len(site.requests()), sb.store_fp()
    rep = sb.once()
    check(len(site.requests()) == count, f"a pass before the URL was due made {len(site.requests()) - count} request(s)")
    check(rep.get("urls_checked") == 0, f"a pass before the URL was due reports urls_checked={rep.get('urls_checked')!r}")
    check(sb.store_fp() == fp, "a pass with nothing due wrote the store")
    if trace:
        foreign = [l for l in inet_calls(trace)
                   if not ('inet_addr("127.0.0.1")' in l and f"htons({site.port})" in l)]
        if foreign:
            raise Fail(f"`watch once` contacted something other than the watched host: {foreign[0][:200]}")
        return "strace: only the watched host"


@scenario("url-conditional", "If-None-Match / If-Modified-Since sent; 304 and markup-only changes write nothing (new ETag kept); a text change replaces the page")
def s_url_conditional(sb):
    site = Site()
    sb.closers.append(site.close)
    st = {"etag": '"v1"', "lm": "Mon, 07 Dec 2026 10:00:00 GMT", "body": ferry_html("2026-12-01T10:00:00Z")}

    def page(req):
        if req["headers"].get("if-none-match") == st["etag"]:
            return 304, {"ETag": st["etag"]}, b""
        return 200, {"Content-Type": "text/html; charset=utf-8", "ETag": st["etag"], "Last-Modified": st["lm"]}, st["body"].encode()

    site.route("/ferry.html", page)
    sb.seed()
    url = site.url("/ferry.html")
    sb.add(url, "--every", "15m")
    sb.once()
    check(sb.hit_sources("wqfe0001q") == {url}, "the page wasn't learned")
    fp = sb.store_fp()
    learned = sb.sources().get(url, {}).get("learned_at")
    sb.once("--force")
    last = site.requests("/ferry.html")[-1]["headers"]
    check(last.get("if-none-match") == '"v1"', f"If-None-Match was {last.get('if-none-match')!r}, expected '\"v1\"'")
    check(last.get("if-modified-since") == st["lm"], f"If-Modified-Since was {last.get('if-modified-since')!r}")
    check(sb.store_fp() == fp, "a 304 wrote the store")
    check((sb.watch("w1").get("http") or {}).get("status") == 304, f"http.status {(sb.watch('w1').get('http') or {}).get('status')!r} after a 304")
    st.update(etag='"v2"', lm="Tue, 08 Dec 2026 10:00:00 GMT", body=ferry_html("2026-12-08T09:59:59Z", spacing="\n    "))
    sb.once("--force")
    check(sb.store_fp() == fp, "a page whose HTML changed only in markup, script, comments, footer and whitespace was re-learned")
    check(sb.sources().get(url, {}).get("learned_at") == learned, "learned_at changed although the text didn't")
    check((sb.watch("w1").get("http") or {}).get("etag") == '"v2"', f"the new ETag wasn't stored: {(sb.watch('w1').get('http') or {}).get('etag')!r}")
    sb.once("--force")
    check(site.requests("/ferry.html")[-1]["headers"].get("if-none-match") == '"v2"', "the next request didn't send the new ETag")
    st.update(etag='"v3"', body=ferry_html("2026-12-08T10:30:00Z", morning="wqfe0003q"))
    rep = sb.once("--force")
    check(not sb.hits("wqfe0001q") and sb.hit_sources("wqfe0003q") == {url}, "the changed page wasn't replaced (old text gone, new text found)")
    check(sb.hit_sources("wqfe0002q") == {url}, "unchanged text of the page went missing")
    check([c.get("source") for c in actions(rep, "replaced")] == [url], f"replaced changes: {actions(rep, 'replaced')}")


@scenario("url-content-types", "text/plain, text/markdown, text/plain .md and application/pdf are learned; image/png and octet-stream fail with 'content type'")
def s_url_types(sb):
    site = Site()
    sb.closers.append(site.close)
    site.page("/notes.txt", "Plain notes mention wqct0001q.\n", "text/plain; charset=utf-8")
    site.page("/readme", "# Readme Title\n\nMarkdown body wqct0002q.\n", "text/markdown")
    site.page("/plain.md", "# Plain Md\n\nServed as plain wqct0003q.\n", "text/plain")
    site.page("/doc.pdf", make_pdf("The pdf token is wqct0004q."), "application/pdf")
    site.page("/img.png", PNG_BYTES, "image/png")
    site.page("/blob", b"wqct0005q data", "application/octet-stream")
    sb.seed()
    want = {"/notes.txt": ("text", "wqct0001q"), "/readme": ("markdown", "wqct0002q"),
            "/plain.md": ("markdown", "wqct0003q"), "/doc.pdf": ("pdf", "wqct0004q")}
    ids = {}
    for path in ["/notes.txt", "/readme", "/plain.md", "/doc.pdf", "/img.png", "/blob"]:
        ids[path] = sb.add(site.url(path))["id"]
    sb.once()
    srcs = sb.sources()
    for path, (fmt, token) in want.items():
        url = site.url(path)
        check(url in srcs, f"{path} wasn't learned")
        check(srcs[url].get("format") == fmt, f"{path}: format {srcs[url].get('format')!r}, expected {fmt!r}")
        check(sb.hit_sources(token) == {url}, f"{path}: its text isn't searchable under the URL")
    check(srcs[site.url("/readme")].get("title") == "Readme Title", f"markdown title {srcs[site.url('/readme')].get('title')!r}")
    for path in ("/img.png", "/blob"):
        check(site.url(path) not in srcs, f"{path} was learned")
        w = sb.watch(ids[path])
        check(w.get("state") == "error" and "content type" in (w.get("error") or "").lower(),
              f"{path}: state {w.get('state')!r}, error {w.get('error')!r}; expected an error naming the content type")


@scenario("url-redirects-and-size", "same-host redirects are followed (learned under the watched URL); other hosts, loops and non-http targets fail without being requested; >10 MiB fails")
def s_url_redirects(sb):
    site = Site()
    sb.closers.append(site.close)
    big = 11 * 1024 * 1024

    def stream(total):
        chunk = b"wqrd0009q filler text " * 3000
        sent = 0
        while sent < total:
            yield chunk
            sent += len(chunk)

    site.route("/big.txt", lambda req: (200, {"Content-Type": "text/plain"}, stream(big)))
    site.route("/big-cl.txt", lambda req: (200, {"Content-Type": "text/plain", "Content-Length": str(big)}, stream(big)))
    site.redirect("/r1", "/r2")
    site.redirect("/r2", "/final.html", status=301)
    site.page("/final.html", "<html><head><title>Final</title></head><body><p>Arrived wqrd0001q.</p></body></html>")
    site.redirect("/away", f"http://localhost:{site.port}/final.html")
    for i in range(20):
        site.redirect(f"/loop{i}", f"/loop{i + 1}")
    site.redirect("/to-file", "file:///etc/hostname")
    sb.seed()
    ids = {p: sb.add(site.url(p))["id"] for p in ["/big.txt", "/big-cl.txt", "/r1", "/away", "/loop0", "/to-file"]}
    sb.once(timeout=240)
    srcs = sb.sources()
    for p in ("/big.txt", "/big-cl.txt"):
        w = sb.watch(ids[p])
        check(site.url(p) not in srcs, f"{p} (11 MiB) was learned")
        check(w.get("state") == "error" and "10 MiB" in (w.get("error") or ""), f"{p}: error {w.get('error')!r}, expected 'larger than 10 MiB'")
    check(not sb.hits("wqrd0009q"), "text from the oversized body was learned")
    r1 = site.url("/r1")
    check(r1 in srcs and site.url("/final.html") not in srcs, "a same-host redirect chain wasn't learned under the watched URL")
    check(sb.hit_sources("wqrd0001q") == {r1}, "the redirect target's text isn't searchable under the watched URL")
    w = sb.watch(ids["/away"])
    check(w.get("state") == "error" and "another host" in (w.get("error") or ""), f"/away: error {w.get('error')!r}, expected 'redirected to another host'")
    check(not any("localhost" in r["headers"].get("host", "") for r in site.requests()), "the other host was requested")
    w = sb.watch(ids["/loop0"])
    check(w.get("state") == "error" and "redirect" in (w.get("error") or "").lower(), f"/loop0: error {w.get('error')!r}")
    loops = [r for r in site.requests() if r["path"].startswith("/loop")]
    check(len(loops) <= 6, f"{len(loops)} requests along a redirect chain; at most 1 + 5 redirects allowed")
    w = sb.watch(ids["/to-file"])
    check(w.get("state") == "error" and site.url("/to-file") not in srcs, "a redirect to file: wasn't refused")


@scenario("url-robots", "robots.txt: Disallow blocks the page (never requested), longest match and the 'sage' group win, one fetch per host per pass, 5xx fails the check")
def s_url_robots(sb):
    s1, s2, s3 = Site(), Site(), Site()
    for s in (s1, s2, s3):
        sb.closers.append(s.close)
    s1.page("/robots.txt", "User-agent: *\nDisallow: /private/\nAllow: /a/open/\nDisallow: /a/\n", "text/plain")
    for path, token in (("/private/p.html", "wqro0001q"), ("/public/p.html", "wqro0002q"),
                        ("/a/open/p.html", "wqro0003q"), ("/a/closed.html", "wqro0004q")):
        s1.page(path, f"<html><head><title>{path}</title></head><body><p>Page {token}.</p></body></html>")
    s2.page("/robots.txt", "User-agent: *\nAllow: /\n\nUser-agent: SAGE\nDisallow: /docs/\n", "text/plain")
    s2.page("/docs/x.html", "<html><body><p>Docs wqro0005q.</p></body></html>")
    s2.page("/other.html", "<html><body><p>Other wqro0006q.</p></body></html>")
    s3.page("/robots.txt", "oops", "text/plain", status=500)
    s3.page("/p.html", "<html><body><p>Unreachable wqro0007q.</p></body></html>")
    sb.seed()
    ids = {}
    for site, path in ((s1, "/private/p.html"), (s1, "/public/p.html"), (s1, "/a/open/p.html"), (s1, "/a/closed.html"),
                       (s2, "/docs/x.html"), (s2, "/other.html"), (s3, "/p.html")):
        ids[site.url(path)] = sb.add(site.url(path))["id"]
    sb.once()
    srcs = sb.sources()
    check(len(s1.requests("/robots.txt")) == 1, f"robots.txt of one host fetched {len(s1.requests('/robots.txt'))} times in one pass, expected 1")
    for site, path in ((s1, "/private/p.html"), (s1, "/a/closed.html"), (s2, "/docs/x.html")):
        check(not site.requests(path), f"{path} was requested although robots.txt disallows it")
        w = sb.watch(ids[site.url(path)])
        check(w.get("state") == "error" and "robots" in (w.get("error") or "").lower(), f"{path}: error {w.get('error')!r}")
        check((w.get("http") or {}).get("robots") == "disallowed", f"{path}: http.robots {(w.get('http') or {}).get('robots')!r}")
        check(site.url(path) not in srcs, f"{path} was learned")
    for site, path, token in ((s1, "/public/p.html", "wqro0002q"), (s1, "/a/open/p.html", "wqro0003q"), (s2, "/other.html", "wqro0006q")):
        check(sb.hit_sources(token) == {site.url(path)}, f"{path} (allowed) wasn't learned")
    check(not s3.requests("/p.html"), "a page was requested although its robots.txt answered 500")
    w = sb.watch(ids[s3.url("/p.html")])
    check(w.get("state") == "error" and (w.get("http") or {}).get("failures") == 1, f"robots.txt 500: state {w.get('state')!r}, http {w.get('http')}")


@scenario("url-backoff", "failures keep the memories and back off (every x 2^n, Retry-After wins, capped); not due: not requested; a success resets")
def s_url_backoff(sb):
    site = Site()
    sb.closers.append(site.close)
    st = {"mode": "ok"}
    html = "<html><head><title>Status Board</title></head><body><p>Board token wqbo0001q.</p></body></html>"

    def page(req):
        m = st["mode"]
        if m == "ok":
            return 200, {"Content-Type": "text/html"}, html.encode()
        if m == "503":
            return 503, {"Content-Type": "text/plain", "Retry-After": "86400"}, b"busy"
        return int(m), {"Content-Type": "text/plain"}, b"error"

    site.route("/board.html", page)
    sb.seed()
    url = site.url("/board.html")
    sb.add(url, "--every", "15m")
    sb.once()
    check(sb.hit_sources("wqbo0001q") == {url}, "the page wasn't learned")

    def after(mode, failures, gap, force=True):
        st["mode"] = mode
        sb.once(*(["--force"] if force else []))
        w = sb.watch("w1")
        http_ = w.get("http") or {}
        check(http_.get("failures") == failures, f"after {mode}: failures {http_.get('failures')!r}, expected {failures}")
        check(isinstance(w.get("next_check"), int) and isinstance(w.get("last_checked"), int)
              and abs(w["next_check"] - w["last_checked"] - gap) <= 2,
              f"after {mode}: next_check - last_checked = {(w.get('next_check') or 0) - (w.get('last_checked') or 0)}, expected {gap}")
        check(sb.hit_sources("wqbo0001q") == {url}, f"after {mode}: the page's memories are gone")
        return w

    w = after("500", 1, 1800)
    check(w.get("state") == "error" and "500" in (w.get("error") or ""), f"after a 500: state {w.get('state')!r}, error {w.get('error')!r}")
    n = len(site.requests("/board.html"))
    sb.once()
    check(len(site.requests("/board.html")) == n, "a pass before the backed-off check was due requested the page")
    after("500", 2, 3600)
    after("503", 3, 86400)
    after("404", 4, 14400)
    w = after("ok", 0, 900)
    check(w.get("state") == "ok" and w.get("error") is None, f"after a success: state {w.get('state')!r}, error {w.get('error')!r}")


# ── main ─────────────────────────────────────────────────────────────────────────────────────

def main():
    global SCALE, STRACE, UNSHARE, VERBOSE
    ap = argparse.ArgumentParser(description="Black-box acceptance scenarios for `sage watch` (docs/WATCH_SPEC.md).")
    ap.add_argument("--bin", help="path to the sage-cli binary under test")
    ap.add_argument("--only", help="run only these scenario ids (comma-separated)")
    ap.add_argument("--list", action="store_true", help="list the scenarios and exit")
    ap.add_argument("--keep", action="store_true", help="keep each scenario's sandbox for inspection")
    ap.add_argument("--scale", type=float, default=1.0, help="multiply every deadline (slow machines, debug builds)")
    ap.add_argument("--workdir", help="where to create the sandboxes (default: the system temp directory)")
    ap.add_argument("--verbose", action="store_true", help="print a traceback for runner errors")
    args = ap.parse_args()
    if args.list:
        for sid, title, _ in SCENARIOS:
            print(f"{sid:24} {title}")
        return 0
    if not args.bin:
        ap.error("--bin is required")
    binary = os.path.realpath(args.bin)
    if not (os.path.isfile(binary) and os.access(binary, os.X_OK)):
        print(f"not an executable: {args.bin}", file=sys.stderr)
        return 2
    SCALE, VERBOSE = max(args.scale, 0.1), args.verbose
    selected = SCENARIOS
    if args.only:
        want = [s.strip() for s in args.only.split(",") if s.strip()]
        known = {sid for sid, _, _ in SCENARIOS}
        unknown = [s for s in want if s not in known]
        if unknown:
            print(f"unknown scenario id(s): {', '.join(unknown)} (see --list)", file=sys.stderr)
            return 2
        selected = [s for s in SCENARIOS if s[0] in want]
    STRACE = probe(["strace", "-f", "-qq", "-o", os.devnull, "-e", "trace=connect", "true"])
    UNSHARE = probe(["unshare", "-rn", "true"])
    workroot = os.path.realpath(tempfile.mkdtemp(prefix="sage-watch-acceptance-", dir=args.workdir))
    probe_box = Sandbox(workroot, "version", binary)  # even `--version` runs with a sandboxed SAGE_HOME
    try:
        version = probe_box.sage("--version", timeout=30).out.strip()
    except Exception as e:
        version = f"? ({e})"
    finally:
        probe_box.cleanup(False)
    print(f"sage watch acceptance: {binary} ({version}); strace: {'yes' if STRACE else 'no'}; "
          f"network namespace: {'yes' if UNSHARE else 'no'}; sandboxes in {workroot}", flush=True)
    counts = {"PASS": 0, "FAIL": 0, "SKIP": 0}
    for sid, title, fn in selected:
        sb = Sandbox(workroot, sid, binary)
        start = time.monotonic()
        note = None
        try:
            note = fn(sb)
            status = "PASS"
        except Skip as e:
            status, note = "SKIP", str(e)
        except Fail as e:
            status, note = "FAIL", str(e)
        except Exception as e:  # a bug in the runner or a wildly unexpected output
            status, note = "FAIL", f"runner error: {type(e).__name__}: {e}"
            if VERBOSE:
                traceback.print_exc()
        finally:
            sb.cleanup(args.keep)
        counts[status] += 1
        line = f"{status} {sid} ({time.monotonic() - start:.1f}s)"
        print(line + (f" - {note}" if note else ""), flush=True)
    if not args.keep:
        shutil.rmtree(workroot, ignore_errors=True)
    total = sum(counts.values())
    print(f"\n{counts['PASS']} passed, {counts['FAIL']} failed, {counts['SKIP']} skipped, of {total} scenarios")
    return 1 if counts["FAIL"] else 0


if __name__ == "__main__":
    sys.exit(main())
