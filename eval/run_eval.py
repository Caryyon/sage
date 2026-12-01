#!/usr/bin/env python3
"""SAGE evaluation harness (python3 stdlib only).

Learns a split's documents into a throw-away sandbox home, re-learns the v2
versions, optionally adds distractor books, then asks every question through
the CLI and scores retrieval, abstention, re-learning, answers and latency.

See eval/README.md for the design and the rules (tune on dev only; the test
split is sealed).

Safety: every sage invocation runs with HOME and SAGE_HOME set to a fresh
/tmp/sage-v07-eval-XXXX directory that contains a `.sage -> .` symlink, so no
legacy path variant can reach the user's real ~/.sage.
"""

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import unicodedata
from collections import OrderedDict, defaultdict

CATEGORIES = [
    "lookup", "heading", "paraphrase", "exact-term", "disambiguation", "relearn",
    "near-miss", "out-of-domain", "book-detail",
]
UNANSWERABLE = {"near-miss", "out-of-domain"}
SUPPORTED_DOC_EXT = {".md", ".markdown", ".txt", ".html", ".htm", ".pdf"}

REFUSAL_RE = re.compile(
    r"(don't know|do not know|not sure|haven't learned|have not learned|no information|"
    r"not mentioned|isn't mentioned|is not mentioned|doesn't say|does not say|doesn't mention|"
    r"does not mention|don't contain|do not contain|doesn't contain|does not contain|"
    r"not in the (provided |given )?(sources|documents|context)|cannot find|can't find|"
    r"couldn't find|could not find|unable to find|no relevant)", re.I)


# --------------------------------------------------------------------------
# Normalisation shared with validate_split.py
# --------------------------------------------------------------------------

def norm_tokens(s):
    """Lower-case, strip accents, NFKC, drop thousands separators, keep only
    letter/digit runs. Punctuation, markup and whitespace differences vanish,
    so a span matches whatever the ingester did to quotes, bullets or line
    breaks, but word order and every word must still match exactly."""
    if not s:
        return []
    s = unicodedata.normalize("NFKC", s)
    s = unicodedata.normalize("NFKD", s)
    s = "".join(c for c in s if not unicodedata.combining(c))
    s = s.lower()
    s = re.sub(r"(?<=\d),(?=\d{3}(\D|$))", "", s)
    return re.findall(r"[^\W_]+", s)


def norm(s):
    return " ".join(norm_tokens(s))


def contains(haystack_norm, needle_norm):
    if not needle_norm:
        return False
    return (" " + needle_norm + " ") in (" " + haystack_norm + " ")


def longest_common_run(a, b):
    """Length of the longest contiguous token run shared by lists a and b."""
    if not a or not b:
        return 0
    best = 0
    prev = [0] * (len(b) + 1)
    for i in range(1, len(a) + 1):
        cur = [0] * (len(b) + 1)
        ai = a[i - 1]
        for j in range(1, len(b) + 1):
            if ai == b[j - 1]:
                v = prev[j - 1] + 1
                cur[j] = v
                if v > best:
                    best = v
        prev = cur
    return best


def lenient_contains(hay_tokens, span_tokens, ratio=0.6, min_run=4):
    """Diagnostic only: true when a long-enough contiguous part of the span is
    present (catches spans cut by a chunk boundary)."""
    if not span_tokens:
        return False
    run = longest_common_run(span_tokens, hay_tokens)
    return run >= min(min_run, len(span_tokens)) and run / len(span_tokens) >= ratio


def basename(p):
    return os.path.basename(p or "")


# --------------------------------------------------------------------------
# Sandbox and process helpers
# --------------------------------------------------------------------------

def under(path, root):
    path = os.path.realpath(path)
    root = os.path.realpath(root)
    return path == root or path.startswith(root + os.sep)


def make_sandbox(model_cache):
    sb = tempfile.mkdtemp(prefix="sage-v07-eval-", dir="/tmp")
    real = os.path.realpath(sb)
    if not os.path.basename(real).startswith("sage-v07-eval-") or not real.startswith("/tmp/"):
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


def sandbox_env(sb):
    env = {k: v for k, v in os.environ.items() if not k.startswith("SAGE_")}
    dropped = sorted(k for k in os.environ if k.startswith("SAGE_"))
    env.update({
        "HOME": sb,
        "SAGE_HOME": sb,
        "XDG_CONFIG_HOME": os.path.join(sb, ".config"),
        "XDG_DATA_HOME": os.path.join(sb, ".local", "share"),
        "XDG_CACHE_HOME": os.path.join(sb, ".cache"),
        "HF_HOME": os.path.join(sb, ".cache", "huggingface"),
        "NO_COLOR": "1",
    })
    return env, dropped


def run(cmd, env, cwd, timeout):
    t0 = time.perf_counter()
    try:
        p = subprocess.run(cmd, env=env, cwd=cwd, capture_output=True, text=True,
                           timeout=timeout, errors="replace")
        return {"rc": p.returncode, "stdout": p.stdout, "stderr": p.stderr,
                "seconds": time.perf_counter() - t0, "timeout": False}
    except subprocess.TimeoutExpired as e:
        return {"rc": None, "stdout": e.stdout or "", "stderr": e.stderr or "",
                "seconds": time.perf_counter() - t0, "timeout": True}


def parse_json_output(out):
    if out is None:
        return None
    if isinstance(out, bytes):
        out = out.decode("utf-8", "replace")
    s = out.strip()
    try:
        return json.loads(s)
    except Exception:
        pass
    a, b = s.find("{"), s.rfind("}")
    if a != -1 and b > a:
        try:
            return json.loads(s[a:b + 1])
        except Exception:
            return None
    return None


def tail(s, n=600):
    s = s or ""
    return s[-n:]


def percentile(xs, p):
    if not xs:
        return None
    xs = sorted(xs)
    k = (len(xs) - 1) * p / 100.0
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


# --------------------------------------------------------------------------
# CLI adapters
# --------------------------------------------------------------------------

def learn_files(cli, sage, files, env, cwd, timeout, extra):
    """Returns list of step records (one per command invoked)."""
    steps = []
    if not files:
        return steps
    if cli == "v06":
        for f in files:
            r = run([sage, "learn", f, "--fastembed"] + extra, env, cwd, timeout)
            steps.append({"files": [basename(f)], "rc": r["rc"], "seconds": r["seconds"],
                          "timeout": r["timeout"], "stderr_tail": tail(r["stderr"]),
                          "stdout_tail": tail(r["stdout"])})
    else:
        r = run([sage, "learn"] + list(files) + extra, env, cwd, timeout)
        steps.append({"files": [basename(f) for f in files], "rc": r["rc"], "seconds": r["seconds"],
                      "timeout": r["timeout"], "stderr_tail": tail(r["stderr"]),
                      "stdout_tail": tail(r["stdout"])})
    return steps


def do_search(cli, sage, query, k, env, cwd, timeout, extra):
    if cli == "v06":
        cmd = [sage, "search", query, "--json", "-n", str(k)] + extra
    else:
        cmd = [sage, "search", query, "--json", "--limit", str(k)] + extra
    r = run(cmd, env, cwd, timeout)
    data = parse_json_output(r["stdout"])
    res = {"rc": r["rc"], "seconds": r["seconds"], "timeout": r["timeout"], "raw": data,
           "stderr_tail": tail(r["stderr"], 300), "hits": [], "confidence": None,
           "elapsed_ms": None, "ok": False}
    # v0.6 exits 1 when nothing passes its threshold but still prints valid JSON with an
    # empty result list. That is its only "nothing found" signal (= abstention for v0.6),
    # so it counts as zero hits, not as an error.
    v06_empty = (cli == "v06" and r["rc"] == 1 and isinstance(data, dict)
                 and data.get("results") == [])
    if (r["rc"] != 0 and not v06_empty) or not isinstance(data, dict):
        return res
    res["ok"] = True
    if cli == "v06":
        for i, h in enumerate(data.get("results") or [], 1):
            res["hits"].append({"rank": i, "source": h.get("source"), "title": None,
                                "heading_path": None, "text": h.get("text") or "",
                                "score": h.get("relevance")})
    else:
        res["confidence"] = data.get("confidence")
        res["elapsed_ms"] = data.get("elapsed_ms")
        # A research build's `--cube` output: a `cube` object and per-hit fields (Memory Cube
        # design §10.4 and amendment A3 §18.7).
        res["cube"] = data.get("cube")
        hits = []
        for h in data.get("hits") or []:
            hits.append({"cli_rank": h.get("rank"), "source": h.get("source"),
                         "title": h.get("title"), "heading_path": h.get("heading_path"),
                         "text": h.get("text") or "", "score": h.get("score"),
                         "relevance": h.get("relevance"), "chunk_id": h.get("chunk_id"),
                         "rerank_score": h.get("rerank_score"), "via": h.get("via"),
                         "superseded_by": h.get("superseded_by")})
        # Score by 1-based position. Order by the CLI's 'rank' only when every hit has an
        # integer one (stable sort), else keep output order ("best first"). This way a
        # 0-based, duplicated or missing rank can't silently shift hit@1 or MRR.
        if hits and all(type(h["cli_rank"]) is int for h in hits):
            hits.sort(key=lambda h: h["cli_rank"])
        for pos, h in enumerate(hits, 1):
            h["rank"] = pos
        res["rank_mismatch"] = any(h["cli_rank"] != h["rank"] for h in hits)
        res["hits"] = hits
    return res


def do_ask(sage, query, k, env, cwd, timeout, extra):
    cmd = [sage, "ask", query, "--json"] + extra
    r = run(cmd, env, cwd, timeout)
    data = parse_json_output(r["stdout"])
    res = {"rc": r["rc"], "seconds": r["seconds"], "timeout": r["timeout"],
           "stderr_tail": tail(r["stderr"], 300), "ok": False, "answer": "", "mode": None,
           "citations": [], "retrieval_hits": [], "engine": None}
    if r["rc"] != 0 or not isinstance(data, dict):
        return res
    res["ok"] = True
    res["answer"] = data.get("answer") or ""
    res["mode"] = data.get("mode")
    res["citations"] = data.get("citations") or []
    res["engine"] = data.get("engine")
    retr = data.get("retrieval") or {}
    res["retrieval_hits"] = retr.get("hits") or []
    res["retrieval_confidence"] = retr.get("confidence")
    # A research build's `ask --cube`: the cube object of the answer's own retrieval (A7 §A7.4-5).
    res["retrieval_cube"] = retr.get("cube")
    return res


# --------------------------------------------------------------------------
# Scoring
# --------------------------------------------------------------------------

def hit_record(h, quiet):
    """One returned hit as stored in the results. The reranker's logit, chunk id and cube
    annotations are kept when the CLI reports them; quiet mode keeps no text (no passage, no
    heading path, no `via.concept`)."""
    rec = {"rank": h["rank"], "source": basename(h["source"]), "score": h.get("score"),
           "relevance": h.get("relevance"), "rerank_score": h.get("rerank_score")}
    if h.get("chunk_id") is not None:
        rec["chunk_id"] = h["chunk_id"]
    if isinstance(h.get("via"), dict):
        rec["via"] = {k: v for k, v in h["via"].items() if not (quiet and k == "concept")}
    if h.get("superseded_by") is not None:
        rec["superseded_by"] = h["superseded_by"]
    if not quiet:
        rec["heading_path"] = h.get("heading_path")
        rec["text"] = (h["text"] or "")[:300]
    return rec


def score_hits(q, hits, k, focus_words=600):
    spans = [norm_tokens(e) for e in q.get("evidence") or []]
    spans_n = [" ".join(t) for t in spans if t]
    gold = basename(q.get("doc"))
    stale = [norm(s) for s in q.get("stale") or []]
    first = lenient_first = doc_first = focused_first = None
    per_hit = []
    words = []
    for h in hits[:k]:
        toks = norm_tokens(h["text"])
        tn = " ".join(toks)
        ev = any(contains(tn, s) for s in spans_n)
        len_ev = ev or any(lenient_contains(toks, s) for s in spans if s)
        is_doc = gold and basename(h.get("source")) == gold
        r = h["rank"]
        words.append(len(toks))
        if ev and first is None:
            first = r
        if ev and len(toks) <= focus_words and focused_first is None:
            focused_first = r
        if len_ev and lenient_first is None:
            lenient_first = r
        if is_doc and doc_first is None:
            doc_first = r
        per_hit.append({"rank": r, "evidence": ev, "lenient": len_ev, "gold_doc": bool(is_doc),
                        "words": len(toks)})
    out = {"first_rank": first, "focused_first_rank": focused_first, "lenient_first_rank": lenient_first,
           "doc_first_rank": doc_first, "hit_words": words, "per_hit": per_hit}
    if stale:
        top = norm(hits[0]["text"]) if hits else ""
        out["stale_in_top"] = any(contains(top, s) for s in stale)
        out["stale_in_topk"] = any(contains(norm(h["text"]), s) for h in hits[:k] for s in stale)
    return out


def score_answer(q, ask):
    out = {}
    ans_n = norm(ask.get("answer", ""))
    accepted = [norm(a) for a in q.get("answers") or []]
    out["answer_correct"] = any(contains(ans_n, a) for a in accepted if a)
    stale = [norm(s) for s in q.get("stale") or []]
    if stale:
        out["stale_in_answer"] = any(contains(ans_n, s) for s in stale)
        out["answer_correct"] = out["answer_correct"] and not out["stale_in_answer"]
    gold = basename(q.get("doc"))
    cites = ask.get("citations") or []
    out["cited_gold_doc"] = any(basename(c.get("source")) == gold for c in cites)
    spans = [norm(e) for e in q.get("evidence") or []]
    ev_sources = set()
    ev_ranks = set()
    for i, h in enumerate(ask.get("retrieval_hits") or [], 1):
        if any(contains(norm(h.get("text") or ""), s) for s in spans if s):
            ev_sources.add(h.get("source"))
            ev_ranks.add(h.get("rank", i))
    out["cited_evidence"] = any(c.get("source") in ev_sources for c in cites) or \
        any(c.get("n") in ev_ranks for c in cites if c.get("source") is None)
    out["answer_correct_and_cited"] = out["answer_correct"] and (out["cited_evidence"] or out["cited_gold_doc"])
    return out


def rate(xs):
    xs = [x for x in xs if x is not None]
    return (sum(1 for x in xs if x) / len(xs)) if xs else None


def summarise(records, k, cli, with_answers):
    """Aggregate per category and overall."""
    by_cat = defaultdict(list)
    for r in records:
        by_cat[r["category"]].append(r)
    cats = [c for c in CATEGORIES if c in by_cat] + sorted(c for c in by_cat if c not in CATEGORIES)

    def agg(rs):
        a = OrderedDict()
        a["n"] = len(rs)
        ans = [r for r in rs if r["answerable"]]
        una = [r for r in rs if not r["answerable"]]
        if ans:
            fr = [r["retrieval"]["first_rank"] for r in ans]
            a["hit@1"] = rate([x == 1 for x in fr])
            a["hit@3"] = rate([x is not None and x <= 3 for x in fr])
            a[f"hit@{k}"] = rate([x is not None for x in fr])
            a["mrr"] = sum((1.0 / x) if x else 0.0 for x in fr) / len(fr)
            ff = [r["retrieval"]["focused_first_rank"] for r in ans]
            a[f"focused_hit@{k}"] = rate([x is not None for x in ff])
            lf = [r["retrieval"]["lenient_first_rank"] for r in ans]
            a[f"lenient_hit@{k}"] = rate([x is not None for x in lf])
            hw = [w for r in ans for w in r["retrieval"]["hit_words"]]
            a["words_per_hit"] = round(statistics.mean(hw), 1) if hw else None
            if cli == "v07":
                df = [r["retrieval"]["doc_first_rank"] for r in ans]
                a["doc_hit@1"] = rate([x == 1 for x in df])
                a[f"doc_hit@{k}"] = rate([x is not None for x in df])
            a["false_abstention"] = rate([r["abstained"] for r in ans])
            rl = [r for r in ans if r["category"] == "relearn"]
            if rl:
                a["relearn_correct"] = rate([r["relearn_correct"] for r in rl])
                a["stale_in_top"] = rate([r["retrieval"].get("stale_in_top") for r in rl])
        if una:
            a["abstain_acc"] = rate([r["abstained"] for r in una])
        a["errors"] = sum(1 for r in rs if r.get("search_error"))
        if with_answers:
            if ans:
                a["answer_acc"] = rate([r["answer"].get("answer_correct") for r in ans if "answer" in r])
                a["answer_acc_cited"] = rate([r["answer"].get("answer_correct_and_cited") for r in ans if "answer" in r])
                a["ask_false_abstention"] = rate([r["answer"].get("abstained") for r in ans if "answer" in r])
            if una:
                a["ask_abstain_acc"] = rate([r["answer"].get("abstained") for r in una if "answer" in r])
                a["ask_abstain_or_refusal"] = rate([r["answer"].get("abstained_or_refusal") for r in una if "answer" in r])
            a["ask_errors"] = sum(1 for r in rs if r.get("answer", {}).get("error"))
        return a

    summary = OrderedDict()
    summary["overall"] = agg(records)
    summary["answerable"] = agg([r for r in records if r["answerable"]])
    summary["unanswerable"] = agg([r for r in records if not r["answerable"]])
    summary["by_category"] = OrderedDict((c, agg(by_cat[c])) for c in cats)
    return summary


def fmt(v):
    if v is None:
        return "  -  "
    if isinstance(v, float) and v > 1.0:
        return f"{v:5.0f}"
    if isinstance(v, float):
        return f"{v:5.3f}"
    return f"{v:>5}"


def print_table(summary, k, with_answers, cli, file=sys.stdout):
    cols = ["n", "hit@1", f"hit@{k}", "mrr", f"focused_hit@{k}", f"lenient_hit@{k}", "words_per_hit"]
    if cli == "v07":
        cols += [f"doc_hit@{k}"]
    cols += ["false_abstention", "abstain_acc", "relearn_correct", "errors"]
    if with_answers:
        cols += ["answer_acc", "answer_acc_cited", "ask_abstain_acc", "ask_errors"]
    short = {"false_abstention": "falseAbst", "abstain_acc": "abstAcc", "relearn_correct": "relearn",
             f"lenient_hit@{k}": f"len@{k}", f"doc_hit@{k}": f"doc@{k}", "answer_acc": "ansAcc",
             f"focused_hit@{k}": f"foc@{k}", "words_per_hit": "wds/hit",
             "answer_acc_cited": "ansCited", "ask_abstain_acc": "askAbst", "ask_errors": "askErr"}
    head = f"{'category':<16}" + "".join(f"{short.get(c, c):>10}" for c in cols)
    print(head, file=file)
    print("-" * len(head), file=file)
    rows = [("ANSWERABLE", summary["answerable"]), ("UNANSWERABLE", summary["unanswerable"])]
    rows += list(summary["by_category"].items())
    rows += [("OVERALL", summary["overall"])]
    for name, a in rows:
        print(f"{name:<16}" + "".join(f"{fmt(a.get(c)):>10}" for c in cols), file=file)


# --------------------------------------------------------------------------
# Main
# --------------------------------------------------------------------------

def load_questions(path):
    qs = []
    with open(path, encoding="utf-8") as f:
        for ln, line in enumerate(f, 1):
            line = line.strip()
            if not line:
                continue
            try:
                qs.append(json.loads(line))
            except json.JSONDecodeError as e:
                raise SystemExit(f"{path}:{ln}: bad JSON: {e}")
    return qs


def list_docs(d):
    out = []
    for name in sorted(os.listdir(d)):
        p = os.path.join(d, name)
        if os.path.isfile(p) and os.path.splitext(name)[1].lower() in SUPPORTED_DOC_EXT:
            out.append(p)
    return out


def v2_target(versions_dir, docs_dir):
    """versions/<stem>.v2<ext> -> docs/<stem><ext>"""
    pairs = []
    if not os.path.isdir(versions_dir):
        return pairs
    for name in sorted(os.listdir(versions_dir)):
        m = re.match(r"^(.*)\.v(\d+)(\.[^.]+)$", name)
        if not m:
            continue
        stem, ver, ext = m.group(1), int(m.group(2)), m.group(3)
        tgt = os.path.join(docs_dir, stem + ext)
        if os.path.exists(tgt):
            pairs.append((ver, os.path.join(versions_dir, name), tgt))
    pairs.sort()
    return [(src, tgt) for _, src, tgt in pairs]


def main():
    ap = argparse.ArgumentParser(description="SAGE evaluation harness")
    ap.add_argument("--split-dir", required=True, help="dir with docs/, versions/, questions.jsonl")
    ap.add_argument("--sage-bin", required=True, help="path to the sage binary under test")
    ap.add_argument("--cli", choices=["v06", "v07"], default="v07")
    ap.add_argument("--scaled", action="store_true", help="also learn distractor books and score book-detail questions")
    ap.add_argument("--distractors", help="dir of .txt books (required with --scaled)")
    ap.add_argument("--answers", action="store_true", help="also run 'sage ask --json' (v07 only)")
    ap.add_argument("--out", help="results JSON path (default: <split-dir>/../results/<split>-<cli>-<ts>.json)")
    ap.add_argument("--k", type=int, default=5)
    ap.add_argument("--focus-words", type=int, default=600,
                    help="focused_hit@k only counts hits whose text has at most this many words")
    qt = ap.add_mutually_exclusive_group()
    qt.add_argument("--quiet-test", dest="quiet", action="store_true", default=None,
                    help="never print or store question/hit/answer text (default on under ~/sage-eval-sealed)")
    qt.add_argument("--no-quiet-test", dest="quiet", action="store_false")
    ap.add_argument("--model-cache", default="/tmp/sage-v07-model-cache",
                    help="shared dir symlinked into the sandbox for downloaded models (not knowledge)")
    ap.add_argument("--no-model-cache", action="store_true", help="download models into the fresh sandbox")
    ap.add_argument("--keep-sandbox", action="store_true")
    ap.add_argument("--learn-timeout", type=int, default=7200)
    ap.add_argument("--query-timeout", type=int, default=600)
    ap.add_argument("--learn-arg", action="append", default=[], help="extra arg for 'sage learn' (repeatable)")
    ap.add_argument("--search-arg", action="append", default=[], help="extra arg for 'sage search' (repeatable)")
    ap.add_argument("--ask-arg", action="append", default=[], help="extra arg for 'sage ask', e.g. --ask-arg=--no-llm")
    ap.add_argument("--dream", action="store_true",
                    help="run 'sage dream --json' (plus --dream-arg) once, after learning and before the "
                         "questions; its report is stored in meta (research builds only)")
    ap.add_argument("--dream-arg", action="append", default=[], help="extra arg for 'sage dream' (repeatable)")
    ap.add_argument("--dream-timeout", type=int, default=7200)
    ap.add_argument("--config", help="TOML file copied into the sandbox as config.toml (e.g. an [llm] section "
                                     "choosing the answer engine)")
    ap.add_argument("--only", help="comma-separated categories to run (debugging)")
    ap.add_argument("--limit", type=int, help="run only the first N questions (debugging)")
    ap.add_argument("-v", "--verbose", action="store_true", help="print each question's outcome (suppressed when quiet)")
    args = ap.parse_args()

    split_dir = os.path.realpath(args.split_dir)
    sage = os.path.realpath(args.sage_bin)
    if not os.access(sage, os.X_OK):
        raise SystemExit(f"not executable: {sage}")
    sealed_root = os.path.expanduser("~/sage-eval-sealed")
    quiet = args.quiet if args.quiet is not None else under(split_dir, sealed_root)
    if under(split_dir, sealed_root):
        os.umask(0o077)  # results of sealed runs stay private, like the split itself
    if args.scaled and not args.distractors:
        raise SystemExit("--scaled needs --distractors <dir of .txt>")
    if args.config:
        if not os.path.isfile(args.config):
            raise SystemExit(f"--config: no such file: {args.config}")
        if under(args.config, os.path.expanduser("~/.sage")):
            raise SystemExit("--config must not be read from ~/.sage; copy it elsewhere first")
    if args.answers and args.cli == "v06":
        print("note: v0.6 has no 'ask --json'; --answers ignored", file=sys.stderr)
        args.answers = False

    qpath = os.path.join(split_dir, "questions.jsonl")
    questions = load_questions(qpath)
    if not args.scaled:
        questions = [q for q in questions if q["category"] != "book-detail"]
    if args.only:
        keep = set(args.only.split(","))
        questions = [q for q in questions if q["category"] in keep]
    if args.limit:
        questions = questions[:args.limit]
    split_name = os.path.basename(split_dir.rstrip("/"))

    sb = make_sandbox(None if args.no_model_cache else args.model_cache)
    env, dropped = sandbox_env(sb)
    corpus = os.path.join(sb, "corpus")
    docs_dst = os.path.join(corpus, "docs")
    shutil.copytree(os.path.join(split_dir, "docs"), docs_dst)
    if args.config:
        shutil.copyfile(args.config, os.path.join(sb, "config.toml"))
    print(f"sandbox: {sb}  (HOME=SAGE_HOME, .sage -> .)", file=sys.stderr)
    if dropped:
        print(f"dropped env vars: {', '.join(dropped)}", file=sys.stderr)

    meta = OrderedDict()
    meta["split"] = split_name
    meta["split_dir"] = split_dir
    meta["cli"] = args.cli
    meta["sage_bin"] = sage
    ver = run([sage, "--version"], env, sb, 60)
    meta["sage_version"] = (ver["stdout"] or ver["stderr"]).strip()[:200]
    meta["k"] = args.k
    meta["focus_words"] = args.focus_words
    meta["scaled"] = bool(args.scaled)
    meta["answers"] = bool(args.answers)
    meta["quiet"] = quiet
    meta["started"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    meta["sandbox"] = sb
    meta["model_cache"] = None if args.no_model_cache else os.path.realpath(args.model_cache)
    if args.config:
        with open(args.config, encoding="utf-8") as f:
            meta["config_toml"] = f.read()
    meta["n_questions"] = len(questions)
    meta["extra_args"] = {"learn": args.learn_arg, "search": args.search_arg, "ask": args.ask_arg,
                          "dream": args.dream_arg if args.dream else None}

    learn = OrderedDict()
    try:
        # 1. learn the documents (v1 state)
        doc_files = list_docs(docs_dst)
        steps = learn_files(args.cli, sage, doc_files, env, sb, args.learn_timeout, args.learn_arg)
        learn["docs"] = {"files": len(doc_files), "seconds": sum(s["seconds"] for s in steps),
                         "failures": [s for s in steps if s["rc"] != 0], "steps": steps}
        print(f"learned {len(doc_files)} docs in {learn['docs']['seconds']:.1f}s "
              f"({len(learn['docs']['failures'])} failed commands)", file=sys.stderr)

        # 1b. re-learning unchanged files should be a cheap no-op (v0.7 contract)
        if args.cli == "v07":
            steps = learn_files(args.cli, sage, doc_files, env, sb, args.learn_timeout, args.learn_arg)
            learn["noop_relearn"] = {"seconds": sum(s["seconds"] for s in steps),
                                     "failures": [s for s in steps if s["rc"] != 0], "steps": steps}

        # 2. overwrite the changed documents with their v2 version and re-learn them
        pairs = v2_target(os.path.join(split_dir, "versions"), docs_dst)
        v2_steps = []
        for src, tgt in pairs:
            shutil.copyfile(src, tgt)
            os.utime(tgt, None)
            v2_steps += learn_files(args.cli, sage, [tgt], env, sb, args.learn_timeout, args.learn_arg)
        learn["v2"] = {"files": [basename(s) for s, _ in pairs], "seconds": sum(s["seconds"] for s in v2_steps),
                       "failures": [s for s in v2_steps if s["rc"] != 0], "steps": v2_steps}

        # 3. distractor books
        if args.scaled:
            dst = os.path.join(corpus, "distractors")
            os.makedirs(dst)
            books = []
            for name in sorted(os.listdir(args.distractors)):
                if name.endswith(".txt"):
                    shutil.copyfile(os.path.join(args.distractors, name), os.path.join(dst, name))
                    books.append(os.path.join(dst, name))
            steps = learn_files(args.cli, sage, books, env, sb, args.learn_timeout, args.learn_arg)
            learn["distractors"] = {"files": len(books), "seconds": sum(s["seconds"] for s in steps),
                                    "failures": [s for s in steps if s["rc"] != 0], "steps": steps}
            print(f"learned {len(books)} distractor books in {learn['distractors']['seconds']:.1f}s", file=sys.stderr)

        store_files = {}
        for name in ("knowledge.bin", "hdc_store.bin"):
            p = os.path.join(sb, name)
            if os.path.exists(p):
                store_files[name] = os.path.getsize(p)
        learn["store_bytes"] = store_files

        # 3b. one dream, with no new input, before any question
        if args.dream:
            r = run([sage, "dream", "--json"] + args.dream_arg, env, sb, args.dream_timeout)
            dream = OrderedDict([("rc", r["rc"]), ("seconds", round(r["seconds"], 3)), ("timeout", r["timeout"]),
                                 ("args", args.dream_arg)])
            report = parse_json_output(r["stdout"])
            dream["report"] = "(withheld in quiet mode)" if (quiet and report is not None) else report
            if not quiet:
                dream["stderr_tail"] = tail(r["stderr"], 600)
            st = run([sage, "status", "--json"], env, sb, 120)
            dream["status_after"] = parse_json_output(st["stdout"]) if st["rc"] == 0 else None
            meta["dream"] = dream
            print(f"dream: rc={r['rc']} in {r['seconds']:.1f}s", file=sys.stderr)
            if r["rc"] != 0:
                raise SystemExit("sage dream failed; no question was asked"
                                 + ("" if quiet else f": {tail(r['stderr'], 300)}"))

        # 4. questions
        records = []
        search_lat, search_rep, ask_lat = [], [], []
        for i, q in enumerate(questions, 1):
            rec = OrderedDict()
            rec["id"] = q["id"]
            rec["category"] = q["category"]
            rec["answerable"] = bool(q.get("answerable"))
            rec["doc"] = q.get("doc")
            if not quiet:
                rec["question"] = q["question"]
            s = do_search(args.cli, sage, q["question"], args.k, env, sb, args.query_timeout, args.search_arg)
            search_lat.append(s["seconds"])
            if isinstance(s.get("elapsed_ms"), (int, float)):
                search_rep.append(s["elapsed_ms"])
            rec["search_seconds"] = round(s["seconds"], 4)
            rec["search_error"] = None if s["ok"] else ("timeout" if s["timeout"] else f"rc={s['rc']}")
            if not s["ok"] and not quiet:
                rec["search_stderr"] = s["stderr_tail"]
            rec["confidence"] = s["confidence"]
            rec["n_hits"] = len(s["hits"])
            if s.get("rank_mismatch"):
                rec["cli_rank_mismatch"] = True
            if args.cli == "v06":
                rec["abstained"] = s["ok"] and len(s["hits"]) == 0
            else:
                rec["abstained"] = s["ok"] and (s["confidence"] == "none" or
                                                (s["confidence"] is None and len(s["hits"]) == 0))
            rec["retrieval"] = score_hits(q, s["hits"], args.k, args.focus_words)
            if q["category"] == "relearn":
                rec["relearn_correct"] = rec["retrieval"]["first_rank"] is not None and \
                    not rec["retrieval"].get("stale_in_top", False)
            rec["hits"] = [hit_record(h, quiet) for h in s["hits"][:args.k]]
            if s.get("cube") is not None and not quiet:
                rec["cube"] = s["cube"]
            if args.answers:
                a = do_ask(sage, q["question"], args.k, env, sb, args.query_timeout, args.ask_arg)
                ask_lat.append(a["seconds"])
                ar = OrderedDict()
                ar["seconds"] = round(a["seconds"], 3)
                ar["error"] = None if a["ok"] else ("timeout" if a["timeout"] else f"rc={a['rc']}")
                ar["mode"] = a["mode"]
                ar["engine"] = a["engine"]
                ar["abstained"] = a["ok"] and a["mode"] == "abstained"
                ar["abstained_or_refusal"] = ar["abstained"] or (a["ok"] and bool(REFUSAL_RE.search(a["answer"] or "")))
                ar["citations"] = [{"n": c.get("n"), "source": basename(c.get("source"))} for c in a["citations"]]
                if rec["answerable"]:
                    ar.update(score_answer(q, a))
                if not quiet:
                    ar["answer"] = a["answer"]
                    if not a["ok"]:
                        ar["stderr"] = a["stderr_tail"]
                rec["answer"] = ar
            records.append(rec)
            if args.verbose and not quiet:
                fr = rec["retrieval"]["first_rank"]
                mark = ("ABST " if rec["abstained"] else "") + (f"rank={fr}" if rec["answerable"] else "")
                print(f"[{i:3d}/{len(questions)}] {q['id']} {q['category']:<14} {mark:<16} {q['question'][:70]}",
                      file=sys.stderr)
            elif i % 10 == 0:
                print(f"  {i}/{len(questions)} questions", file=sys.stderr)

        summary = summarise(records, args.k, args.cli, args.answers)
        meta["cli_rank_mismatches"] = sum(1 for r in records if r.get("cli_rank_mismatch"))
        latency = OrderedDict()
        latency["learn_docs_seconds"] = learn["docs"]["seconds"]
        latency["learn_noop_seconds"] = learn.get("noop_relearn", {}).get("seconds")
        latency["learn_v2_seconds"] = learn["v2"]["seconds"]
        latency["learn_distractors_seconds"] = learn.get("distractors", {}).get("seconds")
        latency["search_p50_s"] = percentile(search_lat, 50)
        latency["search_p95_s"] = percentile(search_lat, 95)
        latency["search_reported_p50_ms"] = percentile(search_rep, 50)
        latency["search_reported_p95_ms"] = percentile(search_rep, 95)
        latency["ask_p50_s"] = percentile(ask_lat, 50)
        latency["ask_p95_s"] = percentile(ask_lat, 95)
        engines = sorted({str(r["answer"].get("engine")) for r in records if "answer" in r})

        result = OrderedDict()
        result["meta"] = meta
        result["meta"]["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        result["meta"]["engines"] = engines
        result["learn"] = learn
        result["latency"] = latency
        result["summary"] = summary
        result["questions"] = records

        out = args.out
        if not out:
            rd = os.path.join(os.path.dirname(split_dir), "results")
            os.makedirs(rd, exist_ok=True)
            out = os.path.join(rd, f"{split_name}-{args.cli}{'-scaled' if args.scaled else ''}-"
                                   f"{time.strftime('%Y%m%d-%H%M%S')}.json")
        os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
        with open(out, "w", encoding="utf-8") as f:
            json.dump(result, f, indent=1, ensure_ascii=False)

        print()
        print(f"SAGE eval: split={split_name} cli={args.cli} version={meta['sage_version']!r} "
              f"k={args.k} scaled={args.scaled} answers={args.answers} quiet={quiet}")
        fails = len(learn["docs"]["failures"]) + len(learn["v2"]["failures"]) + \
            len(learn.get("distractors", {}).get("failures", []))
        print(f"learn: docs {latency['learn_docs_seconds']:.1f}s"
              + (f", no-op re-learn {latency['learn_noop_seconds']:.1f}s" if latency['learn_noop_seconds'] is not None else "")
              + f", v2 {latency['learn_v2_seconds']:.1f}s"
              + (f", distractors {latency['learn_distractors_seconds']:.1f}s" if latency['learn_distractors_seconds'] is not None else "")
              + f"; failed learn commands: {fails}; store: {store_files}")
        p50, p95 = latency["search_p50_s"], latency["search_p95_s"]
        if p50 is not None:
            print(f"search latency (wall, incl. process start): p50 {p50*1000:.0f} ms, p95 {p95*1000:.0f} ms")
        if latency["ask_p50_s"] is not None:
            print(f"ask latency: p50 {latency['ask_p50_s']:.2f} s, p95 {latency['ask_p95_s']:.2f} s; engines: {engines}")
        print()
        print_table(summary, args.k, args.answers, args.cli)
        if args.cli == "v06":
            print("\nnote: v0.6 has no confidence; 'abstAcc' = fraction of unanswerable questions with zero hits.")
        if meta["cli_rank_mismatches"]:
            print(f"\nwarning: {meta['cli_rank_mismatches']} searches returned 'rank' values that are not "
                  f"1..n in order; hits were scored by position.")
        print(f"\nresults: {out}")
    finally:
        if args.keep_sandbox:
            print(f"sandbox kept: {sb}", file=sys.stderr)
        else:
            shutil.rmtree(sb, ignore_errors=True)


if __name__ == "__main__":
    main()
