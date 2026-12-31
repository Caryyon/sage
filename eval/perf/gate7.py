#!/usr/bin/env python3
"""Gate 7 (speed) harness. See gate7-METHOD.md for what is measured and why.

  gate7.py learn  SAGE_BIN CORPUS_DIR WORK_DIR RUNS          -> learn runs, fresh store each
  gate7.py warm   SAGE_BIN HOME_DIR QUERIES REPS WARMUP       -> MCP stdio search latencies
  gate7.py cold   SAGE_BIN HOME_DIR QUERIES N [--lexical-only] -> one `sage search` process per query

Every SAGE process runs as `/usr/bin/time -v taskset -c $GATE7_CPUS sage …` (default 0-3) with
HOME=SAGE_HOME=<sandbox> (a `.sage -> .` symlink in it). Results are JSON on stdout.
"""
import json, os, re, shutil, statistics, subprocess, sys, tempfile, time

CPUS = os.environ.get("GATE7_CPUS", "0-3")


def env_for(home):
    e = {k: v for k, v in os.environ.items() if not k.startswith("SAGE_")}
    e.update(HOME=home, SAGE_HOME=home)
    return e


def sandbox(home):
    os.makedirs(home, exist_ok=True)
    link = os.path.join(home, ".sage")
    if not os.path.lexists(link):
        os.symlink(".", link)


def wrap(sage, args, tv):
    return ["/usr/bin/time", "-v", "-o", tv, "taskset", "-c", CPUS, sage, *args]


def parse_time_v(path):
    txt = open(path).read()
    rss = int(re.search(r"Maximum resident set size \(kbytes\): (\d+)", txt).group(1))
    m = re.search(r"Elapsed \(wall clock\) time \(h:mm:ss or m:ss\): (.+)", txt).group(1).strip()
    parts = [float(p) for p in m.split(":")]
    wall = sum(p * 60 ** i for i, p in enumerate(reversed(parts)))
    return {"peak_rss_mib": round(rss / 1024, 1), "wall_s": round(wall, 2)}


def pct(xs, p):
    xs = sorted(xs)
    k = (len(xs) - 1) * p / 100
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def summary(ms):
    return {"n": len(ms), "p50_ms": round(pct(ms, 50), 1), "p95_ms": round(pct(ms, 95), 1),
            "p99_ms": round(pct(ms, 99), 1), "mean_ms": round(statistics.mean(ms), 1), "max_ms": round(max(ms), 1)}


def du(path):
    return sum(os.path.getsize(os.path.join(path, f)) for f in os.listdir(path)
               if os.path.isfile(os.path.join(path, f)))


def cmd_learn(sage, corpus, work, runs):
    out = []
    for r in range(int(runs)):
        home = os.path.join(work, f"learn-{r + 1}")
        shutil.rmtree(home, ignore_errors=True)
        sandbox(home)
        subprocess.run(["sh", "-c", f"cat {corpus}/* > /dev/null"], check=True)  # warm the page cache
        tv = os.path.join(work, f"learn-{r + 1}.time")
        t = time.monotonic()
        p = subprocess.run(wrap(sage, ["learn", corpus, "--json"], tv), env=env_for(home), capture_output=True, text=True)
        wall = time.monotonic() - t
        if p.returncode != 0:
            sys.exit(f"learn failed: {p.stderr[-2000:]}")
        rep = json.loads(p.stdout)
        res = {"run": r + 1, "wall_s": round(wall, 2), **{k: v for k, v in parse_time_v(tv).items() if k != "wall_s"},
               "store_bytes": du(home), "report": {k: v for k, v in rep.items() if not isinstance(v, (list, dict))}}
        print(json.dumps(res), file=sys.stderr)
        out.append(res)
    print(json.dumps({"learn": out}, indent=1))


class Mcp:
    def __init__(self, sage, home, tv):
        self.p = subprocess.Popen(wrap(sage, ["mcp"], tv), env=env_for(home), stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1)
        self.id = 0

    def call(self, method, params=None, notify=False):
        msg = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        if not notify:
            self.id += 1
            msg["id"] = self.id
        self.p.stdin.write(json.dumps(msg) + "\n")
        self.p.stdin.flush()
        if notify:
            return None
        while True:
            line = self.p.stdout.readline()
            if not line:
                sys.exit("mcp server exited")
            r = json.loads(line)
            if r.get("id") == self.id:
                if "error" in r:
                    sys.exit(f"mcp error: {r['error']}")
                return r["result"]

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=600)


def cmd_warm(sage, home, queries, reps, warmup):
    qs = [q.strip() for q in open(queries) if q.strip()]
    tv = os.path.join(tempfile.mkdtemp(prefix="gate7-"), "mcp.time")
    t0 = time.monotonic()
    m = Mcp(sage, home, tv)
    m.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "gate7", "version": "1"}})
    m.call("notifications/initialized", notify=True)
    for q in qs[: int(warmup)]:
        m.call("tools/call", {"name": "search", "arguments": {"query": q}})
        ready = ready if "ready" in locals() else time.monotonic() - t0  # start to first result
    reps_out, allms, empty = [], [], 0
    for r in range(int(reps)):
        ms = []
        for q in qs:
            t = time.perf_counter()
            res = m.call("tools/call", {"name": "search", "arguments": {"query": q}})
            ms.append((time.perf_counter() - t) * 1000)
            if res.get("isError"):
                sys.exit(f"search error: {res}")
        reps_out.append(summary(ms))
        allms += ms
        print(json.dumps({"rep": r + 1, **reps_out[-1]}), file=sys.stderr)
    m.close()
    print(json.dumps({"warm": {"ready_s": round(ready, 2), "reps": reps_out, "all": summary(allms),
                               **parse_time_v(tv)}}, indent=1))


def cmd_cold(sage, home, queries, n, lexical=False):
    qs = [q.strip() for q in open(queries) if q.strip()][: int(n)]
    d = tempfile.mkdtemp(prefix="gate7-")
    ms, rss = [], []
    for i, q in enumerate(qs):
        tv = os.path.join(d, f"{i}.time")
        args = ["search", q, "--json"] + (["--lexical-only"] if lexical else [])
        t = time.perf_counter()
        p = subprocess.run(wrap(sage, args, tv), env=env_for(home), capture_output=True, text=True)
        ms.append((time.perf_counter() - t) * 1000)
        if p.returncode != 0:
            sys.exit(f"search failed: {p.stderr[-2000:]}")
        rss.append(parse_time_v(tv)["peak_rss_mib"])
    shutil.rmtree(d)
    print(json.dumps({"cold": {"lexical_only": lexical, **summary(ms), "peak_rss_mib_max": max(rss)}}, indent=1))


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[0] == "learn":
        cmd_learn(*a[1:5])
    elif a[0] == "warm":
        cmd_warm(*a[1:6])
    elif a[0] == "cold":
        cmd_cold(*a[1:5], lexical="--lexical-only" in a)
    else:
        sys.exit(__doc__)
