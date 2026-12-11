#!/usr/bin/env python3
"""Make data/observatory/sources/explainers.txt from scripts/observatory-explainers.seed.txt.

Every seed title is looked up through the English Wikipedia API (50 titles a request, one
request at a time, a second apart, like the Observatory's own fetcher: the API is made for
programs, so robots.txt, which is for pages, is not what governs it; Wikimedia's API etiquette is): redirects followed to the
article's own title; missing pages, disambiguation pages and stubs (under MIN_BYTES of wikitext)
left out; titles already on the Vital Articles or companion lists (wikipedia.txt,
companions.txt) left out, so the list only holds new articles.

    python3 -I scripts/observatory-explainers.py
"""
import json
import re
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SEED = ROOT / "scripts/observatory-explainers.seed.txt"
OUT = ROOT / "data/observatory/sources/explainers.txt"
API = "https://en.wikipedia.org/w/api.php"
UA = "SAGE-observatory/0.7 (+https://whatssage.ai/live)"
MIN_BYTES = 6000


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read().decode("utf-8")


def key(title):
    return re.sub(r"_+", "_", re.sub(r"[^A-Za-z0-9_-]", "_", title.strip().replace(" ", "_"))).strip("_").lower()


def listed():
    have = set()
    src = ROOT / "data/observatory/sources"
    for line in (src / "wikipedia.txt").read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            have.add(key(line.split("|")[0]))
    for line in (src / "companions.txt").read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            for t in line.split("|")[1:]:
                if t.strip() not in ("", "-"):
                    have.add(key(t))
    return have


def main():
    seed, section = [], ""
    for line in SEED.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            section = line.strip("[]")
            continue
        seed.append((line, section))
    resolved = {}
    for i in range(0, len(seed), 50):
        chunk = [t for t, _ in seed[i : i + 50]]
        params = {"action": "query", "format": "json", "formatversion": "2", "redirects": "1", "prop": "info|pageprops", "ppprop": "disambiguation", "titles": "|".join(chunk)}
        d = json.loads(get(API + "?" + urllib.parse.urlencode(params)))["query"]
        hop = {n["from"]: n["to"] for n in d.get("normalized", [])}
        hop.update({r["from"]: r["to"] for r in d.get("redirects", [])})
        pages = {p["title"]: p for p in d.get("pages", [])}
        for t in chunk:
            c = t
            for _ in range(3):
                c = hop.get(c, c)
            p = pages.get(c)
            if not p or p.get("missing") or p.get("invalid"):
                resolved[t] = (None, "missing")
            elif "disambiguation" in p.get("pageprops", {}):
                resolved[t] = (None, "disambiguation")
            elif p.get("length", 0) < MIN_BYTES:
                resolved[t] = (None, f"stub ({p.get('length')} bytes)")
            else:
                resolved[t] = (c, "")
        time.sleep(1.0)
    # Sections interleaved (the first of each, then the second of each, …), as in wikipedia.txt,
    # so the shelf's first hours cover every kind of question; the seed's own order within one.
    by_section = {}
    for t, section in seed:
        by_section.setdefault(section, []).append((t, section))
    rounds = max(len(v) for v in by_section.values())
    seed = [v[i] for i in range(rounds) for v in by_section.values() if i < len(v)]
    have, seen, out, dropped = listed(), set(), [], []
    for t, section in seed:
        c, why = resolved[t]
        if c is None:
            dropped.append(f"{t}: {why}")
        elif key(c) in have:
            dropped.append(f"{t}: already listed as {c}")
        elif key(c) in seen:
            dropped.append(f"{t}: same article as an earlier title ({c})")
        else:
            seen.add(key(c))
            out.append(f"{c} | {section}")
    head = f"""# SAGE Observatory, Encyclopedia shelf: explainers. English Wikipedia articles that explain the
# topics visitors ask about and the other shelves cover (the languages, runtimes and tools of the
# Docs shelf; computer science; AI and statistics behind the Research shelf; the science and
# maths of the Courses and News shelves; history and people the Vital Articles leave out).
#
# Made {time.strftime('%Y-%m-%d')} by scripts/observatory-explainers.py from its seed: every title looked up
# through the Wikipedia API (redirects followed to the article's own title; missing pages,
# disambiguation pages and stubs left out) and left out when wikipedia.txt or companions.txt
# already lists it. {len(out)} of {len(seed)} seed titles kept; sections interleaved.
#
# Learned first on the shelf (before the companions and the Vital Articles), like them: plain
# text through the MediaWiki API, CC BY-SA 4.0, credited to Wikipedia's contributors with the
# revision read. Titles already learned are not fetched again.
#
# Format: <article title> | <section>
"""
    OUT.write_text(head + "\n".join(out) + "\n")
    print(f"{len(out)} kept of {len(seed)}; dropped {len(dropped)}:")
    for d in dropped:
        print("  " + d)


if __name__ == "__main__":
    main()
