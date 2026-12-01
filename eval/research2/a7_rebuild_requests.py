#!/usr/bin/env python3
"""Amendment A7, rule 1: rebuild every dream generation request independently of SAGE and compare it
with the request sha256 the dream recorded in cube.infer.jsonl.

The request is rebuilt from a chunk dump (a7_chunks.py dump) and the registered prompt constants as
they appear in src/cube/infer.rs (DREAM_SYSTEM, GEN_TEMPLATE; §A7.3 holds the same text): the
passage is "<title> › <heading> › …\\n<text>" cut to 1,500 characters (§A7.14 item 4), and the body
is Ollama's /api/chat JSON with the A7 options (temperature 0.0, num_predict 120, num_ctx 8192, seed
20261201). Python 3, stdlib only.

    python3 eval/research2/a7_rebuild_requests.py --chunks chunks.jsonl --calls SANDBOX/cube.infer.jsonl
"""
import argparse
import hashlib
import json
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
INFER_RS = os.path.join(os.path.dirname(os.path.dirname(HERE)), "src", "cube", "infer.rs")


def const(src, name):
    m = re.search(r'pub const ' + name + r': &str = "(.*?)";\n', src, re.S)
    return m.group(1).replace('\\"', '"').replace("\\n", "\n")


def render(c):
    title = (c["title"] or "").strip() or c["source"]
    head = title + "".join(" › " + p.strip() for p in c["heading_path"] if p.strip())
    s = head + "\n" + c["text"].strip()
    if len(s) > 1500:
        s = s[:1499]
        i = s.rfind(" ")
        s = (s[:i] if i > 750 else s) + "…"
    return s


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--chunks", required=True)
    ap.add_argument("--calls", required=True)
    ap.add_argument("--model", default="qwen2.5:7b")
    a = ap.parse_args()
    with open(INFER_RS, encoding="utf-8") as f:
        src = f.read()
    system, gen = const(src, "DREAM_SYSTEM"), const(src, "GEN_TEMPLATE")
    with open(a.chunks, encoding="utf-8") as f:
        chunks = {c["id"]: c for c in (json.loads(l) for l in f if l.strip())}
    with open(a.calls, encoding="utf-8") as f:
        calls = [json.loads(l) for l in f if l.strip()]
    ok = 0
    for x in calls:
        pa, pb = (render(chunks[i]) for i in x["pair"])
        user = gen.replace("{A}", pa, 1).replace("{B}", pb, 1)
        body = {"model": a.model, "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
                "stream": False, "options": {"temperature": 0.0, "num_predict": 120, "num_ctx": 8192, "seed": 20261201}}
        b = json.dumps(body, ensure_ascii=False, separators=(",", ":")).encode()
        ok += hashlib.sha256(b).hexdigest() == x["generate"]["request_sha256"]
    print(f"rebuilt {ok} of {len(calls)} generation requests byte for byte; {len(calls) - ok} differ")


if __name__ == "__main__":
    main()
