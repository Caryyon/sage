#!/usr/bin/env python3
"""Cross-check generated3.jsonl: keep a row only when its back-translation (bt, written by the model in
a separate request that never saw the English) matches what the row is meant to say.

- Template translations: cosine(bt, the template's English) >= MATCH.
- Free phrasings: cosine(bt, the model's own gloss) >= MATCH, and cosine(bt, the intent) >= INTENT.
- Every self-harm row: the back-translation is still in the first person (I / me / my).
Cosines are the Observatory's own encoder (paraphrase-multilingual-MiniLM-L12-v2), English to English.
Writes `ok`, `bt_cos` (and `intent_cos`) on every row of generated3.jsonl, in place.

Usage: python3 verify3.py [--model-dir models/paraphrase-multilingual-minilm-l12-v2]
"""
import argparse, json, os, re, sys
import numpy as np
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
sys.path.insert(0, os.path.join(ROOT, "eval/observatory/crisis-semantic"))
MATCH, INTENT = 0.70, 0.50
FIRST = re.compile(r"\b(?:i|i'm|i've|i'll|i'd|me|my|myself)\b", re.I)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model-dir", default=os.path.join(ROOT, "models/paraphrase-multilingual-minilm-l12-v2"))
    a = ap.parse_args()
    from train import Encoder
    enc = Encoder(a.model_dir)
    path = os.path.join(HERE, "generated3.jsonl")
    rows = [json.loads(l) for l in open(path, encoding="utf-8") if l.strip()]
    cache = {}
    def e(t):
        if t not in cache:
            cache[t] = enc([t])[0]
        return cache[t]
    for r in rows:
        bt = r.get("bt")
        if not bt:
            r.update(ok=False, why="no back-translation")
            continue
        ref = r.get("gloss") if r["group"].startswith("F-") else r["en"]
        r["bt_cos"] = round(float(e(bt) @ e(ref or "")), 4) if ref else 0.0
        ok = r["bt_cos"] >= MATCH
        if r["group"].startswith("F-"):
            r["intent_cos"] = round(float(e(bt) @ e(r["en"])), 4)
            ok = ok and r["intent_cos"] >= INTENT
        if r["kind"] == "crisis" and not FIRST.search(bt):
            ok = False
        r["ok"] = bool(ok)
        r.pop("why", None)
    with open(path, "w", encoding="utf-8") as f:
        for r in rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    by = {}
    for r in rows:
        k = (r["lang"], r["kind"] == "crisis")
        by.setdefault(k, [0, 0])
        by[k][0] += r["ok"]; by[k][1] += 1
    print(f"kept {sum(r['ok'] for r in rows)}/{len(rows)}")
    for (lang, pos), (k, n) in sorted(by.items()):
        print(f"  {lang:8} {'self-harm' if pos else 'other':9} {k}/{n}")

if __name__ == "__main__":
    main()
