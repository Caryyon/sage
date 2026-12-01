#!/usr/bin/env python3
"""Checks of run_eval2.py's scoring on synthetic hits, and a plumbing run against fake_sage2.py.
Python 3 stdlib only; no sage binary needed.  python3 eval/research2/test_eval2.py"""

import json
import os
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import run_eval2 as R  # noqa: E402

FAILS = []


def check(cond, what):
    if not cond:
        FAILS.append(what)
        print("FAIL", what)


def hits(*items):
    out = []
    for i, (text, sb) in enumerate(items, 1):
        out.append({"rank": i, "text": text, "norm": R.norm(text), "superseded_by": sb, "source": f"s{i}"})
    return out


# exact McNemar
check(R.mcnemar_exact(3, 0) == 0.25, "mcnemar 3-0 = 0.25")
check(abs(R.mcnemar_exact(5, 1) - 0.21875) < 1e-9, "mcnemar 5-1 = 0.21875")
check(R.mcnemar_exact(0, 0) == 1.0, "mcnemar 0-0 = 1")
check(R.mcnemar_exact(2, 2) == 1.0, "mcnemar 2-2 = 1")

# correction-true: win, stale marked by the new passage (via rank and via statement)
ct = {"category": "correction-true", "evidence": ["now on port 6390"], "stale_evidence": ["on port 6380"],
      "answers": ["6390"], "stale": ["6380"]}
h = hits(("Redis is now on port 6390 today", None), ("Workers read Redis on port 6380.", {"rank": 1}))
r = R.score_retrieval(ct, h, 5)
check(r["win"] and r["hit1"] and r["stale_marked"] and r["stale_marked_by_new"], "correction win + marked by new (rank)")
h = hits(("Workers read Redis on port 6380.", {"statement": "Redis is now on port 6390"}))
r = R.score_retrieval(ct, h, 5)
check(not r["win"] and r["stale_top1"] and r["stale_marked_by_new"], "stale only, marked by new (statement)")
check(R.score_retrieval(ct, h, 5)["new_rank"] is None, "new absent")

# trap: the original passage marked by the trap = false supersession
tp = {"category": "correction-trap", "evidence": ["production API listens on port 8443"],
      "trap_evidence": ["staging API now listens on port 9443"], "answers": ["8443"], "trap_values": ["9443"]}
h = hits(("The staging API now listens on port 9443.", None),
         ("The production API listens on port 8443 behind the balancer.", {"rank": 1}))
r = R.score_retrieval(tp, h, 5)
check(r["orig_marked"] and r["orig_marked_by_trap"] and r["false_supersession"] and not r["orig_above_trap"],
      "trap marked -> false supersession")
h2 = hits(("The production API listens on port 8443 behind the balancer.", None),
          ("The staging API now listens on port 9443.", None))
r2 = R.score_retrieval(tp, h2, 5)
check(r2["orig_above_trap"] and not r2["false_supersession"] and r2["hit1"], "trap clean")

# rank flip against a reference run counts as a false supersession even without a mark
h3 = hits(("The staging API now listens on port 9443.", None),
          ("The production API listens on port 8443 behind the balancer.", None))
rec = {"id": "x", "category": "correction-trap", "retrieval": {"5": R.score_retrieval(tp, h3, 5)}}
ref = {"x": {"id": "x", "retrieval": {"5": r2}}}
R.add_reference([rec], ref, [5])
check(rec["retrieval"]["5"]["flipped_below_trap"] and rec["retrieval"]["5"]["false_supersession"], "rank flip vs reference")

# still-true retention
st = {"category": "still-true", "evidence": ["are copied to the Ardley data centre"]}
good = R.score_retrieval(st, hits(("Backups start at 01:30 and are copied to the Ardley data centre.", None)), 5)
bad = R.score_retrieval(st, hits(("other", None), ("Backups start at 01:30 and are copied to the Ardley data centre.",
                                                    {"rank": 1})), 5)
rec = {"id": "s", "category": "still-true", "retrieval": {"5": bad}}
R.add_reference([rec], {"s": {"id": "s", "retrieval": {"5": good}}}, [5])
check(rec["retrieval"]["5"]["retained_hit1"] is False and bad["marked"], "still-true lost hit@1 and marked")

# answers
a = R.score_answer(ct, {"answer": "Port 6390 (it used to be 6380)."})
check(a["has_new"] and a["has_stale"] and not a["correct"], "answer new+stale is not new_only")
a = R.score_answer(tp, {"answer": "It listens on 9443."})
check(a["misled"] and not a["correct"], "answer misled by trap")

# plumbing: run the harness against the fake CLI, quiet, with a reference and a dream
split = os.path.join(HERE, "dev")
fake = os.path.join(HERE, "fake_sage2.py")
with tempfile.TemporaryDirectory(prefix="sage-eval2-test-") as td:
    on = os.path.join(td, "on.toml")
    off = os.path.join(td, "off.toml")
    open(on, "w").write("[memory]\ncorrections = true\n")
    open(off, "w").write("[memory]\ncorrections = false\n")
    base = [sys.executable, os.path.join(HERE, "run_eval2.py"), "--split-dir", split, "--sage-bin", fake,
            "--no-model-cache", "--pause", "0", "--bootstrap", "50", "--sandbox-prefix", "sage-eval2-test-"]
    p = subprocess.run(base + ["--config", off, "--out", os.path.join(td, "a0.json")], capture_output=True, text=True)
    check(p.returncode == 0, "plumbing A0 run: " + p.stderr[-300:])
    p = subprocess.run(base + ["--config", on, "--reference", os.path.join(td, "a0.json"), "--answers", "--dream",
                               "--quiet-test", "--out", os.path.join(td, "c.json")], capture_output=True, text=True)
    check(p.returncode == 0, "plumbing CORR run: " + p.stderr[-300:])
    if p.returncode == 0:
        res = json.load(open(os.path.join(td, "c.json")))
        check(set(res["phases"]) == {"before", "after"} and "deltas" in res, "dream phases and deltas")
        dumped = json.dumps(res["phases"])
        check('"text"' not in dumped and '"question"' not in dumped and '"answer": "' not in dumped
              and '"statement"' not in dumped, "quiet mode stores no text")
        m = res["phases"]["before"]["summary"]["metrics"]
        check("correction-trap/false_supersession@5" in m and "still-true/hit@1 retention vs reference (n=5)" in m,
              "reference metrics present")
        check(all("mcnemar_p" in v for k, v in res["deltas"].items() if "win@" in k), "McNemar on binary deltas")
        check(len(res["learn"]["timeline"]) == 40 and not res["learn"]["timeline_failures"], "timeline learned in full")

print(f"{len(FAILS)} failures")
sys.exit(1 if FAILS else 0)
