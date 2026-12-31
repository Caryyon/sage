#!/usr/bin/env python3
"""Fetch the gate-7 corpus: 1,000 ~500-word pages from English Wikipedia (CC BY-SA 4.0).

Titles: the main-namespace links of "Wikipedia:Vital articles/Level 3" (999 articles), in
title order. Each article's plain-text extract (TextExtracts API, one request per article,
~2 requests/s) is split into pages: consecutive runs of sentences, a page ends at the first
sentence end at or after 450 words (hard cap 600 words). The corpus is page 1 of every article
in title order, then page 2 of articles in title order, until 1,000 pages. Each page is written
as <out>/NNNN.txt ("# <title>" line, blank line, page text). A manifest (title, revid, page
number, words, sha256 of the file) is written to stdout as TSV.

Usage: python3 -I fetch_corpus.py OUT_DIR > gate7-corpus.tsv
Only the manifest goes into the repository, never the text.
"""
import json, re, sys, time, hashlib, os, urllib.parse, urllib.request

UA = "sage-perf-bench/0.1 (one-time benchmark corpus fetch)"
API = "https://en.wikipedia.org/w/api.php"
N_PAGES = 1000

def get(params):
    params = dict(params, format="json", formatversion="2", maxlag="5")
    url = API + "?" + urllib.parse.urlencode(params)
    for attempt in range(8):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": UA}), timeout=60) as r:
                d = json.load(r)
            if "error" in d and d["error"].get("code") == "maxlag":
                time.sleep(5); continue
            return d
        except Exception:
            time.sleep(min(60, 5 * 2 ** attempt))
    raise SystemExit(f"failed: {url}")

def pages_of(text):
    sents = re.split(r"(?<=[.!?])\s+", re.sub(r"\n+", " ", re.sub(r"^=+.*?=+$", "", text, flags=re.M)).strip())
    pages, cur, n = [], [], 0
    for s in sents:
        w = len(s.split())
        if cur and n + w > 600:
            pages.append(" ".join(cur)); cur, n = [], 0
        cur.append(s); n += w
        if n >= 450:
            pages.append(" ".join(cur)); cur, n = [], 0
    if n >= 450:
        pages.append(" ".join(cur))
    return pages

def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    d = get({"action": "parse", "page": "Wikipedia:Vital articles/Level 3", "redirects": "1", "prop": "links|revid"})
    titles = sorted(x["title"] for x in d["parse"]["links"] if x["ns"] == 0 and x.get("exists"))
    print(f"# list revid {d['parse'].get('revid')} titles {len(titles)}", file=sys.stderr)
    arts = []
    for t in titles:
        q = get({"action": "query", "prop": "extracts|revisions", "rvprop": "ids", "explaintext": "1",
                 "exsectionformat": "wiki", "titles": t, "redirects": "1"})
        p = q["query"]["pages"][0]
        arts.append((t, p["revisions"][0]["revid"], pages_of(p.get("extract", ""))))
        time.sleep(0.5)
    chosen = [(t, rev, 1, ps[0]) for t, rev, ps in arts if ps]
    for t, rev, ps in arts:
        if len(chosen) >= N_PAGES: break
        if len(ps) > 1: chosen.append((t, rev, 2, ps[1]))
    chosen = chosen[:N_PAGES]
    print("file\ttitle\trevid\tpage\twords\tsha256")
    for i, (t, rev, k, text) in enumerate(chosen):
        name = f"{i:04d}.txt"
        body = f"# {t}\n\n{text}\n".encode()
        open(os.path.join(out, name), "wb").write(body)
        print(f"{name}\t{t}\t{rev}\t{k}\t{len(text.split())}\t{hashlib.sha256(body).hexdigest()}")

if __name__ == "__main__":
    main()
