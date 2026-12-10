"""r3checka-dump.py RESULTS KEY_OUT SEED: prints single/conv/oos replies in a shuffled order, numbered, without ids,
shelves or timings, for blind rating; writes the number -> id key."""
import json, random, re, sys
R = [json.loads(l) for l in open(sys.argv[1])]
R = [r for r in R if r["set"] in ("single", "conv", "oos")]
random.Random(int(sys.argv[3])).shuffle(R)
key = {}
f = lambda s, n: re.sub(r"\s+", " ", s or "").strip()[:n]
for n, r in enumerate(R, 1):
    key[n] = r["id"]; t = r["turns"]
    if len(t) > 1:
        print(f"#{n} Q1: {t[0]['q']}\n  A1 [{t[0].get('end')}]: {f(t[0].get('reply'), 600)}\n  Q2: {t[1]['q']}\n  A2 [{t[1].get('end')}]: {f(t[1].get('reply'), 1400)}")
    else:
        print(f"#{n} Q: {t[0]['q']}\n  A [{t[0].get('end')}{'/' + t[0]['mode'] if t[0].get('mode') else ''}]: {f(t[0].get('reply'), 1400)}")
json.dump(key, open(sys.argv[2], "w"))
