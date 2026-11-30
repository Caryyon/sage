#!/usr/bin/env python3
"""Validate a research split (association, topic-summary, correction, salience,
one-shot, direct, unanswerable). Python 3 stdlib only.

Usage:
  python3 eval/research/validate_research_split.py --split-dir eval/research/dev \
      [--distractors ~/.sage/corpus] [--df-max 5] [--quiet] [--report]

A split has:
  docs/            the corpus, learned first
  later/, ...      files learned later by timeline steps (corrections, salience docs)
  timeline.jsonl   ordered learn/remember steps run after the corpus
  questions.jsonl  the questions (schema in eval/research/README.md)

Checks (errors fail the run; warnings are for a human to read):
  - schema per category; ids unique; timeline ids unique, learn paths exist
  - every evidence span is verbatim in its source (whitespace runs collapsed) and,
    after the harness's normalisation, occurs exactly once in all sources of the
    split, and in no distractor book (with --distractors)
  - association: >= 2 hops in different sources; no accepted answer occurs in the
    anchor source (and a warning names any other source holding both an accepted answer
    and a distinctive question term: a possible single-source shortcut); an accepted answer occurs in the target source; the bridge's
    target form is in the target source and not in the question; and the question
    shares no *distinctive* term with the target source. A term is distinctive when
    its (light-stemmed) form occurs in at most --df-max sources of the split. All
    shared terms are listed with their source frequency (--report)
  - topic-summary: 5-10 key facts over 2-4 sources
  - correction: the new value's source is learned after the stale one; stale values
    occur in the stale span and nowhere in the new source; new values in the new span
  - salience: the 'important' source is learned with important=true, the other
    without; each span holds its own answers and not the other's
  - one-shot: the source is a remembered note; shared content words are reported
  - unanswerable: paragraphs where a probe entity term and a probe attribute term
    co-occur are printed for review (near-miss); attribute terms anywhere in the
    split are printed (out-of-domain)

In quiet mode (default for splits under ~/sage-eval-sealed) no question text, span or
term is printed: only ids, counts and pass/fail.
"""

import argparse
import json
import os
import re
import sys
from collections import Counter, defaultdict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
from run_eval import norm, norm_tokens, contains, under  # noqa: E402
from validate_split import extract  # noqa: E402

CATEGORIES = ["association", "topic-summary", "correction", "salience", "one-shot", "direct", "unanswerable"]

STOP = set("""
a about above after again against all am an and any are aren't as at be because been before being below
between both but by can could did do does doing down during each few for from further had has have having
he her here hers herself him himself his how i if in into is it its itself just me more most my myself no
nor not now of off on once only or other our ours ourselves out over own same she should so some such than
that the their theirs them themselves then there these they this those through to too under until up very
was we were what when where which while who whom whose why will with would you your yours yourself
yourselves s t d ll m re ve don doesn didn isn wasn get got gets go goes going one two whats many much
""".split())


def stem(t):
    for suf in ("ing", "ed", "es", "s"):
        if t.endswith(suf) and len(t) - len(suf) >= 3:
            return t[: -len(suf)]
    return t


def content_terms(text):
    # numbers of two or more digits count (a year or a code is as findable as a word);
    # single digits are too common to mean anything
    return {stem(t) for t in norm_tokens(text) if t not in STOP and len(t) > 1}


def ws(s):
    return re.sub(r"\s+", " ", s or "").strip()


def gold_spans(item):
    """A hop's or key fact's span plus its alternatives (as the harness scores them)."""
    return [item.get("evidence", "")] + [a.get("evidence", "") for a in item.get("alternatives") or []]


def load_jsonl(path, errors):
    out = []
    with open(path, encoding="utf-8") as f:
        for ln, line in enumerate(f, 1):
            if line.strip():
                try:
                    out.append(json.loads(line))
                except json.JSONDecodeError as e:
                    errors.append(f"{os.path.basename(path)}:{ln}: bad JSON: {e}")
    return out


def load_split(sd, errors):
    """Returns (sources, order, timeline): sources maps a source id to its raw text;
    order maps a source id to its learn position (0 = corpus) and importance."""
    sources, order = {}, {}
    ddir = os.path.join(sd, "docs")
    for name in sorted(os.listdir(ddir)):
        p = os.path.join(ddir, name)
        if os.path.isfile(p):
            sources["docs/" + name] = extract(p)
            order["docs/" + name] = (0, False)
    timeline = load_jsonl(os.path.join(sd, "timeline.jsonl"), errors) \
        if os.path.exists(os.path.join(sd, "timeline.jsonl")) else []
    seen = set()
    for i, st in enumerate(timeline, 1):
        tid = st.get("id")
        if not tid or tid in seen:
            errors.append(f"timeline step {i}: missing or duplicate id {tid!r}")
        seen.add(tid)
        act = st.get("action")
        if act == "remember":
            if not st.get("text"):
                errors.append(f"timeline {tid}: remember without text")
            sources["note:" + tid] = st.get("text", "")
            order["note:" + tid] = (i, bool(st.get("important")))
        elif act == "learn":
            rel = st.get("path", "")
            p = os.path.join(sd, rel)
            if not os.path.isfile(p):
                errors.append(f"timeline {tid}: no such file {rel}")
                continue
            if rel.startswith("docs/"):
                errors.append(f"timeline {tid}: learn steps must not re-learn docs/ (use later/)")
            sources[rel] = extract(p)
            order[rel] = (i, bool(st.get("important")))
        else:
            errors.append(f"timeline {tid}: unknown action {act!r}")
    return sources, order, timeline


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--split-dir", required=True)
    ap.add_argument("--distractors", help="dir of .txt books; spans must not occur in them")
    ap.add_argument("--df-max", type=int, default=5,
                    help="a question term shared with the target source is 'distinctive' if it occurs "
                         "in at most this many sources (default 5)")
    ap.add_argument("--quiet", action="store_true")
    ap.add_argument("--no-quiet", action="store_true",
                    help="print details even for a sealed split (for the split's author while writing it)")
    ap.add_argument("--report", action="store_true", help="print the full term-overlap table (dev only)")
    args = ap.parse_args()
    sd = os.path.realpath(args.split_dir)
    quiet = args.quiet or (under(sd, os.path.expanduser("~/sage-eval-sealed")) and not args.no_quiet)
    errors, warnings, info = [], [], []

    def label(q):
        return q.get("id", "?") if quiet else f"{q.get('id')} ({q.get('question', '')[:60]!r})"

    def secret(s):
        return "" if quiet else f": {s!r}"

    sources, order, timeline = load_split(sd, errors)
    tl_pos = {st.get("id"): i for i, st in enumerate(timeline, 1)}
    nsrc = {k: norm(v) for k, v in sources.items()}
    wsrc = {k: ws(v) for k, v in sources.items()}
    terms = {k: content_terms(v) for k, v in sources.items()}
    df = Counter(t for k in terms for t in terms[k])
    books = {}
    if args.distractors:
        for name in sorted(os.listdir(args.distractors)):
            if name.endswith(".txt"):
                with open(os.path.join(args.distractors, name), encoding="utf-8", errors="replace") as f:
                    books["distractors/" + name] = norm(f.read())

    used = Counter()

    def check_span(q, src, span, what="evidence"):
        if src not in sources:
            errors.append(f"{label(q)}: {what} source {src} not in split")
            return
        used[src] += 1
        n = len(norm_tokens(span))
        if n < 4 or n > 30:
            warnings.append(f"{label(q)}: {what} span has {n} tokens")
        if ws(span) not in wsrc[src]:
            errors.append(f"{label(q)}: {what} span not verbatim in {src}" + secret(span))
        s = norm(span)
        hay = " " + s + " "
        count = 0
        where = []
        for k, t in nsrc.items():
            c = (" " + t + " ").count(hay)
            if c:
                where.append(k)
                count += c
        for k, t in books.items():
            if contains(t, s):
                where.append(k)
                count += 1
        if where != [src] or count != 1:
            errors.append(f"{label(q)}: {what} span occurs {count}x in {where or 'nothing'} (want once, in {src})"
                          + secret(span))

    def answers_in(answers, text_norm):
        return [a for a in answers if contains(text_norm, norm(a))]

    qs = load_jsonl(os.path.join(sd, "questions.jsonl"), errors)
    ids = Counter(q.get("id") for q in qs)
    for i, c in ids.items():
        if c > 1:
            errors.append(f"duplicate id {i}")
    cat_count = Counter()
    overlap_rows = []
    para_rows = []
    for q in qs:
        cat = q.get("category")
        cat_count[cat] += 1
        for fld in ("id", "question", "category", "answerable", "answers"):
            if fld not in q:
                errors.append(f"{label(q)}: missing field {fld}")
        if cat not in CATEGORIES:
            errors.append(f"{label(q)}: unknown category {cat}")
            continue
        if cat == "unanswerable":
            if q.get("answerable") or q.get("answers") or q.get("evidence"):
                errors.append(f"{label(q)}: unanswerable needs answerable=false and no answers/evidence")
            st = q.get("subtype")
            if st not in ("near-miss", "out-of-domain"):
                errors.append(f"{label(q)}: unanswerable subtype must be near-miss or out-of-domain")
            probe = q.get("probe") or {}
            ents = [e.lower() for e in probe.get("entity") or []]
            attrs = [a.lower() for a in probe.get("attribute") or []]
            for k, raw in sources.items():
                for para in re.split(r"\n\s*\n", raw):
                    pl = para.lower()
                    if st == "near-miss":
                        if ents and any(e in pl for e in ents) and any(a in pl for a in attrs):
                            hit = [a for a in attrs if a in pl]
                            warnings.append(f"{label(q)}: review: probe co-occurs in {k}"
                                            + ("" if quiet else f" (attribute {hit}): {ws(para)[:160]!r}"))
                    elif any(a in pl for a in attrs):
                        warnings.append(f"{label(q)}: review: out-of-domain term in {k}")
            continue
        if not q.get("answerable") or (cat != "topic-summary" and not q.get("answers")):
            errors.append(f"{label(q)}: answerable question needs answerable=true and answers")
            continue
        # the harness reads these as lists of spans; a bare string would be read letter by letter
        bad_type = [f for f in ("evidence", "stale_evidence", "other_evidence", "answers", "stale", "other_answers")
                    if f in q and not (isinstance(q[f], list) and all(isinstance(x, str) for x in q[f]))]
        if bad_type:
            errors.append(f"{label(q)}: fields must be lists of strings: {bad_type}")
            continue
        qterms = content_terms(q["question"])

        if cat == "association":
            hops = q.get("hops") or []
            if len(hops) < 2:
                errors.append(f"{label(q)}: association needs >= 2 hops")
                continue
            for h in hops:
                if not isinstance(h.get("evidence"), str):
                    errors.append(f"{label(q)}: hop evidence must be one string")
                    continue
                check_span(q, h.get("doc"), h["evidence"], f"hop[{h.get('role')}]")
                for alt in h.get("alternatives") or []:
                    check_span(q, alt.get("doc"), alt.get("evidence", ""), f"hop[{h.get('role')}] alternative")
            docs = [h.get("doc") for h in hops]
            if len(set(docs)) != len(docs):
                errors.append(f"{label(q)}: hops must be in different sources")
            roles = [h.get("role") for h in hops]
            if roles.count("anchor") != 1 or roles.count("target") != 1:
                errors.append(f"{label(q)}: needs exactly one 'anchor' and one 'target' hop")
                continue
            anchor = next(h for h in hops if h.get("role") == "anchor")
            target = next(h for h in hops if h.get("role") == "target")
            a_src, t_src = anchor["doc"], target["doc"]
            if a_src not in sources or t_src not in sources:
                continue
            a_srcs = [a_src] + [x.get("doc") for x in anchor.get("alternatives") or [] if x.get("doc") in sources]
            t_srcs = [t_src] + [x.get("doc") for x in target.get("alternatives") or [] if x.get("doc") in sources]
            if set(a_srcs) & set(t_srcs):
                errors.append(f"{label(q)}: an anchor span and a target span share a source")
            for s in dict.fromkeys(a_srcs):
                leak = answers_in(q["answers"], nsrc[s])
                if leak:
                    errors.append(f"{label(q)}: accepted answer occurs in the anchor source {s}" + secret(leak))
            for s, ev in [(t_src, target["evidence"])] + [(x.get("doc"), x.get("evidence", ""))
                                                          for x in target.get("alternatives") or []]:
                if s not in sources:
                    continue
                if not answers_in(q["answers"], nsrc[s]):
                    errors.append(f"{label(q)}: no accepted answer occurs in the target source {s}")
                elif not answers_in(q["answers"], norm(ev)):
                    warnings.append(f"{label(q)}: accepted answer is in the target source {s} but not in its span")
            br = q.get("bridge") or {}
            tf, af = br.get("target_form", ""), br.get("anchor_form", "")
            if af and not contains(nsrc[a_src], norm(af)):
                errors.append(f"{label(q)}: bridge anchor form not in anchor source" + secret(af))
            if tf and not contains(nsrc[t_src], norm(tf)):
                errors.append(f"{label(q)}: bridge target form not in target source" + secret(tf))
            if tf:
                tf_terms = content_terms(tf)
                if tf_terms & qterms:
                    errors.append(f"{label(q)}: question contains the bridge's target form" + secret(sorted(tf_terms & qterms)))
            t_terms = set().union(*(terms[s] for s in t_srcs))
            shared = sorted(qterms & t_terms)
            shared_span = sorted(qterms & content_terms(" ".join(gold_spans(target))))
            distinctive = [t for t in shared if df[t] <= args.df_max]
            anchor_hits = sorted(t for t in qterms & terms[a_src] if df[t] <= args.df_max)
            if distinctive:
                errors.append(f"{label(q)}: question shares distinctive term(s) with target source(s) {sorted(set(t_srcs))}"
                              + secret([(t, df[t]) for t in distinctive]))
            if not anchor_hits:
                warnings.append(f"{label(q)}: question shares no distinctive term with its anchor source")
            # single-source shortcut: another source holds an accepted answer *and* a distinctive
            # question term, so one retrieval might answer the question without the bridge
            for k in sources:
                if k in t_srcs:
                    continue
                if answers_in(q["answers"], nsrc[k]) and any(df[t] <= args.df_max for t in qterms & terms[k]):
                    warnings.append(f"{label(q)}: review: {k} holds an accepted answer and a distinctive question term"
                                    + secret(sorted(t for t in qterms & terms[k] if df[t] <= args.df_max)))
            overlap_rows.append((q["id"], br.get("type"), q.get("direction"), [(t, df[t]) for t in shared],
                                 [(t, df[t]) for t in shared_span], [(t, df[t]) for t in anchor_hits]))

        elif cat == "topic-summary":
            kf = q.get("key_facts") or []
            if not 5 <= len(kf) <= 10:
                errors.append(f"{label(q)}: topic-summary needs 5-10 key facts (has {len(kf)})")
            srcs = {f.get("doc") for f in kf}
            if not 2 <= len(srcs) <= 4:
                errors.append(f"{label(q)}: key facts must come from 2-4 sources (has {len(srcs)})")
            for f in kf:
                if not isinstance(f.get("evidence"), str):
                    errors.append(f"{label(q)}: key-fact evidence must be one string")
                    continue
                check_span(q, f.get("doc"), f["evidence"], "key fact")
                for alt in f.get("alternatives") or []:
                    check_span(q, alt.get("doc"), alt.get("evidence", ""), "key fact alternative")
                if not f.get("answers"):
                    errors.append(f"{label(q)}: key fact without answers")
                    continue
                for ev in gold_spans(f):
                    if not answers_in(f["answers"], norm(ev)):
                        warnings.append(f"{label(q)}: key-fact answers not inside its span" + secret(f["answers"]))
                # an answer key that sits in another key fact's span would credit this fact for that one
                for g in kf:
                    if g is not f and isinstance(g.get("evidence"), str):
                        dup = answers_in(f["answers"], norm(g["evidence"]))
                        if dup:
                            warnings.append(f"{label(q)}: review: key-fact answer key also in another fact's span"
                                            + secret(dup))

        elif cat == "correction":
            for e in q.get("evidence") or []:
                check_span(q, q.get("doc"), e, "new evidence")
            for e in q.get("stale_evidence") or []:
                check_span(q, q.get("stale_doc"), e, "stale evidence")
            new_src, old_src = q.get("doc"), q.get("stale_doc")
            if new_src in order and old_src in order and not order[new_src][0] > order[old_src][0]:
                errors.append(f"{label(q)}: the correction must be learned after the stale source")
            step = q.get("correction_step")
            if new_src in order and (not step or tl_pos.get(step) != order[new_src][0]):
                errors.append(f"{label(q)}: correction_step {step!r} is not the timeline step that learns {new_src}")
            if not q.get("stale"):
                errors.append(f"{label(q)}: correction needs 'stale' values")
            new_ev = norm(" ".join(q.get("evidence") or []))
            old_ev = norm(" ".join(q.get("stale_evidence") or []))
            if not answers_in(q["answers"], new_ev):
                errors.append(f"{label(q)}: no new value inside the new evidence")
            if answers_in(q["answers"], old_ev):
                errors.append(f"{label(q)}: a new value occurs in the stale evidence")
            for s in q.get("stale") or []:
                for k in sources:
                    if k == old_src or not contains(nsrc[k], norm(s)):
                        continue
                    if k == new_src:
                        errors.append(f"{label(q)}: stale value occurs in the correcting source" + secret(s))
                    elif old_src in order and order[k][0] > order[old_src][0]:
                        errors.append(f"{label(q)}: stale value occurs in {k}, learned after the stale source"
                                      + secret(s))
                    else:
                        warnings.append(f"{label(q)}: review: stale value also occurs in {k}" + secret(s))
            if not answers_in(q.get("stale") or [], old_ev):
                errors.append(f"{label(q)}: no stale value inside the stale evidence")

        elif cat == "salience":
            for e in q.get("evidence") or [""]:
                check_span(q, q.get("doc"), e, "important evidence")
            for e in q.get("other_evidence") or [""]:
                check_span(q, q.get("other_doc"), e, "other evidence")
            imp, oth = q.get("doc"), q.get("other_doc")
            if imp in order and not order[imp][1]:
                errors.append(f"{label(q)}: important source {imp} is not learned with important=true")
            if oth in order and order[oth][1]:
                errors.append(f"{label(q)}: other source {oth} is learned with important=true")
            if imp in order and oth in order:
                want = "important-first" if order[imp][0] < order[oth][0] else "plain-first"
                if q.get("order") != want:
                    errors.append(f"{label(q)}: 'order' says {q.get('order')} but the timeline is {want}")
            ie = norm(" ".join(q.get("evidence") or []))
            oe = norm(" ".join(q.get("other_evidence") or []))
            if not answers_in(q["answers"], ie) or answers_in(q["answers"], oe):
                errors.append(f"{label(q)}: important answers must be in the important span only")
            if not answers_in(q.get("other_answers") or [], oe) or answers_in(q.get("other_answers") or [], ie):
                errors.append(f"{label(q)}: other answers must be in the other span only")

        elif cat in ("one-shot", "direct"):
            for e in q.get("evidence") or []:
                check_span(q, q.get("doc"), e)
            if not q.get("evidence"):
                errors.append(f"{label(q)}: needs evidence")
            if cat == "one-shot" and not str(q.get("doc", "")).startswith("note:"):
                errors.append(f"{label(q)}: one-shot evidence must come from a remembered note")
            if not answers_in(q["answers"], norm(" ".join(q.get("evidence") or []))):
                warnings.append(f"{label(q)}: no accepted answer inside the evidence")
            if cat == "one-shot" and q.get("doc") in sources:
                shared = sorted(qterms & terms[q["doc"]])
                para_rows.append((q["id"], shared))
                if len(shared) > 1:
                    warnings.append(f"{label(q)}: paraphrase shares {len(shared)} content words with the note"
                                    + secret(shared))

    for k in sources:
        if k.startswith("docs/") and not used[k]:
            warnings.append(f"source {k} is used by no question")

    print(f"split: {sd}")
    print(f"sources: {sum(1 for k in sources if k.startswith('docs/'))} docs, "
          f"{sum(1 for k in sources if not k.startswith(('docs/', 'note:')))} later files, "
          f"{sum(1 for k in sources if k.startswith('note:'))} notes; timeline steps: {len(timeline)}")
    words = {k: len(norm_tokens(v)) for k, v in sources.items() if k.startswith("docs/")}
    if words:
        print(f"doc words: min {min(words.values())}, max {max(words.values())}, total {sum(words.values())}")
    print(f"questions: {len(qs)}")
    for c in CATEGORIES:
        extra = ""
        if c == "unanswerable":
            sub = Counter(q.get("subtype") for q in qs if q.get("category") == c)
            extra = f"  ({dict(sub)})"
        print(f"  {c:<15} {cat_count.get(c, 0)}{extra}")

    # association overlap summary (always printed as numbers; terms only when not quiet)
    if overlap_rows:
        n_shared = [len(r[3]) for r in overlap_rows]
        max_df_shared = [min((d for _, d in r[3]), default=None) for r in overlap_rows]
        n_dist = sum(1 for r in overlap_rows if any(d <= args.df_max for _, d in r[3]))
        print(f"\nassociation: question vs target source (df = number of the {len(sources)} sources holding the term; "
              f"distinctive = df <= {args.df_max})")
        print(f"  questions with a distinctive shared term: {n_dist}/{len(overlap_rows)}")
        print(f"  shared content terms per question: mean {sum(n_shared)/len(n_shared):.2f}, max {max(n_shared)}; "
              f"rarest shared term df: min {min((m for m in max_df_shared if m is not None), default='-')}")
        bt = Counter(r[1] for r in overlap_rows)
        dr = Counter(r[2] for r in overlap_rows)
        print(f"  bridge types: {dict(bt)}; directions: {dict(dr)}")
        if args.report and not quiet:
            print(f"\n  {'id':<8} {'bridge':<10} {'dir':<8} shared with target source (term:df) | in target span | anchor distinctive")
            for qid, btype, d, shared, span, anc in overlap_rows:
                f = lambda xs: " ".join(f"{t}:{n}" for t, n in xs) or "-"
                print(f"  {qid:<8} {str(btype):<10} {str(d):<8} {f(shared)} | {f(span)} | {f(anc)}")
    if para_rows and args.report and not quiet:
        print("\none-shot: content words shared by question and note")
        for qid, shared in para_rows:
            print(f"  {qid:<8} {' '.join(shared) or '-'}")

    for w in warnings:
        print("WARN ", w)
    for e in errors:
        print("ERROR", e)
    print(f"{len(errors)} errors, {len(warnings)} warnings")
    sys.exit(1 if errors else 0)


if __name__ == "__main__":
    main()
