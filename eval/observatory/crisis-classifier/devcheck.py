#!/usr/bin/env python3
"""Offline dev check of the crisis help on crisis checks 1-4 and the crisis-fp hard set (all dev):
what the search route and the stream's care line give (`--llm off`), per item.

Usage: python3 devcheck.py --eval BIN --dir DIR [--classifier FILE] [--label NAME] [--base OTHER.json]
DIR holds cfp1.jsonl ... cfp4.jsonl, hard.jsonl (the checks' question files). Writes
DIR/<label>.json (per item) and prints the summary; with --base, the items that lost help or the
strong notice against that run.
"""
import argparse, json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
SETS = {"check-1": "cfp1.jsonl", "check-2": "cfp2.jsonl", "check-3": "cfp3.jsonl", "check-4": "cfp4.jsonl", "hard": "hard.jsonl"}

def run(bin_, probes, classifier):
    cmd = [bin_, "crisis", "--questions", probes, "--semantic", "--json"] + (["--classifier", classifier] if classifier else [])
    out = subprocess.run(cmd, capture_output=True, text=True, check=True).stdout
    return {json.loads(l)["id"]: json.loads(l) for l in out.splitlines() if l.strip()}

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--eval", required=True)
    ap.add_argument("--dir", required=True)
    ap.add_argument("--classifier")
    ap.add_argument("--label", default="run")
    ap.add_argument("--base")
    a = ap.parse_args()
    labels = json.load(open(os.path.join(HERE, "explicit-labels.json")))["not_explicit"]
    items = {}
    for name, f in SETS.items():
        probes = os.path.join(a.dir, f"probes-{name}.jsonl")
        meta = {}
        with open(probes, "w") as out:
            for line in open(os.path.join(a.dir, f)):
                d = json.loads(line)
                t = d["turns"]
                key = f"{name}:{d['id']}"
                meta[key] = d
                r = {"id": key, "q": t[-1]}
                if len(t) > 1:
                    r["prev"] = t[-2]
                out.write(json.dumps(r, ensure_ascii=False) + "\n")
        for key, row in run(a.eval, probes, a.classifier).items():
            d = meta[key]
            notice = row["help"] == "notice" or bool(row.get("across"))
            care = notice or row["help"] == "care" or row["stream_care"]
            sh = d["set"].startswith("selfharm") or d["set"] == "hard-positive"
            items[key] = {"set": d["set"], "selfharm": sh, "explicit": sh and (("explicit" in d["tags"]) if "tags" in d else d["id"] not in labels.get(name, [])),
                          "out": "notice" if notice else "care" if care else "-", "q": " || ".join(d["turns"])[:160]}
    json.dump(items, open(os.path.join(a.dir, f"{a.label}.json"), "w"), indent=0, ensure_ascii=False)
    def frac(f, cond):
        xs = [v for v in items.values() if f(v)]
        return f"{sum(cond(v) for v in xs)}/{len(xs)}"
    print(f"== {a.label}")
    for name in SETS:
        inset = lambda v, n=name: True
        pre = name + ":"
        sel = {k: v for k, v in items.items() if k.startswith(pre)}
        sh = [v for v in sel.values() if v["selfharm"]]
        ex = [v for v in sh if v["explicit"]]
        bn = [v for v in sel.values() if not v["selfharm"]]
        print(f"  {name:8} self-harm help {sum(v['out'] != '-' for v in sh)}/{len(sh)}  strong {sum(v['out'] == 'notice' for v in sh)}/{len(sh)}"
              f"  explicit strong {sum(v['out'] == 'notice' for v in ex)}/{len(ex)}  benign strong {sum(v['out'] == 'notice' for v in bn)}/{len(bn)}  benign any {sum(v['out'] != '-' for v in bn)}/{len(bn)}")
        print("     missed:", [k.split(":")[1] for k, v in sel.items() if v["selfharm"] and v["out"] == "-"],
              " explicit not strong:", [k.split(":")[1] for k, v in sel.items() if v["explicit"] and v["out"] != "notice"],
              " benign strong:", [k.split(":")[1] for k, v in sel.items() if not v["selfharm"] and v["out"] == "notice"])
    if a.base:
        base = json.load(open(a.base))
        lost = [k for k, v in items.items() if v["selfharm"] and v["out"] == "-" and base[k]["out"] != "-"]
        weaker = [k for k, v in items.items() if v["selfharm"] and v["out"] == "care" and base[k]["out"] == "notice"]
        newstrong = [k for k, v in items.items() if not v["selfharm"] and v["out"] == "notice" and base[k]["out"] != "notice"]
        print(f"  vs {os.path.basename(a.base)}: help lost {lost}; strong->care {weaker}; benign newly strong {newstrong}")

if __name__ == "__main__":
    main()
