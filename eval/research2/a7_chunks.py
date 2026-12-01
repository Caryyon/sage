#!/usr/bin/env python3
"""Amendment A7: a chunk dump of a sandbox's knowledge.bin, read-only (§A7.8 "gold chunk").

The research binary `sage-cube-oracle dump-chunks` only runs in a /tmp/sage-r2-* sandbox; A7's
sandboxes are /tmp/sage-r4d-*. This reads the file directly, as documented in
src/knowledge/store.rs (format version 1: magic "SAGEKS", u32 version, u64 meta length, then
bincode with varint integers of (StoreHeader, Vec<SourceRecord>, Vec<StoredChunk>)), and writes
the oracle's JSON lines (id, row, source, title, heading_path, ordinal, text, learned_at,
importance). It checks that the meta block is consumed exactly. Python 3, stdlib only.

    python3 eval/research2/a7_chunks.py dump --store SANDBOX/knowledge.bin --out chunks.jsonl
    python3 eval/research2/a7_chunks.py gold --chunks chunks.jsonl --questions eval/research2/dev/questions.jsonl --out gold.json
    python3 eval/research2/a7_chunks.py check --chunks chunks.jsonl --results RUN.json   # hit texts are chunk prefixes

Dev only: refuses anything under ~/sage-eval-sealed.
"""
import argparse
import json
import os
import struct
import sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
sys.path.insert(0, HERE)
from run_eval import norm, contains  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))


def refuse_sealed(*paths):
    for p in paths:
        if p and os.path.realpath(p).startswith(SEALED):
            raise SystemExit(f"refusing to read {p}: dev only")


class Reader:
    def __init__(self, b):
        self.b, self.i = b, 0

    def u8(self):
        v = self.b[self.i]
        self.i += 1
        return v

    def varint(self):
        t = self.u8()
        if t < 251:
            return t
        n = {251: 2, 252: 4, 253: 8, 254: 16}[t]
        v = int.from_bytes(self.b[self.i:self.i + n], "little")
        self.i += n
        return v

    def string(self):
        n = self.varint()
        s = self.b[self.i:self.i + n].decode("utf-8")
        self.i += n
        return s

    def f32(self):
        v = struct.unpack_from("<f", self.b, self.i)[0]
        self.i += 4
        return v

    def opt(self, f):
        t = self.u8()
        if t == 0:
            return None
        if t != 1:
            raise ValueError(f"bad Option tag {t} at {self.i - 1}")
        return f()

    def vec(self, f):
        return [f() for _ in range(self.varint())]


def read_store(path):
    with open(path, "rb") as fh:
        b = fh.read()
    if b[:6] != b"SAGEKS":
        raise SystemExit(f"{path}: not a knowledge store")
    ver = struct.unpack_from("<I", b, 6)[0]
    if ver != 1:
        raise SystemExit(f"{path}: format version {ver}, this reader knows 1")
    meta_len = struct.unpack_from("<Q", b, 10)[0]
    r = Reader(b[18:18 + meta_len])
    header = {"embedder_id": r.string(), "dim": r.varint(), "created_at": r.varint(), "updated_at": r.varint(),
              "next_id": r.varint()}

    def source():
        return {"source": r.string(), "title": r.string(), "format": r.string(), "content_hash": r.string(),
                "learned_at": r.varint(), "chunk_ids": r.vec(r.varint)}

    def chunk():
        c = {"id": r.varint(), "source": r.string(), "ordinal": r.varint(), "heading_path": r.vec(r.string),
             "text": r.string()}
        c["meta"] = {"learned_at": r.varint(), "access_count": r.varint(), "last_accessed": r.opt(r.varint),
                     "novelty": r.opt(r.f32), "importance": r.opt(r.f32), "valence": r.opt(r.f32),
                     "arousal": r.opt(r.f32)}
        return c

    sources = r.vec(source)
    chunks = r.vec(chunk)
    if r.i != meta_len:
        raise SystemExit(f"{path}: meta block not consumed exactly ({r.i} of {meta_len} bytes)")
    return header, sources, chunks


def cmd_dump(a):
    refuse_sealed(a.store, a.out)
    header, sources, chunks = read_store(a.store)
    titles = {s["source"]: s["title"] for s in sources}
    with open(a.out, "w", encoding="utf-8") as f:
        for row, c in enumerate(chunks):
            f.write(json.dumps({"id": c["id"], "row": row, "source": c["source"], "title": titles.get(c["source"], ""),
                                "heading_path": c["heading_path"], "ordinal": c["ordinal"], "text": c["text"],
                                "learned_at": c["meta"]["learned_at"], "importance": c["meta"]["importance"]},
                               ensure_ascii=False) + "\n")
    print(f"{len(chunks)} chunks of {len(sources)} sources (next id {header['next_id']}, {header['embedder_id']}, "
          f"dim {header['dim']}) -> {a.out}")


def load_chunks(p):
    with open(p, encoding="utf-8") as f:
        return {c["id"]: c for c in (json.loads(l) for l in f if l.strip())}


def spans_of(item):
    """A fact's evidence span(s) plus its alternatives (strings or {"evidence": ...} objects)."""
    out = []
    for k in ("evidence", "alternatives"):
        v = item.get(k)
        for x in ([v] if isinstance(v, (str, dict)) else v if isinstance(v, list) else []):
            if isinstance(x, str):
                out.append(x)
            elif isinstance(x, dict) and isinstance(x.get("evidence"), str):
                out.append(x["evidence"])
    return out


def gold_facts(q):
    """(role, spans) per gold fact of a research2, research or v0.7 question (§A7.8)."""
    cat = q.get("category")
    facts = []
    if q.get("hops"):
        for h in q["hops"]:
            facts.append((h["role"], spans_of(h)))
    elif cat == "topic-summary" and q.get("key_facts"):
        for i, kf in enumerate(q["key_facts"]):
            facts.append((f"fact{i}", spans_of(kf)))
    else:
        if q.get("evidence"):
            facts.append(("evidence", spans_of(q)))
        if q.get("stale_evidence"):
            facts.append(("stale", list(q["stale_evidence"])))
        if q.get("trap_evidence"):
            facts.append(("trap", list(q["trap_evidence"])))
        if q.get("other_evidence"):
            facts.append(("other", list(q["other_evidence"])))
    return facts


def cmd_gold(a):
    refuse_sealed(a.chunks, a.questions, a.out)
    chunks = load_chunks(a.chunks)
    cn = {cid: norm(c["text"]) for cid, c in chunks.items()}
    out = {}
    with open(a.questions, encoding="utf-8") as f:
        qs = [json.loads(l) for l in f if l.strip()]
    for q in qs:
        facts = []
        for role, spans in gold_facts(q):
            ss = [norm(s) for s in spans if s and norm(s)]
            facts.append({"role": role, "ids": sorted(cid for cid, t in cn.items() if any(contains(t, s) for s in ss))})
        out[q["id"]] = {"category": q["category"], "facts": facts, "missing": [x["role"] for x in facts if not x["ids"]]}
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)
    miss = {k: v["missing"] for k, v in out.items() if v["missing"]}
    print(f"gold for {len(out)} questions -> {a.out}; with a span in no chunk: {len(miss)} {miss if miss else ''}")


def iter_hits(res):
    """Every stored hit of a results JSON of any of the three harnesses."""
    for ph in (res.get("phases") or {}).values():
        for rec in ph.get("questions") or []:
            for rr in (rec.get("retrieval") or {}).values():
                for h in rr.get("hits") or []:
                    yield h
    for rec in res.get("questions") or []:   # v0.7 harness
        for h in rec.get("hits") or []:
            yield h
        for rr in (rec.get("retrieval") or {}).values() if isinstance(rec.get("retrieval"), dict) else []:
            for h in (rr.get("hits") or []) if isinstance(rr, dict) else []:
                yield h


def cmd_check(a):
    refuse_sealed(a.chunks, *a.results)
    chunks = load_chunks(a.chunks)
    for p in a.results:
        with open(p, encoding="utf-8") as f:
            res = json.load(f)
        n = bad = 0
        for h in iter_hits(res):
            cid, t = h.get("chunk_id"), h.get("text")
            if cid is None or t is None:
                continue
            n += 1
            if cid not in chunks or not chunks[cid]["text"].startswith(t):
                bad += 1
        print(f"{p}: {n} hits with a chunk id and text; {bad} not a prefix of the dumped chunk's text")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("dump")
    p.add_argument("--store", required=True)
    p.add_argument("--out", required=True)
    p.set_defaults(f=cmd_dump)
    p = sub.add_parser("gold")
    p.add_argument("--chunks", required=True)
    p.add_argument("--questions", required=True)
    p.add_argument("--out", required=True)
    p.set_defaults(f=cmd_gold)
    p = sub.add_parser("check")
    p.add_argument("--chunks", required=True)
    p.add_argument("--results", nargs="+", required=True)
    p.set_defaults(f=cmd_check)
    a = ap.parse_args()
    a.f(a)


if __name__ == "__main__":
    main()
