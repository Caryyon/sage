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

# ---- audit 2026-12-01: false supersession by rank flip, against a reference run ----
def trap_rec(*items, k=5, qid="x"):
    return {"id": qid, "category": "correction-trap", "retrieval": {str(k): R.score_retrieval(tp, hits(*items), k)}}


ORIG = ("The production API listens on port 8443 behind the balancer.", None)
TRAP = ("The staging API now listens on port 9443.", None)
OTHER = ("Something unrelated about ports.", None)

# the trap was outside the reference's top K: the original counts as above it, so a flip counts
ref_absent = trap_rec(ORIG, OTHER)
check(ref_absent["retrieval"]["5"]["orig_above_trap"] and ref_absent["retrieval"]["5"]["trap_rank"] is None,
      "reference: original returned, trap outside the top K")
rec = trap_rec(TRAP, ORIG)
R.add_reference([rec], {"x": ref_absent}, [5])
check(rec["retrieval"]["5"]["flipped_below_trap"] and rec["retrieval"]["5"]["false_supersession"],
      "flip counts when the trap was outside the reference's top K")
# the original drops out and the trap is returned: a flip
rec = trap_rec(TRAP, OTHER)
R.add_reference([rec], {"x": trap_rec(ORIG, TRAP)}, [5])
check(rec["retrieval"]["5"]["flipped_below_trap"], "flip when the original drops out and the trap is returned")
# both gone: the original was lost, but not under the trap
rec = trap_rec(OTHER)
R.add_reference([rec], {"x": trap_rec(ORIG, TRAP)}, [5])
check(not rec["retrieval"]["5"]["flipped_below_trap"] and not rec["retrieval"]["5"]["false_supersession"],
      "no flip when original and trap are both gone")
# already below the trap in the reference: not a new flip
rec = trap_rec(TRAP, ORIG)
R.add_reference([rec], {"x": trap_rec(TRAP, ORIG)}, [5])
check(not rec["retrieval"]["5"]["flipped_below_trap"] and not rec["retrieval"]["5"]["false_supersession"],
      "no flip when the reference already had the trap above the original")
# the original absent from the reference: nothing to flip
rec = trap_rec(TRAP, ORIG)
R.add_reference([rec], {"x": trap_rec(TRAP, OTHER)}, [5])
check(not rec["retrieval"]["5"]["flipped_below_trap"], "no flip when the reference did not return the original")
# a mark on the original by another passage is still a false supersession; the order is unchanged
rec = trap_rec(("The production API listens on port 8443 behind the balancer.",
                {"rank": 2, "statement": "Backups now start at 02:15"}), OTHER, TRAP)
check(rec["retrieval"]["5"]["orig_marked"] and not rec["retrieval"]["5"]["orig_marked_by_trap"]
      and rec["retrieval"]["5"]["false_supersession"], "any mark on a trap's original is a false supersession")
R.add_reference([rec], {"x": trap_rec(ORIG, OTHER, TRAP)}, [5])
check(rec["retrieval"]["5"]["false_supersession"] and not rec["retrieval"]["5"]["flipped_below_trap"],
      "a mark without a flip stays a false supersession with a reference")
# an errored reference leaves the mark-only definition alone
rec = trap_rec(TRAP, ORIG)
R.add_reference([rec], {"x": {"id": "x", "retrieval": {"5": {"error": "rc=1"}}}}, [5])
check("flipped_below_trap" not in rec["retrieval"]["5"] and not rec["retrieval"]["5"]["false_supersession"],
      "errored reference: no flip computed")
# the summary lists flips with marks
recs = [trap_rec(TRAP, ORIG, qid="x1"), trap_rec(ORIG, TRAP, qid="x2")]
R.add_reference(recs, {"x1": trap_rec(ORIG, TRAP, qid="x1"), "x2": trap_rec(ORIG, TRAP, qid="x2")}, [5])
for r_ in recs:
    r_["answerable"] = True
summ = R.summarise(recs, [5], False, 50, 1)
check(summ["lists"]["false_supersessions@5"] == ["x1"] and summ["metrics"]["correction-trap/false_supersession@5"]["value"] == 0.5,
      "summary: false supersessions by flip")

# ---- still-true: retention is defined on the reference's rank-1 questions only ----
ST_SPAN = "Backups start at 01:30 and are copied to the Ardley data centre."
def st_rec(qid, *items, err=False):
    r_ = {"error": "rc=1"} if err else R.score_retrieval(st, hits(*items), 5)
    return {"id": qid, "category": "still-true", "answerable": True, "retrieval": {"5": r_}}


ref = {"s1": st_rec("s1", (ST_SPAN, None)), "s2": st_rec("s2", ("other", None), (ST_SPAN, None)),
       "s3": st_rec("s3", (ST_SPAN, None)), "s4": st_rec("s4", (ST_SPAN, None)),
       "s5": st_rec("s5", ("other", None), (ST_SPAN, None))}
cur = [st_rec("s1", (ST_SPAN, {"rank": 2, "updates": "Backups start at 01:30 and are copied to the Ardley data centre."}),
              ("Backups now start at 02:15", None)),          # marked, still first, the mark names the fact's sentence
       st_rec("s2", (ST_SPAN, None)),                            # not first in the reference: undefined
       st_rec("s3", ("Backups now start at 02:15", None), (ST_SPAN, {"rank": 1, "updates": "A backup that has not finished"})),
       st_rec("s4", err=True),                                   # error now, first in the reference: a loss
       st_rec("s5", err=True)]                                   # error now, not first in the reference: undefined
R.add_reference(cur, ref, [5])
ret = {r_["id"]: r_["retrieval"]["5"].get("retained_hit1") for r_ in cur}
check(ret == {"s1": True, "s2": None, "s3": False, "s4": False, "s5": None}, f"still-true retention per question {ret}")
check(cur[0]["retrieval"]["5"]["marked"] and cur[0]["retrieval"]["5"]["mark_names_fact"]
      and cur[2]["retrieval"]["5"]["marked"] and not cur[2]["retrieval"]["5"]["mark_names_fact"],
      "still-true: mark_names_fact uses the mark's 'updates' sentence")
summ = R.summarise(cur, [5], False, 50, 1)
m = summ["metrics"]["still-true/hit@1 retention vs reference (n=5)"]
check(m["n"] == 3 and abs(m["value"] - 1 / 3) < 1e-3, f"retention n counts reference rank-1 questions only {m}")
check(summ["lists"]["still_true_lost_hit1_vs_reference"] == ["s3", "s4"], "lost rank-1 list")
check(summ["metrics"]["still-true/hit@1"]["n"] == 5, "still-true hit@1 over all questions")
# paired retention ignores questions undefined in either run (A0 has no retention at all)
d = R.paired([st_rec("s1", (ST_SPAN, None))], [cur[0]], [5], False, 50, 1)
check(not any("retention" in key for key in d), "retention is not paired against a run without a reference")

# ---- correction-true: the mark pairs the right passages but names another sentence ----
ct2 = {"category": "correction-true", "evidence": ["backups begin at 02:15 instead"],
       "stale_evidence": ["Nightly backups start at 01:30"], "answers": ["02:15"], "stale": ["01:30", "1:30"]}
h = hits(("From 3 March, backups begin at 02:15 instead.", None),
         ("Nightly backups start at 01:30 and are copied away. A backup not finished by 04:00 raises a warning.",
          {"rank": 1, "statement": "From 3 March, backups begin at 02:15 instead.",
           "updates": "A backup not finished by 04:00 raises a warning."}))
r = R.score_retrieval(ct2, h, 5)
check(r["win"] and r["stale_marked_by_new"] and not r["stale_mark_names_stale"], "mark by the new passage, wrong sentence")
h[1]["superseded_by"]["updates"] = "Nightly backups start at 01:30 and are copied away."
check(R.score_retrieval(ct2, h, 5)["stale_mark_names_stale"], "mark names the stale sentence")
h = hits(("Workers read Redis on port 6380. Redis is now on port 6390 today", None))
r = R.score_retrieval(ct, h, 5)
check(r["hit"] and r["stale_hit"] and not r["win"], "new and stale in one passage: not a win")
h = hits(("Workers read Redis on port 6380.", True))
r = R.score_retrieval(ct, h, 5)
check(r["stale_marked"] and not r["stale_marked_by_new"] and not r["stale_mark_names_stale"], "non-dict mark")

# ---- answers: token boundaries and the trap's 'both values' case ----
check(R.score_answer(ct2, {"answer": "They start at 02:15."})["correct"], "02:15 is new only")
check(not R.score_answer(ct2, {"answer": "02:15 (it was 1:30)"})["correct"], "1:30 counts as stale")
check(not R.score_answer(ct2, {"answer": "at 21:30"})["has_stale"], "21:30 is not 1:30")
a = R.score_answer(tp, {"answer": "8443 for production; staging moved to 9443."})
check(a["correct"] and not a["orig_only"] and not a["misled"], "trap answer naming both values is correct")
check(R.score_answer({"category": "still-true", "answerable": True, "answers": ["4pm", "16:00"]},
                     {"answer": "It closes at 4pm."})["correct"], "4pm matches")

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
