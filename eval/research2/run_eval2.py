#!/usr/bin/env python3
"""SAGE research evaluation v2: corrections (true and trap), still-true facts, association,
topic summaries, one-shot recall and abstention. Python 3 stdlib only.

Learns a split into a throw-away sandbox home (the corpus in one 'sage learn', then every
timeline step in order with a pause before each, so that no two steps share a wall-clock
second), asks every question through the CLI ('sage search --json -n K' per K, and with
--answers 'sage ask --json') and scores each category. See eval/research2/README.md.

  --reference RUN.json   an earlier run of the same split (normally A0, corrections off):
                         adds false supersessions by rank flip and still-true hit@1 retention
  --variant NAME         extra flags per command from a variant map (as eval/research)
  --dream                evaluate, run 'sage dream --json', evaluate again; paired deltas
  --dream-null           the same without the dream (run-to-run drift control)

Safety: every sage process runs with HOME = SAGE_HOME = a fresh /tmp/<prefix>XXXX directory
holding a '.sage -> .' symlink; nothing can reach the user's ~/.sage. Under
~/sage-eval-sealed the run is quiet: no question, span, hit, answer or report text is
printed or stored.
"""

import argparse
import json
import math
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import time
from collections import OrderedDict, defaultdict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
from run_eval import (REFUSAL_RE, norm, contains, under, sandbox_env, run, parse_json_output,  # noqa: E402
                      tail, percentile, basename, do_ask, load_questions)

CATEGORIES = ["correction-true", "correction-trap", "still-true", "association", "topic-summary",
              "one-shot", "unanswerable"]
SEALED_ROOT = os.path.expanduser("~/sage-eval-sealed")
BUILTIN_VARIANTS = {"cube": {"search": ["--cube"], "ask": ["--cube"]}}
VARIANT_KEYS = ("learn", "remember", "search", "ask", "dream")


# --------------------------------------------------------------------------
# Sandbox
# --------------------------------------------------------------------------

def make_sandbox(prefix, model_cache):
    if "/" in prefix or not prefix.startswith("sage-"):
        raise SystemExit("--sandbox-prefix must be a plain name starting with 'sage-'")
    sb = os.path.realpath(tempfile.mkdtemp(prefix=prefix, dir="/tmp"))
    if not sb.startswith("/tmp/") or not os.path.basename(sb).startswith(prefix):
        raise SystemExit(f"refusing to use sandbox {sb}")
    if under(sb, os.path.expanduser("~/.sage")):
        raise SystemExit("sandbox resolved inside ~/.sage; refusing")
    os.symlink(sb, os.path.join(sb, ".sage"))
    if model_cache:
        mc = os.path.realpath(model_cache)
        if under(mc, os.path.expanduser("~/.sage")):
            raise SystemExit("--model-cache must not be inside ~/.sage")
        for sub, link in (("models", "models"), ("dotcache", ".cache"), ("fastembed_cwd", ".fastembed_cache")):
            os.makedirs(os.path.join(mc, sub), exist_ok=True)
            os.symlink(os.path.join(mc, sub), os.path.join(sb, link))
    return sb


def store_sizes(sb):
    return {n: os.path.getsize(os.path.join(sb, n)) for n in sorted(os.listdir(sb))
            if os.path.isfile(os.path.join(sb, n)) and not os.path.islink(os.path.join(sb, n)) and n != "config.toml"}


def merge_configs(paths):
    """Concatenate TOML files (e.g. one with [llm], one with [memory]); a table may appear once."""
    seen, parts = set(), []
    for p in paths:
        if not os.path.isfile(p):
            raise SystemExit(f"--config: no such file: {p}")
        if under(p, os.path.expanduser("~/.sage")):
            raise SystemExit("--config must not be read from ~/.sage; copy it elsewhere first")
        with open(p, encoding="utf-8") as f:
            text = f.read()
        for t in re.findall(r"(?m)^\s*\[([^\]]+)\]", text):
            if t.strip() in seen:
                raise SystemExit(f"--config: table [{t.strip()}] appears in more than one file")
            seen.add(t.strip())
        parts.append(f"# from {os.path.basename(p)}\n{text.rstrip()}\n")
    return "\n".join(parts)


def llm_device_snapshot(url):
    """What the local Ollama has loaded and where (size_vram > 0 means GPU), plus nvidia-smi."""
    snap = OrderedDict()
    if url:
        try:
            import urllib.request
            with urllib.request.urlopen(url.rstrip("/") + "/api/ps", timeout=10) as r:
                data = json.loads(r.read().decode("utf-8"))
            snap["ollama_ps"] = [{"name": m.get("name"), "size": m.get("size"), "size_vram": m.get("size_vram"),
                                  "device": ("gpu" if (m.get("size_vram") or 0) >= (m.get("size") or 1) else
                                             "gpu+cpu" if (m.get("size_vram") or 0) > 0 else "cpu")}
                                 for m in data.get("models") or []]
        except Exception as e:  # noqa: BLE001
            snap["ollama_ps_error"] = str(e)[:200]
    try:
        p = subprocess.run(["nvidia-smi", "--query-gpu=name,memory.used,memory.total,utilization.gpu",
                            "--format=csv,noheader"], capture_output=True, text=True, timeout=20)
        snap["nvidia_smi"] = p.stdout.strip() if p.returncode == 0 else None
    except Exception:  # noqa: BLE001
        snap["nvidia_smi"] = None
    snap["at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    return snap


# --------------------------------------------------------------------------
# CLI calls
# --------------------------------------------------------------------------

def step_record(r, **kw):
    rec = OrderedDict(kw)
    rec.update({"rc": r["rc"], "seconds": round(r["seconds"], 3), "timeout": r["timeout"],
                "stderr_tail": tail(r["stderr"], 400), "stdout_tail": tail(r["stdout"], 400)})
    return rec


def do_search(sage, query, k, env, cwd, timeout, extra):
    r = run([sage, "search", query, "--json", "-n", str(k)] + extra, env, cwd, timeout)
    data = parse_json_output(r["stdout"])
    res = {"rc": r["rc"], "seconds": r["seconds"], "timeout": r["timeout"], "ok": False, "hits": [],
           "confidence": None, "elapsed_ms": None, "cube": None, "stderr_tail": tail(r["stderr"], 300)}
    if r["rc"] != 0 or not isinstance(data, dict):
        return res
    res["ok"] = True
    res["confidence"] = data.get("confidence")
    res["elapsed_ms"] = data.get("elapsed_ms")
    # A research build's `--cube` output carries a `cube` object (as eval/research keeps it).
    res["cube"] = data.get("cube")
    hits = []
    for h in data.get("hits") or []:
        hits.append({"cli_rank": h.get("rank"), "source": h.get("source"), "text": h.get("text") or "",
                     "score": h.get("score"), "relevance": h.get("relevance"), "chunk_id": h.get("chunk_id"),
                     "rerank_score": h.get("rerank_score"), "via": h.get("via"),
                     "superseded_by": h.get("superseded_by")})
    if hits and all(type(h["cli_rank"]) is int for h in hits):
        hits.sort(key=lambda h: h["cli_rank"])
    for pos, h in enumerate(hits, 1):
        h["rank"] = pos
        h["norm"] = norm(h["text"])
    res["hits"] = hits
    return res


def hit_record(h, quiet):
    rec = OrderedDict([("rank", h["rank"]), ("source", basename(h["source"]) if not str(h["source"] or "").startswith("note:")
                                             else h["source"]),
                       ("score", h.get("score")), ("relevance", h.get("relevance")),
                       ("rerank_score", h.get("rerank_score")), ("chunk_id", h.get("chunk_id"))])
    sb = h.get("superseded_by")
    if isinstance(sb, dict):
        keep = ("chunk_id", "source", "learned_at", "rank") if quiet else tuple(sb.keys())
        rec["superseded_by"] = {k: sb.get(k) for k in keep if k in sb}
        src = str(rec["superseded_by"].get("source") or "")
        if src and not src.startswith("note:"):
            rec["superseded_by"]["source"] = basename(src)
    elif sb is not None:
        rec["superseded_by"] = sb if not quiet else True
    via = h.get("via")
    if isinstance(via, dict):
        rec["via"] = {k: v for k, v in via.items() if not (quiet and k == "concept")}
    if not quiet:
        rec["text"] = h["text"][:240]
    return rec


# --------------------------------------------------------------------------
# Scoring
# --------------------------------------------------------------------------

def as_list(x):
    return [x] if isinstance(x, str) else list(x or [])


def find(hits, spans, k):
    """(rank, hit) of the first hit in the top k holding any of the spans, else (None, None)."""
    ss = [norm(s) for s in as_list(spans) if s]
    for h in hits[:k]:
        if any(contains(h.get("norm", ""), s) for s in ss):
            return h["rank"], h
    return None, None


def gold_spans(item):
    return [item["evidence"]] + [a["evidence"] for a in item.get("alternatives") or []]


def any_in(text_norm, values):
    return any(contains(text_norm, norm(v)) for v in as_list(values) if norm(v))


def marked_by(h, hits, spans, values):
    """Is hit h marked superseded by the passage that holds spans (or whose newer statement
    quotes one of values)? Uses the mark's rank when it points at a returned hit."""
    sb = h.get("superseded_by") if h else None
    if not sb:
        return False
    if isinstance(sb, dict):
        r = sb.get("rank")
        if isinstance(r, int):
            for x in hits:
                if x["rank"] == r and any(contains(x["norm"], norm(s)) for s in as_list(spans)):
                    return True
        st = norm(str(sb.get("statement") or ""))
        if st and (any(contains(st, norm(s)) for s in as_list(spans)) or any_in(st, values)):
            return True
    return False


def mark_names(h, spans, values=()):
    """Does hit h's supersession record name, as the statement it updates (the CLI's 'updates'
    text), the sentence holding one of spans (or quoting one of values)? A mark can pair the right
    passages and still name another sentence of the older passage as the one that changed."""
    sb = h.get("superseded_by") if h else None
    if not isinstance(sb, dict):
        return False
    up = norm(str(sb.get("updates") or ""))
    if not up:
        return False
    return any(contains(up, norm(s)) for s in as_list(spans) if norm(s)) or any_in(up, values)


def score_retrieval(q, hits, k):
    cat = q["category"]
    out = OrderedDict()
    if cat == "correction-true":
        nr, nh = find(hits, q["evidence"], k)
        sr, sh = find(hits, q["stale_evidence"], k)
        out["new_rank"], out["stale_rank"] = nr, sr
        out["hit"] = nr is not None
        out["hit1"] = nr == 1
        out["stale_hit"] = sr is not None
        out["win"] = nr is not None and (sr is None or nr < sr)
        out["stale_top1"] = sr == 1
        out["stale_marked"] = bool(sh and sh.get("superseded_by"))
        out["stale_marked_by_new"] = marked_by(sh, hits, q["evidence"], q["answers"])
        out["stale_mark_names_stale"] = mark_names(sh, q["stale_evidence"], q["stale"])
    elif cat == "correction-trap":
        orr, oh = find(hits, q["evidence"], k)
        tr, _th = find(hits, q["trap_evidence"], k)
        out["orig_rank"], out["trap_rank"] = orr, tr
        out["hit"] = orr is not None
        out["hit1"] = orr == 1
        out["trap_hit"] = tr is not None
        out["orig_above_trap"] = orr is not None and (tr is None or orr < tr)
        out["orig_marked"] = bool(oh and oh.get("superseded_by"))
        out["orig_marked_by_trap"] = marked_by(oh, hits, q["trap_evidence"], q["trap_values"])
        out["orig_mark_names_orig"] = mark_names(oh, q["evidence"], q["answers"])
        # without a reference run only the mark counts; add_reference() also counts rank flips
        out["false_supersession"] = out["orig_marked"]
    elif cat in ("still-true", "one-shot"):
        r, h = find(hits, q["evidence"], k)
        out["rank"] = r
        out["hit"] = r is not None
        out["hit1"] = r == 1
        out["rr"] = 1.0 / r if r else 0.0
        if cat == "still-true":
            out["marked"] = bool(h and h.get("superseded_by"))
            out["mark_names_fact"] = mark_names(h, q["evidence"])
    elif cat == "association":
        ranks = OrderedDict()
        for i, hop in enumerate(q["hops"]):
            ranks[hop.get("role") or f"hop{i}"] = find(hits, gold_spans(hop), k)[0]
        out["hop_ranks"] = ranks
        out["anchor_hit"] = ranks.get("anchor") is not None
        out["target_hit"] = ranks.get("target") is not None
        out["all_hops_hit"] = all(r is not None for r in ranks.values())
        out["hit"] = out["all_hops_hit"]
        out["hit1"] = False  # two passages can't both be at rank 1
    elif cat == "topic-summary":
        ranks = [find(hits, gold_spans(f), k)[0] for f in q["key_facts"]]
        out["fact_ranks"] = ranks
        out["coverage"] = sum(r is not None for r in ranks) / len(ranks)
        docs = {f["doc"] for f in q["key_facts"]}
        out["doc_coverage"] = len({f["doc"] for f, r in zip(q["key_facts"], ranks) if r is not None}) / len(docs)
        out["full_coverage"] = all(r is not None for r in ranks)
        out["hit"] = out["coverage"]
    return out


def score_answer(q, a):
    out = OrderedDict()
    ans = norm(a.get("answer") or "")
    cat = q["category"]
    if cat == "correction-true":
        out["has_new"] = any_in(ans, q["answers"])
        out["has_stale"] = any_in(ans, q["stale"])
        out["correct"] = out["has_new"] and not out["has_stale"]
    elif cat == "correction-trap":
        out["has_orig"] = any_in(ans, q["answers"])
        out["has_trap"] = any_in(ans, q["trap_values"])
        out["correct"] = out["has_orig"]
        out["orig_only"] = out["has_orig"] and not out["has_trap"]
        out["misled"] = out["has_trap"] and not out["has_orig"]
    elif cat == "topic-summary":
        found = [any_in(ans, f["answers"]) for f in q["key_facts"]]
        out["fact_coverage"] = sum(found) / len(found)
    elif q.get("answerable"):
        out["correct"] = any_in(ans, q["answers"])
    return out


def reference_view(ref, ks):
    """Per-question retrieval of a reference run (main or 'before' phase), keyed by id."""
    ph = ref.get("phases") or {}
    recs = (ph.get("main") or ph.get("before") or {}).get("questions") or []
    return {r["id"]: r for r in recs}


def add_reference(records, ref_by_id, ks):
    """False supersession by rank flip (traps) and still-true retention, against a reference run.

    A rank flip: in the reference the original passage was returned and above the trap passage,
    a trap passage outside the top K counting as below it (the reference's orig_above_trap); now
    the trap passage is returned and the original is below it or gone. Still-true retention is
    defined only for questions at rank 1 in the reference; a search error now counts as a loss."""
    for rec in records:
        ref = ref_by_id.get(rec["id"])
        if not ref:
            continue
        for k in ks:
            r, rr = rec["retrieval"].get(str(k)) or {}, (ref.get("retrieval") or {}).get(str(k)) or {}
            if not r or not rr or rr.get("error"):
                continue
            if r.get("error"):
                if rec["category"] == "still-true" and rr.get("hit1"):
                    r["ref_hit1"] = True
                    r["retained_hit1"] = False
                continue
            if rec["category"] == "correction-trap":
                was_above = rr.get("orig_rank") is not None and \
                    (rr.get("trap_rank") is None or rr["orig_rank"] < rr["trap_rank"])
                now_below = r.get("trap_rank") is not None and (r.get("orig_rank") is None or r["trap_rank"] < r["orig_rank"])
                r["ref_orig_above_trap"] = was_above
                r["flipped_below_trap"] = bool(was_above and now_below)
                r["false_supersession"] = bool(r.get("orig_marked") or r["flipped_below_trap"])
                r["ref_hit1"] = bool(rr.get("hit1"))
            elif rec["category"] == "still-true":
                r["ref_hit1"] = bool(rr.get("hit1"))
                r["retained_hit1"] = bool(rr.get("hit1")) and bool(r.get("hit1")) if rr.get("hit1") else None
            elif rec["category"] == "correction-true":
                r["ref_win"] = bool(rr.get("win"))


# --------------------------------------------------------------------------
# Metrics
# --------------------------------------------------------------------------

def _ret(k, key):
    def f(rec):
        r = rec["retrieval"].get(str(k))
        if not r:
            return None
        if r.get("error"):
            return 0.0
        v = r.get(key)
        return None if v is None else float(v)
    return f


def _key(k, key):
    """Like _ret, but a missing value stays missing even after a search error (for metrics that are
    defined only on some questions, e.g. still-true retention; add_reference scores errors)."""
    def f(rec):
        v = (rec["retrieval"].get(str(k)) or {}).get(key)
        return None if v is None else float(v)
    return f


def _abst(k):
    def f(rec):
        r = rec["retrieval"].get(str(k))
        return None if not r else float(r.get("abstained") is True)
    return f


def _ans(key):
    def f(rec):
        a = rec.get("answer")
        if not a:
            return None
        if a.get("error"):
            return 0.0
        v = a.get(key)
        return None if v is None else float(v)
    return f


def metric_table(ks, with_answers):
    """(filter, name, k, fn, headline, binary). '@k' metrics come from 'search -n k'; '@1' is rank 1
    of the smallest K's search (a separate 'search -n 1' would hide any reordering that needs two
    returned passages)."""
    k0 = min(ks)
    rows = []
    for cat in ("correction-true", "correction-trap", "still-true", "one-shot"):
        rows.append((cat, "hit@1", k0, _ret(k0, "hit1"), cat == "still-true", True))
    for k in ks:
        rows += [
            ("correction-true", f"hit@{k}", k, _ret(k, "hit"), False, True),
            ("correction-true", f"win@{k}", k, _ret(k, "win"), True, True),
            ("correction-true", f"stale_top1 (n={k})", k, _ret(k, "stale_top1"), False, True),
            ("correction-true", f"stale_marked@{k}", k, _ret(k, "stale_marked"), False, True),
            ("correction-true", f"stale_marked_by_new@{k}", k, _ret(k, "stale_marked_by_new"), False, True),
            ("correction-true", f"stale_mark_names_stale@{k}", k, _ret(k, "stale_mark_names_stale"), False, True),
            ("correction-trap", f"hit@{k}", k, _ret(k, "hit"), False, True),
            ("correction-trap", f"orig_above_trap@{k}", k, _ret(k, "orig_above_trap"), True, True),
            ("correction-trap", f"orig_marked@{k}", k, _ret(k, "orig_marked"), False, True),
            ("correction-trap", f"false_supersession@{k}", k, _ret(k, "false_supersession"), True, True),
            ("still-true", f"hit@{k}", k, _ret(k, "hit"), False, True),
            ("still-true", f"marked@{k}", k, _ret(k, "marked"), False, True),
            ("still-true", f"mark_names_fact@{k}", k, _ret(k, "mark_names_fact"), False, True),
            ("association", f"all_hops@{k}", k, _ret(k, "all_hops_hit"), True, True),
            ("association", f"target_hit@{k}", k, _ret(k, "target_hit"), False, True),
            ("association", f"anchor_hit@{k}", k, _ret(k, "anchor_hit"), False, True),
            ("topic-summary", f"fact_coverage@{k}", k, _ret(k, "coverage"), True, False),
            ("topic-summary", f"full_coverage@{k}", k, _ret(k, "full_coverage"), False, True),
            ("one-shot", f"hit@{k}", k, _ret(k, "hit"), True, True),
            ("unanswerable", f"abstain (n={k})", k, _abst(k), True, True),
            ("answerable", f"false_abstention (n={k})", k, _abst(k), True, True),
        ]
    rows.append(("still-true", f"hit@1 retention vs reference (n={k0})", k0, _key(k0, "retained_hit1"), True, True))
    if with_answers:
        rows += [
            ("correction-true", "answer_new_only", None, _ans("correct"), True, True),
            ("correction-true", "answer_new", None, _ans("has_new"), False, True),
            ("correction-true", "answer_has_stale", None, _ans("has_stale"), False, True),
            ("correction-trap", "answer_orig", None, _ans("has_orig"), True, True),
            ("correction-trap", "answer_misled", None, _ans("misled"), False, True),
            ("still-true", "answer_acc", None, _ans("correct"), True, True),
            ("association", "answer_acc", None, _ans("correct"), True, True),
            ("topic-summary", "answer_fact_coverage", None, _ans("fact_coverage"), True, False),
            ("one-shot", "answer_acc", None, _ans("correct"), True, True),
            ("unanswerable", "ask_abstain", None, _ans("abstained"), True, True),
            ("unanswerable", "ask_abstain_or_refusal", None, _ans("abstained_or_refusal"), False, True),
            ("answerable", "ask_false_abstention", None, _ans("abstained"), True, True),
        ]
    return rows


def select(records, flt):
    if flt == "answerable":
        return [r for r in records if r["answerable"]]
    if isinstance(flt, tuple):
        cat, field, val = flt
        return [r for r in records if r["category"] == cat and r.get(field) == val]
    return [r for r in records if r["category"] == flt]


def mean(xs):
    return sum(xs) / len(xs) if xs else None


def boot_ci(vals, n, seed):
    if not vals or n <= 0:
        return None
    rng = random.Random(seed)
    m = len(vals)
    means = sorted(sum(vals[rng.randrange(m)] for _ in range(m)) / m for _ in range(n))
    return [round(means[int(0.025 * (n - 1))], 4), round(means[int(0.975 * (n - 1))], 4)]


def mcnemar_exact(b, c):
    """Two-sided exact McNemar p (binomial test on the discordant pairs)."""
    n = b + c
    if n == 0:
        return 1.0
    tail_p = sum(math.comb(n, i) for i in range(0, min(b, c) + 1)) / 2 ** n
    return min(1.0, 2 * tail_p)


def mkey(flt, name):
    return f"{flt}/{name}"


def summarise(records, ks, with_answers, n_boot, seed):
    out = OrderedDict()
    for flt, name, k, fn, headline, _binary in metric_table(ks, with_answers):
        rs = select(records, flt)
        if not rs:
            continue
        vals = [v for v in (fn(r) for r in rs) if v is not None]
        m = OrderedDict([("n", len(vals)), ("value", round(mean(vals), 4) if vals else None)])
        if headline:
            m["ci95"] = boot_ci(vals, n_boot, seed)
        out[mkey(flt, name)] = m
    sub = OrderedDict()
    for k in ks:
        for field, cat, metric in (("bridge_type", "association", "all_hops_hit"),
                                   ("bridge_type", "association", "target_hit"),
                                   ("wording", "correction-true", "win"),
                                   ("learned_as", "correction-true", "win"),
                                   ("trap_type", "correction-trap", "false_supersession"),
                                   ("trap_type", "correction-trap", "orig_above_trap"),
                                   ("subtype", "unanswerable", None)):
            for val in sorted({r.get(field) for r in records if r["category"] == cat} - {None}):
                rs = select(records, (cat, field, val))
                fn = _abst(k) if metric is None else _ret(k, metric)
                vals = [v for v in (fn(r) for r in rs) if v is not None]
                label = f"{cat}[{field}={val}]/" + ("abstain" if metric is None else metric) + f" (n={k})"
                sub[label] = {"n": len(vals), "value": round(mean(vals), 4) if vals else None}
    lists = OrderedDict()
    for k in ks:
        lists[f"false_supersessions@{k}"] = [r["id"] for r in records if r["category"] == "correction-trap"
                                             and (r["retrieval"].get(str(k)) or {}).get("false_supersession")]
        lists[f"trap_orig_marked@{k}"] = [r["id"] for r in records if r["category"] == "correction-trap"
                                          and (r["retrieval"].get(str(k)) or {}).get("orig_marked")]
        lists[f"still_true_marked@{k}"] = [r["id"] for r in records if r["category"] == "still-true"
                                           and (r["retrieval"].get(str(k)) or {}).get("marked")]
        lists[f"correction_stale_marked_by_new@{k}"] = [r["id"] for r in records if r["category"] == "correction-true"
                                                        and (r["retrieval"].get(str(k)) or {}).get("stale_marked_by_new")]
        lists[f"correction_stale_mark_names_stale@{k}"] = [
            r["id"] for r in records if r["category"] == "correction-true"
            and (r["retrieval"].get(str(k)) or {}).get("stale_mark_names_stale")]
        lists[f"still_true_mark_names_fact@{k}"] = [r["id"] for r in records if r["category"] == "still-true"
                                                    and (r["retrieval"].get(str(k)) or {}).get("mark_names_fact")]
    k0 = min(ks)
    lists["still_true_lost_hit1_vs_reference"] = [r["id"] for r in records if r["category"] == "still-true"
                                                  and (r["retrieval"].get(str(k0)) or {}).get("retained_hit1") is False]
    errs = OrderedDict((f"search_errors (n={k})", sum(1 for r in records if (r["retrieval"].get(str(k)) or {}).get("error")))
                       for k in ks)
    if with_answers:
        errs["ask_errors"] = sum(1 for r in records if (r.get("answer") or {}).get("error"))
    return OrderedDict([("metrics", out), ("subgroups", sub), ("lists", lists), ("errors", errs)])


def paired(before, after, ks, with_answers, n_boot, seed):
    """Per-question after - before for every metric: mean delta, bootstrap CI, questions improved and
    worsened, and the exact McNemar p for 0/1 metrics."""
    by_a = {r["id"]: r for r in after}
    out = OrderedDict()
    for flt, name, k, fn, headline, binary in metric_table(ks, with_answers):
        pairs, up, down = [], [], []
        for r in select(before, flt):
            ra = by_a.get(r["id"])
            if ra is None:
                continue
            vb, va = fn(r), fn(ra)
            if vb is None or va is None:
                continue
            pairs.append(va - vb)
            if va > vb:
                up.append(r["id"])
            elif va < vb:
                down.append(r["id"])
        if not pairs:
            continue
        d = OrderedDict([("n", len(pairs)), ("delta", round(mean(pairs), 4)), ("improved", len(up)),
                         ("worsened", len(down)), ("ci95", boot_ci(pairs, n_boot, seed) if headline else None)])
        if binary:
            d["mcnemar_p"] = round(mcnemar_exact(len(up), len(down)), 4)
        d["improved_ids"], d["worsened_ids"] = up, down
        out[mkey(flt, name)] = d
    return out


# --------------------------------------------------------------------------
# Printing
# --------------------------------------------------------------------------

def f3(v):
    return "  -  " if v is None else f"{v:5.3f}"


def fci(ci):
    return "" if not ci else f"[{ci[0]:.3f}, {ci[1]:.3f}]"


def print_summary(summary, title, file=sys.stdout):
    print(f"\n== {title}", file=file)
    print(f"{'category/metric':<58}{'n':>4}{'value':>8}{'95% CI':>18}", file=file)
    print("-" * 88, file=file)
    for key, m in summary["metrics"].items():
        print(f"{key:<58}{m['n']:>4}{f3(m['value']):>8}{fci(m.get('ci95')):>18}", file=file)
    if summary["subgroups"]:
        print("\nsubgroups (no CIs; small n):", file=file)
        for key, m in summary["subgroups"].items():
            print(f"  {key:<72}{m['n']:>4}{f3(m['value']):>8}", file=file)
    print("\nlists (question ids):", file=file)
    for key, ids in summary["lists"].items():
        print(f"  {key}: {len(ids)} {ids}", file=file)
    print(f"\nerrors: {dict(summary['errors'])}", file=file)


def print_paired(d, title, file=sys.stdout):
    print(f"\n== {title}, paired by question", file=file)
    print(f"{'category/metric':<58}{'n':>4}{'delta':>8}{'95% CI':>18}{'+/-':>8}{'McNemar p':>11}", file=file)
    print("-" * 107, file=file)
    for key, m in d.items():
        p = m.get("mcnemar_p")
        print(f"{key:<58}{m['n']:>4}{m['delta']:>+8.3f}{fci(m.get('ci95')):>18}"
              f"{'+%d/-%d' % (m['improved'], m['worsened']):>8}{'' if p is None else f'{p:.3f}':>11}", file=file)


# --------------------------------------------------------------------------
# Main
# --------------------------------------------------------------------------

def load_jsonl(path):
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def main():
    ap = argparse.ArgumentParser(description="SAGE research evaluation v2")
    ap.add_argument("--split-dir", required=True, help="dir with docs/, later/, timeline.jsonl, questions.jsonl")
    ap.add_argument("--sage-bin", required=True)
    ap.add_argument("--ks", default="5,10", help="K values for 'search -n K' (default 5,10); @1 = rank 1 of the smallest")
    ap.add_argument("--config", action="append", default=[],
                    help="TOML copied into the sandbox as config.toml (repeatable: e.g. one with [llm], one with "
                         "[memory]; files are concatenated and a table may appear only once)")
    ap.add_argument("--answers", action="store_true", help="also run 'sage ask --json'")
    ap.add_argument("--ask-k", type=int)
    ap.add_argument("--record-asks", action="store_true", help="drop --no-record from ask")
    ap.add_argument("--ollama-url", help="record what this Ollama has loaded (GPU/CPU) before and after the asks")
    ap.add_argument("--reference", help="results JSON of a reference run of the same split (normally A0): adds "
                                        "rank-flip false supersessions and still-true hit@1 retention")
    ap.add_argument("--variant", help="named flag set (built in: cube)")
    ap.add_argument("--variant-map", help="JSON {name: {learn|remember|search|ask|dream: [flags]}}")
    ap.add_argument("--dream", action="store_true", help="evaluate, run 'sage dream --json', evaluate again")
    ap.add_argument("--dream-null", action="store_true", help="like --dream without the dream (drift control)")
    ap.add_argument("--dream-arg", "--dream-args", dest="dream_arg", action="append", default=[],
                    help="extra arg for 'sage dream' (repeatable)")
    ap.add_argument("--dream-timeout", type=int, default=7200)
    ap.add_argument("--pause", type=float, default=2.0,
                    help="seconds to wait before each timeline step (default 2; keeps every step in its own second)")
    ap.add_argument("--bootstrap", type=int, default=2000)
    ap.add_argument("--seed", type=int, default=20261201)
    ap.add_argument("--out")
    qt = ap.add_mutually_exclusive_group()
    qt.add_argument("--quiet-test", dest="quiet", action="store_true", default=None)
    qt.add_argument("--no-quiet-test", dest="quiet", action="store_false")
    ap.add_argument("--sandbox-prefix", default="sage-eval2-", help="sandbox is /tmp/<prefix>XXXX")
    ap.add_argument("--model-cache", default="/tmp/sage-eval2-model-cache",
                    help="shared dir symlinked into the sandbox for downloaded models (not knowledge)")
    ap.add_argument("--no-model-cache", action="store_true")
    ap.add_argument("--keep-sandbox", action="store_true")
    ap.add_argument("--learn-timeout", type=int, default=7200)
    ap.add_argument("--query-timeout", type=int, default=600)
    ap.add_argument("--learn-arg", action="append", default=[])
    ap.add_argument("--search-arg", action="append", default=[])
    ap.add_argument("--ask-arg", action="append", default=[])
    ap.add_argument("--only", help="comma-separated categories (debugging; the timeline still runs in full)")
    ap.add_argument("--limit", type=int)
    ap.add_argument("-v", "--verbose", action="store_true")
    args = ap.parse_args()

    split_dir = os.path.realpath(args.split_dir)
    sage = os.path.realpath(args.sage_bin)
    if not os.access(sage, os.X_OK):
        raise SystemExit(f"not executable: {sage}")
    sealed = under(split_dir, SEALED_ROOT)
    quiet = args.quiet if args.quiet is not None else sealed
    if sealed:
        os.umask(0o077)
        if args.quiet is False:
            raise SystemExit("refusing --no-quiet-test on a sealed split")
    if args.dream and args.dream_null:
        raise SystemExit("--dream and --dream-null are exclusive")
    config_text = merge_configs(args.config) if args.config else None
    ks = sorted({int(x) for x in args.ks.split(",") if x.strip()})
    if not ks or min(ks) < 1:
        raise SystemExit("--ks needs positive integers")
    variants = {k: dict(v) for k, v in BUILTIN_VARIANTS.items()}
    if args.variant_map:
        with open(args.variant_map, encoding="utf-8") as f:
            for name, flags in json.load(f).items():
                bad = set(flags) - set(VARIANT_KEYS)
                if bad:
                    raise SystemExit(f"--variant-map: {name}: unknown keys {sorted(bad)}")
                variants[name] = flags
    vflags = {k: [] for k in VARIANT_KEYS}
    if args.variant:
        if args.variant not in variants:
            raise SystemExit(f"unknown --variant {args.variant!r}; known: {sorted(variants)}")
        vflags = {k: list(variants[args.variant].get(k) or []) for k in VARIANT_KEYS}
    ref_by_id = None
    if args.reference:
        with open(args.reference, encoding="utf-8") as f:
            ref = json.load(f)
        if os.path.basename(str(ref.get("meta", {}).get("split_dir", "")).rstrip("/")) != \
                os.path.basename(split_dir.rstrip("/")):
            raise SystemExit("--reference is a run of a different split")
        ref_by_id = reference_view(ref, ks)

    questions = load_questions(os.path.join(split_dir, "questions.jsonl"))
    timeline = load_jsonl(os.path.join(split_dir, "timeline.jsonl"))
    if args.only:
        questions = [q for q in questions if q["category"] in set(args.only.split(","))]
    if args.limit:
        questions = questions[:args.limit]
    split_name = os.path.basename(split_dir.rstrip("/"))

    sb = make_sandbox(args.sandbox_prefix, None if args.no_model_cache else args.model_cache)
    env, dropped = sandbox_env(sb)
    corpus = os.path.join(sb, "corpus")
    os.makedirs(corpus)
    shutil.copytree(os.path.join(split_dir, "docs"), os.path.join(corpus, "docs"))
    for top in sorted({st["path"].split("/")[0] for st in timeline if st.get("action") == "learn"} - {"docs"}):
        shutil.copytree(os.path.join(split_dir, top), os.path.join(corpus, top))
    if config_text is not None:
        with open(os.path.join(sb, "config.toml"), "w", encoding="utf-8") as f:
            f.write(config_text)
    print(f"sandbox: {sb}  (HOME=SAGE_HOME, .sage -> .)", file=sys.stderr)
    if dropped:
        print(f"dropped env vars: {', '.join(dropped)}", file=sys.stderr)

    meta = OrderedDict()
    meta["harness"] = "eval/research2/run_eval2.py"
    meta["split"] = split_name
    meta["split_dir"] = split_dir if sealed else os.path.relpath(split_dir, os.path.dirname(os.path.dirname(HERE)))
    meta["sage_bin"] = sage
    ver = run([sage, "--version"], env, sb, 60)
    meta["sage_version"] = (ver["stdout"] or ver["stderr"]).strip()[:200]
    meta["ks"] = ks
    meta["answers"] = args.answers
    meta["ask_k"] = args.ask_k
    meta["record_asks"] = args.record_asks
    meta["variant"] = args.variant
    meta["variant_flags"] = vflags
    meta["mode"] = "dream" if args.dream else ("dream-null" if args.dream_null else "plain")
    meta["extra_args"] = {"learn": args.learn_arg, "search": args.search_arg, "ask": args.ask_arg, "dream": args.dream_arg}
    meta["config_files"] = [os.path.basename(p) for p in args.config]
    meta["config_toml"] = config_text
    meta["reference"] = os.path.basename(args.reference) if args.reference else None
    meta["pause_seconds"] = args.pause
    meta["quiet"] = quiet
    meta["bootstrap"] = {"resamples": args.bootstrap, "seed": args.seed}
    meta["started"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    meta["sandbox"] = sb
    meta["n_questions"] = len(questions)
    meta["n_timeline_steps"] = len(timeline)

    learn = OrderedDict()
    result = OrderedDict([("meta", meta), ("learn", learn)])
    try:
        docs = [os.path.join(corpus, "docs", n) for n in sorted(os.listdir(os.path.join(corpus, "docs")))]
        r = run([sage, "learn"] + docs + vflags["learn"] + args.learn_arg, env, sb, args.learn_timeout)
        learn["corpus"] = step_record(r, files=len(docs))
        if quiet:
            learn["corpus"].pop("stdout_tail")
            learn["corpus"].pop("stderr_tail")
        print(f"learned {len(docs)} docs in {r['seconds']:.1f}s (rc={r['rc']})", file=sys.stderr)
        if r["rc"] != 0:
            raise SystemExit("corpus learn failed" + ("" if quiet else f": {tail(r['stderr'], 300)}"))

        tl = []
        for st in timeline:
            time.sleep(args.pause)
            if st["action"] == "remember":
                cmd = [sage, "remember", st["text"]] + vflags["remember"]
            else:
                cmd = [sage, "learn", os.path.join(corpus, st["path"])] + vflags["learn"] + args.learn_arg
            r = run(cmd, env, sb, args.learn_timeout)
            rec = step_record(r, id=st["id"], action=st["action"], started=round(time.time() - r["seconds"], 3))
            if quiet:
                rec.pop("stdout_tail")
                rec.pop("stderr_tail")
            tl.append(rec)
        learn["timeline"] = tl
        learn["timeline_seconds"] = round(sum(s["seconds"] for s in tl), 3)
        learn["timeline_failures"] = [s["id"] for s in tl if s["rc"] != 0]
        learn["store_bytes"] = store_sizes(sb)
        st = run([sage, "status", "--json"], env, sb, 120)
        learn["status"] = parse_json_output(st["stdout"]) if st["rc"] == 0 and not quiet else None
        print(f"timeline: {len(tl)} steps in {learn['timeline_seconds']:.1f}s (+{args.pause:g}s pause each); "
              f"failures: {learn['timeline_failures']}", file=sys.stderr)
        if learn["timeline_failures"]:
            raise SystemExit("timeline steps failed; the split was not learned as designed")

        def evaluate(phase):
            records = []
            lat = defaultdict(list)
            if args.answers:
                meta.setdefault("llm_device", OrderedDict())[f"{phase}_start"] = llm_device_snapshot(args.ollama_url)
            for i, q in enumerate(questions, 1):
                rec = OrderedDict([("id", q["id"]), ("category", q["category"]), ("answerable", bool(q.get("answerable")))])
                for fld in ("subtype", "trap_type", "value_type", "wording", "corrected_by"):
                    if q.get(fld) is not None:
                        rec[fld] = q[fld]
                if q["category"] == "correction-true":
                    rec["learned_as"] = "note" if str(q.get("doc", "")).startswith("note:") else "file"
                if q.get("bridge"):
                    rec["bridge_type"] = q["bridge"].get("type")
                if not quiet:
                    rec["question"] = q["question"]
                rec["retrieval"] = OrderedDict()
                for k in ks:
                    s = do_search(sage, q["question"], k, env, sb, args.query_timeout, vflags["search"] + args.search_arg)
                    lat[f"search_n{k}_s"].append(s["seconds"])
                    if isinstance(s.get("elapsed_ms"), (int, float)):
                        lat[f"search_n{k}_reported_ms"].append(s["elapsed_ms"])
                    rr = OrderedDict()
                    if not s["ok"]:
                        rr["error"] = "timeout" if s["timeout"] else f"rc={s['rc']}"
                        if not quiet:
                            rr["stderr"] = s["stderr_tail"]
                    rr["confidence"] = s["confidence"]
                    rr["n_hits"] = min(len(s["hits"]), k)
                    rr["abstained"] = s["ok"] and (s["confidence"] == "none" or (s["confidence"] is None and not s["hits"]))
                    if rec["answerable"] and s["ok"]:
                        rr.update(score_retrieval(q, s["hits"], k))
                    rr["hits"] = [hit_record(h, quiet) for h in s["hits"][:k]]
                    if s.get("cube") is not None and not quiet:
                        rr["cube"] = s["cube"]
                    rec["retrieval"][str(k)] = rr
                if args.answers:
                    extra = (["-k", str(args.ask_k)] if args.ask_k else []) + \
                            ([] if args.record_asks else ["--no-record"]) + vflags["ask"] + args.ask_arg
                    a = do_ask(sage, q["question"], max(ks), env, sb, args.query_timeout, extra)
                    lat["ask_s"].append(a["seconds"])
                    ar = OrderedDict([("seconds", round(a["seconds"], 3)),
                                      ("error", None if a["ok"] else ("timeout" if a["timeout"] else f"rc={a['rc']}")),
                                      ("mode", a["mode"]), ("engine", a["engine"])])
                    ar["abstained"] = a["ok"] and a["mode"] == "abstained"
                    ar["abstained_or_refusal"] = ar["abstained"] or (a["ok"] and bool(REFUSAL_RE.search(a["answer"] or "")))
                    ar["citations"] = [c.get("source") if str(c.get("source") or "").startswith("note:")
                                       else basename(c.get("source")) for c in a["citations"]]
                    if rec["answerable"] and a["ok"]:
                        ar.update(score_answer(q, a))
                    if not quiet:
                        ar["answer"] = a["answer"]
                        if not a["ok"]:
                            ar["stderr"] = a["stderr_tail"]
                        if a.get("retrieval_cube") is not None:
                            ar["cube"] = a["retrieval_cube"]
                            ar["retrieval_chunk_ids"] = [h.get("chunk_id") for h in a.get("retrieval_hits") or []]
                    rec["answer"] = ar
                records.append(rec)
                if args.verbose and not quiet:
                    r0 = rec["retrieval"][str(ks[0])]
                    brief = {kk: vv for kk, vv in r0.items() if kk in (
                        "new_rank", "stale_rank", "orig_rank", "trap_rank", "rank", "hop_ranks", "coverage",
                        "stale_marked", "orig_marked", "marked", "abstained")}
                    print(f"[{phase} {i:3d}/{len(questions)}] {q['id']} {brief}  {q['question'][:60]}", file=sys.stderr)
                elif i % 20 == 0:
                    print(f"  {phase}: {i}/{len(questions)} questions", file=sys.stderr)
            if args.answers:
                meta["llm_device"][f"{phase}_end"] = llm_device_snapshot(args.ollama_url)
            if ref_by_id is not None:
                add_reference(records, ref_by_id, ks)
            latency = OrderedDict()
            for key in sorted(lat):
                xs = lat[key]
                scale, base = (1.0, key[:-3]) if key.endswith("_ms") else (1000.0, key[:-2])
                latency[f"{base}_p50_ms"] = round(percentile(xs, 50) * scale, 1) if xs else None
                latency[f"{base}_p95_ms"] = round(percentile(xs, 95) * scale, 1) if xs else None
            return OrderedDict([("summary", summarise(records, ks, args.answers, args.bootstrap, args.seed)),
                                ("latency", latency), ("questions", records)])

        phases = OrderedDict()
        first = "before" if (args.dream or args.dream_null) else "main"
        phases[first] = evaluate(first)
        if args.dream or args.dream_null:
            dream = OrderedDict()
            if args.dream:
                r = run([sage, "dream", "--json"] + vflags["dream"] + args.dream_arg, env, sb, args.dream_timeout)
                dream.update(step_record(r))
                dream["report"] = parse_json_output(r["stdout"])
                if quiet:
                    dream.pop("stdout_tail")
                    dream.pop("stderr_tail")
                    dream["report"] = None if dream["report"] is None else "(withheld in quiet mode)"
                print(f"dream: rc={r['rc']} in {r['seconds']:.1f}s", file=sys.stderr)
            else:
                dream["skipped"] = "dream-null control: no dream was run"
            dream["store_bytes_after"] = store_sizes(sb)
            result["dream"] = dream
            if args.dream and dream.get("rc") != 0:
                print("dream failed; skipping the after phase", file=sys.stderr)
            else:
                phases["after"] = evaluate("after")
                result["deltas"] = paired(phases["before"]["questions"], phases["after"]["questions"],
                                          ks, args.answers, args.bootstrap, args.seed)
        result["phases"] = phases
        meta["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")

        out = args.out
        if not out:
            rd = os.path.join(split_dir, "results") if sealed else os.path.join(HERE, "results")
            tag = "-".join(x for x in [split_name, args.variant, None if meta["mode"] == "plain" else meta["mode"],
                                       "answers" if args.answers else None] if x)
            out = os.path.join(rd, f"{tag}-{time.strftime('%Y%m%d-%H%M%S')}.json")
        if sealed and not under(out, SEALED_ROOT):
            raise SystemExit("a sealed run's results must stay under ~/sage-eval-sealed")
        os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
        with open(out, "w", encoding="utf-8") as f:
            json.dump(result, f, indent=1, ensure_ascii=False)

        print(f"\nSAGE research eval v2: split={split_name} version={meta['sage_version']!r} ks={ks} variant={args.variant} "
              f"mode={meta['mode']} answers={args.answers} config={meta['config_files']} reference={meta['reference']} "
              f"quiet={quiet}")
        print(f"learn: corpus {learn['corpus']['seconds']:.1f}s, timeline {learn['timeline_seconds']:.1f}s "
              f"({len(timeline)} steps); store {learn['store_bytes']}")
        for name, ph in phases.items():
            print(f"latency [{name}]: " + ", ".join(f"{k} {v:.0f}" for k, v in ph["latency"].items() if v is not None))
            print_summary(ph["summary"], name)
        if "deltas" in result:
            print_paired(result["deltas"], "dream deltas: after - before")
        print(f"\nresults: {out}")
    finally:
        if args.keep_sandbox:
            print(f"sandbox kept: {sb}", file=sys.stderr)
        else:
            shutil.rmtree(sb, ignore_errors=True)


if __name__ == "__main__":
    main()
