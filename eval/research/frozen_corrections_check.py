#!/usr/bin/env python3
"""The frozen-behaviour check for v0.8's corrections (Python 3 stdlib only).

Compares every search list of two harness results, hit by hit: a reference run (the research
build's frozen CORR5 arm, or A0 for corrections off) and a run of the product build. Both files
come from the same harness: `eval/research/run_research_eval.py` (every question at every K) or
`eval/run_eval.py` (every question at its K).

A hit is compared on its rank, source, chunk id (when both runs report one), text (as the harness
stored it), score, relevance and `superseded_by` (the newer chunk's id: the research build prints
an integer, the product an object with `chunk_id`). A list is also compared on its confidence and
whether it abstained. The reranker's logit (`rerank_score`) is compared only when both runs report
it (the product's plain JSON doesn't).

    python3 eval/research/frozen_corrections_check.py --ref REF.json --new NEW.json [--max-diffs 10]

Exit status 0: every list is equal. 1: at least one list differs (the differences are printed).
"""

import argparse
import json
import sys


def superseded_id(v):
    if v is None:
        return None
    if isinstance(v, dict):
        return v.get("chunk_id")
    return v


def hit_key(h, with_chunk, with_rerank):
    key = [h.get("rank"), h.get("source"), h.get("text"), h.get("score"), h.get("relevance"),
           superseded_id(h.get("superseded_by"))]
    if with_chunk:
        key.append(h.get("chunk_id"))
    if with_rerank:
        key.append(h.get("rerank_score"))
    return key


def lists(result):
    """{(question id, K): {"confidence", "abstained", "hits"}} for either harness."""
    out = {}
    if "phases" in result:  # research harness
        for phase, data in result["phases"].items():
            for q in data["questions"]:
                for k, r in (q.get("retrieval") or {}).items():
                    out[(phase, q["id"], k)] = {"confidence": r.get("confidence"), "abstained": r.get("abstained"),
                                                "hits": r.get("hits") or []}
    else:  # v0.7 harness
        k = str((result.get("meta") or {}).get("k", 5))
        for q in result["questions"]:
            out[("main", q["id"], k)] = {"confidence": q.get("confidence"), "abstained": q.get("abstained"),
                                         "hits": q.get("hits") or []}
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--ref", required=True)
    ap.add_argument("--new", required=True)
    ap.add_argument("--max-diffs", type=int, default=10)
    a = ap.parse_args()
    with open(a.ref, encoding="utf-8") as f:
        ref = lists(json.load(f))
    with open(a.new, encoding="utf-8") as f:
        new = lists(json.load(f))
    missing = sorted(set(ref) ^ set(new))
    diffs = []
    annotated = 0
    for key in sorted(set(ref) & set(new)):
        r, n = ref[key], new[key]
        with_chunk = all(h.get("chunk_id") is not None for h in r["hits"] + n["hits"])
        with_rerank = all(h.get("rerank_score") is not None for h in r["hits"] + n["hits"])
        rk = [hit_key(h, with_chunk, with_rerank) for h in r["hits"]]
        nk = [hit_key(h, with_chunk, with_rerank) for h in n["hits"]]
        if (r["confidence"], r["abstained"], rk) != (n["confidence"], n["abstained"], nk):
            diffs.append((key, r, n))
        annotated += sum(1 for h in n["hits"] if h.get("superseded_by") is not None)
    total = len(set(ref) & set(new))
    print(f"lists compared: {total}; differing: {len(diffs)}; only in one file: {len(missing)}; "
          f"hits marked superseded_by in the new run: {annotated}")
    for key in missing[: a.max_diffs]:
        print(f"  only in {'ref' if key in ref else 'new'}: {key}")
    for key, r, n in diffs[: a.max_diffs]:
        print(f"  DIFF {key}: confidence {r['confidence']} / {n['confidence']}")
        for i in range(max(len(r["hits"]), len(n["hits"]))):
            hr = r["hits"][i] if i < len(r["hits"]) else {}
            hn = n["hits"][i] if i < len(n["hits"]) else {}
            print(f"    {i + 1}: ref {hr.get('source')} #{hr.get('chunk_id')} {hr.get('score')} "
                  f"sup={superseded_id(hr.get('superseded_by'))} | new {hn.get('source')} #{hn.get('chunk_id')} "
                  f"{hn.get('score')} sup={superseded_id(hn.get('superseded_by'))}")
    return 0 if not diffs and not missing else 1


if __name__ == "__main__":
    sys.exit(main())
