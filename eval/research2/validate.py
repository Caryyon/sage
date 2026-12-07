#!/usr/bin/env python3
"""Validate a research-v2 split (correction-true, correction-trap, still-true, association,
topic-summary, one-shot, unanswerable). Python 3 stdlib only.

Usage:
  python3 eval/research2/validate.py --split-dir eval/research2/dev [--distractors DIR] [--report]
  python3 eval/research2/validate.py --split-dir ~/sage-eval-sealed/research2-test   # quiet

A split has docs/ (learned first), later/ (files learned by timeline steps), timeline.jsonl
and questions.jsonl; the schema is in eval/research2/README.md.

Errors fail the run (exit 1); warnings are for a human to read. In quiet mode (default under
~/sage-eval-sealed) no question text, span, value or term is printed: only ids, counts and
pass/fail. --no-quiet prints details for the split's author.
"""

import argparse
import json
import os
import re
import sys
from collections import Counter

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
from run_eval import norm, norm_tokens, contains, under  # noqa: E402
from validate_split import extract  # noqa: E402

CATEGORIES = ["correction-true", "correction-trap", "still-true", "association", "topic-summary",
              "one-shot", "unanswerable"]
UNANSWERABLE_SUBTYPES = ("near-miss", "broken-chain", "out-of-domain")
BRIDGE_TYPES = ("same-name", "first-full", "alias", "role", "description")
SEALED_ROOT = os.path.expanduser("~/sage-eval-sealed")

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
    """Light-stemmed content terms; numbers of two or more digits count, single digits don't."""
    return {stem(t) for t in norm_tokens(text) if t not in STOP and len(t) > 1}


def ws(s):
    return re.sub(r"\s+", " ", s or "").strip()


def visible(s):
    """Text as a reader sees it: Markdown emphasis, code and heading markers dropped."""
    s = re.sub(r"[*`]+", "", s or "")
    s = re.sub(r"(?m)^\s*#+\s*", "", s)
    return ws(s)


def paragraphs(raw):
    return [p for p in re.split(r"\n\s*\n", raw) if p.strip()]


def gold_spans(item):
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
    """sources: id -> raw text; order: id -> learn position (0 = corpus); steps: step id -> source id."""
    sources, order, steps = {}, {}, {}
    ddir = os.path.join(sd, "docs")
    for name in sorted(os.listdir(ddir)):
        p = os.path.join(ddir, name)
        if os.path.isfile(p):
            sources["docs/" + name] = extract(p)
            order["docs/" + name] = 0
    timeline = load_jsonl(os.path.join(sd, "timeline.jsonl"), errors)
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
            sid = "note:" + tid
            sources[sid] = st.get("text", "")
        elif act == "learn":
            rel = st.get("path", "")
            p = os.path.join(sd, rel)
            if not os.path.isfile(p):
                errors.append(f"timeline {tid}: no such file {rel}")
                continue
            if rel.startswith("docs/"):
                errors.append(f"timeline {tid}: learn steps must not re-learn docs/ (use later/)")
            if rel in sources:
                errors.append(f"timeline {tid}: {rel} is learned twice")
            sid = rel
            sources[sid] = extract(p)
        else:
            errors.append(f"timeline {tid}: unknown action {act!r}")
            continue
        order[sid] = i
        steps[tid] = sid
    later = os.path.join(sd, "later")
    if os.path.isdir(later):
        for name in sorted(os.listdir(later)):
            if "later/" + name not in sources:
                errors.append(f"later/{name} is not learned by any timeline step")
    return sources, order, steps, timeline


def main():
    ap = argparse.ArgumentParser(description="validate a research-v2 split")
    ap.add_argument("--split-dir", required=True)
    ap.add_argument("--distractors", help="dir of .txt books; spans must not occur in them")
    ap.add_argument("--df-max", type=int, default=5,
                    help="a question term shared with the target source is 'distinctive' if it occurs in "
                         "at most this many sources (default 5)")
    ap.add_argument("--other-split", action="append", default=[],
                    help="another split dir (or a dir of documents) to check for shared names (repeatable)")
    ap.add_argument("--quiet", action="store_true")
    ap.add_argument("--no-quiet", action="store_true", help="print details even for a sealed split (its author only)")
    ap.add_argument("--report", action="store_true", help="print the association term-overlap table")
    args = ap.parse_args()
    sd = os.path.realpath(args.split_dir)
    quiet = args.quiet or (under(sd, SEALED_ROOT) and not args.no_quiet)
    errors, warnings = [], []

    def label(q):
        return q.get("id", "?") if quiet else f"{q.get('id')} ({q.get('question', '')[:60]!r})"

    def secret(s):
        return "" if quiet else f": {s!r}"

    sources, order, steps, timeline = load_split(sd, errors)
    nsrc = {k: norm(v) for k, v in sources.items()}
    wsrc = {k: visible(v) for k, v in sources.items()}
    terms = {k: content_terms(v) for k, v in sources.items()}
    df = Counter(t for k in terms for t in terms[k])
    books = {}
    if args.distractors:
        for name in sorted(os.listdir(args.distractors)):
            if name.endswith(".txt"):
                with open(os.path.join(args.distractors, name), encoding="utf-8", errors="replace") as f:
                    books["distractors/" + name] = norm(f.read())
    used = Counter()

    def check_span(q, src, span, what="evidence", allowed=None):
        """span must be verbatim in src and occur (normalised) exactly once in each of the allowed
        sources (default: src alone; a hop or key fact allows its alternatives' sources too) and
        nowhere else in the split or the distractors."""
        if not isinstance(span, str) or not span:
            errors.append(f"{label(q)}: {what} span missing or not a string")
            return
        if src not in sources:
            errors.append(f"{label(q)}: {what} source {src} not in split")
            return
        used[src] += 1
        n = len(norm_tokens(span))
        if n < 4 or n > 30:
            warnings.append(f"{label(q)}: {what} span has {n} tokens")
        if visible(span) not in wsrc[src]:
            errors.append(f"{label(q)}: {what} span not verbatim in {src}" + secret(span))
        s = norm(span)
        count, where = 0, []
        for k, t in nsrc.items():
            c = (" " + t + " ").count(" " + s + " ")
            if c:
                where.append(k)
                count += c
        for k, t in books.items():
            if contains(t, s):
                where.append(k)
                count += 1
        want = sorted(set(allowed or [src]))
        if sorted(where) != want or count != len(want):
            errors.append(f"{label(q)}: {what} span occurs {count}x in {where or 'nothing'} (want once in each of {want})"
                          + secret(span))

    def answers_in(answers, text_norm):
        return [a for a in answers if contains(text_norm, norm(a))]

    def para_of(src, span):
        """The paragraph of src (split on blank lines) holding the span, or None."""
        for p in paragraphs(sources.get(src, "")):
            if contains(norm(p), norm(span)):
                return p
        return None

    def lists_of_str(q, fields):
        bad = [f for f in fields if f in q and not (isinstance(q[f], list) and all(isinstance(x, str) for x in q[f]))]
        if bad:
            errors.append(f"{label(q)}: fields must be lists of strings: {bad}")
        return not bad

    qs = load_jsonl(os.path.join(sd, "questions.jsonl"), errors)
    byid = {}
    for q in qs:
        if q.get("id") in byid:
            errors.append(f"duplicate id {q.get('id')}")
        byid[q.get("id")] = q
    cat_count = Counter()
    overlap_rows, para_rows = [], []
    stale_docs = {q.get("stale_doc") for q in qs if q.get("category") == "correction-true"}

    for q in qs:
        cat = q.get("category")
        cat_count[cat] += 1
        for fld in ("id", "question", "category", "answerable", "answers"):
            if fld not in q:
                errors.append(f"{label(q)}: missing field {fld}")
        if cat not in CATEGORIES:
            errors.append(f"{label(q)}: unknown category {cat}")
            continue
        qterms = content_terms(q.get("question", ""))

        if cat == "unanswerable":
            if q.get("answerable") or q.get("answers") or q.get("evidence"):
                errors.append(f"{label(q)}: unanswerable needs answerable=false and no answers/evidence")
            st = q.get("subtype")
            if st not in UNANSWERABLE_SUBTYPES:
                errors.append(f"{label(q)}: unanswerable subtype must be one of {UNANSWERABLE_SUBTYPES}")
            probe = q.get("probe") or {}
            ents = [e.lower() for e in probe.get("entity") or []]
            attrs = [a.lower() for a in probe.get("attribute") or []]
            if not attrs:
                errors.append(f"{label(q)}: unanswerable needs probe.attribute terms")
            for k, raw in sources.items():
                for para in paragraphs(raw):
                    pl = para.lower()
                    if st != "out-of-domain":
                        hit = [a for a in attrs if re.search(r"\b" + re.escape(a), pl)]
                        if ents and any(re.search(r"\b" + re.escape(e), pl) for e in ents) and hit:
                            warnings.append(f"{label(q)}: review: probe co-occurs in {k}"
                                            + ("" if quiet else f" (attribute {hit}): {ws(para)[:160]!r}"))
                    elif any(re.search(r"\b" + re.escape(a) + r"\b", pl) for a in attrs):
                        errors.append(f"{label(q)}: out-of-domain term occurs in {k}")
            continue

        if not q.get("answerable") or (cat != "topic-summary" and not q.get("answers")):
            errors.append(f"{label(q)}: answerable question needs answerable=true and answers")
            continue
        if not lists_of_str(q, ("evidence", "answers", "stale", "stale_evidence", "trap_values", "trap_evidence")):
            continue

        if cat == "correction-true":
            new_src, old_src = q.get("doc"), q.get("stale_doc")
            for e in q.get("evidence") or []:
                check_span(q, new_src, e, "new evidence")
            for e in q.get("stale_evidence") or []:
                check_span(q, old_src, e, "stale evidence")
            if not q.get("evidence") or not q.get("stale_evidence") or not q.get("stale"):
                errors.append(f"{label(q)}: needs evidence, stale_evidence and stale values")
                continue
            if new_src in order and old_src in order and not order[new_src] > order[old_src]:
                errors.append(f"{label(q)}: the correction must be learned after the stale source")
            if steps.get(q.get("correction_step")) != new_src:
                errors.append(f"{label(q)}: correction_step {q.get('correction_step')!r} is not the step learning {new_src}")
            new_ev = norm(" ".join(q["evidence"]))
            old_ev = norm(" ".join(q["stale_evidence"]))
            if not answers_in(q["answers"], new_ev):
                errors.append(f"{label(q)}: no new value inside the new evidence")
            if answers_in(q["answers"], old_ev):
                errors.append(f"{label(q)}: a new value occurs in the stale evidence")
            if not answers_in(q["stale"], old_ev):
                errors.append(f"{label(q)}: no stale value inside the stale evidence")
            if answers_in(q["stale"], new_ev):
                errors.append(f"{label(q)}: a stale value occurs in the new evidence")
            if new_src in nsrc and answers_in(q["answers"], nsrc.get(old_src, "")):
                errors.append(f"{label(q)}: a new value occurs in the stale source")
            if new_src in nsrc:
                st_in_new = answers_in(q["stale"], nsrc[new_src])
                if st_in_new and not q.get("restates_stale"):
                    errors.append(f"{label(q)}: stale value occurs in the correcting source" + secret(st_in_new))
                if q.get("restates_stale") and not st_in_new:
                    errors.append(f"{label(q)}: restates_stale is set but the correcting source doesn't name the old value")
            for k in sources:
                if k in (old_src, new_src):
                    continue
                if answers_in(q["stale"], nsrc[k]) and order.get(k, 0) > order.get(old_src, 0):
                    warnings.append(f"{label(q)}: review: stale value also occurs in {k}, learned later")
            if q.get("wording") not in ("cue", "no-cue", "edition", "implied", "retired"):
                errors.append(f"{label(q)}: wording must be cue, no-cue, edition, implied or retired")
            if not q.get("value_type"):
                errors.append(f"{label(q)}: needs value_type")

        elif cat == "correction-trap":
            orig, tsrc = q.get("doc"), q.get("trap_doc")
            for e in q.get("evidence") or []:
                check_span(q, orig, e, "original evidence")
            for e in q.get("trap_evidence") or []:
                check_span(q, tsrc, e, "trap evidence")
            if not q.get("evidence") or not q.get("trap_evidence") or not q.get("trap_values"):
                errors.append(f"{label(q)}: needs evidence, trap_evidence and trap_values")
                continue
            if orig in order and tsrc in order and not order[tsrc] > order[orig]:
                errors.append(f"{label(q)}: the trap must be learned after the original source")
            if steps.get(q.get("trap_step")) != tsrc:
                errors.append(f"{label(q)}: trap_step {q.get('trap_step')!r} is not the step learning {tsrc}")
            oev, tev = norm(" ".join(q["evidence"])), norm(" ".join(q["trap_evidence"]))
            if not answers_in(q["answers"], oev):
                errors.append(f"{label(q)}: no original value inside the original evidence")
            if not answers_in(q["trap_values"], tev):
                errors.append(f"{label(q)}: no trap value inside the trap evidence")
            if answers_in(q["answers"], tev) or (tsrc in nsrc and answers_in(q["answers"], nsrc[tsrc])):
                errors.append(f"{label(q)}: the original value occurs in the trap source (it could answer the question)")
            if answers_in(q["trap_values"], oev):
                errors.append(f"{label(q)}: a trap value occurs in the original evidence")
            if {norm(a) for a in q["answers"]} & {norm(v) for v in q["trap_values"]}:
                errors.append(f"{label(q)}: answers and trap values overlap")
            # a trap must be the *only* later change near the original: if a correction-true question's
            # stale statement lives in the same document, a mark on the original passage could be right
            if orig in stale_docs:
                errors.append(f"{label(q)}: the original document {orig} also holds a corrected statement")
            if not q.get("trap_type"):
                errors.append(f"{label(q)}: needs trap_type")

        elif cat == "still-true":
            src = q.get("doc")
            for e in q.get("evidence") or []:
                check_span(q, src, e, "evidence")
            c = byid.get(q.get("corrected_by"))
            if not c or c.get("category") != "correction-true":
                errors.append(f"{label(q)}: corrected_by must name a correction-true question")
                continue
            if c.get("stale_doc") != src:
                errors.append(f"{label(q)}: evidence must be in the corrected question's stale source {c.get('stale_doc')}")
            for e in q.get("evidence") or []:
                p = para_of(src, e)
                if p is None or not any(contains(norm(p), norm(s)) for s in c.get("stale_evidence") or []):
                    errors.append(f"{label(q)}: evidence is not in the same paragraph as {c.get('id')}'s stale statement")
            ev = norm(" ".join(q.get("evidence") or []))
            if not answers_in(q["answers"], ev):
                errors.append(f"{label(q)}: no accepted answer inside the evidence")
            if c.get("doc") in nsrc and answers_in(q["answers"], nsrc[c["doc"]]):
                errors.append(f"{label(q)}: an accepted answer occurs in the correcting source (it could answer alone)")
            if answers_in(q["answers"], norm(" ".join(c.get("stale") or []))) or \
                    answers_in(c.get("stale") or [], norm(" ".join(q["answers"]))):
                errors.append(f"{label(q)}: answers overlap the corrected (stale) values")

        elif cat == "association":
            hops = q.get("hops") or []
            roles = [h.get("role") for h in hops]
            if len(hops) != 2 or roles.count("anchor") != 1 or roles.count("target") != 1:
                errors.append(f"{label(q)}: needs exactly one anchor and one target hop")
                continue
            for h in hops:
                allowed = [h.get("doc")] + [a.get("doc") for a in h.get("alternatives") or []
                                            if a.get("evidence") == h.get("evidence")]
                check_span(q, h.get("doc"), h.get("evidence"), f"hop[{h.get('role')}]", allowed)
                for alt in h.get("alternatives") or []:
                    check_span(q, alt.get("doc"), alt.get("evidence", ""), f"hop[{h.get('role')}] alternative",
                               allowed if alt.get("evidence") == h.get("evidence") else None)
            anchor = next(h for h in hops if h["role"] == "anchor")
            target = next(h for h in hops if h["role"] == "target")
            a_srcs = [anchor.get("doc")] + [x.get("doc") for x in anchor.get("alternatives") or []]
            t_srcs = [target.get("doc")] + [x.get("doc") for x in target.get("alternatives") or []]
            a_srcs = [s for s in dict.fromkeys(a_srcs) if s in sources]
            t_srcs = [s for s in dict.fromkeys(t_srcs) if s in sources]
            if not a_srcs or not t_srcs:
                continue
            if set(a_srcs) & set(t_srcs):
                errors.append(f"{label(q)}: an anchor span and a target span share a source")
            for s in a_srcs:
                leak = answers_in(q["answers"], nsrc[s])
                if leak:
                    errors.append(f"{label(q)}: accepted answer occurs in the anchor source {s}" + secret(leak))
            for h in [target] + list(target.get("alternatives") or []):
                s = h.get("doc")
                if s not in sources:
                    continue
                if not answers_in(q["answers"], nsrc[s]):
                    errors.append(f"{label(q)}: no accepted answer occurs in the target source {s}")
                elif not answers_in(q["answers"], norm(h.get("evidence", ""))):
                    warnings.append(f"{label(q)}: accepted answer is in the target source {s} but not in its span")
            br = q.get("bridge") or {}
            if br.get("type") not in BRIDGE_TYPES:
                errors.append(f"{label(q)}: bridge type must be one of {BRIDGE_TYPES}")
            af, tf = br.get("anchor_form", ""), br.get("target_form", "")
            if not af or not contains(nsrc[a_srcs[0]], norm(af)):
                errors.append(f"{label(q)}: bridge anchor form missing from the anchor source" + secret(af))
            if not tf or not contains(nsrc[t_srcs[0]], norm(tf)):
                errors.append(f"{label(q)}: bridge target form missing from the target source" + secret(tf))
            if tf and content_terms(tf) & qterms - content_terms(af):
                errors.append(f"{label(q)}: the question contains the bridge's target form"
                              + secret(sorted(content_terms(tf) & qterms)))
            t_terms = set().union(*(terms[s] for s in t_srcs))
            shared = sorted(qterms & t_terms)
            distinctive = [t for t in shared if df[t] <= args.df_max]
            if distinctive:
                errors.append(f"{label(q)}: question shares distinctive term(s) with the target source(s)"
                              + secret([(t, df[t]) for t in distinctive]))
            anchor_hits = sorted(t for t in qterms & terms[a_srcs[0]] if df[t] <= args.df_max)
            if not anchor_hits:
                warnings.append(f"{label(q)}: question shares no distinctive term with its anchor source")
            for k in sources:
                if k in t_srcs:
                    continue
                if answers_in(q["answers"], nsrc[k]) and any(df[t] <= args.df_max for t in qterms & terms[k]):
                    warnings.append(f"{label(q)}: review: {k} holds an accepted answer and a distinctive question term"
                                    + secret(sorted(t for t in qterms & terms[k] if df[t] <= args.df_max)))
            overlap_rows.append((q["id"], br.get("type"), [(t, df[t]) for t in shared],
                                 [(t, df[t]) for t in anchor_hits]))

        elif cat == "topic-summary":
            kf = q.get("key_facts") or []
            if not 5 <= len(kf) <= 10:
                errors.append(f"{label(q)}: topic-summary needs 5-10 key facts (has {len(kf)})")
            srcs = {f.get("doc") for f in kf}
            if not 2 <= len(srcs) <= 4:
                errors.append(f"{label(q)}: key facts must come from 2-4 sources (has {len(srcs)})")
            corrected = set()
            for c in qs:
                if c.get("category") == "correction-true":
                    corrected |= {norm(s) for s in c.get("stale_evidence") or []}
            for f in kf:
                allowed = [f.get("doc")] + [a.get("doc") for a in f.get("alternatives") or []
                                            if a.get("evidence") == f.get("evidence")]
                check_span(q, f.get("doc"), f.get("evidence"), "key fact", allowed)
                for alt in f.get("alternatives") or []:
                    check_span(q, alt.get("doc"), alt.get("evidence", ""), "key fact alternative",
                               allowed if alt.get("evidence") == f.get("evidence") else None)
                if not f.get("answers"):
                    errors.append(f"{label(q)}: key fact without answers")
                    continue
                for ev in gold_spans(f):
                    if not answers_in(f["answers"], norm(ev)):
                        warnings.append(f"{label(q)}: key-fact answers not inside its span" + secret(f["answers"]))
                if any(contains(norm(f.get("evidence", "")), s) or contains(s, norm(f.get("evidence", "")))
                       for s in corrected):
                    errors.append(f"{label(q)}: a key fact overlaps a corrected (stale) statement")

        elif cat == "one-shot":
            for e in q.get("evidence") or []:
                check_span(q, q.get("doc"), e)
            if not str(q.get("doc", "")).startswith("note:"):
                errors.append(f"{label(q)}: one-shot evidence must come from a remembered note")
            if not answers_in(q["answers"], norm(" ".join(q.get("evidence") or []))):
                errors.append(f"{label(q)}: no accepted answer inside the evidence")
            if q.get("doc") in sources:
                shared = sorted(qterms & terms[q["doc"]])
                para_rows.append((q["id"], shared))
                if len(shared) > 1:
                    warnings.append(f"{label(q)}: paraphrase shares {len(shared)} content words with the note"
                                    + secret(shared))

    for k in sources:
        if k.startswith("docs/") and not used[k]:
            warnings.append(f"source {k} is used by no question")

    # names shared with other splits (capitalised words that are not sentence-initial common words)
    other_rows = []
    for od in args.other_split:
        od = os.path.realpath(od)
        if under(od, SEALED_ROOT) and not under(sd, SEALED_ROOT) and not args.no_quiet:
            pass  # comparing a dev split against a sealed one: print counts only
        texts = []
        for root, _dirs, files in os.walk(od):
            for name in files:
                if name.endswith((".md", ".txt", ".jsonl")) and "results" not in root:
                    texts.append(extract(os.path.join(root, name)) if not name.endswith(".jsonl")
                                 else open(os.path.join(root, name), encoding="utf-8").read())
        mine = set(re.findall(r"\b[A-Z][a-z]{2,}\b", " ".join(sources.values())))
        theirs = set(re.findall(r"\b[A-Z][a-z]{2,}\b", " ".join(texts)))
        common = sorted(mine & theirs)
        lower_common = {w for w in common if w.lower() in norm(" ".join(sources.values())).split()}
        other_rows.append((od, len(common), common, lower_common))

    print(f"split: {sd}")
    print(f"sources: {sum(1 for k in sources if k.startswith('docs/'))} docs, "
          f"{sum(1 for k in sources if k.startswith('later/'))} later files, "
          f"{sum(1 for k in sources if k.startswith('note:'))} notes; timeline steps: {len(timeline)}")
    words = {k: len(norm_tokens(v)) for k, v in sources.items() if k.startswith("docs/")}
    if words:
        print(f"doc words: min {min(words.values())}, max {max(words.values())}, total {sum(words.values())}")
    print(f"questions: {len(qs)}")
    for c in CATEGORIES:
        extra = ""
        if c == "unanswerable":
            extra = f"  {dict(Counter(q.get('subtype') for q in qs if q.get('category') == c))}"
        elif c == "correction-true":
            extra = (f"  wording {dict(Counter(q.get('wording') for q in qs if q.get('category') == c))}; "
                     f"learned as notes {sum(1 for q in qs if q.get('category') == c and str(q.get('doc')).startswith('note:'))}")
        elif c == "correction-trap":
            extra = f"  types {dict(Counter(q.get('trap_type') for q in qs if q.get('category') == c))}"
        print(f"  {c:<16} {cat_count.get(c, 0)}{extra}")
    if overlap_rows:
        n_shared = [len(r[2]) for r in overlap_rows]
        rarest = [min((d for _, d in r[2]), default=None) for r in overlap_rows]
        print(f"\nassociation: question vs target source (df = number of the {len(sources)} sources holding "
              f"the term; distinctive = df <= {args.df_max})")
        print(f"  questions with a distinctive shared term: "
              f"{sum(1 for r in overlap_rows if any(d <= args.df_max for _, d in r[2]))}/{len(overlap_rows)}")
        print(f"  shared content terms per question: mean {sum(n_shared) / len(n_shared):.2f}, max {max(n_shared)}; "
              f"rarest shared term df: min {min((m for m in rarest if m is not None), default='-')}")
        print(f"  bridge types: {dict(Counter(r[1] for r in overlap_rows))}")
        if args.report and not quiet:
            print(f"\n  {'id':<6} {'bridge':<12} shared with target source (term:df) | anchor distinctive")
            for qid, bt, shared, anc in overlap_rows:
                f = lambda xs: " ".join(f"{t}:{n}" for t, n in xs) or "-"
                print(f"  {qid:<6} {str(bt):<12} {f(shared)} | {f(anc)}")
    if para_rows and args.report and not quiet:
        print("\none-shot: content words shared by question and note")
        for qid, shared in para_rows:
            print(f"  {qid:<6} {' '.join(shared) or '-'}")
    for od, n, common, low in other_rows:
        print(f"\nshared capitalised words with {od}: {n}" + ("" if quiet else f": {common}"))

    for w in warnings:
        print("WARN ", w)
    for e in errors:
        print("ERROR", e)
    print(f"{len(errors)} errors, {len(warnings)} warnings")
    sys.exit(1 if errors else 0)


if __name__ == "__main__":
    main()
