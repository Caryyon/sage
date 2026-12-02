#!/usr/bin/env python3
"""SAGE research evaluation: does the Memory Cube (and dreaming) earn a place?
Python 3 stdlib only.

Learns a research split into a throw-away sandbox home, runs the split's timeline
(remember / remember --important / learn --important / corrections) in order, then
asks every question through the CLI ('sage search --json -n K' for each K, and
optionally 'sage ask --json') and scores association (per hop and all hops),
topic-summary coverage, correction wins, salience, one-shot recall, direct-lookup
controls, abstention, false abstention and latency, with bootstrap 95% CIs.

Research modes:
  --variant NAME   pass extra flags (from a configurable map) to search/ask (and
                   optionally learn/remember/dream), e.g. --variant cube -> --cube
  --dream          evaluate, run 'sage dream --json' (no new input), evaluate again,
                   and report before/after deltas per category with paired CIs
  --dream-null     the same, but skip the dream: measures run-to-run drift

See eval/research/README.md. Rules as in eval/README.md: tune on dev only; the test
split is sealed (~/sage-eval-sealed/research-test) and runs in quiet mode.

Safety: every sage invocation runs with HOME and SAGE_HOME set to a fresh
/tmp/sage-r1-research-XXXX directory with a `.sage -> .` symlink, so no path variant
can reach the user's real ~/.sage.
"""

import argparse
import json
import os
import random
import re
import shutil
import statistics
import sys
import tempfile
import time
from collections import OrderedDict, defaultdict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
from run_eval import (REFUSAL_RE, norm, contains, under, sandbox_env, run, parse_json_output,  # noqa: E402
                      tail, percentile, basename, do_ask, load_questions)

CATEGORIES = ["association", "topic-summary", "correction", "salience", "one-shot", "direct", "unanswerable"]
SEALED_ROOT = os.path.expanduser("~/sage-eval-sealed")
SANDBOX_PREFIX = "sage-r1-research-"

# --variant NAME -> extra CLI flags per command. Extend or override with --variant-map FILE.json,
# e.g. {"cube": {"search": ["--cube"], "ask": ["--cube"]}, "cube-learn": {"learn": ["--cube"], ...}}.
BUILTIN_VARIANTS = {
    "cube": {"search": ["--cube"], "ask": ["--cube"]},
}
VARIANT_KEYS = ("learn", "remember", "search", "ask", "dream")


# --------------------------------------------------------------------------
# Sandbox
# --------------------------------------------------------------------------

def make_sandbox(model_cache):
    sb = tempfile.mkdtemp(prefix=SANDBOX_PREFIX, dir="/tmp")
    real = os.path.realpath(sb)
    if not os.path.basename(real).startswith(SANDBOX_PREFIX) or not real.startswith("/tmp/"):
        raise SystemExit(f"refusing to use sandbox {real}")
    if under(real, os.path.expanduser("~/.sage")):
        raise SystemExit("sandbox resolved inside ~/.sage; refusing")
    os.symlink(real, os.path.join(real, ".sage"))
    if model_cache:
        mc = os.path.realpath(model_cache)
        if under(mc, os.path.expanduser("~/.sage")):
            raise SystemExit("--model-cache must not be inside ~/.sage")
        for sub, link in (("models", "models"), ("dotcache", ".cache"), ("fastembed_cwd", ".fastembed_cache")):
            os.makedirs(os.path.join(mc, sub), exist_ok=True)
            os.symlink(os.path.join(mc, sub), os.path.join(real, link))
    return real


def store_sizes(sb):
    out = {}
    for name in sorted(os.listdir(sb)):
        p = os.path.join(sb, name)
        if os.path.isfile(p) and not os.path.islink(p) and name != "config.toml":
            out[name] = os.path.getsize(p)
    return out


# --------------------------------------------------------------------------
# CLI calls
# --------------------------------------------------------------------------

def step_record(r, **kw):
    rec = OrderedDict(kw)
    rec.update({"rc": r["rc"], "seconds": round(r["seconds"], 3), "timeout": r["timeout"],
                "stderr_tail": tail(r["stderr"], 400), "stdout_tail": tail(r["stdout"], 400)})
    return rec


def do_search(sage, query, k, env, cwd, timeout, extra):
    cmd = [sage, "search", query, "--json", "-n", str(k)] + extra
    r = run(cmd, env, cwd, timeout)
    data = parse_json_output(r["stdout"])
    res = {"rc": r["rc"], "seconds": r["seconds"], "timeout": r["timeout"], "ok": False, "hits": [],
           "confidence": None, "elapsed_ms": None, "cube": None, "stderr_tail": tail(r["stderr"], 300)}
    if r["rc"] != 0 or not isinstance(data, dict):
        return res
    res["ok"] = True
    res["confidence"] = data.get("confidence")
    res["elapsed_ms"] = data.get("elapsed_ms")
    # A research build's `--cube` output adds a `cube` object and per-hit fields (design §10.4).
    res["cube"] = data.get("cube")
    hits = []
    for h in data.get("hits") or []:
        hits.append({"cli_rank": h.get("rank"), "source": h.get("source"), "title": h.get("title"),
                     "heading_path": h.get("heading_path"), "text": h.get("text") or "",
                     "score": h.get("score"), "relevance": h.get("relevance"),
                     "chunk_id": h.get("chunk_id"), "rerank_score": h.get("rerank_score"),
                     "via": h.get("via"), "superseded_by": h.get("superseded_by")})
    # Score by 1-based position; order by the CLI's rank only if every hit has an int one.
    if hits and all(type(h["cli_rank"]) is int for h in hits):
        hits.sort(key=lambda h: h["cli_rank"])
    for pos, h in enumerate(hits, 1):
        h["rank"] = pos
        h["norm"] = norm(h["text"])
    res["hits"] = hits
    return res


def hit_record(h, quiet):
    """One returned hit as stored in the results: rank, source, score, relevance, and the
    reranker's logit, chunk id and cube annotations when the CLI reports them. Quiet mode keeps
    no text: no passage, and no `via.concept` (a name from the documents)."""
    rec = OrderedDict([("rank", h["rank"]), ("source", basename(h["source"])), ("score", h.get("score")),
                       ("relevance", h.get("relevance")), ("rerank_score", h.get("rerank_score"))])
    if h.get("chunk_id") is not None:
        rec["chunk_id"] = h["chunk_id"]
    via = h.get("via")
    if isinstance(via, dict):
        rec["via"] = {k: v for k, v in via.items() if not (quiet and k == "concept")}
    if h.get("superseded_by") is not None:
        rec["superseded_by"] = h["superseded_by"]
    if not quiet:
        rec["text"] = h["text"][:240]
    return rec


# --------------------------------------------------------------------------
# Scoring
# --------------------------------------------------------------------------

def first_rank(hits, spans, k):
    if isinstance(spans, str):  # a bare string would otherwise be read as one-letter spans
        spans = [spans]
    ss = [norm(s) for s in spans if s]
    for h in hits[:k]:
        if any(contains(h.get("norm", ""), s) for s in ss):
            return h["rank"]
    return None


def gold_spans(item):
    """A hop's or key fact's span plus its 'alternatives' (the same information stated
    word for word elsewhere, e.g. a loans-table row repeating a sentence); a hit holding
    any of them counts as finding it."""
    return [item["evidence"]] + [a["evidence"] for a in item.get("alternatives") or []]


def any_in(text_norm, values):
    return any(contains(text_norm, norm(v)) for v in values if norm(v))


def score_retrieval(q, hits, k):
    """Category-specific retrieval outcome for one question at one k."""
    cat = q["category"]
    out = OrderedDict()
    if cat == "association":
        ranks = OrderedDict()
        for i, h in enumerate(q["hops"]):
            role = h.get("role") or f"hop{i}"
            ranks[role if role not in ranks else f"{role}{i}"] = first_rank(hits, gold_spans(h), k)
        out["hop_ranks"] = ranks
        out["anchor_hit"] = ranks.get("anchor") is not None
        out["target_hit"] = ranks.get("target") is not None
        out["all_hops_hit"] = all(r is not None for r in ranks.values())
    elif cat == "topic-summary":
        ranks = [first_rank(hits, gold_spans(f), k) for f in q["key_facts"]]
        out["fact_ranks"] = ranks
        out["coverage"] = sum(1 for r in ranks if r is not None) / len(ranks)
        docs = {f["doc"] for f in q["key_facts"]}
        found = {f["doc"] for f, r in zip(q["key_facts"], ranks) if r is not None}
        out["doc_coverage"] = len(found) / len(docs)
        out["full_coverage"] = all(r is not None for r in ranks)
    elif cat == "correction":
        nr = first_rank(hits, q["evidence"], k)
        sr = first_rank(hits, q["stale_evidence"], k)
        out["new_rank"], out["stale_rank"] = nr, sr
        out["new_hit"] = nr is not None
        out["stale_hit"] = sr is not None
        out["win"] = nr is not None and (sr is None or nr < sr)
        out["stale_top1"] = sr == 1
    elif cat == "salience":
        ir = first_rank(hits, q["evidence"], k)
        orr = first_rank(hits, q["other_evidence"], k)
        out["important_rank"], out["other_rank"] = ir, orr
        out["important_hit"] = ir is not None
        out["both_hit"] = ir is not None and orr is not None
        out["important_first"] = ir is not None and (orr is None or ir < orr)
    elif cat in ("one-shot", "direct"):
        r = first_rank(hits, q["evidence"], k)
        out["rank"] = r
        out["hit1"] = r == 1
        out["hit"] = r is not None
        out["rr"] = (1.0 / r) if r else 0.0
    return out


def score_answer(q, a):
    out = OrderedDict()
    ans = norm(a.get("answer") or "")
    cat = q["category"]
    if cat == "topic-summary":
        found = [any_in(ans, f["answers"]) for f in q["key_facts"]]
        out["fact_coverage"] = sum(found) / len(found)
    elif cat == "correction":
        new = any_in(ans, q["answers"])
        stale = any_in(ans, q.get("stale") or [])
        out["has_new"], out["has_stale"] = new, stale
        out["new_only"] = new and not stale
    elif cat == "salience":
        imp = any_in(ans, q["answers"])
        oth = any_in(ans, q.get("other_answers") or [])
        out["has_important"], out["has_other"] = imp, oth
        out["important_only"] = imp and not oth
    elif q.get("answerable"):
        out["correct"] = any_in(ans, q["answers"])
    return out


# --------------------------------------------------------------------------
# Metrics: per-question values, aggregation, bootstrap
# --------------------------------------------------------------------------

def _ret(k, key, cast=float):
    def f(rec):
        r = rec["retrieval"].get(str(k))
        if not r or r.get("error"):
            return 0.0 if r and r.get("error") else None
        v = r.get(key)
        return None if v is None else cast(v)
    return f


def _abst(k, want):
    def f(rec):
        r = rec["retrieval"].get(str(k))
        if not r:
            return None
        return float(r.get("abstained") is want)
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


AT_K = {"all_hops_hit", "target_hit", "anchor_hit", "fact_coverage", "doc_coverage", "full_coverage",
        "win", "new_hit", "stale_hit", "important_first", "both_hit", "hit", "mrr"}


def mkey(flt, base, k):
    if k is None:
        return f"{flt}/{base}"
    return f"{flt}/{base}@{k}" if base in AT_K else f"{flt}/{base} (n={k})"


def metric_table(ks, with_answers):
    """Rows (category filter, base name, k, value function, is_headline). The filter is a
    category, 'answerable', or (category, field, value) for subgroups. Metrics '@k' are
    scored on the top k hits of 'search -n k'; '(n=k)' ones on the same search's other
    output (confidence, rank 1)."""
    rows = []
    for k in ks:
        rows += [
            ("association", "all_hops_hit", k, _ret(k, "all_hops_hit"), True),
            ("association", "target_hit", k, _ret(k, "target_hit"), True),
            ("association", "anchor_hit", k, _ret(k, "anchor_hit"), False),
            ("topic-summary", "fact_coverage", k, _ret(k, "coverage"), True),
            ("topic-summary", "doc_coverage", k, _ret(k, "doc_coverage"), False),
            ("topic-summary", "full_coverage", k, _ret(k, "full_coverage"), False),
            ("correction", "win", k, _ret(k, "win"), True),
            ("correction", "new_hit", k, _ret(k, "new_hit"), False),
            ("correction", "stale_hit", k, _ret(k, "stale_hit"), False),
            ("correction", "stale_top1", k, _ret(k, "stale_top1"), False),
            ("salience", "important_first", k, _ret(k, "important_first"), True),
            ("salience", "both_hit", k, _ret(k, "both_hit"), False),
            ("one-shot", "hit", k, _ret(k, "hit"), True),
            ("one-shot", "hit@1", k, _ret(k, "hit1"), False),
            ("one-shot", "mrr", k, _ret(k, "rr"), False),
            ("direct", "hit", k, _ret(k, "hit"), True),
            ("direct", "hit@1", k, _ret(k, "hit1"), False),
            ("direct", "mrr", k, _ret(k, "rr"), False),
            ("unanswerable", "abstain_acc", k, _abst(k, True), True),
            ("answerable", "false_abstention", k, _abst(k, True), True),
        ]
    if with_answers:
        rows += [
            ("association", "answer_acc", None, _ans("correct"), True),
            ("topic-summary", "answer_fact_coverage", None, _ans("fact_coverage"), True),
            ("correction", "answer_new", None, _ans("has_new"), False),
            ("correction", "answer_new_only", None, _ans("new_only"), True),
            ("salience", "answer_important_only", None, _ans("important_only"), False),
            ("one-shot", "answer_acc", None, _ans("correct"), True),
            ("direct", "answer_acc", None, _ans("correct"), True),
            ("unanswerable", "ask_abstain_acc", None, _ans("abstained"), True),
            ("unanswerable", "ask_abstain_or_refusal", None, _ans("abstained_or_refusal"), False),
            ("answerable", "ask_false_abstention", None, _ans("abstained"), True),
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


def summarise(records, ks, with_answers, n_boot, seed):
    out = OrderedDict()
    for flt, base, k, fn, headline in metric_table(ks, with_answers):
        rs = select(records, flt)
        vals = [v for v in (fn(r) for r in rs) if v is not None]
        if not rs:
            continue
        key = mkey(flt, base, k)
        out[key] = OrderedDict([("n", len(vals)), ("value", None if not vals else round(mean(vals), 4))])
        if headline:
            out[key]["ci95"] = boot_ci(vals, n_boot, seed)
    # subgroups (no CIs: too small)
    sub = OrderedDict()
    for k in ks:
        for field in ("bridge_type", "direction"):
            for val in sorted({r.get(field) for r in records if r["category"] == "association"} - {None}):
                rs = select(records, ("association", field, val))
                for m in ("all_hops_hit", "target_hit"):
                    vals = [v for v in (_ret(k, m)(r) for r in rs) if v is not None]
                    sub[mkey(f"association[{field}={val}]", m, k)] = {"n": len(vals), "value": round(mean(vals), 4) if vals else None}
        for val in ("important-first", "plain-first"):
            rs = select(records, ("salience", "order", val))
            vals = [v for v in (_ret(k, "important_first")(r) for r in rs) if v is not None]
            sub[mkey(f"salience[order={val}]", "important_first", k)] = {"n": len(vals), "value": round(mean(vals), 4) if vals else None}
        for val in ("near-miss", "out-of-domain"):
            rs = select(records, ("unanswerable", "subtype", val))
            vals = [v for v in (_abst(k, True)(r) for r in rs) if v is not None]
            sub[mkey(f"unanswerable[subtype={val}]", "abstain_acc", k)] = {"n": len(vals), "value": round(mean(vals), 4) if vals else None}
        for cat in CATEGORIES:
            if cat == "unanswerable":
                continue
            rs = select(records, cat)
            vals = [v for v in (_abst(k, True)(r) for r in rs) if v is not None]
            if vals:
                sub[mkey(cat, "false_abstention", k)] = {"n": len(vals), "value": round(mean(vals), 4)}
    errs = OrderedDict()
    for k in ks:
        errs[f"search_errors (n={k})"] = sum(1 for r in records if r["retrieval"].get(str(k), {}).get("error"))
    if with_answers:
        errs["ask_errors"] = sum(1 for r in records if (r.get("answer") or {}).get("error"))
    return OrderedDict([("metrics", out), ("subgroups", sub), ("errors", errs)])


def deltas(before, after, ks, with_answers, n_boot, seed):
    """Paired per-question deltas (after - before) for every metric, with bootstrap CIs."""
    by_id_a = {r["id"]: r for r in after}
    out = OrderedDict()
    for flt, base, k, fn, headline in metric_table(ks, with_answers):
        pairs = []
        for r in select(before, flt):
            ra = by_id_a.get(r["id"])
            if ra is None:
                continue
            vb, va = fn(r), fn(ra)
            if vb is not None and va is not None:
                pairs.append(va - vb)
        if not pairs:
            continue
        d = OrderedDict([("n", len(pairs)), ("delta", round(mean(pairs), 4)),
                         ("improved", sum(1 for p in pairs if p > 0)), ("worsened", sum(1 for p in pairs if p < 0))])
        d["ci95"] = boot_ci(pairs, n_boot, seed) if headline else None
        out[mkey(flt, base, k)] = d
    return out


# --------------------------------------------------------------------------
# Printing
# --------------------------------------------------------------------------

def f3(v):
    return "  -  " if v is None else f"{v:5.3f}"


def fci(ci):
    return "" if not ci else f"[{ci[0]:.3f}, {ci[1]:.3f}]"


def group_rows(keys):
    """'cat/base@5', 'cat/base@10' -> one row 'cat/base@k' with a column per k."""
    rows = OrderedDict()
    for key in keys:
        m = re.match(r"^(.*?)(@(\d+)| \(n=(\d+)\))$", key)
        if m:
            k = int(m.group(3) or m.group(4))
            name = m.group(1) + ("@k" if m.group(3) else "")
        else:
            k, name = None, key
        rows.setdefault(name, OrderedDict())[k] = key
    return rows


def print_summary(summary, title, ks, file=sys.stdout):
    print(f"\n== {title}", file=file)
    cols = "".join(f"{'k=' + str(k):>9}{'95% CI':>18}" for k in ks)
    print(f"{'category/metric':<44}{'n':>4}{cols}", file=file)
    print("-" * (48 + 27 * len(ks)), file=file)
    ms = summary["metrics"]
    for name, byk in group_rows(ms).items():
        n = next(iter(ms[key]["n"] for key in byk.values()))
        if None in byk:
            m = ms[byk[None]]
            print(f"{name:<44}{n:>4}{f3(m['value']):>9}{fci(m.get('ci95')):>18}   (from ask)", file=file)
            continue
        cells = ""
        for k in ks:
            m = ms.get(byk.get(k), {})
            cells += f"{f3(m.get('value')):>9}{fci(m.get('ci95')):>18}"
        print(f"{name:<44}{n:>4}{cells}", file=file)
    if summary["subgroups"]:
        print("\nsubgroups (no CIs; small n):", file=file)
        sg = summary["subgroups"]
        for name, byk in group_rows(sg).items():
            n = next(iter(sg[key]["n"] for key in byk.values()))
            cells = "".join(f"{f3(sg.get(byk.get(k), {}).get('value')):>9}" for k in ks)
            print(f"  {name:<58}{n:>4}{cells}", file=file)
    print(f"\nerrors: {dict(summary['errors'])}", file=file)


def print_deltas(d, ks, file=sys.stdout):
    print("\n== dream deltas: after - before, paired by question (+up/-down = questions that changed)", file=file)
    cols = "".join(f"{'k=' + str(k):>9}{'95% CI':>18}{'+/-':>8}" for k in ks)
    print(f"{'category/metric':<44}{'n':>4}{cols}", file=file)
    print("-" * (48 + 35 * len(ks)), file=file)
    for name, byk in group_rows(d).items():
        n = next(iter(d[key]["n"] for key in byk.values()))
        cells = ""
        for k in ([None] if None in byk else ks):
            m = d.get(byk.get(k))
            if not m:
                cells += f"{'-':>9}{'':>18}{'':>8}"
                continue
            cells += f"{m['delta']:>+9.3f}{fci(m.get('ci95')):>18}{'+%d/-%d' % (m['improved'], m['worsened']):>8}"
        print(f"{name:<44}{n:>4}{cells}" + ("   (from ask)" if None in byk else ""), file=file)


def lat_line(lat):
    """search_n5 = wall clock per 'search -n 5' process (start-up included); *_reported = the
    CLI's own elapsed_ms; ask = wall clock per 'ask' process."""
    return ", ".join(f"{k[:-3]} {v:.0f} ms" for k, v in lat.items() if v is not None)


# --------------------------------------------------------------------------
# Main
# --------------------------------------------------------------------------

def load_timeline(path):
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def main():
    ap = argparse.ArgumentParser(description="SAGE research evaluation (Memory Cube / dreaming)")
    ap.add_argument("--split-dir", required=True, help="dir with docs/, timeline.jsonl, questions.jsonl")
    ap.add_argument("--sage-bin", required=True, help="the sage binary under test")
    ap.add_argument("--ks", default="5,10", help="comma-separated K values for 'search -n K' (default 5,10)")
    ap.add_argument("--single-search", action="store_true",
                    help="run one search at the largest K and score smaller K on its top hits "
                         "(faster; default runs one search per K)")
    ap.add_argument("--scaled", action="store_true", help="also learn distractor books after the corpus")
    ap.add_argument("--distractors", help="dir of .txt books (required with --scaled)")
    ap.add_argument("--answers", action="store_true", help="also run 'sage ask --json'")
    ap.add_argument("--config", help="TOML copied into the sandbox as config.toml (e.g. [llm])")
    ap.add_argument("--ask-k", type=int, help="pass '-k N' to ask (default: the CLI's own default)")
    ap.add_argument("--record-asks", action="store_true",
                    help="let 'ask' record which passages it used (default passes --no-record, so asking "
                         "doesn't change the store between the before and after phases)")
    ap.add_argument("--variant", help="named flag set from the variant map (built in: "
                                      + ", ".join(f"{k} -> {v}" for k, v in BUILTIN_VARIANTS.items()) + ")")
    ap.add_argument("--variant-map", help="JSON file {name: {learn|remember|search|ask|dream: [flags]}} "
                                          "merged over the built-in map")
    ap.add_argument("--dream", action="store_true",
                    help="evaluate, run 'sage dream --json', evaluate again; report deltas")
    ap.add_argument("--dream-null", action="store_true",
                    help="like --dream but without running the dream (control for run-to-run drift)")
    ap.add_argument("--dream-arg", action="append", default=[], help="extra arg for 'sage dream' (repeatable)")
    ap.add_argument("--dream-timeout", type=int, default=7200)
    ap.add_argument("--important-flag", default="--important", help="flag that marks a memory important")
    ap.add_argument("--no-important-fallback", action="store_true",
                    help="if the CLI rejects the important flag, fail the step instead of retrying without it")
    ap.add_argument("--bootstrap", type=int, default=2000, help="bootstrap resamples for CIs (0 = off)")
    ap.add_argument("--seed", type=int, default=20261130)
    ap.add_argument("--out", help="results JSON path")
    qt = ap.add_mutually_exclusive_group()
    qt.add_argument("--quiet-test", dest="quiet", action="store_true", default=None,
                    help="never print or store question/hit/answer text (default on under ~/sage-eval-sealed)")
    qt.add_argument("--no-quiet-test", dest="quiet", action="store_false")
    ap.add_argument("--model-cache", default="/tmp/sage-v07-model-cache",
                    help="shared dir symlinked into the sandbox for downloaded models (not knowledge)")
    ap.add_argument("--no-model-cache", action="store_true")
    ap.add_argument("--keep-sandbox", action="store_true")
    ap.add_argument("--learn-timeout", type=int, default=7200)
    ap.add_argument("--query-timeout", type=int, default=600)
    ap.add_argument("--learn-arg", action="append", default=[])
    ap.add_argument("--search-arg", action="append", default=[])
    ap.add_argument("--ask-arg", action="append", default=[])
    ap.add_argument("--only", help="comma-separated categories (debugging; the timeline still runs in full)")
    ap.add_argument("--limit", type=int, help="first N questions only (debugging)")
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
    if args.scaled and not args.distractors:
        raise SystemExit("--scaled needs --distractors <dir of .txt>")
    if args.dream and args.dream_null:
        raise SystemExit("--dream and --dream-null are exclusive")
    if args.config:
        if not os.path.isfile(args.config):
            raise SystemExit(f"--config: no such file: {args.config}")
        if under(args.config, os.path.expanduser("~/.sage")):
            raise SystemExit("--config must not be read from ~/.sage; copy it elsewhere first")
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
        for key in VARIANT_KEYS:
            vflags[key] = list(variants[args.variant].get(key) or [])

    questions = load_questions(os.path.join(split_dir, "questions.jsonl"))
    timeline = load_timeline(os.path.join(split_dir, "timeline.jsonl"))
    if args.only:
        keep = set(args.only.split(","))
        questions = [q for q in questions if q["category"] in keep]
    if args.limit:
        questions = questions[:args.limit]
    split_name = os.path.basename(split_dir.rstrip("/"))

    sb = make_sandbox(None if args.no_model_cache else args.model_cache)
    env, dropped = sandbox_env(sb)
    corpus = os.path.join(sb, "corpus")
    os.makedirs(corpus)
    shutil.copytree(os.path.join(split_dir, "docs"), os.path.join(corpus, "docs"))
    for top in sorted({st["path"].split("/")[0] for st in timeline if st.get("action") == "learn"}):
        if top != "docs":
            shutil.copytree(os.path.join(split_dir, top), os.path.join(corpus, top))
    if args.config:
        shutil.copyfile(args.config, os.path.join(sb, "config.toml"))
    print(f"sandbox: {sb}  (HOME=SAGE_HOME, .sage -> .)", file=sys.stderr)
    if dropped:
        print(f"dropped env vars: {', '.join(dropped)}", file=sys.stderr)

    meta = OrderedDict()
    meta["split"] = split_name
    meta["split_dir"] = split_dir
    meta["sage_bin"] = sage
    ver = run([sage, "--version"], env, sb, 60)
    meta["sage_version"] = (ver["stdout"] or ver["stderr"]).strip()[:200]
    meta["ks"] = ks
    meta["single_search"] = args.single_search
    meta["scaled"] = bool(args.scaled)
    meta["answers"] = bool(args.answers)
    meta["ask_k"] = args.ask_k
    meta["record_asks"] = args.record_asks
    meta["variant"] = args.variant
    meta["variant_flags"] = vflags
    meta["mode"] = "dream" if args.dream else ("dream-null" if args.dream_null else "plain")
    meta["extra_args"] = {"learn": args.learn_arg, "search": args.search_arg, "ask": args.ask_arg,
                          "dream": args.dream_arg}
    meta["quiet"] = quiet
    meta["bootstrap"] = {"resamples": args.bootstrap, "seed": args.seed}
    meta["started"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    meta["sandbox"] = sb
    meta["model_cache"] = None if args.no_model_cache else os.path.realpath(args.model_cache)
    if args.config:
        with open(args.config, encoding="utf-8") as f:
            meta["config_toml"] = f.read()
    meta["n_questions"] = len(questions)
    meta["n_timeline_steps"] = len(timeline)

    learn = OrderedDict()
    result = OrderedDict([("meta", meta), ("learn", learn)])
    try:
        # 1. corpus
        docs = [os.path.join(corpus, "docs", n) for n in sorted(os.listdir(os.path.join(corpus, "docs")))]
        r = run([sage, "learn"] + docs + vflags["learn"] + args.learn_arg, env, sb, args.learn_timeout)
        learn["corpus"] = step_record(r, files=len(docs))
        if quiet:  # the CLI's output can name documents
            learn["corpus"].pop("stdout_tail", None)
            learn["corpus"].pop("stderr_tail", None)
        print(f"learned {len(docs)} docs in {r['seconds']:.1f}s (rc={r['rc']})", file=sys.stderr)
        if r["rc"] != 0:
            print("warning: corpus learn failed" + ("" if quiet else f": {tail(r['stderr'], 300)}"),
                  file=sys.stderr)

        # 2. distractor books
        if args.scaled:
            dst = os.path.join(corpus, "distractors")
            os.makedirs(dst)
            books = []
            for name in sorted(os.listdir(args.distractors)):
                if name.endswith(".txt"):
                    shutil.copyfile(os.path.join(args.distractors, name), os.path.join(dst, name))
                    books.append(os.path.join(dst, name))
            r = run([sage, "learn"] + books + vflags["learn"] + args.learn_arg, env, sb, args.learn_timeout)
            learn["distractors"] = step_record(r, files=len(books))
            print(f"learned {len(books)} distractor books in {r['seconds']:.1f}s (rc={r['rc']})", file=sys.stderr)

        # 3. timeline, in order
        tl = []
        rejected_important = 0
        for st in timeline:
            imp = bool(st.get("important"))
            if st["action"] == "remember":
                base = [sage, "remember", st["text"]]
                extra = vflags["remember"]
            else:
                base = [sage, "learn", os.path.join(corpus, st["path"])]
                extra = vflags["learn"] + args.learn_arg
            cmd = base + ([args.important_flag] if imp else []) + extra
            r = run(cmd, env, sb, args.learn_timeout)
            rec = step_record(r, id=st["id"], action=st["action"], important=imp)
            if r["rc"] != 0 and imp and not args.no_important_fallback:
                r2 = run(base + extra, env, sb, args.learn_timeout)
                rec["important_rejected"] = True
                rec["retry_without_important"] = step_record(r2)
                rejected_important += 1
            if quiet:
                rec.pop("stdout_tail", None)
                rec.pop("stderr_tail", None)
            tl.append(rec)
        learn["timeline"] = tl
        learn["timeline_seconds"] = round(sum(s["seconds"] for s in tl), 3)
        learn["timeline_failures"] = [s["id"] for s in tl if s["rc"] != 0 and
                                      (s.get("retry_without_important") or {}).get("rc", 1) != 0]
        learn["important_rejected"] = rejected_important
        learn["store_bytes"] = store_sizes(sb)
        st = run([sage, "status", "--json"], env, sb, 120)
        learn["status"] = parse_json_output(st["stdout"]) if st["rc"] == 0 else None
        print(f"timeline: {len(tl)} steps in {learn['timeline_seconds']:.1f}s; failures: "
              f"{learn['timeline_failures']}; important flag rejected: {rejected_important}", file=sys.stderr)
        if rejected_important:
            print("warning: the CLI rejected the important flag; salience memories were stored without it",
                  file=sys.stderr)

        def evaluate(phase):
            records = []
            lat = defaultdict(list)
            for i, q in enumerate(questions, 1):
                rec = OrderedDict()
                rec["id"] = q["id"]
                rec["category"] = q["category"]
                rec["answerable"] = bool(q.get("answerable"))
                for fld in ("subtype", "order", "direction"):
                    if q.get(fld) is not None:
                        rec[fld] = q[fld]
                if q.get("bridge"):
                    rec["bridge_type"] = q["bridge"].get("type")
                if not quiet:
                    rec["question"] = q["question"]
                rec["retrieval"] = OrderedDict()
                searches = {}
                if args.single_search:
                    s = do_search(sage, q["question"], max(ks), env, sb, args.query_timeout,
                                  vflags["search"] + args.search_arg)
                    searches = {k: s for k in ks}
                    lat[f"search_n{max(ks)}_s"].append(s["seconds"])
                    if isinstance(s.get("elapsed_ms"), (int, float)):
                        lat[f"search_n{max(ks)}_reported_ms"].append(s["elapsed_ms"])
                else:
                    for k in ks:
                        s = do_search(sage, q["question"], k, env, sb, args.query_timeout,
                                      vflags["search"] + args.search_arg)
                        searches[k] = s
                        lat[f"search_n{k}_s"].append(s["seconds"])
                        if isinstance(s.get("elapsed_ms"), (int, float)):
                            lat[f"search_n{k}_reported_ms"].append(s["elapsed_ms"])
                for k in ks:
                    s = searches[k]
                    rr = OrderedDict()
                    if not s["ok"]:
                        rr["error"] = "timeout" if s["timeout"] else f"rc={s['rc']}"
                        if not quiet:
                            rr["stderr"] = s["stderr_tail"]
                    rr["confidence"] = s["confidence"]
                    rr["n_hits"] = min(len(s["hits"]), k)
                    rr["abstained"] = s["ok"] and (s["confidence"] == "none" or
                                                   (s["confidence"] is None and not s["hits"]))
                    if rec["answerable"]:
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
                    ar = OrderedDict()
                    ar["seconds"] = round(a["seconds"], 3)
                    ar["error"] = None if a["ok"] else ("timeout" if a["timeout"] else f"rc={a['rc']}")
                    ar["mode"] = a["mode"]
                    ar["engine"] = a["engine"]
                    ar["abstained"] = a["ok"] and a["mode"] == "abstained"
                    ar["abstained_or_refusal"] = ar["abstained"] or (a["ok"] and bool(REFUSAL_RE.search(a["answer"] or "")))
                    ar["citations"] = [basename(c.get("source")) for c in a["citations"]]
                    if rec["answerable"]:
                        ar.update(score_answer(q, a))
                    if not quiet:
                        ar["answer"] = a["answer"]
                        if not a["ok"]:
                            ar["stderr"] = a["stderr_tail"]
                    rec["answer"] = ar
                records.append(rec)
                if args.verbose and not quiet:
                    r0 = rec["retrieval"][str(ks[0])]
                    brief = {kk: vv for kk, vv in r0.items() if kk in (
                        "hop_ranks", "coverage", "new_rank", "stale_rank", "important_rank", "other_rank",
                        "rank", "abstained")}
                    print(f"[{phase} {i:3d}/{len(questions)}] {q['id']} {q['category']:<13} {brief}  "
                          f"{q['question'][:60]}", file=sys.stderr)
                elif i % 10 == 0:
                    print(f"  {phase}: {i}/{len(questions)} questions", file=sys.stderr)
            latency = OrderedDict()
            for key in sorted(lat):
                xs = lat[key]
                # wall-clock seconds (incl. process start) -> ms; CLI-reported elapsed_ms as is
                scale, base = (1.0, key[:-3]) if key.endswith("_ms") else (1000.0, key[:-2])
                latency[f"{base}_p50_ms"] = None if not xs else round(percentile(xs, 50) * scale, 1)
                latency[f"{base}_p95_ms"] = None if not xs else round(percentile(xs, 95) * scale, 1)
            summary = summarise(records, ks, args.answers, args.bootstrap, args.seed)
            return OrderedDict([("summary", summary), ("latency", latency), ("questions", records)])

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
                    dream.pop("stdout_tail", None)
                    dream.pop("stderr_tail", None)
                    dream["report"] = None if dream["report"] is None else "(withheld in quiet mode)"
                print(f"dream: rc={r['rc']} in {r['seconds']:.1f}s", file=sys.stderr)
            else:
                dream["skipped"] = "dream-null control: no dream was run"
            dream["store_bytes_after"] = store_sizes(sb)
            st = run([sage, "status", "--json"], env, sb, 120)
            dream["status_after"] = parse_json_output(st["stdout"]) if st["rc"] == 0 else None
            result["dream"] = dream
            if args.dream and dream.get("rc") != 0:
                print("dream failed; skipping the after phase", file=sys.stderr)
            else:
                phases["after"] = evaluate("after")
                result["deltas"] = deltas(phases["before"]["questions"], phases["after"]["questions"],
                                          ks, args.answers, args.bootstrap, args.seed)
        result["phases"] = phases
        meta["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")

        out = args.out
        if not out:
            rd = os.path.join(split_dir, "results") if sealed else os.path.join(HERE, "results")
            os.makedirs(rd, exist_ok=True)
            tag = "-".join(x for x in [split_name, args.variant, meta["mode"] if meta["mode"] != "plain" else None,
                                       "scaled" if args.scaled else None, "answers" if args.answers else None] if x)
            out = os.path.join(rd, f"{tag}-{time.strftime('%Y%m%d-%H%M%S')}.json")
        os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
        with open(out, "w", encoding="utf-8") as f:
            json.dump(result, f, indent=1, ensure_ascii=False)

        print()
        print(f"SAGE research eval: split={split_name} version={meta['sage_version']!r} ks={ks} "
              f"variant={args.variant} mode={meta['mode']} scaled={args.scaled} answers={args.answers} quiet={quiet}")
        print(f"learn: corpus {learn['corpus']['seconds']:.1f}s"
              + (f", distractors {learn['distractors']['seconds']:.1f}s" if 'distractors' in learn else "")
              + f", timeline {learn['timeline_seconds']:.1f}s ({len(timeline)} steps, "
              f"failures {learn['timeline_failures']}, important flag rejected {rejected_important}); "
              f"store {learn['store_bytes']}")
        for name, ph in phases.items():
            print(f"latency [{name}]: {lat_line(ph['latency'])}")
            print_summary(ph["summary"], f"{name}", ks)
        if "dream" in result:
            d = result["dream"]
            print(f"\ndream: {d.get('skipped') or ('rc=%s, %.1fs' % (d.get('rc'), d.get('seconds', 0)))}; "
                  f"store after: {d.get('store_bytes_after')}")
        if "deltas" in result:
            print_deltas(result["deltas"], ks)
        print(f"\nresults: {out}")
    finally:
        if args.keep_sandbox:
            print(f"sandbox kept: {sb}", file=sys.stderr)
        else:
            shutil.rmtree(sb, ignore_errors=True)


if __name__ == "__main__":
    main()
