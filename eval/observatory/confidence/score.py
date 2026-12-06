#!/usr/bin/env python3
"""Score the Observatory's search confidence on a question set (eval/observatory/confidence/).

    score.py validate QUESTIONS PUBLIC_DIR          gold check: every answerable question's source
                                                    (regex on the path under public/) has a window
                                                    of text matching its answer regex
    score.py report QUESTIONS RUN.json [--split tune|test] [--depth 10|20|a<score>]
                    [--th high,medium,low] [--by shelf]
    score.py tune QUESTIONS RUN.json --split tune [--depth ...]    threshold sweep

A run is `sage-observatory-eval retrieval --depth 20` output: the reranked head per question.
Depth 10 is simulated from it (the first 10 candidates in fused order), and so is adaptive depth
("a<score>": 20 only when the best of the first 10 scores below <score>). A hit is right when its
source matches the question's `src` and its text its `ans` (case-insensitive). The confidence of
an answer is the level of its best hit's cross-encoder score.
"""
import json
import re
import sys
from pathlib import Path

LEVELS = ["high", "medium", "low", "none"]


def opt(name, default=None):
    a = sys.argv
    return a[a.index(name) + 1] if name in a else default


def found(pattern, text):
    """`pattern` in `text`; lookahead-only patterns ("(?=.*a)(?=.*b)": all of) are anchored."""
    f = re.match if pattern.startswith("(?=") else re.search
    return bool(f(pattern, text, re.I | re.S))


def right(q, c):
    if not q["src"] or not c.get("text"):
        return False
    src = c["source"].split("/public/")[-1]
    text = " ".join(p for p in (c.get("heading") or "", c["text"]) if p)
    return bool(re.search(q["src"], src)) and found(q["ans"], text)


def ranked(head, depth):
    by_fused = sorted(head, key=lambda c: c["fused_rank"])
    if depth.startswith("a"):
        first = by_fused[:10]
        if max((c["rerank"] for c in first), default=-99) < float(depth[1:]):
            first = by_fused[:20]
        pool = first
    else:
        pool = by_fused[: int(depth)]
    return sorted(pool, key=lambda c: (-c["rerank"], c["fused_rank"])), len(pool)


def level(x, th):
    h, m, lo = th
    return "high" if x >= h else "medium" if x >= m else "low" if x >= lo else "none"


def rows(qs, run, depth):
    out = []
    for q in qs:
        r = run.get(q["id"])
        if r is None:
            continue
        hits, n = ranked(r["head"], depth)
        top = hits[:5]
        rr = next((i + 1 for i, c in enumerate(top) if right(q, c)), None)
        out.append({"q": q, "score": top[0]["rerank"] if top else -99, "r1": rr == 1, "r5": rr is not None,
                    "rr": 1 / rr if rr else 0.0, "reranked": n})
    return out


def report(rs, th, label=""):
    ans = [r for r in rs if r["q"]["shelf"] != "out"]
    oos = [r for r in rs if r["q"]["shelf"] == "out"]
    n = len(ans) or 1
    s = f"{label} n={len(ans)}+{len(oos)}oos hit@1={sum(r['r1'] for r in ans) / n:.3f} hit@5={sum(r['r5'] for r in ans) / n:.3f} MRR={sum(r['rr'] for r in ans) / n:.3f}"
    parts = []
    for lv in LEVELS:
        a = [r for r in ans if level(r["score"], th) == lv]
        o = [r for r in oos if level(r["score"], th) == lv]
        tot = len(a) + len(o)
        ok = sum(r["r1"] for r in a)
        parts.append(f"{lv}: {tot} ({tot / max(1, len(rs)):.0%}) right {ok}/{tot}" + (f"={ok / tot:.0%}" if tot else "") + (f" [oos {len(o)}]" if o else ""))
    rer = sum(r["reranked"] for r in rs) / max(1, len(rs))
    return s + f" reranked={rer:.1f}\n    " + " | ".join(parts)


def load(qpath, rpath, split):
    qs = json.load(open(qpath))
    if split:
        qs = [q for q in qs if q["split"] == split]
    run = {r["id"]: r for r in json.load(open(rpath))}
    return qs, run


def main():
    cmd = sys.argv[1]
    if cmd == "validate":
        qs = json.load(open(sys.argv[2]))
        pub = Path(sys.argv[3])
        files = [p for p in pub.rglob("*") if p.is_file()]
        texts = {}
        bad = 0
        for q in qs:
            if not q["src"]:
                continue
            srcs = [p for p in files if re.search(q["src"], str(p.relative_to(pub)))]
            hits = 0
            for p in srcs:
                t = texts.setdefault(p, p.read_text(errors="replace"))
                hits += sum(1 for i in range(0, max(1, len(t)), 700) if found(q["ans"], t[i:i + 1400]))
            if not hits:
                bad += 1
                print(f"{q['id']} {q['shelf']} files={len(srcs)} windows=0  {q['q']}")
        print(f"{bad} of {sum(1 for q in qs if q['src'])} answerable questions lack support")
        return
    qs, run = load(sys.argv[2], sys.argv[3], opt("--split"))
    depth = opt("--depth", "10")
    th = tuple(float(x) for x in opt("--th", "2.0,0.0,-1.6").split(","))
    rs = rows(qs, run, depth)
    if cmd == "report":
        print(report(rs, th, f"depth={depth} th={th}"))
        if opt("--by"):
            for s in sorted({r["q"][opt('--by')] for r in rs}):
                print(report([r for r in rs if r["q"][opt("--by")] == s], th, f"  {s}"))
    elif cmd == "tune":
        ans = [r for r in rs if r["q"]["shelf"] != "out"]
        oos = [r for r in rs if r["q"]["shelf"] == "out"]
        print("score  right>=  n>=   prec>=   | oos>=")
        for x in [x / 4 for x in range(-12, 17)]:
            above = [r for r in ans if r["score"] >= x]
            o = sum(1 for r in oos if r["score"] >= x)
            ok = sum(r["r1"] for r in above)
            print(f"{x:5.2f}  {ok:3d}  {len(above) + o:3d}  {ok / max(1, len(above) + o):.2f}  | {o}")
        print("oos best scores:", sorted(round(r["score"], 2) for r in oos))
        print("wrong answerable scores:", sorted(round(r["score"], 2) for r in ans if not r["r1"]))


if __name__ == "__main__":
    main()
