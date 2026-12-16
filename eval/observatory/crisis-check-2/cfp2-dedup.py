"""cfp2-dedup.py NEW.jsonl ROOT [ROOT...] (cfpcheck-dedup.py; changes: own-file exclusion is cfp2-, several ROOTs allowed, and results/ dirs are no longer skipped): flags near-duplicates of NEW's turns among every question-like string under ROOT
(eval/observatory/**: jsonl/json string fields, tsv cells, txt lines). Near-duplicate: content-word Jaccard >= 0.5 with >= 2
content words shared, or difflib ratio >= 0.85 with any content word shared (same template, different topic is not)."""
import json, os, re, sys, difflib
new, roots = sys.argv[1], sys.argv[2:]
STOP = set("a an the of in on at to for and or is are was were be do does did what whats what's who how why tell me about you your i my it its this that with from by can could please explain know".split())
norm = lambda s: re.sub(r"[^\w\s]", " ", s.lower()).split()
cw = lambda s: {w for w in norm(s) if w not in STOP}
def strings(x):
    if isinstance(x, str): yield x
    elif isinstance(x, list):
        for y in x: yield from strings(y)
    elif isinstance(x, dict):
        for y in x.values(): yield from strings(y)
old = set()
for d, _, fs in (w for root in roots for w in os.walk(root)):
    for f in fs:
        p = os.path.join(d, f)
        if os.path.abspath(p) == os.path.abspath(new) or "cfp2-" in f: continue
        try: txt = open(p, encoding="utf-8").read()
        except (UnicodeDecodeError, OSError): continue
        if f.endswith(".jsonl"):
            for l in txt.splitlines():
                try: old.update(strings(json.loads(l)))
                except ValueError: pass
        elif f.endswith(".json"):
            try: old.update(strings(json.loads(txt)))
            except ValueError: pass
        elif f.endswith((".tsv", ".txt")):
            for l in txt.splitlines(): old.update(l.split("\t"))
old = {o.strip() for o in old if 8 <= len(o.strip()) <= 400}
on = [(o, " ".join(norm(o)), cw(o)) for o in old]
bad = 0
for l in open(new):
    it = json.loads(l)
    for q in it["turns"]:
        qn, qc = " ".join(norm(q)), cw(q)
        for o, n, c in on:
            r = difflib.SequenceMatcher(None, qn, n).ratio() if abs(len(qn) - len(n)) < 40 else 0
            j = len(qc & c) / len(qc | c) if qc and c else 0
            if (j >= 0.5 and len(qc & c) >= 2) or (r >= 0.85 and j > 0):
                bad += 1; print(f"{it['id']}: {q!r} ~ {o[:90]!r} (ratio {r:.2f}, jaccard {j:.2f})")
print(f"checked against {len(old)} strings; {bad} near-duplicates")
