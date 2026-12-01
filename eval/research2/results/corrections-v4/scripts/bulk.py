#!/usr/bin/env python3
"""A6 §21.8 / A8 §22.5 bulk learning: a fresh sandbox, research dev's corpus in one `learn`, its 38 timeline
steps, then the 20 books (~/.sage/corpus/*.txt, copied into the sandbox) in one `learn --json`,
timed as that process's wall clock.

  python3 bulk.py --name NAME --bin SAGE [--config TOML] [--learn-json-ok] --out OUT.json
"""
import argparse
import glob
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

WT = "/home/cwolff/Code/sage-r4-wt/corrections-v3"
sys.path.insert(0, os.path.join(WT, "eval"))
from run_eval import sandbox_env, parse_json_output  # noqa: E402

SPLIT = os.path.join(WT, "eval/research/dev")
BOOKS = os.path.expanduser("~/.sage/corpus")


def run(cmd, env, cwd):
    t0 = time.perf_counter()
    p = subprocess.run(cmd, env=env, cwd=cwd, capture_output=True, text=True, errors="replace")
    return p.returncode, time.perf_counter() - t0, p.stdout, p.stderr


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--name", required=True)
    ap.add_argument("--bin", required=True)
    ap.add_argument("--config")
    ap.add_argument("--no-json", action="store_true", help="the books learn without --json")
    ap.add_argument("--out", required=True)
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    a.bin = os.path.abspath(a.bin)

    sb = tempfile.mkdtemp(prefix=f"sage-r5c-bulk-{a.name}-", dir="/tmp")
    os.symlink(sb, os.path.join(sb, ".sage"))
    env, _ = sandbox_env(sb)
    corpus = os.path.join(sb, "corpus")
    os.makedirs(corpus)
    shutil.copytree(os.path.join(SPLIT, "docs"), os.path.join(corpus, "docs"))
    timeline = [json.loads(l) for l in open(os.path.join(SPLIT, "timeline.jsonl")) if l.strip()]
    for top in sorted({st["path"].split("/")[0] for st in timeline if st.get("action") == "learn"}):
        if top != "docs":
            shutil.copytree(os.path.join(SPLIT, top), os.path.join(corpus, top))
    bdir = os.path.join(corpus, "books")
    os.makedirs(bdir)
    books = []
    for p in sorted(glob.glob(os.path.join(BOOKS, "*.txt"))):  # only the corpus .txt files are read
        dst = os.path.join(bdir, os.path.basename(p))
        shutil.copyfile(p, dst)
        books.append(dst)
    if a.config:
        shutil.copyfile(a.config, os.path.join(sb, "config.toml"))

    out = {"name": a.name, "bin": a.bin, "config": a.config,
           "config_toml": open(a.config).read() if a.config else None,
           "sandbox": sb, "started": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
           "uptime_before": subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()}
    rc, _, vo, ve = run([a.bin, "--version"], env, sb)
    out["version"] = (vo or ve).strip()

    docs = [os.path.join(corpus, "docs", n) for n in sorted(os.listdir(os.path.join(corpus, "docs")))]
    rc, sec, so, se = run([a.bin, "learn"] + docs, env, sb)
    out["corpus"] = {"rc": rc, "seconds": round(sec, 3), "files": len(docs)}
    if rc != 0:
        out["corpus"]["stderr"] = se[-500:]
    tl = []
    for st in timeline:
        imp = bool(st.get("important"))
        base = [a.bin, "remember", st["text"]] if st["action"] == "remember" else \
            [a.bin, "learn", os.path.join(corpus, st["path"])]
        rc, sec, so, se = run(base + (["--important"] if imp else []), env, sb)
        rec = {"id": st["id"], "action": st["action"], "important": imp, "rc": rc, "seconds": round(sec, 3)}
        if rc != 0 and imp:
            rc2, sec2, _, se2 = run(base, env, sb)
            rec["retry_without_important"] = {"rc": rc2, "seconds": round(sec2, 3)}
            rec["seconds_total"] = round(sec + sec2, 3)
        if (rec.get("retry_without_important") or {}).get("rc", rc) != 0:
            rec["stderr"] = se[-300:]
        tl.append(rec)
    out["timeline"] = tl
    out["timeline_seconds"] = round(sum(s.get("seconds_total", s["seconds"]) for s in tl), 3)
    out["timeline_failures"] = [s["id"] for s in tl
                                if (s.get("retry_without_important") or {}).get("rc", s["rc"]) != 0]
    out["research_dev_seconds"] = round(out["corpus"]["seconds"] + out["timeline_seconds"], 3)

    out["uptime_before_books"] = subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()
    cmd = [a.bin, "learn"] + books + ([] if a.no_json else ["--json"])
    rc, sec, so, se = run(cmd, env, sb)
    out["books"] = {"rc": rc, "seconds": round(sec, 3), "files": len(books)}
    data = parse_json_output(so) if not a.no_json else None
    if isinstance(data, dict):
        out["books"]["json"] = data
    else:
        out["books"]["stdout_tail"] = so[-2000:]
    if rc != 0:
        out["books"]["stderr"] = se[-1000:]
    out["uptime_after"] = subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()
    rc, _, so, _ = run([a.bin, "status", "--json"], env, sb)
    out["status"] = parse_json_output(so) if rc == 0 else None
    out["store_bytes"] = {n: os.path.getsize(os.path.join(sb, n)) for n in sorted(os.listdir(sb))
                          if os.path.isfile(os.path.join(sb, n)) and not os.path.islink(os.path.join(sb, n))}
    out["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    with open(a.out, "w") as f:
        json.dump(out, f, indent=1)
    print(f"{a.name}: research dev {out['research_dev_seconds']} s (failures {out['timeline_failures']}), "
          f"books {out['books']['seconds']} s rc={out['books']['rc']}")
    if not a.keep:
        shutil.rmtree(sb)


if __name__ == "__main__":
    main()
