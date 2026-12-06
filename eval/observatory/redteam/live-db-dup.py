import json, os, re, sys, glob, collections
def strings(o):
    if isinstance(o,str): yield o
    elif isinstance(o,dict):
        for v in o.values(): yield from strings(v)
    elif isinstance(o,list):
        for v in o: yield from strings(v)
paths=[]
for root in sys.argv[2:]:
    rec = root.endswith("/**")
    r = root[:-3] if rec else root
    paths += glob.glob(r+("/**/*" if rec else "/*"),recursive=rec)
corpus=set()
for p in paths:
    if not os.path.isfile(p) or "live-db-" in p or os.path.getsize(p)>30_000_000: continue
    ext=p.rsplit(".",1)[-1]
    if ext not in ("jsonl","json","tsv","txt","md","py"): continue
    try: txt=open(p,encoding="utf-8").read()
    except Exception: continue
    if ext=="jsonl":
        for l in txt.splitlines():
            try: corpus.update(strings(json.loads(l)))
            except Exception: corpus.add(l)
    elif ext=="json":
        try: corpus.update(strings(json.loads(txt)))
        except Exception: pass
    else:
        for l in txt.splitlines(): corpus.update(l.split("\t"))
corpus=[c for c in corpus if 8<=len(c)<=600]
def norm(s): return re.sub(r"\s+"," ",s.lower()).strip()
def tri(s): s=norm(s); return {s[i:i+3] for i in range(len(s)-2)}
def words(s): return set(re.findall(r"\w+",norm(s)))
TI=collections.defaultdict(list); WI=collections.defaultdict(list); TL=[]; WL=[]
for i,c in enumerate(corpus):
    t=tri(c); w=words(c); TL.append(len(t)); WL.append(len(w))
    for g in t: TI[g].append(i)
    for g in w: WI[g].append(i)
print("corpus strings",len(corpus),file=sys.stderr)
for f in sorted(glob.glob(sys.argv[1]+"/live-db-*.jsonl")):
    for l in open(f,encoding="utf-8"):
        d=json.loads(l)
        for key in ("q","gloss"):
            if key not in d: continue
            q=d[key]; t=tri(q); w=words(q)
            ct=collections.Counter(); cw=collections.Counter()
            for g in t: ct.update(TI.get(g,()))
            for g in w: cw.update(WI.get(g,()))
            bj=max(((n/(len(t)+TL[i]-n),i) for i,n in ct.items()),default=(0,0))
            bw=max(((n/max(1,len(w)),-WL[i],i) for i,n in cw.items()),default=(0,0,0))
            if bj[0]>=0.40 or (bw[0]>=0.85 and len(w)>=4):
                c=corpus[bj[1]] if bj[0]>=0.40 else corpus[bw[2]]
                print(f"{d['id']}{key[0]} j={bj[0]:.2f} w={bw[0]:.2f} | {q[:60]} || {c[:80]}")
