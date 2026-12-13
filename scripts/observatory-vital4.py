#!/usr/bin/env python3
"""Wikipedia's Vital Articles, level 4, for the Observatory's Encyclopedia shelf.

    python3 -I scripts/observatory-vital4.py   # writes data/observatory/sources/vital4.txt

1. The wikitext of every level 4 sublist (the 11 pages linked from
   Wikipedia:Vital_articles/Level_4), through the API: each numbered list item's first link.
2. Every title looked up through the API (50 per request; redirects followed to the article's own
   title); missing pages and disambiguation pages are left out, and so is every article that
   wikipedia.txt (level 3), explainers.txt or companions.txt already lists (their titles looked up
   the same way, so a redirect and its target count as one).
3. Order: within a sublist its sections (People: Entertainers, Writers, …) take turns; the
   sublists are then spread through the list in proportion to their size, so every stretch of
   the shelf mixes People, History, Geography, Arts, … and the cube grows varied.
One request at a time, a pause between, maxlag, the Observatory's generic User-Agent.
"""
import json
import textwrap
import re
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "data/observatory/sources"
OUT = SRC / "vital4.txt"
API = "https://en.wikipedia.org/w/api.php"
UA = "SAGE-observatory/0.7 (+https://whatssage.ai/live)"
PAUSE = 1.0
INDEX = "Wikipedia:Vital articles/Level 4"
SUBLISTS = [
    "People",
    "History",
    "Geography",
    "Arts",
    "Everyday life",
    "Philosophy and religion",
    "Society and social sciences",
    "Biology and health sciences",
    "Physical sciences",
    "Mathematics",
    "Technology",
]


def get(params):
    time.sleep(PAUSE)
    params = {"format": "json", "formatversion": "2", "maxlag": "5", **params}
    url = API + "?" + urllib.parse.urlencode(params)
    req = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "application/json"})
    for attempt in range(5):
        try:
            with urllib.request.urlopen(req, timeout=90) as r:
                body = json.loads(r.read().decode("utf-8"))
            if body.get("error", {}).get("code") == "maxlag":
                time.sleep(10)
                continue
            return body
        except Exception as e:  # noqa: BLE001
            if attempt == 4:
                raise
            print(f"retry after {e}", file=sys.stderr)
            time.sleep(15)
    raise RuntimeError("the API stayed lagged")


def key(title):
    """As the Observatory keys a title (wiki::wikipedia_key, lower-cased)."""
    return re.sub(r"_+", "_", re.sub(r"[^A-Za-z0-9_-]", "_", title.strip().replace(" ", "_"))).strip("_").lower()


def wikitext(page):
    p = get({"action": "query", "prop": "revisions", "rvprop": "content|ids", "rvslots": "main", "titles": page})["query"]["pages"][0]
    rev = p["revisions"][0]
    return rev["slots"]["main"]["content"], rev["revid"]


LINK = re.compile(r"\[\[([^\]|#]+)")


def items(text):
    """(section, title) for each numbered list item, its first article link."""
    out, section = [], ""
    for line in text.splitlines():
        h = re.match(r"^==([^=].*?)==\s*$", line)
        if h:
            section = h.group(1).strip()
            continue
        if not line.startswith("#"):
            continue
        for m in LINK.finditer(re.sub(r"<!--.*?-->", "", line)):
            t = m.group(1).strip()
            if ":" in t and t.split(":", 1)[0].lower() in ("file", "image", "category", "wikipedia", "wp", "template", "help", "portal"):
                continue
            if t:
                out.append((section, t.replace("_", " ")))
            break
    return out


def resolve(titles):
    """title -> (canonical title, None) or (None, why)."""
    out = {}
    titles = list(dict.fromkeys(titles))
    for i in range(0, len(titles), 50):
        chunk = titles[i:i + 50]
        d = get({"action": "query", "redirects": "1", "prop": "pageprops", "ppprop": "disambiguation", "titles": "|".join(chunk)})["query"]
        hop = {n["from"]: n["to"] for n in d.get("normalized", [])}
        hop.update({r["from"]: r["to"] for r in d.get("redirects", [])})
        pages = {p["title"]: p for p in d.get("pages", [])}
        for t in chunk:
            c = t
            for _ in range(3):
                c = hop.get(c, c)
            p = pages.get(c)
            if not p or p.get("missing") or p.get("invalid"):
                out[t] = (None, "missing")
            elif "disambiguation" in p.get("pageprops", {}):
                out[t] = (None, "disambiguation")
            else:
                out[t] = (c, None)
        if i and i % 1000 == 0:
            print(f"  {i} of {len(titles)} looked up", file=sys.stderr)
    return out


def listed_titles():
    titles = []
    for name in ("wikipedia.txt", "explainers.txt"):
        for line in (SRC / name).read_text().splitlines():
            if line.strip() and not line.startswith("#"):
                titles.append(line.split("|")[0].strip())
    for line in (SRC / "companions.txt").read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            titles += [t.strip() for t in line.split("|")[1:] if t.strip() not in ("", "-")]
    return titles


def spread(groups):
    """Each group's items spread evenly through one list, in proportion to the group's size."""
    keyed = []
    for g, members in enumerate(groups):
        n = len(members)
        keyed += [((i + 0.5) / n, g, x) for i, x in enumerate(members)]
    return [x for _, _, x in sorted(keyed, key=lambda k: (k[0], k[1]))]


def take_turns(sections):
    rounds = max((len(v) for v in sections.values()), default=0)
    return [v[i] for i in range(rounds) for v in sections.values() if i < len(v)]


def main():
    _, index_rev = wikitext(INDEX)
    per_list, revs, raw = [], {}, 0
    for name in SUBLISTS:
        text, rev = wikitext(f"{INDEX}/{name}")
        revs[name] = rev
        sections = {}
        for section, t in items(text):
            sections.setdefault(section, []).append(t)
        found = take_turns(sections)
        raw += len(found)
        per_list.append((name, found))
        print(f"{name}: {len(found)} items (revision {rev})", file=sys.stderr)
    have_titles = listed_titles()
    res = resolve([t for _, found in per_list for t in found] + have_titles)
    have = {key(t) for t in have_titles} | {key(res[t][0]) for t in have_titles if res[t][0]}
    seen, groups, dropped, already = set(), [], [], 0
    for name, found in per_list:
        kept = []
        for t in found:
            c, why = res[t]
            if c is None:
                dropped.append(f"{t} ({name}): {why}")
            elif key(c) in have or key(t) in have:
                already += 1
            elif key(c) in seen:
                dropped.append(f"{t} ({name}): same article as an earlier item ({c})")
            else:
                seen.add(key(c))
                kept.append(f"{c} | {name}")
        groups.append(kept)
    out = spread(groups)
    revlist = ", ".join(f"{n} {r}" for n, r in revs.items())
    made = textwrap.fill(
        f"Made {time.strftime('%Y-%m-%d')} by scripts/observatory-vital4.py from "
        f"https://en.wikipedia.org/wiki/Wikipedia:Vital_articles/Level_4 (revision {index_rev}) and its 11 "
        f"sublists (revisions: {revlist}): every numbered item's first link, looked up through the API "
        f"(redirects followed to the article's own title; missing and disambiguation pages left out), and "
        f"left out when wikipedia.txt (level 3), explainers.txt or companions.txt already lists it "
        f"({already:,} were). {len(out):,} titles kept. A sublist's sections take turns, and the sublists "
        f"are spread through the list in proportion to their size, so the cube grows varied.",
        width=96, initial_indent="# ", subsequent_indent="# ", break_on_hyphens=False, break_long_words=False)
    head = f"""# SAGE Observatory, Encyclopedia shelf: Wikipedia's Vital Articles, level 4 (the 10,000 articles the
# English Wikipedia community considers most vital after level 3; {raw:,} list items when fetched).
#
{made}
#
# Learned last on the shelf, after the level 3 articles, the same way: plain text through the
# MediaWiki API, one request at a time; disambiguation pages and stubs skipped. Licence: CC BY-SA
# 4.0 (https://creativecommons.org/licenses/by-sa/4.0/), credited to Wikipedia's contributors with
# the revision read.
#
# Format: <article title> | <sublist>
"""
    OUT.write_text(head + "\n".join(out) + "\n")
    print(f"{len(out)} kept of {raw}; {already} already listed; dropped {len(dropped)}:", file=sys.stderr)
    for d in dropped:
        print("  " + d, file=sys.stderr)


if __name__ == "__main__":
    main()
