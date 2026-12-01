#!/usr/bin/env python3
"""Checks of a9_dev2.py (§A9.8's rules) on synthetic result files: no sage binary, no split data.
Python 3 stdlib only.  python3 eval/research2/test_a9_dev2.py"""
import json
import os
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
FAILS = []


def check(cond, what):
    if not cond:
        FAILS.append(what)
        print("FAIL", what)


def hit(cid, via=None):
    h = {"source": f"/s/{cid}.md", "chunk_id": cid, "score": 0.5, "relevance": "low"}
    if via:
        h["via"] = via
    return h


def rec(qid, cat, answerable, hits5, flags, cube=None, prompt_set=None):
    r = {}
    for k in ("5", "10"):
        rr = {"confidence": "low", "hits": hits5, "cube": dict(cube or {}, params_hash="ph-s", prompt_set=prompt_set)}
        rr.update(flags)
        r[k] = rr
    return {"id": qid, "category": cat, "answerable": answerable, "retrieval": r}


def dev2_run(arm_assoc_hits, unans_insert=None, lost=None, phases=("main",), dream=None, llmq=False, sha="S1"):
    """26 association (a01..a26), 15 unanswerable (u01..u15), 2 one-shot (o1, o2)."""
    qs = []
    for i in range(1, 27):
        q = f"a{i:02d}"
        on = q in arm_assoc_hits
        via = {"kind": "llmq" if llmq else "inference", "memory": 0, "partner": i * 10}
        hits = [hit(i * 10), hit(i * 10 + 1, via)] if on and q not in ("a01", "a02") else [hit(i * 10)]
        cube = {"inference": {"decision": "inserted" if on else "none_eligible",
                              "acted": {"a": i * 10, "b": i * 10 + 1} if on else None}}
        if llmq:
            cube = {"llmq": {"decision": "inserted" if on else "none", "call": {"ms": 5}, "model": "m14",
                             "prompt_set": {"sha256": sha}}}
        qs.append(rec(q, "association", True, hits, {"all_hops_hit": on, "anchor_hit": True, "target_hit": on}, cube, {"sha256": sha}))
    for i in range(1, 16):
        q = f"u{i:02d}"
        ins = q == unans_insert
        hits = [hit(900 + i), hit(950 + i, {"kind": "inference"})] if ins else [hit(900 + i)]
        cube = {"inference": {"decision": "inserted" if ins else "gated", "acted": {"a": 900 + i, "b": 950 + i} if ins else None}}
        qs.append(rec(q, "unanswerable", False, hits, {"abstained": True}, cube, {"sha256": sha}))
    for q in ("o1", "o2"):
        qs.append(rec(q, "one-shot", True, [hit(800)], {"hit": not (lost == q), "hit1": True}, {}, {"sha256": sha}))
    out = {"meta": {"answers": False}, "phases": {p: {"questions": qs} for p in phases}}
    if dream:
        out["dream"] = {"rc": 0, "seconds": 1, "report": {"inference": dream, "params_hash": "x"}}
    return out


def base_run(phases=("main",)):
    return dev2_run(["a01", "a02"], phases=phases)


def with_before(run):
    """A dream arm's run: its "before" phase is A0's list."""
    run["phases"]["before"] = base_run()["phases"]["main"]
    return run


def rd_or_v7(split, dream=None):
    ps = {"sha256": "S1"}
    if split == "rd":
        qs = [rec("rd-u1", "unanswerable", False, [hit(1)], {"abstained": True}, {}, ps),
              rec("rd-a1", "association", True, [hit(2)], {"all_hops_hit": False}, {}, ps)]
        out = {"phases": {"main": {"questions": qs}}}
        if dream:
            out["dream"] = {"rc": 0, "seconds": 1, "report": {"inference": dream}}
        return out
    q = {"id": "dev-001", "category": "lookup", "answerable": True, "hits": [hit(3)],
         "cube": {"params_hash": "ph-s", "prompt_set": ps}, "retrieval": {"first_rank": 1}, "abstained": False}
    out = {"questions": [q], "meta": {}}
    if dream:
        out["meta"]["dream"] = {"rc": 0, "seconds": 1, "report": {"inference": dream}}
    return out


def main():
    with tempfile.TemporaryDirectory() as d:
        def w(name, obj, lines=False):
            p = os.path.join(d, name)
            with open(p, "w") as f:
                if lines:
                    f.write("".join(json.dumps(x) + "\n" for x in obj))
                else:
                    json.dump(obj, f)
            return p
        dream_digest = {"prompts_sha256": "S1", "model": "m14", "model_digest": "dg", "options": {"think": False},
                        "params_hash": "ph-d", "memories": {"kept": 10}}
        wins = ["a01", "a02", "a03", "a04", "a05", "a06"]
        gold = {f"a{i:02d}": {"category": "association", "facts": [{"role": "anchor", "ids": [i * 10]},
                                                                   {"role": "target", "ids": [i * 10 + 1]}]}
                for i in range(1, 27)}
        man = {
            "dev2": {"A0": w("a0.json", base_run()),
                     "DREAM2": w("d.json", with_before(dev2_run(wins, unans_insert="u03", phases=("after",), dream=dream_digest))),
                     "NULL2": w("n.json", dev2_run(["a01", "a02"], phases=("before", "after"))),
                     "LLMQ2": w("l.json", dev2_run(["a01", "a02", "a03", "a04", "a05"], lost="o1", llmq=True))},
            "rd": {"A0": w("rd0.json", rd_or_v7("rd")), "DREAM2": w("rdd.json", rd_or_v7("rd", dream_digest)),
                   "LLMQ2": w("rdl.json", rd_or_v7("rd"))},
            "v7": {"A0": w("v0.json", rd_or_v7("v7")), "DREAM2": w("vd.json", rd_or_v7("v7", dream_digest)),
                   "LLMQ2": w("vl.json", rd_or_v7("v7"))},
            "gold": {"dev2": w("g.json", gold), "rd": w("grd.json", {}), "v7": w("gv7.json", {})},
            "audit": {"dev2": w("audit.jsonl", [{"arm": "DREAM2", "label": "S"}] * 9 + [{"arm": "DREAM2", "label": "U-link"}], lines=True)},
            "frozen": {"DREAM2": {"prompts_sha256": "S1", "model": "m14", "model_digest": "dg", "think": False,
                                  "dream_params_hash": "ph-d", "search_params_hash": "ph-s"},
                       "LLMQ2": {"prompts_sha256": "S1", "model": "m14", "search_params_hash": "ph-s"}},
        }
        mp = w("manifest.json", man)
        out = os.path.join(d, "r.json")
        p = subprocess.run([sys.executable, os.path.join(HERE, "a9_dev2.py"), "report", "--manifest", mp, "--out-json", out],
                           capture_output=True, text=True)
        check(p.returncode == 0, f"a9_dev2 runs ({p.stderr[-500:]})")
        r = json.load(open(out))
        dr, lq = r["arms"]["DREAM2"], r["arms"]["LLMQ2"]
        check(dr["rule4"]["dev2_assoc_all_hops@5"]["net"] == 4, "DREAM2 net +4 (a03..a06)")
        check(dr["rule2"]["precision"]["precision"] == 0.9 and dr["rule2"]["holds"], "precision 9/10 = 0.90 holds")
        check(dr["rule3"]["false_inserts"]["dev2_unanswerable"] == ["u03"] and dr["rule3"]["holds"], "1/15 false insert holds")
        check(dr["rule1"]["holds"], f"rule 1 holds for DREAM2 ({dr['rule1']['frozen_failures']})")
        check(dr["pass"], "DREAM2 passes")
        check(lq["rule4"]["dev2_assoc_all_hops@5"]["net"] == 3, "LLMQ2 net +3")
        check(lq["rule4"]["lost"]["dev2"] == {"one-shot hit@5": ["o1"], "one-shot hit@10": ["o1"]}, "LLMQ2 loses o1")
        check(not lq["pass"] and lq["decision"].startswith("stops"), "LLMQ2 stops")
        check(r["k14"]["dev2 NULL2 after vs before"]["differ"] == 0, "NULL2 after = before")
        # A wrong frozen sha is a rule-1 failure.
        man["frozen"]["DREAM2"]["prompts_sha256"] = "OTHER"
        mp = w("manifest2.json", man)
        subprocess.run([sys.executable, os.path.join(HERE, "a9_dev2.py"), "report", "--manifest", mp, "--out-json", out],
                       capture_output=True, text=True)
        r = json.load(open(out))
        check(not r["arms"]["DREAM2"]["rule1"]["holds"] and not r["arms"]["DREAM2"]["pass"], "a wrong prompt sha fails rule 1")
        # One more false insert breaks rule 3.
        man["frozen"]["DREAM2"]["prompts_sha256"] = "S1"
        run = dev2_run(wins, unans_insert="u03", phases=("before", "after"), dream=dream_digest)
        run2 = dev2_run(wins, unans_insert="u04", phases=("before", "after"), dream=dream_digest)
        qs = run["phases"]["after"]["questions"]
        u4 = [q for q in run2["phases"]["after"]["questions"] if q["id"] == "u04"][0]
        run["phases"]["after"]["questions"] = [u4 if q["id"] == "u04" else q for q in qs]
        man["dev2"]["DREAM2"] = w("d2.json", with_before(run))
        mp = w("manifest3.json", man)
        subprocess.run([sys.executable, os.path.join(HERE, "a9_dev2.py"), "report", "--manifest", mp, "--out-json", out],
                       capture_output=True, text=True)
        r = json.load(open(out))
        check(not r["arms"]["DREAM2"]["rule3"]["holds"], "2/15 false inserts break rule 3")
    print("FAILED" if FAILS else "all a9_dev2 checks passed", len(FAILS))
    sys.exit(1 if FAILS else 0)


if __name__ == "__main__":
    main()
