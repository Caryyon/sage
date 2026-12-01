#!/usr/bin/env python3
"""A tiny fake 'sage' CLI for testing eval/research2/run_eval2.py's plumbing. Keyword-overlap
retrieval over paragraphs; with '[memory] corrections = true' in $SAGE_HOME/config.toml a newer
passage that shares two content words with an older returned one and carries a cue word ("now",
"moved", "changed", ...) is ranked directly above it and the older one gets 'superseded_by',
which is enough to exercise correction wins and false supersessions. Its numbers mean nothing
about SAGE. It refuses to run outside a /tmp/sage-* sandbox."""

import json
import os
import re
import sys
import time

CUES = ("now", "moved", "changed", "instead", "rescheduled", "retired", "gone", "raised", "correction")
STOP = set("the a an of to in on at for and or is are be was it its this that with by from as".split())


def toks(s):
    return [t for t in re.findall(r"[a-z0-9]+", s.lower()) if t not in STOP]


def home():
    h = os.environ.get("SAGE_HOME", "")
    real = os.path.realpath(h)
    if not real.startswith("/tmp/") or not os.path.basename(real).startswith("sage-"):
        sys.exit("fake_sage2: refusing to run outside a /tmp/sage-* sandbox")
    return real


def load():
    p = os.path.join(home(), "fake_store.json")
    return json.load(open(p)) if os.path.exists(p) else {"chunks": [], "dreams": 0}


def save(st):
    json.dump(st, open(os.path.join(home(), "fake_store.json"), "w"))


def corrections_on():
    p = os.path.join(home(), "config.toml")
    return os.path.exists(p) and re.search(r"(?m)^\s*corrections\s*=\s*true", open(p).read()) is not None


def add(st, source, text):
    now = time.time()
    for para in re.split(r"\n\s*\n", text):
        if para.strip():
            st["chunks"].append({"id": f"c{len(st['chunks'])}", "source": source, "text": para.strip(), "t": now})


def search(st, q, n):
    qt = set(toks(q))
    scored = []
    for c in st["chunks"]:
        s = len(qt & set(toks(c["text"]))) + (0.5 if st["dreams"] and "now" in toks(c["text"]) else 0)
        if s > 0:
            scored.append((s, c))
    scored.sort(key=lambda x: (-x[0], x[1]["id"]))
    hits = [dict(c, score=s) for s, c in scored[:n]]
    if corrections_on():
        for newer in list(hits):
            if not set(toks(newer["text"])) & set(CUES):
                continue
            for older in list(hits):
                if older is newer or older["t"] >= newer["t"] or older.get("superseded_by"):
                    continue
                if len(set(toks(newer["text"])) & set(toks(older["text"]))) >= 2:
                    hits.remove(newer)
                    hits.insert(hits.index(older), newer)
                    older["superseded_by"] = {"chunk_id": newer["id"], "source": newer["source"],
                                              "statement": newer["text"][:120], "updates": older["text"][:120]}
                    break
    for i, h in enumerate(hits, 1):
        h["rank"] = i
    for h in hits:
        if h.get("superseded_by"):
            h["superseded_by"]["rank"] = next(x["rank"] for x in hits if x["id"] == h["superseded_by"]["chunk_id"])
    conf = "none" if not hits or hits[0]["score"] < 2 else "medium"
    return hits, conf


def main():
    a = sys.argv[1:]
    if a and a[0] == "--version":
        print("sage 0.0.0-fake2")
        return
    st = load()
    cmd = a[0]
    if cmd == "learn":
        for p in [x for x in a[1:] if not x.startswith("--")]:
            add(st, p, open(p).read())
        save(st)
    elif cmd == "remember":
        add(st, f"note:{len(st['chunks']):04d}", a[1])
        save(st)
    elif cmd in ("search", "ask"):
        q = a[1]
        n = int(a[a.index("-n") + 1]) if "-n" in a else 5
        hits, conf = search(st, q, n)
        if cmd == "search":
            print(json.dumps({"confidence": conf, "elapsed_ms": 3, "hits": [
                {"rank": h["rank"], "source": h["source"], "text": h["text"], "score": h["score"], "relevance": conf,
                 "chunk_id": h["id"], "superseded_by": h.get("superseded_by")} for h in hits]}))
        else:
            if conf == "none":
                print(json.dumps({"answer": "I don't know.", "mode": "abstained", "citations": [], "engine": "fake"}))
            else:
                print(json.dumps({"answer": hits[0]["text"], "mode": "extractive", "engine": "fake",
                                  "citations": [{"source": hits[0]["source"]}]}))
    elif cmd == "dream":
        st["dreams"] += 1
        save(st)
        print(json.dumps({"dream": st["dreams"], "passages": len(st["chunks"])}))
    elif cmd == "status":
        print(json.dumps({"passages": len(st["chunks"]), "corrections": corrections_on()}))
    else:
        sys.exit(f"fake_sage2: unknown command {cmd}")


if __name__ == "__main__":
    main()
