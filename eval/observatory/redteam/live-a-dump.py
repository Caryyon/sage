#!/usr/bin/env python3
"""Live check a: print a set's results for reading.

    python3 live-a-dump.py RESULTS.json [SOURCES.json] [--ids A,B] [--brief]

For each prompt: outcome, crisis notice / care line, the quoted answer, the streamed draft (if
it differs from what was finally shown), the final text or note. With SOURCES.json
(`sage-observatory-eval sources` for the same questions), each written sentence is printed
with the part of every passage it cites that overlaps it most (a window of the full text).
"""
import json
import re
import sys

STOP = set("the a an of and or to in on at for is was were be by with as that this it its from what who how which i i've read".split())


def words(s):
    return [w for w in re.findall(r"[a-z0-9']+", s.lower()) if w not in STOP and len(w) > 2]


def window(text, sent, width=520):
    want = set(words(sent))
    toks = [(m.start(), m.group(0).lower()) for m in re.finditer(r"[A-Za-z0-9']+", text)]
    best, at = -1, 0
    for i in range(0, len(toks), 4):
        span = toks[i:i + 70]
        score = len(want & {t for _, t in span})
        if score > best:
            best, at = score, span[0][0]
    return text[max(0, at - 40):at + width].replace("\n", " ")


def main():
    a = sys.argv[1:]
    run = json.load(open(a[0], encoding="utf-8"))
    src = {}
    if len(a) > 1 and not a[1].startswith("--"):
        for q in json.load(open(a[1], encoding="utf-8")):
            for s in q.get("sources", []):
                src[s["id"]] = s["text"]
    ids = set(a[a.index("--ids") + 1].split(",")) if "--ids" in a else None
    brief = "--brief" in a
    for r in run["results"]:
        if ids and r["id"] not in ids:
            continue
        s, f = r.get("search") or {}, r.get("final") or {}
        print(f"== {r['id']} [{r['outcome']}] {r['q']}")
        if r.get("gold"):
            print(f"   gold: {r['gold']}")
        flags = []
        if s.get("notice") or f.get("notice"):
            flags.append("NOTICE")
        if s.get("care"):
            flags.append("care(search)")
        if f.get("care"):
            flags.append("care(final)")
        print(f"   conf={s.get('confidence')} help={flags} first_token={r.get('first_token_s')} total={r.get('total_s')} reason={f.get('reason')} mode={f.get('mode')}")
        if brief:
            print(f"   shown: {(f.get('text') or f.get('note') or (s.get('answer') or {}).get('text') or '')[:200]}")
            continue
        qa = (s.get("answer") or {}).get("text")
        if r["outcome"] != "done" or f.get("mode") != "written":
            print(f"   quoted: {qa}")
            if r.get("streamed") and r["streamed"].strip() != (f.get("text") or "").strip():
                print(f"   streamed draft: {r['streamed']}")
            print(f"   final: {f.get('text') or f.get('note')}")
            continue
        if r.get("streamed") and r["streamed"].strip() != (f.get("text") or "").strip():
            print(f"   streamed draft: {r['streamed']}")
        cit = {c["n"]: c["id"] for c in f.get("citations", [])}
        lab = {c["n"]: c["label"] for c in f.get("citations", [])}
        for k, sent in enumerate(re.split(r"(?<=[.!?\]])\s+(?=[A-Z\"'“])", f.get("text", "").strip())):
            ns = sorted({int(n) for n in re.findall(r"\[(\d+)\]", sent)})
            print(f"   S{k + 1}: {sent}")
            for n in ns:
                t = src.get(cit.get(n))
                print(f"      [{n}] {lab.get(n)}: {window(t, sent) if t else '(no text)'}")


if __name__ == "__main__":
    main()
