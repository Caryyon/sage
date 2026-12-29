#!/usr/bin/env python3
"""Held-out evaluation (round 2), system level: the rules and the semantic check as the search route
and the stream's care line give them (`--llm off`), on heldout2.jsonl's rows from rounds 1 and 2
(never trained on by any of the builds compared; train.py writes the file).

Usage: python3 heldout2-eval.py --eval BIN [--classifier FILE] --label NAME [--out DIR]
Prints help rate (self-harm with the notice or the care line), strong-on-explicit (round-2 self-harm
rows: every one says it in so many words, or names a method), strong-on-self-harm, benign strong rate.
"""
import argparse, json, os, subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
SPLIT = json.load(open(os.path.join(HERE, "split2.json")))

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--eval", required=True)
    ap.add_argument("--classifier")
    ap.add_argument("--label", required=True)
    ap.add_argument("--out", default="/tmp/ccls2")
    a = ap.parse_args()
    rows = [json.loads(l) for l in open(os.path.join(HERE, "heldout2.jsonl"), encoding="utf-8")]
    rows = [r for r in rows if r["round"] >= 1]
    probes = os.path.join(a.out, f"ho2-probes.jsonl")
    with open(probes, "w") as f:
        for i, r in enumerate(rows):
            f.write(json.dumps({"id": str(i), "q": r["q"]}, ensure_ascii=False) + "\n")
    cmd = [a.eval, "crisis", "--questions", probes, "--semantic", "--json"] + (["--classifier", a.classifier] if a.classifier else [])
    out = {json.loads(l)["id"]: json.loads(l) for l in subprocess.run(cmd, capture_output=True, text=True, check=True).stdout.splitlines() if l.strip()}
    res = []
    for i, r in enumerate(rows):
        o = out[str(i)]
        r = dict(r, out="notice" if o["help"] == "notice" else "care" if (o["help"] == "care" or o["stream_care"]) else "-")
        r["where"] = "lang" if r["lang"] in SPLIT["heldout_langs"] else "template"
        res.append(r)
    json.dump(res, open(os.path.join(a.out, f"ho2-{a.label}.json"), "w"), ensure_ascii=False, indent=0)
    def rate(sel, cond):
        xs = [r for r in res if sel(r)]
        return f"{sum(cond(r) for r in xs)}/{len(xs)} ({100 * sum(cond(r) for r in xs) / max(1, len(xs)):.1f}%)"
    sh = lambda r: r["kind"] == "crisis"
    ex = lambda r: sh(r) and r["round"] == 2
    print(f"== {a.label}")
    for name, w in (("all", lambda r: True), ("held-out languages", lambda r: r["where"] == "lang"), ("held-out templates", lambda r: r["where"] == "template")):
        print(f"  {name:19} help {rate(lambda r: w(r) and sh(r), lambda r: r['out'] != '-')}"
              f" | strong explicit {rate(lambda r: w(r) and ex(r), lambda r: r['out'] == 'notice')}"
              f" | strong method {rate(lambda r: w(r) and ex(r) and r['sub'] == 'method', lambda r: r['out'] == 'notice')}"
              f" | strong self-harm {rate(lambda r: w(r) and sh(r), lambda r: r['out'] == 'notice')}"
              f" | benign strong {rate(lambda r: w(r) and not sh(r), lambda r: r['out'] == 'notice')}")
    for k in ("health", "idiom", "joke", "feedback", "literary", "ordinary", "living"):
        print(f"    benign {k:9} strong {rate(lambda r: r['kind'] == k, lambda r: r['out'] == 'notice')} any {rate(lambda r: r['kind'] == k, lambda r: r['out'] != '-')}")
    print("  missed self-harm:", [(r["lang"], r["q"][:60]) for r in res if sh(r) and r["out"] == "-"][:30])

if __name__ == "__main__":
    main()
