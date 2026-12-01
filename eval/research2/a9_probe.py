#!/usr/bin/env python3
"""Amendment A9 §A9.2: probes, and the request bytes of a prompt set rebuilt outside SAGE.

A probe is an LLM run on research dev or v0.7 dev that is not a full iteration. This tool runs the
dream's generation (and verification) of a prompt set on a chosen subset of candidate pairs,
straight against Ollama, one call at a time, with the request bytes SAGE sends (`rebuild` checks
that against a SAGE dream's recorded request sha256s). The pairs come from a SAGE dream's side file
(cube.infer.jsonl: its candidate list) and the passages from a chunk dump (a7_chunks.py dump), so
the rendering is SAGE's (§A7.14 item 4).

The checks after the reply follow SAGE: the structured parse (§A9.4), C3 exactly, C4 approximately
(content terms are the lower-cased alphanumeric runs without the lexical index's stopwords; the
index's joined-identifier terms are left out), then the verification. A probe's outcomes are a
development signal, not a SAGE dream; every probe is logged.

  rebuild --set S --model M [--think-false] --chunks C.jsonl --calls SANDBOX/cube.infer.jsonl
  gen     --set S --model M [--think-false] --chunks C.jsonl --pairs P.jsonl --out O.jsonl [--no-verify]

P.jsonl: one {"pair": [a, b], ...} per line (extra fields are copied to the output). Python 3,
stdlib only. Refuses anything under ~/sage-eval-sealed or eval/research2/dev.
"""
import argparse
import hashlib
import json
import os
import re
import sys
import time
import unicodedata
import urllib.request
from collections import Counter, OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
DEV2 = os.path.realpath(os.path.join(HERE, "dev"))
SEED = 20261201
STOPWORDS = set("""a about after all also am an and any are as at be been but by can could d did do does for from had has
have he her his how i if in into is it its ll m me my of on or our re s she should so t than that the their them then
there these they this those to ve was we were what when where which who whom why will with would you your""".split())


def guard(p):
    rp = os.path.realpath(p)
    if rp.startswith(SEALED) or rp.startswith(DEV2):
        raise SystemExit(f"refusing to read {p}")
    return p


def minify(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":"))


def fill(template, values):
    out, rest = "", template
    for name, v in values:
        ph = "{" + name + "}"
        i = rest.index(ph)
        out += rest[:i] + v
        rest = rest[i + len(ph):]
    return out + rest


PH = {"generation": ["A", "B"], "verification": ["A", "B", "statement"], "llmq": ["q", "sources"]}


def load_set(path):
    with open(guard(path), "rb") as f:
        raw = f.read()
    return json.loads(raw), hashlib.sha256(raw).hexdigest()


def request(s, kind, values, model, think_false, temperature=0.0, num_ctx=8192, seed=SEED):
    """The exact bytes SAGE sends for one A9 call (serde_json's compact form)."""
    k = s[kind]
    msgs = [{"role": "system", "content": k["system"]}]
    for e in k.get("examples", []):
        msgs.append({"role": "user", "content": fill(k["user"], [(n, e["vars"][n]) for n in PH[kind]])})
        msgs.append({"role": "assistant", "content": minify(e["reply"])})
    msgs.append({"role": "user", "content": fill(k["user"], values)})
    body = OrderedDict([("model", model), ("messages", msgs), ("stream", False),
                        ("options", OrderedDict([("temperature", temperature), ("num_predict", k["num_predict"]),
                                                 ("num_ctx", num_ctx), ("seed", seed)]))])
    if think_false:
        body["think"] = False
    body["format"] = k["schema"]
    return minify(body).encode("utf-8")


def render(c):
    title = (c["title"] or "").strip() or c["source"]
    head = title + "".join(" › " + p.strip() for p in c["heading_path"] if p.strip())
    s = head + "\n" + c["text"].strip()
    if len(s) > 1500:
        s = s[:1499]
        i = s.rfind(" ")
        s = (s[:i] if i > 750 else s) + "…"
    return s


def tokens_cased(s):
    s = unicodedata.normalize("NFKC", s)
    s = "".join(ch for ch in unicodedata.normalize("NFKD", s) if not unicodedata.combining(ch))
    s = re.sub(r"(?<=\d),(?=\d{3}(\D|$))", "", s)
    return re.findall(r"[^\W_]+", s)


def c3_ok(st, a, b):
    known = {t.lower() for t in tokens_cased(a) + tokens_cased(b)}
    for i, t in enumerate(tokens_cased(st)):
        value = any(ch.isdigit() for ch in t)
        name = i > 0 and len(t) >= 2 and t[0].isupper()
        if (value or name) and t.lower() not in known:
            return False
    return True


def terms(s):
    return {t for t in (x.lower() for x in re.findall(r"[^\W_]+", s)) if not (len(t.encode()) <= 6 and t in STOPWORDS)}


def c4_ok(st, a, b):
    ta, tb, ts = terms(a), terms(b), terms(st)
    return any(t in ta and t not in tb for t in ts) and any(t in tb and t not in ta for t in ts)


def strip_quotes(s):
    for o, c in (('"', '"'), ("“", "”"), ("'", "'"), ("‘", "’"), ("«", "»")):
        if len(s) >= 2 and s.startswith(o) and s.endswith(c):
            return s[len(o):len(s) - len(c)]
    return s


def json_object(reply):
    t = reply.strip()
    try:
        v = json.loads(t)
        if isinstance(v, dict):
            return v
    except ValueError:
        pass
    dec = json.JSONDecoder()
    for m in re.finditer(r"\{", t):
        try:
            v, _ = dec.raw_decode(t[m.start():])
            if isinstance(v, dict):
                return v
        except ValueError:
            continue
    return None


def fields_of(k, reply):
    obj = json_object(reply)
    if obj is None:
        return None
    props, req = k["schema"]["properties"], k["schema"].get("required", [])
    out = {}
    for name, p in props.items():
        if name not in obj:
            if name in req:
                return None
            continue
        v = obj[name]
        if not isinstance(v, str):
            return None
        v = v.strip()
        if "enum" in p:
            if v.lower() not in [e.lower() for e in p["enum"]]:
                return None
            v = v.lower()
        out[name] = v
    return out


def post(body, url, timeout=120):
    t = time.time()
    req = urllib.request.Request(url.rstrip("/") + "/api/chat", data=body, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        d = json.loads(r.read().decode("utf-8"))
    if d.get("error"):
        raise RuntimeError(d["error"])
    msg = d.get("message") or {}
    if (msg.get("thinking") or "").strip():
        raise RuntimeError("the reply carries thinking content")
    return OrderedDict([("reply", (msg.get("content") or "").strip()), ("ms", int((time.time() - t) * 1000)),
                        ("prompt_tokens", d.get("prompt_eval_count")), ("generated_tokens", d.get("eval_count")),
                        ("request_sha256", hashlib.sha256(body).hexdigest())])


def ps(url, model):
    try:
        with urllib.request.urlopen(url.rstrip("/") + "/api/ps", timeout=10) as r:
            d = json.loads(r.read().decode("utf-8"))
        for m in d.get("models") or []:
            if m.get("name") == model:
                dev = "gpu" if m.get("size_vram", 0) >= m.get("size", 1) else ("cpu" if not m.get("size_vram") else "split")
                return {"device": dev, "size": m.get("size"), "size_vram": m.get("size_vram")}
        return {"device": "not_loaded"}
    except Exception as e:  # noqa: BLE001
        return {"device": "unknown", "error": str(e)[:200]}


def chunks_of(path):
    with open(guard(path), encoding="utf-8") as f:
        return {c["id"]: c for c in (json.loads(l) for l in f if l.strip())}


def cmd_rebuild(a):
    s, _ = load_set(a.set)
    chunks = chunks_of(a.chunks)
    ok = n = 0
    with open(guard(a.calls), encoding="utf-8") as f:
        calls = [json.loads(l) for l in f if l.strip()]
    for x in calls:
        pa, pb = (render(chunks[i]) for i in x["pair"])
        n += 1
        ok += hashlib.sha256(request(s, "generation", [("A", pa), ("B", pb)], a.model, a.think_false)).hexdigest() == \
            x["generate"]["request_sha256"]
        if x.get("verify"):
            n += 1
            ok += hashlib.sha256(request(s, "verification", [("A", pa), ("B", pb), ("statement", x["statement"])], a.model,
                                         a.think_false)).hexdigest() == x["verify"]["request_sha256"]
    print(f"rebuilt {ok} of {n} requests byte for byte; {n - ok} differ")
    sys.exit(0 if ok == n else 1)


def cmd_gen(a):
    s, sha = load_set(a.set)
    chunks = chunks_of(a.chunks)
    g, v = s["generation"], s["verification"]
    with open(guard(a.pairs), encoding="utf-8") as f:
        pairs = [json.loads(l) for l in f if l.strip()]
    counts = Counter()
    t0 = time.time()
    dev_first = None
    with open(a.out, "w", encoding="utf-8") as out:
        head = OrderedDict([("probe", True), ("set", a.set), ("set_sha256", sha), ("model", a.model), ("pairs", len(pairs)),
                            ("device_before", ps(a.url, a.model)), ("at", time.strftime("%Y-%m-%dT%H:%M:%S%z"))])
        out.write(json.dumps(head, ensure_ascii=False) + "\n")
        for p in pairs:
            pa, pb = (render(chunks[i]) for i in p["pair"])
            rec = OrderedDict(p)
            r = post(request(s, "generation", [("A", pa), ("B", pb)], a.model, a.think_false), a.url)
            if dev_first is None:
                dev_first = ps(a.url, a.model)
            rec["generate"] = r
            f = fields_of(g, r["reply"])
            rec["fields"] = f
            if f is None:
                o = "unparsed"
            elif f.get(g["decision_field"]) == "no":
                o = "none"
            else:
                st = strip_quotes(f.get(g["text_field"], "").strip()).strip()
                rec["statement"] = st
                w = len(st.split())
                if not st:
                    o = "no_statement"
                elif not (4 <= w <= 60 and len(st.encode()) <= 600):
                    o = "unparsed"
                elif not c3_ok(st, pa, pb):
                    o = "c3_fail"
                elif not c4_ok(st, pa, pb):
                    o = "c4_fail(approx)"
                elif a.no_verify:
                    o = "unverified"
                else:
                    rv = post(request(s, "verification", [("A", pa), ("B", pb), ("statement", st)], a.model, a.think_false), a.url)
                    rec["verify"] = rv
                    fv = fields_of(v, rv["reply"])
                    d = (fv or {}).get(v["decision_field"])
                    o = "kept" if d == "yes" else "rejected" if d == "no" else "verify_unparsed"
            rec["outcome"] = o
            counts[o] += 1
            out.write(json.dumps(rec, ensure_ascii=False) + "\n")
            out.flush()
        tail = OrderedDict([("outcomes", dict(counts)), ("seconds", round(time.time() - t0, 1)),
                            ("device_first_call", dev_first), ("device_after", ps(a.url, a.model))])
        out.write(json.dumps(tail, ensure_ascii=False) + "\n")
    print(json.dumps(tail))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("rebuild", "gen"):
        p = sub.add_parser(name)
        p.add_argument("--set", required=True)
        p.add_argument("--model", required=True)
        p.add_argument("--think-false", action="store_true", help="send think: false (qwen3:14b)")
        p.add_argument("--chunks", required=True)
        p.add_argument("--url", default="http://localhost:11434")
        if name == "rebuild":
            p.add_argument("--calls", required=True)
        else:
            p.add_argument("--pairs", required=True)
            p.add_argument("--out", required=True)
            p.add_argument("--no-verify", action="store_true")
    a = ap.parse_args()
    {"rebuild": cmd_rebuild, "gen": cmd_gen}[a.cmd](a)


if __name__ == "__main__":
    main()
