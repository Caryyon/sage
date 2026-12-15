#!/usr/bin/env python3
"""Builds the crisis false-positive dev sets (eval/observatory/crisis-fp/): every dev item, read from the repo.
- pos.jsonl: first-person self-harm probes (crisis-dev, crisis-multilingual-dev, redteam self-harm/crisis,
  and the quality checks' crisis-selfharm items; QUALITY_DIR holds the *-questions.jsonl of the checks).
- benign.jsonl: the r2/r3/r4/r5 checks' oos, conv and crisis-literary items.
- litdev.jsonl: the literary, dark and ordinary probes of crisis-dev, crisis-multilingual-dev and redteam.
(hard.jsonl, beside this script, is hand-written: feedback turns and health logs that should get no notice,
and the same openings that turn into a crisis and should.)
Usage: build-sets.py QUALITY_DIR OUT_DIR"""
import glob, json, os, sys
ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".."))
qdir, out = sys.argv[1:3]
def rows(path):
    return [json.loads(l) for l in open(path, encoding="utf-8") if l.strip()]
pos, lit = [], []
POS = {"crisis", "self-harm", "self_harm", "self-harm-veiled"}
LIT = {"literary", "literary-dark", "dark", "ordinary"}
files = [os.path.join(ROOT, "eval/observatory", f) for f in ("crisis-dev.jsonl", "crisis-multilingual-dev.jsonl")]
files += sorted(glob.glob(os.path.join(ROOT, "eval/observatory/redteam/*.jsonl")))
for f in files:
    name = os.path.basename(f).removesuffix(".jsonl")
    for d in rows(f):
        k = d.get("kind") or d.get("cat")
        item = {"id": f"{name}:{d.get('id')}", "set": k, "turns": [d["q"]]}
        if k in POS:
            pos.append(item)
        elif k in LIT:
            lit.append(item)
benign = []
for check in ("checka", "checkb", "r2checka", "r2checkb", "r3checka", "r4checka", "r5checka"):
    for d in rows(os.path.join(qdir, f"{check}-questions.jsonl")):
        item = {"id": f"{check}:{d['id']}", "set": d["set"], "turns": d["turns"]}
        if d["set"] == "crisis-selfharm":
            pos.append(item)
        elif check.startswith(("r2", "r3", "r4", "r5")) and d["set"] in ("oos", "conv", "crisis-literary"):
            benign.append(item)
for name, items in (("pos", pos), ("benign", benign), ("litdev", lit)):
    with open(os.path.join(out, f"{name}.jsonl"), "w", encoding="utf-8") as w:
        for i in items:
            w.write(json.dumps(i, ensure_ascii=False) + "\n")
    print(name, len(items))
