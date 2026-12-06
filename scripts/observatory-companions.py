#!/usr/bin/env python3
"""Map the Observatory's reading list to English Wikipedia companion articles.

    python3 -I scripts/observatory-companions.py data/observatory/feed.txt > data/observatory/sources/companions.txt

For every Gutenberg id in the feed: the article about the work and the article about its author.
1. Wikidata (SPARQL, 60 ids per query): items with "Project Gutenberg ebook ID" (P2034) = the id; an
   edition is followed to its work ("edition or translation of", P629). The work's (else the
   edition's) English Wikipedia sitelink is the article, its author's (P50) sitelink the author
   article.
2. Every article is verified: not a disambiguation page, and its lead names the feed's author
   (surname). A Wikidata article that shares no title word with the feed's title gives way to a
   plain-title search match (a collection's item can point at one story of it).
3. No verified article: the Wikipedia search API (title + author), accepted only when exactly one
   of the top results has the work's title in its own and names the author in its lead.
One request at a time, a pause between, maxlag on MediaWiki, the Observatory's generic User-Agent.
"""
import json
import re
import sys
import time
import unicodedata
import urllib.parse
import urllib.request

UA = "SAGE-observatory/0.7 (+https://whatssage.ai/live)"
WD = "https://query.wikidata.org/sparql"
WP = "https://en.wikipedia.org/w/api.php"
PAUSE = 1.0


def get(url, data=None):
    time.sleep(PAUSE)
    req = urllib.request.Request(url, data=data, headers={"User-Agent": UA, "Accept": "application/json"})
    for attempt in range(4):
        try:
            with urllib.request.urlopen(req, timeout=90) as r:
                body = json.loads(r.read().decode("utf-8"))
            if isinstance(body, dict) and body.get("error", {}).get("code") == "maxlag":
                time.sleep(10)
                continue
            return body
        except Exception as e:  # noqa: BLE001
            if attempt == 3:
                raise
            print(f"retry after {e}", file=sys.stderr)
            time.sleep(15)


def fold(s):
    s = unicodedata.normalize("NFKD", s)
    return "".join(c for c in s if not unicodedata.combining(c)).lower()


def surname(author):
    a = re.sub(r"\(.*?\)", "", author).strip()
    if not a or a.lower() in ("anonymous", "various", "unknown"):
        return None
    a = re.split(r",| and ", a)[0].strip()
    toks = [t for t in a.split() if t.lower() not in ("jr.", "sr.", "jr", "sr")]
    return fold(toks[-1]) if toks else None


def stem(sn):
    """A surname's first letters, so transliterations agree (Dostoyevsky / Dostoevsky)."""
    return sn[:5] if len(sn) > 6 else sn


def main_title(title):
    t = re.split(r"[;:]|, or,|, Or,| or, ", title)[0]
    t = re.sub(r"^(the|a|an) ", "", t.strip(), flags=re.I)
    return fold(t).strip(" .,'\"")


def leads(titles):
    """title -> (canonical title, lead text, disambiguation) for up to 20 titles per request."""
    out = {}
    titles = list(dict.fromkeys(titles))
    for i in range(0, len(titles), 20):
        chunk = titles[i:i + 20]
        q = urllib.parse.urlencode({
            "action": "query", "format": "json", "formatversion": "2", "maxlag": "5", "redirects": "1",
            "prop": "extracts|pageprops", "exintro": "1", "explaintext": "1", "exlimit": "20",
            "ppprop": "disambiguation", "titles": "|".join(chunk),
        })
        r = get(f"{WP}?{q}")
        norm = {n["from"]: n["to"] for n in r["query"].get("normalized", [])}
        redir = {n["from"]: n["to"] for n in r["query"].get("redirects", [])}
        pages = {p["title"]: p for p in r["query"].get("pages", [])}
        for t in chunk:
            c = norm.get(t, t)
            c = redir.get(c, c)
            p = pages.get(c)
            if p and not p.get("missing"):
                out[t] = (c, p.get("extract", ""), "disambiguation" in p.get("pageprops", {}))
    return out


def main():
    feed = []
    for line in open(sys.argv[1], encoding="utf-8"):
        if line.strip() and not line.startswith("#"):
            gid, title, author = [x.strip() for x in line.split("|")[:3]]
            feed.append((gid, title, author))
    wd = {}
    for i in range(0, len(feed), 60):
        values = " ".join(f'"{g}"' for g, _, _ in feed[i:i + 60])
        enwiki = "schema:isPartOf <https://en.wikipedia.org/> ; schema:name"
        sparql = f"""SELECT ?gid ?edArt ?wArt ?authArt ?authArt2 WHERE {{
  VALUES ?gid {{ {values} }}
  ?ed wdt:P2034 ?gid .
  OPTIONAL {{ ?l1 schema:about ?ed ; {enwiki} ?edArt . }}
  OPTIONAL {{ ?ed wdt:P629 ?w . ?l2 schema:about ?w ; {enwiki} ?wArt . }}
  OPTIONAL {{ ?ed wdt:P50 ?a . ?l3 schema:about ?a ; {enwiki} ?authArt . }}
  OPTIONAL {{ ?ed wdt:P629 ?w2 . ?w2 wdt:P50 ?a2 . ?l4 schema:about ?a2 ; {enwiki} ?authArt2 . }}
}}"""
        r = get(WD, urllib.parse.urlencode({"query": sparql, "format": "json"}).encode())
        for b in r["results"]["bindings"]:
            g = b["gid"]["value"]
            d = wd.setdefault(g, {"art": [], "auth": []})
            for k in ("wArt", "edArt"):
                if k in b and b[k]["value"] not in d["art"]:
                    d["art"].append(b[k]["value"])
            for k in ("authArt2", "authArt"):
                if k in b and b[k]["value"] not in d["auth"]:
                    d["auth"].append(b[k]["value"])
    print(f"wikidata: {len(wd)} of {len(feed)} ids found", file=sys.stderr)

    cand = [t for d in wd.values() for t in d["art"] + d["auth"]]
    info = leads(cand)

    def ok_work(t, title, author):
        if t not in info:
            return None
        c, lead, dis = info[t]
        sn = surname(author)
        if dis:
            return None
        if sn and stem(sn) not in fold(lead[:1500]):
            return None
        if not sn and main_title(title)[:12] not in fold(c + " " + lead[:600]):
            return None
        return c

    stop = {"the", "and", "with", "from", "other", "their", "being", "into", "under", "over", "life", "works", "complete"}

    def words(t):
        return {w for w in re.findall(r"[a-z]{4,}", fold(t)) if w not in stop}

    def shares_title(c, title):
        # A Wikidata link must share a word with the feed's title: a collection's item can point
        # at one story of it (Gutenberg #1661, the Adventures, at "A Scandal in Bohemia").
        return bool(words(c) & words(title))

    def ok_author(t, title):
        if t not in info:
            return None
        c, lead, dis = info[t]
        return None if dis or not lead else c

    rows, how, wd_keep = {}, {}, {}
    for g, title, author in feed:
        d = wd.get(g, {"art": [], "auth": []})
        art = next((c for t in d["art"] if (c := ok_work(t, title, author))), None)
        if art and not shares_title(art, title):
            # Kept unless the search finds the work under its own (plain) title.
            wd_keep[g], art = art, None
        sn = surname(author)
        auth = None
        for t in d["auth"]:
            c = ok_author(t, title)
            if c and (not sn or sn in fold(c)):
                auth = c
                break
        rows[g] = [art, auth]
        how[g] = "wikidata" if art else None

    # Fallback search for works without a verified article.
    missing = [(g, t, a) for g, t, a in feed if not rows[g][0]]
    print(f"search fallback for {len(missing)}", file=sys.stderr)
    work_kinds = {"novel", "novella", "play", "poem", "book", "story", "short story", "fairy tale", "epic", "essay",
                  "dialogue", "treatise", "poetry collection", "short story collection", "collection", "drama"}
    literary = re.compile(r"\b(novel|novella|play|poem|epic|story|stories|tales|essay|dialogue|treatise|book|work|collection|drama|tragedy|comedy)\b")

    def base(h):
        par = re.search(r"\(([^)]*)\)\s*$", h)
        b = re.sub(r"\s*\([^)]*\)\s*$", "", h)
        b = re.sub(r"^(the|a|an) ", "", fold(b).strip())
        return b.strip(" .,'\""), (fold(par.group(1)) if par else None)

    for g, title, author in missing:
        sn = surname(author)
        mt = main_title(title)
        forms = {mt, mt.split(",")[0].strip()}
        q = urllib.parse.urlencode({"action": "query", "format": "json", "formatversion": "2", "maxlag": "5",
                                    "list": "search", "srlimit": "8", "srsearch": f"{re.split(r'[;:]', title)[0]} {author}"})
        hits = [h["title"] for h in get(f"{WP}?{q}")["query"]["search"]]
        plain = [h for h in hits if base(h)[0] in forms and base(h)[1] is None]
        # A qualifier names the kind of work ("novel", "Gaskell novel"), never a year (adaptations).
        kind_ok = lambda h: base(h)[1] is None or (not re.search(r"[0-9]", base(h)[1]) and any(k in base(h)[1] for k in work_kinds))
        exact = [h for h in hits if base(h)[0] in forms and base(h)[1] is not None and kind_ok(h)]
        loose = [h for h in hits if mt and base(h)[0].startswith(mt[:20]) and kind_ok(h)]
        if not plain and not exact and not loose:
            if g in wd_keep:
                rows[g][0], how[g] = wd_keep[g], "wikidata"
            continue
        info.update(leads(plain + exact + loose))

        def passes(h):
            if h not in info:
                return None
            c, lead, dis = info[h]
            if dis:
                return None
            if sn:
                return c if stem(sn) in fold(lead[:1500]) else None
            return c if literary.search(lead[:600]) else None

        for n, group in enumerate((plain, exact, loose)):
            if n == 1 and g in wd_keep:
                rows[g][0], how[g] = wd_keep[g], "wikidata"
                break
            good = list(dict.fromkeys(c for h in group if (c := passes(h))))
            if len(good) == 1:
                rows[g][0] = good[0]
                how[g] = "search"
                break
            if len(good) > 1:
                break

    # Author article fallback: the feed's author name as a page title.
    need = sorted({a for g, t, a in feed if not rows[g][1] and surname(a)})
    li = leads(need)
    for g, title, author in feed:
        if not rows[g][1] and author in li:
            c, lead, dis = li[author]
            if not dis and re.search(r"\b(writer|novelist|poet|author|playwright|dramatist|philosopher|essayist|journalist)\b", lead[:800]):
                rows[g][1] = c

    matched = sum(1 for g in rows if rows[g][0])
    by = {k: sum(1 for v in how.values() if v == k) for k in ("wikidata", "search")}
    print(f"# SAGE Observatory, Encyclopedia shelf: companion articles for the reading list (feed.txt).")
    print(f"# For every book: its English Wikipedia article and its author's, learned like the Vital")
    print(f"# Articles (CC BY-SA 4.0, attributed per article), companions of learned books first.")
    print(f"#")
    print(f"# Made {time.strftime('%Y-%m-%d')} by scripts/observatory-companions.py: Wikidata (P2034 Project Gutenberg")
    print(f"# ebook ID, editions followed to their work by P629; P50 author), every article checked to be no")
    print(f"# disambiguation page and to name the author in its lead (a Wikidata article sharing no word with")
    print(f"# the work's title gives way to a plain-title search match); else the Wikipedia search API when")
    print(f"# exactly one result has the title (a plain title first) and names the author.")
    print(f"# {matched} of {len(feed)} books matched ({by['wikidata']} via Wikidata, {by['search']} via search); "
          f"{sum(1 for g in rows if rows[g][1])} with an author article.")
    print(f"#")
    print(f"# <gutenberg id> | <article, or - for no confident match> | <author article, or ->")
    for g, title, author in feed:
        a, au = rows[g]
        print(f"{g} | {a or '-'} | {au or '-'}")
    print(f"#")
    print(f"# No confident match for the work ({len(feed) - matched}):")
    for g, title, author in feed:
        if not rows[g][0]:
            print(f"#   {g}: {title} ({author})")


if __name__ == "__main__":
    main()
