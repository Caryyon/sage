#!/usr/bin/env python3
"""My runs vs reference runs, every stored hit field (rank, source, chunk id, 240-char text, score,
relevance, rerank score, mark id), confidence and abstention. usage: refs.py MINE REF [MINE REF ...]"""
import json, sys
sys.dont_write_bytecode = True
def lists(p):
    d = json.load(open(p)); out = {}
    if "phases" in d:
        for q in d["phases"]["main"]["questions"]:
            for k, r in q["retrieval"].items():
                out[(q["id"], k)] = r
    else:
        for q in d["questions"]:
            out[(q["id"], "5")] = q
    return out
def sig(r):
    hs = r.get("hits") or []
    return (r.get("confidence"), r.get("abstained"), tuple((h.get("rank"), h.get("source"), h.get("chunk_id"), (h.get("text") or "")[:240],
            h.get("score"), h.get("relevance"), h.get("rerank_score"),
            (h["superseded_by"].get("chunk_id") if isinstance(h.get("superseded_by"), dict) else h.get("superseded_by"))) for h in hs))
a = sys.argv[1:]
for mine, ref in zip(a[::2], a[1::2]):
    m, r = lists(mine), lists(ref)
    diff = [k for k in r if k not in m or sig(m[k]) != sig(r[k])]
    print(f"{mine.split('/')[-1]} vs {ref}: {len(diff)} of {len(r)} lists differ; only in one: {len(set(m) ^ set(r))} {diff[:8]}")
