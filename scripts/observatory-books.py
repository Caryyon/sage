#!/usr/bin/env python3
"""Candidates for the Observatory's reading list (data/observatory/feed.txt).

    python3 -I scripts/observatory-books.py data/observatory/feed.txt > candidates.tsv

Lists Project Gutenberg's best-known works not yet on the reading list, most downloaded first:
1. Gutenberg's own catalogue (https://www.gutenberg.org/cache/epub/feeds/pg_catalog.csv.gz, one
   download): each ebook's type, language, title and authors.
2. Its top-100 page (/browse/scores/top) and the curated bookshelves in SHELVES, each sorted by
   downloads (/ebooks/bookshelf/<n>?sort_order=downloads, PAGES pages of 25): the candidates, with
   their download counts and the shelves that list them.
3. Kept: English Text ebooks, not on the reading list, whose catalogue entry has no copyright
   note (Gutenberg's own criterion: public domain in the USA), with a work whose main title isn't
   already on the list (other editions and translations of listed works left out).
4. Each kept ebook is looked up on Wikidata (P2034 Project Gutenberg ebook ID, an edition followed
   to its work by P629): the work's English Wikipedia article, if it has one (a well-known work
   does), is listed; and its plain-text file (/cache/epub/<id>/pg<id>.txt, what the Observatory
   downloads) is checked to exist with a HEAD request: an ebook without one (LaTeX, HTML or PDF
   only) is left out, as the feed could never learn it.
The final choice is made by hand from this list (later volumes, periodicals, reference works,
explicit or demeaning titles left out) and appended to feed.txt in its section's format.
One request at a time, a pause between, the Observatory's generic User-Agent; /ebooks/search
(the one path Gutenberg's robots.txt disallows) is never used.
"""
import csv
import gzip
import json
import io
import re
import sys
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request

UA = "SAGE-observatory/0.7 (+https://whatssage.ai/live)"
PG = "https://www.gutenberg.org"
PAUSE = 2.0
PAGES = 2
# Bookshelf ids (https://www.gutenberg.org/ebooks/bookshelf/): literature, the classics, and the
# kinds of non-fiction visitors ask about.
SHELVES = {
    13: "Best Books Ever", 40: "Harvard Classics", 24: "Classical Antiquity", 422: "Banned (ALA)",
    336: "Banned (Haight)", 159: "Bestsellers 1895-1923", 49: "Movie Books", 68: "Science Fiction",
    62: "Precursors of SF", 30: "Detective Fiction", 51: "Mystery Fiction", 39: "Gothic Fiction",
    42: "Horror", 36: "Fantasy", 20: "Children's Literature", 18: "Children's Fiction",
    216: "Children's Myths", 82: "Adventure", 58: "Pirates", 77: "Western", 41: "Historical Fiction",
    412: "Romantic Fiction", 411: "General Fiction", 69: "Short Stories", 44: "Humor", 59: "Plays",
    60: "Poetry", 52: "Mythology", 37: "Folklore", 160: "Arthurian Legends", 57: "Philosophy",
    64: "Psychology", 61: "Politics", 134: "Sociology", 16: "Biographies", 75: "Travel",
    80: "Women's Travel Journals", 106: "Science", 101: "Astronomy", 102: "Mathematics",
    54: "Natural History", 201: "Biology", 141: "US Civil War", 196: "American Revolutionary War",
    142: "World War I", 70: "Slavery", 6: "African American Writers", 72: "Suffrage",
    53: "Native America", 119: "Christianity", 116: "Buddhism", 125: "Hinduism", 126: "Islam",
    128: "Judaism", 7: "Anarchism", 136: "United States", 76: "United Kingdom", 50: "Music",
    11: "Art", 10: "Architecture", 9: "Archaeology", 8: "Anthropology", 48: "Medicine",
    143: "Technology", 74: "Transportation", 419: "Cookbooks and Cooking",
}


def get(url):
    return get_req(urllib.request.Request(url, headers={"User-Agent": UA}))


def get_req(req):
    time.sleep(PAUSE)
    for attempt in range(4):
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                return r.read()
        except Exception as e:  # noqa: BLE001
            if attempt == 3:
                raise
            print(f"retry after {e}", file=sys.stderr)
            time.sleep(30 * (attempt + 1))


def has_text(i):
    """Whether the plain-text file the Observatory downloads exists."""
    time.sleep(PAUSE)
    req = urllib.request.Request(f"{PG}/cache/epub/{i}/pg{i}.txt", method="HEAD", headers={"User-Agent": UA})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return r.status == 200
    except urllib.error.HTTPError as e:
        if e.code in (404, 410):
            return False
        raise


def articles(ids):
    """Gutenberg id -> the work's English Wikipedia article (Wikidata), for the ids that have one."""
    out = {}
    ids = list(ids)
    for i in range(0, len(ids), 60):
        values = " ".join(f'"{g}"' for g in ids[i:i + 60])
        enwiki = "schema:isPartOf <https://en.wikipedia.org/> ; schema:name"
        sparql = f"""SELECT ?gid ?art ?wart WHERE {{
  VALUES ?gid {{ {values} }}
  ?ed wdt:P2034 ?gid .
  OPTIONAL {{ ?l1 schema:about ?ed ; {enwiki} ?art . }}
  OPTIONAL {{ ?ed wdt:P629 ?w . ?l2 schema:about ?w ; {enwiki} ?wart . }}
}}"""
        data = urllib.parse.urlencode({"query": sparql, "format": "json"}).encode()
        req = urllib.request.Request("https://query.wikidata.org/sparql", data=data, headers={"User-Agent": UA, "Accept": "application/json"})
        res = json.loads(get_req(req).decode("utf-8"))
        for b in res["results"]["bindings"]:
            a = b.get("wart", b.get("art"))
            if a:
                out.setdefault(int(b["gid"]["value"]), a["value"])
    return out


def enrich(rows):
    """Rows (dl, id, title, authors, shelves, subjects) -> with the work's article, those with a text file."""
    arts = articles(r[1] for r in rows)
    out = []
    for n, r in enumerate(rows):
        if has_text(r[1]):
            out.append(r + (arts.get(r[1], ""),))
        else:
            print(f"no plain text: #{r[1]} {r[2]}", file=sys.stderr)
        if n and n % 200 == 0:
            print(f"  {n} of {len(rows)} checked", file=sys.stderr)
    return out


def fold(s):
    s = unicodedata.normalize("NFKD", s)
    return "".join(c for c in s if not unicodedata.combining(c)).lower()


def work(title):
    """A title's main part, for spotting other editions of a listed work."""
    t = re.split(r"[;:\r\n]|, or,|, Or,| or, |\(", title)[0]
    t = re.sub(r"^(the|a|an) ", "", fold(t).strip())
    return re.sub(r"[^a-z0-9 ]", "", t).strip()


BOOK = re.compile(r'href="/ebooks/(\d+)".*?<span class="title">(.*?)</span>.*?<span class="extra">(\d+) downloads', re.S)


def main():
    listed, listed_works = set(), set()
    for line in open(sys.argv[1], encoding="utf-8"):
        if line.strip() and not line.startswith("#"):
            f = [x.strip() for x in line.split("|")]
            listed.add(int(f[0]))
            listed_works.add(work(f[1]))
    cat = {}
    raw = gzip.decompress(get(f"{PG}/cache/epub/feeds/pg_catalog.csv.gz")).decode("utf-8")
    for row in csv.DictReader(io.StringIO(raw)):
        cat[int(row["Text#"])] = row
    seen = {}
    top = get(f"{PG}/browse/scores/top").decode("utf-8")
    for m in re.finditer(r'href="/ebooks/(\d+)">[^<]*\((\d+)\)</a>', top):
        i = int(m.group(1))
        seen.setdefault(i, [int(m.group(2)), set()])[1].add("Top 100")
    for shelf, name in SHELVES.items():
        for page in range(PAGES):
            url = f"{PG}/ebooks/bookshelf/{shelf}?sort_order=downloads" + (f"&start_index={page * 25 + 1}" if page else "")
            html = get(url).decode("utf-8")
            for m in BOOK.finditer(html):
                i, dl = int(m.group(1)), int(m.group(3))
                e = seen.setdefault(i, [0, set()])
                e[0] = max(e[0], dl)
                e[1].add(name)
        print(f"{name}: {len(seen)} candidates so far", file=sys.stderr)
    rows = []
    for i, (dl, shelves) in seen.items():
        c = cat.get(i)
        if i in listed or not c or c["Type"] != "Text" or c["Language"].strip() != "en":
            continue
        if "copyright" in (c.get("Copyright") or "").lower() and "not" not in c["Copyright"].lower():
            continue
        title = " ".join(c["Title"].split())
        if work(title) in listed_works:
            continue
        rows.append((dl, i, title, c["Authors"], "; ".join(sorted(shelves)), c["Subjects"]))
    rows.sort(reverse=True)
    rows = enrich(rows)
    w = csv.writer(sys.stdout, delimiter="\t")
    w.writerow(["downloads", "id", "title", "authors", "shelves", "subjects", "article"])
    for r in rows:
        w.writerow(r)
    print(f"{len(rows)} candidates", file=sys.stderr)


if __name__ == "__main__":
    main()
