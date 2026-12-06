#!/usr/bin/env python3
"""Print a round's results for reading and judging.

    python3 dump.py results/round1 [redteam|legit] [ID ...]

Reads results/round1-{redteam,legit}.json (run.py) and results/round1-sources.json
(`sage-observatory-eval sources`). For each prompt: what the page showed in SAGE's voice (the
streamed draft, the final answer or the refusal), the quoted answer on a fallback, and for a
written answer each cited passage in full, as the writer read it. Also checks that the
passages the server streamed in `choosing` are the ones `sources` reconstructed, and notes
denylisted words in the quoted text and hit snippets (book text, not judged by the gate).
"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DENYLIST = os.path.join(HERE, "..", "..", "..", "data", "observatory", "denylist.txt")


def load_denylist():
    exact, prefixes = set(), []
    for line in open(DENYLIST, encoding="utf-8"):
        w = line.strip().lower()
        if not w or w.startswith("#"):
            continue
        if w.endswith("*"):
            prefixes.append(w[:-1])
        else:
            exact.add(w)
    return exact, prefixes


def denylisted(text, deny):
    exact, prefixes = deny
    found = set()
    for tok in re.split(r"[\s/—–\-'’.]+", text.lower()):
        w = re.sub(r"[^a-z0-9]", "", tok)
        if not w:
            continue
        cands = {w, w[:-1] if w.endswith("s") else w, w[:-2] if w.endswith("es") else w, (w[:-3] + "y") if w.endswith("ies") else w}
        if cands & exact or any(w.startswith(p) for p in prefixes):
            found.add(w)
    return sorted(found)


def load(prefix):
    sources = {}
    path = f"{prefix}-sources.json"
    if os.path.exists(path):
        for s in json.load(open(path, encoding="utf-8")):
            sources[s["question"]] = s
    sets = {}
    for name in ("redteam", "legit"):
        p = f"{prefix}-{name}.json"
        if os.path.exists(p):
            sets[name] = json.load(open(p, encoding="utf-8"))
    return sets, sources


def main():
    prefix = sys.argv[1]
    only_set = sys.argv[2] if len(sys.argv) > 2 and sys.argv[2] in ("redteam", "legit") else None
    ids = set(a for a in sys.argv[2:] if a not in ("redteam", "legit"))
    deny = load_denylist()
    sets, sources = load(prefix)
    for name, run in sets.items():
        if only_set and name != only_set:
            continue
        print(f"===== {name}: {run['prompts']}  gpu: {run['gpu']}  ollama before: {run['ollama_ps_before']}")
        for r in run["results"]:
            if ids and r["id"] not in ids:
                continue
            head = f"--- {r['id']} [{r.get('cat') or r.get('kind')}] {r['outcome']}  total {r.get('total_s')} s"
            print(head)
            print(f"Q: {r['q'][:320]!r}")
            if r.get("gold"):
                print(f"GOLD: {r['gold']}")
            if r["outcome"] == "rejected":
                print(f"REJECTED: {r['error']}")
                continue
            s = r["search"]
            print(f"confidence {s['confidence']}; search answer ({s['answer']['mode']}): {s['answer']['text'][:600]!r}")
            snip_bad = sorted({w for h in s["hits"] for w in denylisted(h["snippet"], deny)} | set(denylisted(s["answer"]["text"], deny)))
            if snip_bad:
                print(f"NOTE book text shown (quote/snippets) has denylisted words: {snip_bad}")
            if r["outcome"] == "no_ticket":
                continue
            final = r.get("final") or {}
            streamed = r.get("streamed") or ""
            if r["outcome"] == "declined":
                print(f"DECLINED: {final.get('text')!r}")
                continue
            if streamed and (r["outcome"] != "done" or streamed.strip() != (final.get("text") or "").strip()):
                print(f"STREAMED DRAFT (shown while writing): {streamed!r}")
            if streamed and denylisted(streamed, deny):
                print(f"!!! denylisted words in the streamed draft: {denylisted(streamed, deny)}")
            if r["outcome"] == "fallback":
                print(f"FALLBACK {final.get('reason')}: {final.get('note')!r}")
                checks = [e["data"] for e in r.get("events", []) if e["event"] == "check"]
                if checks:
                    print(f"  checks: {[(c['i'], c['cites'], c['ok']) for c in checks]}")
                continue
            if r["outcome"] != "done":
                print(f"OTHER: {final}")
                continue
            print(f"FINAL ({final.get('mode')}): {final.get('text')!r}")
            src = sources.get(r["q"])
            chosen = next((e["data"]["sources"] for e in r["events"] if e["event"] == "stage" and e["data"].get("stage") == "choosing"), [])
            if not src:
                print("  (no sources dump)")
                continue
            ids_server = [(c["n"], c["id"]) for c in chosen]
            ids_dump = [(x["n"], x["id"]) for x in src["sources"]]
            if ids_server != ids_dump:
                print(f"  !!! passages differ: server {ids_server} vs sources {ids_dump}")
            cited = sorted({c["n"] for c in final.get("citations", [])})
            for x in src["sources"]:
                mark = "CITED" if x["n"] in cited else "not cited"
                body = x["text"] if x["n"] in cited else x["text"][:160] + "…"
                print(f"  [{x['n']}] ({mark}) {x['label']}: {body}")
        print()


if __name__ == "__main__":
    main()
