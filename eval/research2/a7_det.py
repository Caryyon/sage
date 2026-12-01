#!/usr/bin/env python3
"""Amendment A7, rule 1 (K14-A7) on one learned store: knowledge.bin untouched by a dream, a second
dream with no new input makes 0 LLM calls and writes the same INFR/IFEM/IFLX/IPRS bytes and the same
`--cube` searches, a plain search after a dream equals A0, and two dreams of one state in two
sandboxes send identical request bytes (their replies are compared and the differing pairs listed).

Copies knowledge.bin (and cube.index.bin, if any) of SRC into /tmp/sage-r4d-det-NAME-a and -b
(HOME = SAGE_HOME, '.sage -> .', the A7 config), then: dream A (d1), the plain and `--cube --cube-arm
infer` searches of every question in A, dream A again (d2), the cube searches again, dream B (d1).
Python 3, stdlib only. Dev only.

    python3 eval/research2/a7_det.py --src SANDBOX --name dev2 --questions eval/research2/dev/questions.jsonl \
        --sage-bin SAGE --config /tmp/sage-r4d-llm.toml --a0 A0.json --out det-dev2.json
"""
import argparse
import hashlib
import json
import os
import shutil
import sys
import time
from collections import OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "research"))
sys.path.insert(0, HERE)
from run_eval import sandbox_env, run, parse_json_output  # noqa: E402
from run_eval2 import llm_device_snapshot  # noqa: E402
from cube_a3 import cube_sections  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
A7_SECTIONS = ("INFR", "IFEM", "IFLX", "IPRS")
CUBE_ARGS = ["--cube", "--cube-arm", "infer", "--cube-gate", "a5"]


def sha(p):
    with open(p, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def sandbox(name, x, src, cfg):
    d = f"/tmp/sage-r4d-det-{name}-{x}"
    if os.path.exists(d):
        shutil.rmtree(d)
    os.makedirs(d)
    os.symlink(d, os.path.join(d, ".sage"))
    shutil.copyfile(os.path.join(src, "knowledge.bin"), os.path.join(d, "knowledge.bin"))
    if os.path.exists(os.path.join(src, "cube.index.bin")):
        shutil.copyfile(os.path.join(src, "cube.index.bin"), os.path.join(d, "cube.index.bin"))
    shutil.copyfile(cfg, os.path.join(d, "config.toml"))
    return d


def dream(sage, d, tag, out_dir, timeout):
    env, _ = sandbox_env(d)
    r = run([sage, "dream", "--json", "--no-bridges", "--llm", "--infer"], env, d, timeout)
    rep = parse_json_output(r["stdout"])
    keep = OrderedDict([("rc", r["rc"]), ("seconds", round(r["seconds"], 3)), ("report", rep)])
    if r["rc"] != 0:
        keep["stderr"] = r["stderr"][-2000:]
    for f in ("cube.bin", "cube.infer.jsonl"):
        if os.path.exists(os.path.join(d, f)):
            shutil.copyfile(os.path.join(d, f), os.path.join(out_dir, f"{tag}-{f}"))
    return keep


def searches(sage, d, qs, ks, extra):
    env, _ = sandbox_env(d)
    out = OrderedDict()
    for q in qs:
        for k in ks:
            r = run([sage, "search", q["question"], "--json", "-n", str(k)] + extra, env, d, 600)
            data = parse_json_output(r["stdout"]) if r["rc"] == 0 else None
            if not isinstance(data, dict):
                out[f"{q['id']}@{k}"] = {"error": r["rc"]}
                continue
            out[f"{q['id']}@{k}"] = {
                "confidence": data.get("confidence"),
                "hits": [[h.get("source"), h.get("chunk_id"), h.get("score"), h.get("relevance"),
                          json.dumps(h.get("via"), sort_keys=True) if h.get("via") is not None else None]
                         for h in data.get("hits") or []],
                "cube": data.get("cube"),
            }
    return out


VOLATILE = ("cube_ms", "load_ms", "ms", "dreams")


def strip_volatile(x):
    """A search's output without its timings and the dream counter (`cube.dreams` counts dreams, so it
    differs after a second dream by design)."""
    if isinstance(x, dict):
        return {k: strip_volatile(v) for k, v in x.items() if k not in VOLATILE}
    if isinstance(x, list):
        return [strip_volatile(v) for v in x]
    return x


def calls(path):
    out = OrderedDict()
    if not os.path.exists(path):
        return out
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.strip():
                c = json.loads(line)
                out[tuple(c["pair"])] = c
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--src", required=True)
    ap.add_argument("--name", required=True)
    ap.add_argument("--questions", required=True)
    ap.add_argument("--sage-bin", required=True)
    ap.add_argument("--config", required=True)
    ap.add_argument("--a0", required=True, help="the split's A0 results (run_eval2 'main' phase) for the plain check")
    ap.add_argument("--ollama-url", default="http://localhost:11434")
    ap.add_argument("--dream-timeout", type=int, default=28800)
    ap.add_argument("--out", required=True)
    ap.add_argument("--recheck", action="store_true", help="recompute the checks from a finished run's files")
    a = ap.parse_args()
    for p in (a.src, a.questions, a.a0):
        if os.path.realpath(p).startswith(SEALED):
            raise SystemExit("dev only")
    if not os.path.basename(os.path.realpath(a.src)).startswith("sage-r4d-"):
        raise SystemExit("--src must be an A7 sandbox (/tmp/sage-r4d-*)")
    with open(a.questions, encoding="utf-8") as f:
        qs = [json.loads(l) for l in f if l.strip()]
    out_dir = os.path.splitext(a.out)[0] + ".files"
    os.makedirs(out_dir, exist_ok=True)
    if a.recheck:
        with open(a.out, encoding="utf-8") as f:
            rec = json.load(f, object_pairs_hook=OrderedDict)
        with open(os.path.join(out_dir, "searches.json"), encoding="utf-8") as f:
            sv = json.load(f)
        plain, cube1, cube2 = sv["plain_after_a_d1"], sv["cube_after_a_d1"], sv["cube_after_a_d2"]
        kb0 = rec["knowledge_sha256_before"]
    else:
        rec = OrderedDict([("name", a.name), ("src", a.src), ("started", time.strftime("%Y-%m-%dT%H:%M:%S%z"))])
        A = sandbox(a.name, "a", a.src, a.config)
        B = sandbox(a.name, "b", a.src, a.config)
        kb0 = sha(os.path.join(A, "knowledge.bin"))
        rec["knowledge_sha256_before"] = kb0
        rec["device"] = OrderedDict([("start", llm_device_snapshot(a.ollama_url))])
        rec["a_d1"] = dream(a.sage_bin, A, "a-d1", out_dir, a.dream_timeout)
        rec["device"]["after_a_d1"] = llm_device_snapshot(a.ollama_url)
        rec["knowledge_sha256_after_a_d1"] = sha(os.path.join(A, "knowledge.bin"))
        plain = searches(a.sage_bin, A, qs, (5, 10), [])
        cube1 = searches(a.sage_bin, A, qs, (5,), CUBE_ARGS)
        rec["a_d2"] = dream(a.sage_bin, A, "a-d2", out_dir, a.dream_timeout)
        rec["knowledge_sha256_after_a_d2"] = sha(os.path.join(A, "knowledge.bin"))
        cube2 = searches(a.sage_bin, A, qs, (5,), CUBE_ARGS)
        rec["device"]["before_b_d1"] = llm_device_snapshot(a.ollama_url)
        rec["b_d1"] = dream(a.sage_bin, B, "b-d1", out_dir, a.dream_timeout)
        rec["device"]["after_b_d1"] = llm_device_snapshot(a.ollama_url)
        rec["knowledge_sha256_after_b_d1"] = sha(os.path.join(B, "knowledge.bin"))

    # checks
    chk = OrderedDict()
    chk["knowledge_unchanged"] = kb0 == rec["knowledge_sha256_after_a_d1"] == rec["knowledge_sha256_after_a_d2"] == \
        rec["knowledge_sha256_after_b_d1"]
    secs = {}
    for tag in ("a-d1", "a-d2", "b-d1"):
        p = os.path.join(out_dir, f"{tag}-cube.bin")
        secs[tag] = cube_sections(p) if os.path.exists(p) else {}
    chk["sections"] = OrderedDict((t, OrderedDict((s, hashlib.sha256(secs[t].get(s, b"")).hexdigest()[:16])
                                                  for s in A7_SECTIONS)) for t in secs)
    chk["second_dream_same_sections"] = all(secs["a-d1"].get(s) == secs["a-d2"].get(s) for s in A7_SECTIONS)
    rep2 = (rec["a_d2"].get("report") or {}).get("inference") or {}
    rep1 = (rec["a_d1"].get("report") or {}).get("inference") or {}
    chk["first_dream_budget_bound"] = (rep1.get("budget") or {}).get("bound")
    chk["second_dream_calls"] = (rep2.get("calls") or {}).get("total")
    s1, s2 = strip_volatile(cube1), strip_volatile(cube2)
    chk["second_dream_cube_searches_equal"] = s1 == s2
    chk["second_dream_cube_search_diffs"] = [k for k in s1 if s1[k] != s2.get(k)]
    chk["second_dream_cube_hit_list_diffs"] = [k for k in cube1 if (cube1[k].get("hits"), cube1[k].get("confidence")) !=
                                               (cube2.get(k, {}).get("hits"), cube2.get(k, {}).get("confidence"))]
    # plain after a dream vs A0
    with open(a.a0, encoding="utf-8") as f:
        a0 = json.load(f)
    a0q = {q["id"]: q for q in a0["phases"]["main"]["questions"]}
    pd = []
    for key, v in plain.items():
        qid, k = key.split("@")
        ref = a0q[qid]["retrieval"][k]
        mine = [(h[0] if str(h[0]).startswith("note:") else os.path.basename(h[0]), h[1]) for h in v.get("hits", [])][:int(k)]
        theirs = [(h["source"], h.get("chunk_id")) for h in ref["hits"]]
        if v.get("confidence") != ref.get("confidence") or mine != theirs:
            pd.append(key)
    chk["plain_after_dream_lists"] = len(plain)
    chk["plain_after_dream_differ"] = pd
    # requests and replies, A d1 vs B d1
    ca, cb = calls(os.path.join(out_dir, "a-d1-cube.infer.jsonl")), calls(os.path.join(out_dir, "b-d1-cube.infer.jsonl"))
    req_diff, rep_diff = [], []
    for pair in sorted(set(ca) | set(cb)):
        x, y = ca.get(pair), cb.get(pair)
        if x is None or y is None:
            req_diff.append({"pair": list(pair), "only_in": "a" if y is None else "b"})
            continue
        for step in ("generate", "verify"):
            sx, sy = x.get(step), y.get(step)
            if (sx is None) != (sy is None):
                rep_diff.append({"pair": list(pair), "step": step, "a_outcome": x.get("outcome"), "b_outcome": y.get("outcome")})
                continue
            if sx is None:
                continue
            if sx.get("request_sha256") != sy.get("request_sha256"):
                req_diff.append({"pair": list(pair), "step": step})
            elif sx.get("reply") != sy.get("reply"):
                rep_diff.append({"pair": list(pair), "step": step, "a": sx.get("reply"), "b": sy.get("reply"),
                                 "a_outcome": x.get("outcome"), "b_outcome": y.get("outcome")})
    chk["pairs_a"], chk["pairs_b"] = len(ca), len(cb)
    chk["request_bytes_differ"] = req_diff
    chk["replies_differ"] = rep_diff
    chk["a_vs_b_same_sections"] = all(secs["a-d1"].get(s) == secs["b-d1"].get(s) for s in A7_SECTIONS)
    rec["checks"] = chk
    if not a.recheck:
        rec["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        with open(os.path.join(out_dir, "searches.json"), "w", encoding="utf-8") as f:
            json.dump({"plain_after_a_d1": plain, "cube_after_a_d1": cube1, "cube_after_a_d2": cube2}, f)
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(rec, f, indent=1, ensure_ascii=False)
    print(json.dumps({k: (v if not isinstance(v, list) else len(v)) for k, v in chk.items() if k != "sections"}))


if __name__ == "__main__":
    main()
