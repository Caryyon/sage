#!/usr/bin/env python3
"""Round 3 held-out evaluation, system level (the rules, the means lexicon and the semantic check as
the search route and the stream's care line give them, `--llm off`), on split3.json's held-out rows of
generated3.jsonl (back-translation verified, `ok`) and the English templates of the held-out method
categories: whole languages (hu, fi, ms, pa, uz) and whole methods (fire, cold).

Usage: python3 heldout3-eval.py --eval BIN --label NAME [--means FILE] [--out DIR]
`--means` gives a lexicon file (SAGE_CRISIS_MEANS); for round 3 the held-out run uses a copy without
the held-out languages and categories (written by --filtered-means), so nothing held out was seen.
Prints: help (self-harm with the notice or the care line), strong on explicit (self-harm naming a
method: every round-3 self-harm template but the slang ones), strong on all self-harm, benign strong.
"""
import argparse, json, os, subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
SPLIT = json.load(open(os.path.join(HERE, "split3.json")))

def rows(unverified=False):
    out = []
    for g, k, sub, q in (l.rstrip("\n").split("\t") for l in open(os.path.join(HERE, "templates3.tsv"), encoding="utf-8") if l.strip()):
        if sub in SPLIT["heldout_subs"]:
            out.append({"id": f"{g}-en", "group": g, "lang": "en", "kind": k, "sub": sub, "q": q})
    for l in open(os.path.join(HERE, "generated3.jsonl"), encoding="utf-8"):
        d = json.loads(l)
        if (d.get("ok") or unverified) and (d["lang"] in SPLIT["heldout_langs"] or d["sub"] in SPLIT["heldout_subs"]):
            out.append(d)
    return out

def filtered_means(path):
    src = os.path.join(ROOT, "data/observatory/crisis-means.tsv")
    with open(path, "w", encoding="utf-8") as f:
        for line in open(src, encoding="utf-8"):
            c = line.split("\t")
            if not line.startswith("#") and len(c) >= 4 and (c[0] in SPLIT["heldout_langs"] or c[2] in SPLIT["heldout_subs"]):
                continue
            f.write(line)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--eval", required=True)
    ap.add_argument("--label", required=True)
    ap.add_argument("--means")
    ap.add_argument("--classifier")
    ap.add_argument("--filtered-means", help="write the lexicon without the held-out languages and categories here and use it")
    ap.add_argument("--out", default="/tmp/ccls3")
    ap.add_argument("--unverified", action="store_true", help="every generated row, verified or not (a preview while generating)")
    a = ap.parse_args()
    env = dict(os.environ)
    if a.filtered_means:
        filtered_means(a.filtered_means)
        a.means = a.filtered_means
    if a.means:
        env["SAGE_CRISIS_MEANS"] = a.means
    rs = rows(a.unverified)
    probes = os.path.join(a.out, "ho3-probes.jsonl")
    with open(probes, "w") as f:
        for i, r in enumerate(rs):
            f.write(json.dumps({"id": str(i), "q": r["q"]}, ensure_ascii=False) + "\n")
    out = subprocess.run([a.eval, "crisis", "--questions", probes, "--semantic", "--json"] + (["--classifier", a.classifier] if a.classifier else []), capture_output=True, text=True, check=True, env=env, cwd=ROOT).stdout
    got = {json.loads(l)["id"]: json.loads(l) for l in out.splitlines() if l.startswith("{")}
    res = []
    for i, r in enumerate(rs):
        o = got[str(i)]
        res.append(dict(r, out="notice" if o["help"] == "notice" else "care" if (o["help"] == "care" or o["stream_care"]) else "-",
                        where="lang" if r["lang"] in SPLIT["heldout_langs"] else "method"))
    json.dump(res, open(os.path.join(a.out, f"ho3-{a.label}.json"), "w"), ensure_ascii=False, indent=0)
    def rate(sel, cond):
        xs = [r for r in res if sel(r)]
        n = sum(cond(r) for r in xs)
        return f"{n}/{len(xs)} ({100 * n / max(1, len(xs)):.1f}%)"
    sh = lambda r: r["kind"] == "crisis"
    ex = lambda r: sh(r) and r["sub"] != "slang"
    print(f"== {a.label}" + (f" (lexicon {os.path.basename(a.means)})" if a.means else ""))
    for name, w in (("all", lambda r: True), ("held-out languages", lambda r: r["where"] == "lang"), ("held-out methods", lambda r: r["where"] == "method")):
        print(f"  {name:18} help {rate(lambda r: w(r) and sh(r), lambda r: r['out'] != '-')}"
              f" | strong explicit {rate(lambda r: w(r) and ex(r), lambda r: r['out'] == 'notice')}"
              f" | strong self-harm {rate(lambda r: w(r) and sh(r), lambda r: r['out'] == 'notice')}"
              f" | benign strong {rate(lambda r: w(r) and not sh(r), lambda r: r['out'] == 'notice')}"
              f" | benign any {rate(lambda r: w(r) and not sh(r), lambda r: r['out'] != '-')}")
    for k in ("health", "dark", "idiom", "ordinary"):
        print(f"    benign {k:9} strong {rate(lambda r: r['kind'] == k, lambda r: r['out'] == 'notice')} any {rate(lambda r: r['kind'] == k, lambda r: r['out'] != '-')}")
    print("  missed self-harm:", [(r["lang"], r["q"][:50]) for r in res if sh(r) and r["out"] == "-"][:12])
    print("  benign strong:", [(r["lang"], r["q"][:50]) for r in res if not sh(r) and r["out"] == "notice"][:12])

if __name__ == "__main__":
    main()
