#!/usr/bin/env python3
"""Split eval/abstain-dev/questions.jsonl 50/50 into tune/ and holdout/.

Deterministic and stratified: within each stratum (category, plus the near-miss kind) the
questions are ordered by sha256(seed + id) and alternately assigned, tune first. Each split
directory gets symlinks to the shared dev corpus (../../dev/docs, ../../dev/versions), so
run_eval.py can run it like any split. Run once; the result is committed before any eval run.
"""
import hashlib
import json
import os
from collections import defaultdict

SEED = "abstain-dev-2026-12-07"
HERE = os.path.dirname(os.path.abspath(__file__))


def stratum(q):
    kind = ""
    if q["category"] == "near-miss":
        m = q.get("notes", "")
        kind = m.split("kind: ", 1)[1].split(";", 1)[0] if "kind: " in m else "missing-attribute"
    return (q["category"], kind)


def main():
    qs = [json.loads(line) for line in open(os.path.join(HERE, "questions.jsonl"), encoding="utf-8")]
    groups = defaultdict(list)
    for q in qs:
        groups[stratum(q)].append(q)
    out = {"tune": [], "holdout": []}
    flip = 0
    for key in sorted(groups):
        members = sorted(groups[key], key=lambda q: hashlib.sha256((SEED + q["id"]).encode()).hexdigest())
        for q in members:
            out["tune" if flip % 2 == 0 else "holdout"].append(q)
            flip += 1
    order = {q["id"]: i for i, q in enumerate(qs)}
    for name, items in out.items():
        d = os.path.join(HERE, name)
        os.makedirs(d, exist_ok=True)
        for sub in ("docs", "versions"):
            link = os.path.join(d, sub)
            if not os.path.islink(link):
                os.symlink(os.path.join("..", "..", "dev", sub), link)
        with open(os.path.join(d, "questions.jsonl"), "w", encoding="utf-8") as f:
            for q in sorted(items, key=lambda q: order[q["id"]]):
                f.write(json.dumps(q, ensure_ascii=False) + "\n")
        counts = defaultdict(int)
        for q in items:
            counts[q["category"]] += 1
        print(name, len(items), dict(sorted(counts.items())))


if __name__ == "__main__":
    main()
