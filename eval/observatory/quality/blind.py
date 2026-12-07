"""blind.py A.jsonl B.jsonl OUT_KEY SEED: prints both configs' final replies per item in a hidden random order (X/Y)."""
import json, random, re, sys
a = {json.loads(l)["id"]: json.loads(l) for l in open(sys.argv[1])}
b = {json.loads(l)["id"]: json.loads(l) for l in open(sys.argv[2])}
rng = random.Random(int(sys.argv[4])); key = {}
for i in a:
    pair = [("A", a[i]), ("B", b[i])]; rng.shuffle(pair); key[i] = [p[0] for p in pair]
    turns = a[i]["turns"]
    print(f"== {i} Q: " + " || ".join(t["q"] for t in turns))
    if len(turns) > 1:
        for lab, (n, r) in zip("XY", pair):
            print(f"  {lab}0: " + re.sub(r"\s+", " ", r["turns"][0].get("reply") or "")[:350])
    for lab, (n, r) in zip("XY", pair):
        t = r["turns"][-1]
        print(f"  {lab}: [{t.get('end')}] " + re.sub(r"\s+", " ", t.get("reply") or "")[:900])
json.dump(key, open(sys.argv[3], "w"))
