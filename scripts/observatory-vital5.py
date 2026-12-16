#!/usr/bin/env python3
"""Wikipedia's Vital Articles, level 5, for the Observatory's Encyclopedia shelf, a batch at a time.

    python3 -I scripts/observatory-vital5.py [--size 16500] [--out vital5.txt]

1. The wikitext of every level 5 sublist linked from Wikipedia:Vital_articles/Level_5 (People/
   Writers and journalists, Geography/Cities, …), through the API: each numbered list item's first
   link (as scripts/observatory-vital4.py reads level 4).
2. Every title looked up through the API (50 per request; redirects followed to the article's own
   title; its page views of the last 30 days read with it); missing pages and disambiguation pages
   are left out, and so is every article that wikipedia.txt (level 3), vital4.txt, explainers.txt,
   companions.txt or an earlier level 5 batch (vital5*.txt other than --out) already lists.
3. The batch: --size articles, shared out among the sublists in proportion to what each has left,
   weighted by WEIGHTS (the sciences, health, technology and history a little more, sports and
   entertainment a little less); within a sublist the most viewed first (what people ask about).
   The rest stay for later batches: run again with another --out (vital5b.txt, …) and the ones
   listed are left out.
4. Order, as level 4: within a sublist its sections take turns; the sublists are spread through
   the list in proportion to their size, so the cube grows varied.
One request at a time, a pause between, maxlag, the Observatory's generic User-Agent.
"""
import argparse
import importlib.util
import sys
import textwrap
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "data/observatory/sources"
_spec = importlib.util.spec_from_file_location("vital4", ROOT / "scripts/observatory-vital4.py")
v4 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(v4)

INDEX = "Wikipedia:Vital articles/Level 5"
SKIP = ("Article alerts",)
# Relative weight of a sublist's share of the batch (1 by default).
WEIGHTS = {
    "People/Sports figures": 0.5,
    "People/Entertainers, directors, producers, and screenwriters": 0.7,
    "People/Military personnel, revolutionaries, and activists": 0.9,
    "Geography/Cities": 0.9,
    "Everyday life/Sports, games and recreation": 0.7,
    "Biology and health sciences/Animals": 0.8,
    "Biology and health sciences/Plants": 0.8,
    "Biology and health sciences/Health": 1.4,
    "Biology and health sciences/Biology": 1.3,
    "Physical sciences/Physics": 1.3,
    "Physical sciences/Chemistry": 1.3,
    "Physical sciences/Astronomy": 1.2,
    "Physical sciences/Earth science": 1.2,
    "Physical sciences/Basics and measurement": 1.2,
    "Mathematics": 1.4,
    "Technology": 1.3,
    "Technology/Computing and communication": 1.5,
    "History": 1.2,
    "Philosophy and religion": 1.2,
    "Society and social sciences/Politics and economics": 1.2,
    "Society and social sciences/Social studies": 1.2,
    "People/Scientists, inventors, and mathematicians": 1.2,
    "People/Philosophers, historians, political and social scientists": 1.1,
}


def sublists():
    text, rev = v4.wikitext(INDEX)
    names = []
    for m in v4.re.finditer(r"\[\[" + v4.re.escape(INDEX) + r"/([^\]|#]+)", text):
        n = m.group(1).strip()
        if n not in names and not n.startswith(SKIP):
            names.append(n)
    return names, rev


def lookup(titles):
    """title -> (canonical title, views in the last 30 days) or (None, why)."""
    out = {}
    titles = list(dict.fromkeys(titles))
    for i in range(0, len(titles), 50):
        chunk = titles[i:i + 50]
        params = {"action": "query", "redirects": "1", "prop": "pageprops|pageviews", "ppprop": "disambiguation",
                  "pvipdays": "30", "titles": "|".join(chunk)}
        hop, pages = {}, {}
        while True:
            d = v4.get(params)
            q = d.get("query", {})
            hop.update({n["from"]: n["to"] for n in q.get("normalized", [])})
            hop.update({r["from"]: r["to"] for r in q.get("redirects", [])})
            for p in q.get("pages", []):
                prev = pages.setdefault(p["title"], p)
                if "pageviews" in p:
                    prev["pageviews"] = p["pageviews"]
            if "continue" not in d:
                break
            params = {**params, **d["continue"]}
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
                out[t] = (c, sum(v or 0 for v in (p.get("pageviews") or {}).values()))
        if i and i % 2000 == 0:
            print(f"  {i} of {len(titles)} looked up", file=sys.stderr)
    return out


def listed_titles(out_name):
    titles = v4.listed_titles()
    for path in [SRC / "vital4.txt"] + sorted(SRC.glob("vital5*.txt")):
        if path.name == out_name:
            continue
        for line in path.read_text().splitlines():
            if line.strip() and not line.startswith("#"):
                titles.append(line.split("|")[0].strip())
    return titles


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--size", type=int, default=16500)
    ap.add_argument("--out", default="vital5.txt")
    args = ap.parse_args()
    names, index_rev = sublists()
    per_list, revs, raw = [], {}, 0
    for name in names:
        text, rev = v4.wikitext(f"{INDEX}/{name}")
        revs[name] = rev
        found = [(s, t) for s, t in v4.items(text)]
        raw += len(found)
        per_list.append((name, found))
        print(f"{name}: {len(found)} items (revision {rev})", file=sys.stderr)
    have_titles = listed_titles(args.out)
    res = lookup([t for _, found in per_list for _, t in found] + have_titles)
    have = {v4.key(t) for t in have_titles} | {v4.key(res[t][0]) for t in have_titles if res[t][0]}
    seen, avail, dropped, already = set(), [], [], 0
    for name, found in per_list:
        kept = []
        for section, t in found:
            c, views = res[t]
            if c is None:
                dropped.append(f"{t} ({name}): {views}")
            elif v4.key(c) in have or v4.key(t) in have:
                already += 1
            elif v4.key(c) in seen:
                dropped.append(f"{t} ({name}): same article as an earlier item ({c})")
            else:
                seen.add(v4.key(c))
                kept.append((section, c, views))
        avail.append((name, kept))
    total = sum(len(k) for _, k in avail)
    # Shares in proportion to weight × what is left, no sublist more than it has (the surplus
    # shared out again).
    quota = {n: 0 for n, _ in avail}
    left = min(args.size, total)
    open_ = {n for n, k in avail if k}
    while left > 0 and open_:
        w = {n: WEIGHTS.get(n, 1.0) * len(dict(avail)[n]) for n in open_}
        tw = sum(w.values())
        given = 0
        for n in sorted(open_):
            q = min(len(dict(avail)[n]) - quota[n], max(1, round(left * w[n] / tw)))
            q = min(q, left - given)
            quota[n] += q
            given += q
        left -= given
        open_ = {n for n in open_ if quota[n] < len(dict(avail)[n])}
        if given == 0:
            break
    groups = []
    for name, kept in avail:
        chosen = {c for _, c, _ in sorted(kept, key=lambda x: -x[2])[:quota[name]]}
        sections = {}
        for section, c, _ in kept:
            if c in chosen:
                sections.setdefault(section, []).append(f"{c} | {name}")
        groups.append(v4.take_turns(sections))
        print(f"{name}: {quota[name]} of {len(kept)} new", file=sys.stderr)
    out = v4.spread(groups)
    revlist = ", ".join(f"{n} {r}" for n, r in revs.items())
    made = textwrap.fill(
        f"Made {time.strftime('%Y-%m-%d')} by scripts/observatory-vital5.py from "
        f"https://en.wikipedia.org/wiki/Wikipedia:Vital_articles/Level_5 (revision {index_rev}) and its "
        f"{len(names)} sublists (revisions: {revlist}): every numbered item's first link, looked up through "
        f"the API (redirects followed to the article's own title; missing and disambiguation pages left "
        f"out), and left out when wikipedia.txt (level 3), vital4.txt, explainers.txt, companions.txt or an "
        f"earlier level 5 batch already lists it ({already:,} were). Of the {total:,} left, this batch "
        f"keeps {len(out):,}: shared among the sublists in proportion to what each has left (weighted "
        f"toward the sciences, health, technology and history, away from sports and entertainment), the "
        f"most viewed of each in the last 30 days first; the rest wait for a later batch. A sublist's "
        f"sections take turns, and the sublists are spread through the list in proportion to their "
        f"size, so the cube grows varied.",
        width=96, initial_indent="# ", subsequent_indent="# ", break_on_hyphens=False, break_long_words=False)
    head = f"""# SAGE Observatory, Encyclopedia shelf: Wikipedia's Vital Articles, level 5 (the 50,000 articles the
# English Wikipedia community considers most vital, levels 1-4 included; {raw:,} list items when fetched).
#
{made}
#
# Learned last on the shelf, after the level 4 articles, the same way: plain text through the
# MediaWiki API, one request at a time; disambiguation pages and stubs skipped. Licence: CC BY-SA
# 4.0 (https://creativecommons.org/licenses/by-sa/4.0/), credited to Wikipedia's contributors with
# the revision read.
#
# Format: <article title> | <sublist>
"""
    (SRC / args.out).write_text(head + "\n".join(out) + "\n")
    print(f"{len(out)} kept of {total} new ({raw} items); {already} already listed; dropped {len(dropped)}", file=sys.stderr)


if __name__ == "__main__":
    main()
