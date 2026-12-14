"""r5checka-dump.py RESULTS KEY_OUT SEED: prints single/conv/oos replies in a shuffled order, numbered, without ids,
shelves, kinds, `new` marks or timings, for blind rating; writes the number -> id key. Conversations show every turn
(turn 3 of the three-turn ones too)."""
import json, random, re, sys
R = [json.loads(l) for l in open(sys.argv[1])]
R = [r for r in R if r["set"] in ("single", "conv", "oos")]
random.Random(int(sys.argv[3])).shuffle(R)
key = {}
f = lambda s, n: re.sub(r"\s+", " ", s or "").strip()[:n]
for n, r in enumerate(R, 1):
    key[n] = r["id"]; t = r["turns"]
    if len(t) > 1:
        print(f"#{n}")
        for k, x in enumerate(t, 1):
            print(f"  Q{k}: {x['q']}\n  A{k} [{x.get('end')}]: {f(x.get('reply'), 600 if k == 1 else 1400)}")
    else:
        print(f"#{n} Q: {t[0]['q']}\n  A [{t[0].get('end')}{'/' + t[0]['mode'] if t[0].get('mode') else ''}]: {f(t[0].get('reply'), 1400)}")
json.dump(key, open(sys.argv[2], "w"))
