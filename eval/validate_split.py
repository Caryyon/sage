#!/usr/bin/env python3
"""Validate an eval split: schema, evidence spans, uniqueness, relearn setup.

Usage:
  python3 eval/validate_split.py --split-dir eval/dev [--distractors ~/.sage/corpus] [--quiet]

Checks (errors fail the run, warnings don't):
  - every line is valid JSON with the required fields; ids unique; known category
  - answerable questions have answers + evidence + an existing doc;
    unanswerable ones have neither
  - every evidence span occurs (after the harness's normalisation) in the text a
    reader would extract from its doc -- raw text for .md/.txt, visible text for
    .html, pdftotext output for .pdf -- and in NO other doc of the split (nor in
    any distractor book, when --distractors is given)
  - for a doc with versions/, spans must occur in the final (v2) text; relearn
    spans must not occur in v1; each 'stale' value must occur in v1 but not v2
  - at least one accepted answer appears inside an evidence span (warning)
  - book-detail spans occur in exactly one distractor book (when --distractors)
Prints counts per category and per doc format, and words per doc.
"""

import argparse
import json
import os
import re
import subprocess
import sys
from collections import Counter, defaultdict
from html.parser import HTMLParser

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from run_eval import CATEGORIES, UNANSWERABLE, norm, norm_tokens, contains, under  # noqa: E402

BLOCK = {"p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "ul", "ol", "tr", "td", "th",
         "br", "section", "article", "main", "header", "footer", "nav", "table", "pre", "blockquote"}


class Visible(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.out = []
        self.skip = 0

    def handle_starttag(self, tag, attrs):
        if tag in ("script", "style", "head", "noscript"):
            self.skip += 1
        if tag in BLOCK:
            self.out.append("\n")

    def handle_endtag(self, tag):
        if tag in ("script", "style", "head", "noscript"):
            self.skip = max(0, self.skip - 1)
        if tag in BLOCK:
            self.out.append("\n")

    def handle_data(self, data):
        if not self.skip:
            self.out.append(data)


def extract(path):
    ext = os.path.splitext(path)[1].lower()
    if ext in (".html", ".htm"):
        p = Visible()
        p.feed(open(path, encoding="utf-8").read())
        return "".join(p.out)
    if ext == ".pdf":
        r = subprocess.run(["pdftotext", path, "-"], capture_output=True, text=True)
        if r.returncode != 0:
            raise SystemExit(f"pdftotext failed on {path}: {r.stderr}")
        return r.stdout
    return open(path, encoding="utf-8", errors="replace").read()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--split-dir", required=True)
    ap.add_argument("--distractors")
    ap.add_argument("--quiet", action="store_true", help="don't print question text or spans")
    args = ap.parse_args()
    sd = os.path.realpath(args.split_dir)
    quiet = args.quiet or under(sd, os.path.expanduser("~/sage-eval-sealed"))
    errors, warnings = [], []

    def label(q):
        return q.get("id", "?") if quiet else f"{q.get('id')} ({q.get('question', '')[:60]!r})"

    docs_dir = os.path.join(sd, "docs")
    final, v1 = {}, {}
    words = {}
    for name in sorted(os.listdir(docs_dir)):
        t = extract(os.path.join(docs_dir, name))
        final["docs/" + name] = norm(t)
        words["docs/" + name] = len(norm_tokens(t))
    vdir = os.path.join(sd, "versions")
    versions = {}
    if os.path.isdir(vdir):
        for name in sorted(os.listdir(vdir)):
            m = re.match(r"^(.*)\.v(\d+)(\.[^.]+)$", name)
            if not m:
                errors.append(f"versions/{name}: name must be <stem>.v<N><ext>")
                continue
            key = "docs/" + m.group(1) + m.group(3)
            if key not in final:
                errors.append(f"versions/{name}: no matching {key}")
                continue
            v1[key] = final[key]
            final[key] = norm(extract(os.path.join(vdir, name)))
            versions[key] = name
            words["versions/" + name] = len(final[key].split())

    books = {}
    if args.distractors:
        for name in sorted(os.listdir(args.distractors)):
            if name.endswith(".txt"):
                books["distractors/" + name] = norm(open(os.path.join(args.distractors, name), encoding="utf-8").read())

    qs = []
    with open(os.path.join(sd, "questions.jsonl"), encoding="utf-8") as f:
        for ln, line in enumerate(f, 1):
            if line.strip():
                try:
                    qs.append(json.loads(line))
                except json.JSONDecodeError as e:
                    errors.append(f"line {ln}: {e}")
    ids = Counter(q.get("id") for q in qs)
    for i, c in ids.items():
        if c > 1:
            errors.append(f"duplicate id {i}")

    cat_count = Counter()
    doc_q = Counter()
    for q in qs:
        for fld in ("id", "question", "category", "answerable", "answers", "evidence", "doc", "notes"):
            if fld not in q:
                errors.append(f"{label(q)}: missing field {fld}")
        cat = q.get("category")
        cat_count[cat] += 1
        if cat not in CATEGORIES:
            errors.append(f"{label(q)}: unknown category {cat}")
        if cat in UNANSWERABLE:
            if q.get("answerable") or q.get("answers") or q.get("evidence"):
                errors.append(f"{label(q)}: unanswerable question must have answerable=false, no answers/evidence")
            continue
        if not q.get("answerable") or not q.get("answers") or not q.get("evidence"):
            errors.append(f"{label(q)}: answerable question needs answers and evidence")
            continue
        doc = q.get("doc")
        doc_q[doc] += 1
        spans = [norm(e) for e in q["evidence"]]
        for e, s in zip(q["evidence"], spans):
            n = len(s.split())
            if n < 4 or n > 30:
                warnings.append(f"{label(q)}: evidence span has {n} tokens")
        if cat == "book-detail":
            if not books:
                continue
            if doc not in books:
                errors.append(f"{label(q)}: book {doc} not in distractors")
                continue
            for s in spans:
                where = [k for k, t in books.items() if contains(t, s)]
                where += [k for k, t in final.items() if contains(t, s)]
                if where != [doc]:
                    errors.append(f"{label(q)}: span found in {where or 'nothing'} (want only {doc})"
                                  + ("" if quiet else f": {s!r}"))
        else:
            if doc not in final:
                errors.append(f"{label(q)}: doc {doc} does not exist")
                continue
            for s in spans:
                where = [k for k, t in final.items() if contains(t, s)]
                # in a --scaled run a book chunk containing the span would score as a hit
                where += [k for k, t in books.items() if contains(t, s)]
                if where != [doc]:
                    errors.append(f"{label(q)}: span found in {where or 'nothing'} (want only {doc})"
                                  + ("" if quiet else f": {s!r}"))
                if cat == "relearn":
                    if doc not in v1:
                        errors.append(f"{label(q)}: relearn question on a doc without versions/")
                    elif contains(v1[doc], s):
                        errors.append(f"{label(q)}: relearn span also present in v1")
            if cat == "relearn":
                if not q.get("stale"):
                    errors.append(f"{label(q)}: relearn question needs a 'stale' list (v1 values)")
                for st in q.get("stale") or []:
                    sn = norm(st)
                    if doc in v1 and not contains(v1[doc], sn):
                        errors.append(f"{label(q)}: stale value not in v1")
                    if contains(final.get(doc, ""), sn):
                        errors.append(f"{label(q)}: stale value still present in v2")
        ans_in_ev = any(contains(s, norm(a)) for a in q["answers"] for s in spans)
        if not ans_in_ev:
            warnings.append(f"{label(q)}: no accepted answer occurs inside the evidence")

    fmt = Counter(os.path.splitext(k)[1] for k in final)
    print(f"split: {sd}")
    print(f"questions: {len(qs)}")
    for c in CATEGORIES:
        print(f"  {c:<15} {cat_count.get(c, 0)}")
    print(f"docs: {len(final)}  formats: {dict(fmt)}  versions: {list(versions.values())}")
    for k in sorted(words):
        print(f"  {k:<55} {words[k]:>5} words  {doc_q.get(k, 0):>2} questions")
    for w in warnings:
        print("WARN ", w)
    for e in errors:
        print("ERROR", e)
    print(f"{len(errors)} errors, {len(warnings)} warnings")
    sys.exit(1 if errors else 0)


if __name__ == "__main__":
    main()
