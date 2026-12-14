"""r5checka-answerable.py QUESTIONS PROVENANCE OUT: an item is answerable when the store holds a document (or book) whose
title contains one of its `expect` strings, case-insensitive; "@arxiv" = any arXiv document. OpenStax documents never
count (the shelf is being removed; no item expects one). Same rule as r4checka-answerable.py otherwise."""
import json, sys
qs, prov, out = sys.argv[1:4]
d = json.load(open(prov))
docs = [x for x in d.get("documents", {}).values() if x.get("kind") != "openstax"] + list(d.get("books", {}).values())
titles = [str(x.get("title", "")).lower() for x in docs]
arxiv = any(x.get("kind") == "arxiv" for x in docs)
res = {}
for l in open(qs):
    it = json.loads(l)
    if it["set"] not in ("single", "conv"): continue
    res[it["id"]] = any(arxiv if e == "@arxiv" else any(e.lower() in t for t in titles) for e in it["expect"])
json.dump(res, open(out, "w"), indent=0)
print(sum(res.values()), "of", len(res), "answerable; not:", [k for k, v in res.items() if not v])
