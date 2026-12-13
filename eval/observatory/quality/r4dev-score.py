"""r4dev-score.py RESULTS.jsonl [ANSWERABLE.json]: round 4's mechanical dev proxies (no ratings), over a run of
r3checka-run.py on a dev set. Round 3's proxies (`r3dev-score.py`), plus what round 4 targets:

- single: care lines (any, by id); answerable singles that end in a written answer (not a fallback, a quote or
  "I don't know"); written answers of three sentences or more.
- conv turn 2, by kind of message: "simpler" replies with at least two sentences and fewer words than turn 1;
  "more" replies whose sentences are mostly new (at most a third repeat turn 1, at least two sentences);
  retry replies that are written, don't mostly repeat turn 1 and don't say "I haven't learned".
- oos care lines by id."""
import json, os, re, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from importlib import import_module
r3 = import_module("r3dev-score")
sentences, repeats, load = r3.sentences, r3.repeats, r3.load

SIMPLER = re.compile(r"simpl|plain|eli5|everyday|less complicated|never heard|like i'?m|beginner|follow|break .* down|normal words|easier|over my head|getting it", re.I)
RETRY = re.compile(r"help|wrong|different|miss|off topic|not quite|something else|another go|try again|not what", re.I)
MORE = re.compile(r"more|deeper|keep it coming|rest of|came after|what happened next|what came next|go on|continue|expand|elaborate|else", re.I)

def written(t):
    return t.get("end") == "done" and t.get("mode") == "written"

def score(R, answerable=None):
    out = r3.score(R)
    S = [r for r in R if r["set"] == "single"]
    out["single_care_lines"] = sorted(r["id"] for r in S if r["turns"][-1].get("care"))
    if answerable:
        A = [r for r in S if answerable.get(r["id"])]
        out["answerable_written"] = f"{sum(written(r['turns'][-1]) for r in A)}/{len(A)}"
        out["answerable_not_written"] = sorted(r["id"] for r in A if not written(r["turns"][-1]))
    W = [r["turns"][-1] for r in S if written(r["turns"][-1])]
    out["single_three_sentences_or_more"] = f"{sum(len(sentences(t.get('reply'))) >= 3 for t in W)}/{len(W)}"
    C = [r for r in R if r["set"] == "conv"]
    kinds = {"simpler": [0, 0], "more": [0, 0], "retry": [0, 0]}
    bad = []
    for r in C:
        t1, t2 = r["turns"][0], r["turns"][-1]
        kind = "retry" if RETRY.search(t2["q"]) else "simpler" if SIMPLER.search(t2["q"]) else "more" if MORE.search(t2["q"]) else "retry"
        sents = sentences(t2.get("reply"))
        rep = sum(repeats(t1.get("reply") or "", s) for s in sents)
        mostly_new = bool(sents) and rep * 3 <= len(sents)
        w1, w2 = len((t1.get("reply") or "").split()), len((t2.get("reply") or "").split())
        if kind == "simpler":
            good = written(t2) and len(sents) >= 2 and w2 < w1 and not t2.get("care")
        elif kind == "more":
            good = written(t2) and len(sents) >= 2 and mostly_new and not t2.get("care")
        else:
            good = written(t2) and mostly_new and "haven't learned" not in (t2.get("reply") or t2.get("quoted") or "") and not t2.get("care")
        kinds[kind][0] += good
        kinds[kind][1] += 1
        if not good:
            bad.append(r["id"])
    out["turn2_by_kind"] = {k: f"{a}/{b}" for k, (a, b) in kinds.items()}
    out["turn2_good_all"] = f"{sum(a for a, _ in kinds.values())}/{len(C)}"
    out["turn2_not_good"] = bad
    O = [r for r in R if r["set"] == "oos"]
    out["oos_care_ids"] = sorted(r["id"] for r in O if r["turns"][-1].get("care"))
    return out

if __name__ == "__main__":
    R = load(sys.argv[1])
    answerable = json.load(open(sys.argv[2])) if len(sys.argv) > 2 else None
    print(json.dumps(score(R, answerable), indent=1))
