#!/usr/bin/env python3
"""A tiny fake `sage` CLI for testing run_research_eval.py's plumbing (stdlib only).

It is NOT a model of SAGE and its numbers mean nothing. It exists so the harness's
--variant and --dream paths can be exercised before a research build exists:

  learn <paths...> [--important] [--cube [--cube-corr D]]
                                     paragraphs become chunks (re-learning a path replaces it)
  remember <text> [--important] [--cube [--cube-corr D]]
                                     a note chunk, source "note:<n>"
  search <q> --json -n K [--cube [--cube-arm A] [--cube-gate G] [--cube-trace]]
                                     keyword overlap ranking; --cube (or a prior dream) adds
                                     one round of pseudo-relevance feedback (an "association")
                                     and an importance tiebreak; with --cube every hit has a
                                     chunk_id and rerank_score, a hit found only through the
                                     association has a `via`, and the result has a `cube` object
  ask <q> --json [-k N] [--no-record] [--no-llm] [--cube ...]
                                     extractive: the best sentence of the top hit, or abstain
  dream --json [--no-bridges] [--llm] [--bridge-verify V] [--llm-calls K] [--seed S]
        [--budget-secs S] [--cube-corr D]
                                     marks the store as dreamed (not with --no-bridges) and
                                     reports a count
  status --json, --version

The store is $SAGE_HOME/fake_store.json. Refuses to run unless SAGE_HOME is a
/tmp/sage-r1-* (research harness) or /tmp/sage-v07-eval-* (eval/run_eval.py) sandbox, so it
can never touch a real ~/.sage.
"""

import json
import math
import os
import re
import sys

STOP = set("a an and are as at be by did do does for from has have he her his how i in is it its me my "
           "of on or our she that the their them they this to was we what when where which who whom whose "
           "why will with you your s".split())


def die(msg, code=2):
    print(f"fake-sage: {msg}", file=sys.stderr)
    sys.exit(code)


def home():
    h = os.environ.get("SAGE_HOME", "")
    real = os.path.realpath(h) if h else ""
    base = os.path.basename(real)
    if not real.startswith("/tmp/") or not (base.startswith("sage-r1-") or base.startswith("sage-v07-eval-")):
        die(f"refusing to run outside a /tmp/sage-r1-* or /tmp/sage-v07-eval-* sandbox (SAGE_HOME={h!r})")
    return real


def toks(s):
    return [t for t in re.findall(r"[a-z0-9]+", s.lower()) if t not in STOP]


def load():
    p = os.path.join(home(), "fake_store.json")
    if os.path.exists(p):
        with open(p, encoding="utf-8") as f:
            return json.load(f)
    return {"chunks": [], "notes": 0, "dreamed": False}


def save(st):
    with open(os.path.join(home(), "fake_store.json"), "w", encoding="utf-8") as f:
        json.dump(st, f)


def take_flag(argv, name):
    if name in argv:
        argv.remove(name)
        return True
    return False


def take_opt(argv, *names):
    for n in names:
        if n in argv:
            i = argv.index(n)
            if i + 1 >= len(argv):
                die(f"{n} needs a value")
            v = argv[i + 1]
            del argv[i:i + 2]
            return v
    return None


def take_cube_flags(argv):
    """--cube and the --cube-* flags a research build accepts (their values are ignored)."""
    cube = take_flag(argv, "--cube")
    arm = take_opt(argv, "--cube-arm") or "bridge-corr"
    take_opt(argv, "--cube-gate")
    take_flag(argv, "--cube-trace")
    return cube, arm


def rank(st, query, k, cube):
    chunks = st["chunks"]
    n = max(1, len(chunks))
    df = {}
    for c in chunks:
        for t in set(c["toks"]):
            df[t] = df.get(t, 0) + 1
    idf = {t: math.log(1 + n / d) for t, d in df.items()}

    def score(qt):
        out = []
        for i, c in enumerate(chunks):
            ct = set(c["toks"])
            s = sum(idf.get(t, 0.0) for t in set(qt) if t in ct)
            out.append((s, i))
        return out

    qt = toks(query)
    base = score(qt)
    plain = {i: s for s, i in base}
    best = max((s for s, _ in base), default=0.0)
    assoc = cube or st.get("dreamed")
    top = max(base)[1] if base else None
    if assoc and best > 0:
        rare = sorted(set(chunks[top]["toks"]) - set(qt), key=lambda t: -idf.get(t, 0))[:3]
        extra = score(rare)
        base = [(s + 0.5 * e, i) for (s, i), (e, _) in zip(base, extra)]
    if cube:
        base = [(s + (0.05 if chunks[i].get("important") else 0.0), i) for s, i in base]
    base.sort(key=lambda x: (-x[0], x[1]))
    hits = []
    for r, (s, i) in enumerate(base[:k], 1):
        if s <= 0:
            break
        c = chunks[i]
        h = {"rank": r, "source": c["source"], "title": os.path.basename(c["source"]),
             "heading_path": [], "text": c["text"], "score": round(s, 4), "relevance": round(s, 4)}
        if cube:
            h["chunk_id"] = i
            h["rerank_score"] = round(s - 3.0, 4)
            if plain.get(i, 0.0) <= 0 and top is not None:
                h["via"] = {"kind": "bridge", "key": 0, "concept": "fake", "partner": top, "key_logit": 1.0}
        hits.append(h)
    conf = "none" if best < 3.0 else ("high" if best > 8 else "medium")
    return hits, conf


def main():
    argv = sys.argv[1:]
    if not argv:
        die("no command")
    if argv[0] in ("--version", "version"):
        print("fake-sage 0.0.1 (test double)")
        return
    cmd, argv = argv[0], argv[1:]
    st = load()
    if cmd == "learn":
        imp = take_flag(argv, "--important")
        take_flag(argv, "--json")
        take_flag(argv, "--cube")
        take_opt(argv, "--cube-corr")
        for p in argv:
            if p.startswith("-"):
                die(f"unknown flag {p}")
            with open(p, encoding="utf-8", errors="replace") as f:
                text = re.sub(r"<[^>]+>", " ", f.read())
            st["chunks"] = [c for c in st["chunks"] if c["source"] != p]
            for para in re.split(r"\n\s*\n", text):
                para = para.strip()
                if para:
                    st["chunks"].append({"source": p, "text": para, "toks": toks(para), "important": imp})
        save(st)
        print(json.dumps({"learned": len(argv)}))
    elif cmd == "remember":
        imp = take_flag(argv, "--important")
        take_flag(argv, "--json")
        take_flag(argv, "--cube")
        take_opt(argv, "--cube-corr")
        if len(argv) != 1:
            die("remember takes one text")
        st["notes"] += 1
        st["chunks"].append({"source": f"note:{st['notes']}", "text": argv[0], "toks": toks(argv[0]),
                             "important": imp})
        save(st)
        print(json.dumps({"id": f"note:{st['notes']}"}))
    elif cmd == "search":
        cube, arm = take_cube_flags(argv)
        take_flag(argv, "--json")
        k = int(take_opt(argv, "-n", "--limit") or 5)
        if len(argv) != 1:
            die(f"search takes one query, got {argv}")
        hits, conf = rank(st, argv[0], k, cube)
        out = {"query": argv[0], "confidence": conf, "hits": hits, "elapsed_ms": 1.0}
        if cube:
            out["cube"] = {"arm": arm, "dreams": 1 if st.get("dreamed") else 0,
                           "bridge": {"decision": "inserted" if any("via" in h for h in hits) else "none_eligible"}}
        print(json.dumps(out))
    elif cmd == "ask":
        cube, _ = take_cube_flags(argv)
        take_flag(argv, "--json")
        take_flag(argv, "--no-record")
        take_flag(argv, "--no-llm")
        k = int(take_opt(argv, "-k") or 5)
        if len(argv) != 1:
            die(f"ask takes one question, got {argv}")
        hits, conf = rank(st, argv[0], k, cube)
        if conf == "none" or not hits:
            out = {"question": argv[0], "answer": "I don't know.", "mode": "abstained", "citations": [],
                   "retrieval": {"confidence": conf, "hits": hits}, "engine": "fake"}
        else:
            qt = set(toks(argv[0]))
            sents = re.split(r"(?<=[.!?])\s+", hits[0]["text"])
            best = max(sents, key=lambda s: len(qt & set(toks(s))))
            out = {"question": argv[0], "answer": best, "mode": "extractive",
                   "citations": [{"n": 1, "source": hits[0]["source"], "title": hits[0]["title"]}],
                   "retrieval": {"confidence": conf, "hits": hits}, "engine": "fake"}
        print(json.dumps(out))
    elif cmd == "dream":
        take_flag(argv, "--json")
        no_bridges = take_flag(argv, "--no-bridges")
        take_flag(argv, "--llm")
        for opt in ("--bridge-verify", "--llm-calls", "--seed", "--budget-secs", "--cube-corr"):
            take_opt(argv, opt)
        if argv:
            die(f"unknown dream args {argv}")
        st["dreamed"] = not no_bridges
        st["dreams"] = st.get("dreams", 0) + 1
        save(st)
        print(json.dumps({"dream": st["dreams"], "dreamed": st["dreamed"], "memories": len(st["chunks"]),
                          "bridges": {"enabled": not no_bridges, "made": 0 if no_bridges else len(st["chunks"])}}))
    elif cmd == "status":
        print(json.dumps({"fake": True, "chunks": len(st["chunks"]), "dreamed": st.get("dreamed", False)}))
    else:
        die(f"unknown command {cmd}")


if __name__ == "__main__":
    main()
