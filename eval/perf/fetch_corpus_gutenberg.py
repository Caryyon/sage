#!/usr/bin/env python3
"""Fetch the gate-7 corpus (fallback after Wikipedia's API rate-limited the first fetcher):
1,000 ~500-word pages from five public-domain Project Gutenberg books, one download each.

Books, in this order: 30155 (Einstein, Relativity), 1228 (Darwin, On the Origin of Species),
1497 (Plato, The Republic), 2680 (Marcus Aurelius, Meditations), 3300 (Adam Smith, The Wealth
of Nations). The Gutenberg header and footer (outside "*** START OF" / "*** END OF") are
dropped. Pages are split exactly as in fetch_corpus.py: consecutive sentences, a page ends at
the first sentence end at or after 450 words (hard cap 600). Pages are taken book by book until
1,000. Each page is <out>/NNNN.txt ("# <book title>, page <k>" line, blank line, text). A TSV
manifest (file, book id, page, words, sha256 of the file) goes to stdout.

Usage: python3 -I fetch_corpus_gutenberg.py OUT_DIR > gate7-corpus.tsv
"""
import hashlib, os, re, sys, time, urllib.request

UA = "sage-perf-bench/0.1 (one-time benchmark corpus fetch)"
BOOKS = [(30155, "Relativity: The Special and General Theory"), (1228, "On the Origin of Species"),
         (1497, "The Republic"), (2680, "Meditations"), (3300, "The Wealth of Nations")]
N_PAGES = 1000


def pages_of(text):
    sents = re.split(r"(?<=[.!?])\s+", re.sub(r"\s+", " ", text).strip())
    pages, cur, n = [], [], 0
    for s in sents:
        w = len(s.split())
        if cur and n + w > 600:
            pages.append(" ".join(cur)); cur, n = [], 0
        cur.append(s); n += w
        if n >= 450:
            pages.append(" ".join(cur)); cur, n = [], 0
    return pages


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    chosen = []
    for bid, title in BOOKS:
        if len(chosen) >= N_PAGES:
            break
        url = f"https://www.gutenberg.org/cache/epub/{bid}/pg{bid}.txt"
        raw = urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": UA}), timeout=120).read().decode("utf-8", "replace")
        body = re.split(r"\*\*\* ?START OF[^\n]*\n", raw, maxsplit=1)[-1]
        body = re.split(r"\*\*\* ?END OF", body, maxsplit=1)[0]
        for k, p in enumerate(pages_of(body), 1):
            chosen.append((bid, title, k, p))
        time.sleep(2)
    print("file\tbook\tpage\twords\tsha256")
    for i, (bid, title, k, text) in enumerate(chosen[:N_PAGES]):
        name = f"{i:04d}.txt"
        data = f"# {title}, page {k}\n\n{text}\n".encode()
        open(os.path.join(out, name), "wb").write(data)
        print(f"{name}\t{bid}\t{k}\t{len(text.split())}\t{hashlib.sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()
