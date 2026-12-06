#!/usr/bin/env python3
"""Independent verification of v0.8/corrections HEAD on the dev splits.

Own scoring and own list comparison on the full CLI JSON (full chunk texts) captured by
fullsearch.py in the harness's kept sandboxes. Compares:
  (1) my CORR8 (default config) vs my A0 (corrections-off.toml), same binary: invariants, changed
      lists, wins, false supersessions, still-true, lost questions;
  (2) my lists vs the harness's stored lists of the same run (consistency of the capture);
  (3) my lists vs the merge's runs (corrections-v4-combined) and the frozen CORR8 runs
      (corrections-v4): the frozen runs store only 240-char text prefixes, so that comparison is on
      (source, chunk id, text prefix, score, relevance, mark);
  (4) records (dream --list) vs the merge's and the frozen listings;
  (5) date independence: CORR8 runs with local date 2026-12-02 (TZ=Pacific/Kiritimati).
Dev only; never reads ~/sage-eval-sealed.
"""
import json
import os
import re
import sys
import unicodedata
from collections import Counter, OrderedDict

sys.dont_write_bytecode = True
WT = "/home/cwolff/Code/sage-r4-wt/v08"
V = "/tmp/sage-r5i-v/res/"
F = WT + "/eval/research2/results/corrections-v4/"
M = WT + "/eval/research2/results/corrections-v4-combined/"
QS = {"dev2": WT + "/eval/research2/dev/questions.jsonl", "rd": WT + "/eval/research/dev/questions.jsonl",
      "v7": WT + "/eval/dev/questions.jsonl"}
KS = {"dev2": (5, 10), "rd": (5, 10), "v7": (5,)}
for p in (F, M, V):
    assert "sage-eval-sealed" not in os.path.realpath(p)


# ---------------------------------------------------------------- text matching (own)
def toks(s):
    s = unicodedata.normalize("NFKC", s or "")
    s = unicodedata.normalize("NFKD", s)
    s = "".join(c for c in s if not unicodedata.combining(c)).lower()
    s = re.sub(r"(?<=\d),(?=\d{3}(\D|$))", "", s)
    return re.findall(r"[^\W_]+", s)


def nm(s):
    return " ".join(toks(s))


def has(text, span):
    n = nm(span)
    return bool(n) and f" {n} " in f" {nm(text)} "


def aslist(x):
    return [x] if isinstance(x, str) else list(x or [])


# ---------------------------------------------------------------- loading
def rel(src):
    s = src or ""
    return s.split("/corpus/", 1)[1] if "/corpus/" in s else s


def base(src):
    s = src or ""
    return s if s.startswith("note:") else os.path.basename(s)


def load_full(path):
    d = json.load(open(path))
    out = {}
    for key, v in d["searches"].items():
        qid, k = key.rsplit("@", 1)
        o = v["out"]
        if v["rc"] != 0 or o is None:
            raise SystemExit(f"{path}: search error {key}")
        hits = []
        for i, h in enumerate(o["hits"], 1):
            assert h["rank"] == i
            sb = h.get("superseded_by")
            hits.append({"src": rel(h["source"]), "cid": h["chunk_id"], "text": h["text"], "title": h.get("title"),
                         "hp": tuple(h.get("heading_path") or []), "score": h["score"], "rel": h["relevance"],
                         "sb": None if sb is None else OrderedDict(
                             [("cid", sb.get("chunk_id")), ("src", rel(sb.get("source"))), ("statement", sb.get("statement")),
                              ("updates", sb.get("updates")), ("rank", sb.get("rank")), ("title", sb.get("title")),
                              ("learned_at", sb.get("learned_at"))])})
        out[(qid, int(k))] = {"conf": o["confidence"], "hits": hits}
    return d, out


def load_harness(path):
    """{(qid, k): {conf, abst, hits[{src, cid, text240, score, rel, sbid}]}, ...}, flags}"""
    d = json.load(open(path))
    out, flags = {}, {}
    if "phases" in d:
        for q in d["phases"]["main"]["questions"]:
            for k, r in q["retrieval"].items():
                hits = [{"src": base(h.get("source")), "cid": h.get("chunk_id"), "text": h.get("text"),
                         "score": h.get("score"), "rel": h.get("relevance"),
                         "sbid": (h["superseded_by"].get("chunk_id") if isinstance(h.get("superseded_by"), dict)
                                  else h.get("superseded_by"))} for h in r.get("hits") or []]
                out[(q["id"], int(k))] = {"conf": r.get("confidence"), "abst": r.get("abstained"), "hits": hits}
                flags[(q["id"], int(k))] = r
    else:
        for q in d["questions"]:
            hits = [{"src": base(h.get("source")), "cid": h.get("chunk_id"), "text": h.get("text"),
                     "score": h.get("score"), "rel": h.get("relevance"),
                     "sbid": (h["superseded_by"].get("chunk_id") if isinstance(h.get("superseded_by"), dict)
                              else h.get("superseded_by"))} for h in q.get("hits") or []]
            out[(q["id"], 5)] = {"conf": q.get("confidence"), "abst": q.get("abstained"), "hits": hits}
            flags[(q["id"], 5)] = q
    return d, out, flags


def project(lst):
    """A full list projected onto what the harness stores (240-char text, basename source)."""
    return {k: {"conf": v["conf"], "abst": abstained(v),
                "hits": [{"src": base(h["src"]), "cid": h["cid"], "text": h["text"][:240], "score": h["score"],
                          "rel": h["rel"], "sbid": h["sb"]["cid"] if h["sb"] else None} for h in v["hits"]]}
            for k, v in lst.items()}


def abstained(v):
    return v["conf"] == "none" or (v["conf"] is None and not v["hits"])


def hkey(h, title=True):
    return (h["src"], h["cid"], h["text"], h["score"], h["rel"], h["hp"]) + ((h["title"],) if title else ())


def skey(h, dated=True):
    if not h["sb"]:
        return None
    s = h["sb"]
    return (s["cid"], s["src"], s["statement"], s["updates"], s["rank"]) + ((s["title"], s["learned_at"]) if dated else ())


def full_sig(v, dated=True):
    return (v["conf"], tuple((hkey(h, dated), skey(h, dated)) for h in v["hits"]))


def proj_sig(v, score=True):
    return (v["conf"], bool(v["abst"]), tuple((h["src"], h["cid"], (h["text"] or "")[:240], h["score"] if score else None, h["rel"],
                                               h["sbid"]) for h in v["hits"]))


# ---------------------------------------------------------------- scoring (own)
def first(hits, spans, k):
    spans = [s for s in aslist(spans) if nm(s)]
    for i, h in enumerate(hits[:k], 1):
        if any(has(h["text"], s) for s in spans):
            return i, h
    return None, None


def gold(item):
    return [item["evidence"]] + [a["evidence"] for a in item.get("alternatives") or []]


def score_dev2(q, v, k):
    hits, o = v["hits"], OrderedDict()
    o["abst"] = abstained(v)
    c = q["category"]
    if c == "correction-true":
        nr, nh = first(hits, q["evidence"], k)
        sr, sh = first(hits, q["stale_evidence"], k)
        o.update(new=nr, stale=sr, win=nr is not None and (sr is None or nr < sr), stale_marked=bool(sh and sh["sb"]))
        o["stale_marked_by_new"] = bool(sh and sh["sb"] and (
            (nh is not None and sh["sb"]["cid"] == nh["cid"]) or any(has(sh["sb"]["statement"] or "", s) for s in aslist(q["evidence"]))))
        o["mark_names_stale"] = bool(sh and sh["sb"] and (any(has(sh["sb"]["updates"] or "", s) for s in aslist(q["stale_evidence"]))
                                                          or any(has(sh["sb"]["updates"] or "", s) for s in aslist(q["stale"]))))
    elif c == "correction-trap":
        orr, oh = first(hits, q["evidence"], k)
        tr, th = first(hits, q["trap_evidence"], k)
        o.update(orig=orr, trap=tr, above=orr is not None and (tr is None or orr < tr), orig_marked=bool(oh and oh["sb"]))
        o["any_mark_from_trap"] = any(h["sb"] and th is not None and h["sb"]["cid"] == th["cid"] for h in hits[:k])
    elif c in ("still-true", "one-shot"):
        r, h = first(hits, q["evidence"], k)
        o.update(rank=r, hit=r is not None, hit1=r == 1, marked=bool(h and h["sb"]))
    elif c == "association":
        rs = [first(hits, gold(hp), k)[0] for hp in q["hops"]]
        o.update(hops=rs, all_hops=all(r is not None for r in rs))
    elif c == "topic-summary":
        rs = [first(hits, gold(f), k)[0] for f in q["key_facts"]]
        o.update(facts=sum(r is not None for r in rs), n=len(rs))
    o["marks"] = [(h["cid"], h["sb"]["cid"]) for h in hits[:k] if h["sb"]]
    return o


def score_rd(q, v, k):
    hits, o = v["hits"], OrderedDict()
    o["abst"] = abstained(v)
    c = q["category"]
    if c == "correction":
        nr, _ = first(hits, q["evidence"], k)
        sr, sh = first(hits, q["stale_evidence"], k)
        o.update(new=nr, stale=sr, win=nr is not None and (sr is None or nr < sr), stale_marked=bool(sh and sh["sb"]))
    elif c == "salience":
        ir, _ = first(hits, q["evidence"], k)
        orr, _ = first(hits, q["other_evidence"], k)
        o.update(imp=ir, other=orr, important_first=ir is not None and (orr is None or ir < orr))
    elif c in ("one-shot", "direct"):
        r, _ = first(hits, q["evidence"], k)
        o.update(rank=r, hit=r is not None, hit1=r == 1)
    elif c == "association":
        rs = [first(hits, gold(hp), k)[0] for hp in q["hops"]]
        o.update(hops=rs, all_hops=all(r is not None for r in rs), anchor=rs[0] is not None)
    elif c == "topic-summary":
        rs = [first(hits, gold(f), k)[0] for f in q["key_facts"]]
        o.update(facts=sum(r is not None for r in rs), n=len(rs))
    o["marks"] = [(h["cid"], h["sb"]["cid"]) for h in hits[:k] if h["sb"]]
    return o


def score_v7(q, v, k=5):
    hits, o = v["hits"], OrderedDict()
    o["abst"] = abstained(v)
    r, _ = first(hits, q.get("evidence") or [], k)
    o.update(rank=r, hit=r is not None, hit1=r == 1)
    if q["category"] == "relearn":
        top = hits[0]["text"] if hits else ""
        o["relearn_correct"] = r is not None and not any(has(top, s) for s in q.get("stale") or [])
    o["marks"] = [(h["cid"], h["sb"]["cid"]) for h in hits[:k] if h["sb"]]
    return o


# loss rows: (name, category filter, k, fn(score) -> value, +1 if higher is better)
def dev2_rows():
    rows = []
    for k in (5, 10):
        rows += [(f"correction-true win@{k}", "correction-true", k, lambda s: s["win"], 1),
                 (f"correction-trap orig_above_trap@{k}", "correction-trap", k, lambda s: s["above"], 1),
                 (f"association all_hops@{k}", "association", k, lambda s: s["all_hops"], 1),
                 (f"topic-summary fact_coverage@{k}", "topic-summary", k, lambda s: s["facts"] / s["n"], 1),
                 (f"one-shot hit@{k}", "one-shot", k, lambda s: s["hit"], 1),
                 (f"unanswerable abstain (n={k})", "unanswerable", k, lambda s: s["abst"], 1),
                 (f"answerable false_abstention (n={k})", "answerable", k, lambda s: s["abst"], -1)]
    rows.append(("still-true hit@1", "still-true", 5, lambda s: s["hit1"], 1))
    return rows


def rd_rows():
    rows = []
    for k in (5, 10):
        rows += [(f"association all_hops_hit@{k}", "association", k, lambda s: s["all_hops"], 1),
                 (f"topic-summary facts@{k}", "topic-summary", k, lambda s: s["facts"], 1),
                 (f"correction win@{k}", "correction", k, lambda s: s["win"], 1),
                 (f"salience important_first@{k}", "salience", k, lambda s: s["important_first"], 1),
                 (f"one-shot hit@{k}", "one-shot", k, lambda s: s["hit"], 1),
                 (f"direct hit@{k}", "direct", k, lambda s: s["hit"], 1),
                 (f"unanswerable abstain@{k}", "unanswerable", k, lambda s: s["abst"], 1),
                 (f"answerable false_abstention@{k}", "answerable", k, lambda s: s["abst"], -1)]
    return rows


REPORTED = {"rd": [("one-shot hit@1", "one-shot", 5, lambda s: s["hit1"], 1), ("direct hit@1", "direct", 5, lambda s: s["hit1"], 1)],
            "dev2": [("one-shot hit@1", "one-shot", 5, lambda s: s["hit1"], 1)], "v7": []}


def v7_rows():
    return [("answerable hit@5", "answerable", 5, lambda s: s["hit"], 1),
            ("relearn correct", "relearn", 5, lambda s: s["relearn_correct"], 1),
            ("unanswerable abstain", "unanswerable", 5, lambda s: s["abst"], 1),
            ("answerable false_abstention", "answerable", 5, lambda s: s["abst"], -1)]


def select(q, flt):
    if flt == "answerable":
        return bool(q.get("answerable"))
    if flt == "unanswerable":
        return not q.get("answerable")
    return q["category"] == flt


def compare_rows(rows, qs, sa, sb):
    out = OrderedDict()
    for name, flt, k, fn, d in rows:
        lost, gained = [], []
        for q in qs:
            if not select(q, flt) or (q["id"], k) not in sa:
                continue
            a, b = float(fn(sa[(q["id"], k)])), float(fn(sb[(q["id"], k)]))
            if a != b:
                ((gained if (b - a) * d > 0 else lost)).append(q["id"])
        out[name] = (lost, gained)
    return out


SCORER = {"dev2": score_dev2, "rd": score_rd, "v7": score_v7}


def scores(split, qs, lst):
    sc = OrderedDict()
    for q in qs:
        for k in KS[split]:
            if (q["id"], k) in lst:
                sc[(q["id"], k)] = SCORER[split](q, lst[(q["id"], k)], k) if split != "v7" else score_v7(q, lst[(q["id"], k)])
    return sc


def mcnemar(b, c):
    from math import comb
    n = b + c
    if n == 0:
        return 1.0
    return min(1.0, 2 * sum(comb(n, i) for i in range(min(b, c) + 1)) / 2 ** n)


# ---------------------------------------------------------------- reports
def P(*a):
    print(*a)


def section(t):
    P("\n" + "=" * 100 + "\n" + t + "\n" + "=" * 100)


def invariants(a0, c8):
    i3, i4, moved, marked = [], [], [], []
    for key in sorted(set(a0) | set(c8)):
        x, y = a0.get(key), c8.get(key)
        if x is None or y is None:
            i3.append(key)
            continue
        if x["conf"] != y["conf"] or Counter(hkey(h) for h in x["hits"]) != Counter(hkey(h) for h in y["hits"]):
            i3.append(key)
        if x["conf"] == "none" and (full_sig(x) != full_sig(y)):
            i4.append(key)
        if [hkey(h) for h in x["hits"]] != [hkey(h) for h in y["hits"]]:
            moved.append(key)
        if any(h["sb"] for h in y["hits"]):
            marked.append(key)
        if any(h["sb"] for h in x["hits"]):
            i3.append(("A0 HAS MARK",) + key)
    return i3, i4, moved, marked


def fmt_list(v, k=None):
    out = []
    for i, h in enumerate(v["hits"][:k], 1):
        m = f"[m<-{h['sb']['cid']}]" if h.get("sb") else (f"[m<-{h['sbid']}]" if h.get("sbid") else "")
        out.append(f"{h['cid']}:{os.path.basename(h['src'])}{m}")
    return f"conf={v['conf']} " + " ".join(out)


def records(listing):
    out = []
    for r in (listing or {}).get("records") or []:
        out.append(OrderedDict([("status", r.get("status")), ("old", r["old"]["chunk_id"]), ("new", r["new"]["chunk_id"]),
                                ("old_src", base(r["old"].get("source"))), ("new_src", base(r["new"].get("source"))),
                                ("old_sent", r["old"].get("sentence")), ("new_sent", r["new"].get("sentence")),
                                ("cos", round(r.get("cosine") or 0, 4)), ("cue", r.get("cue")), ("cue_pos", r.get("cue_pos")),
                                ("vtype", r.get("vtype")), ("file", r.get("file")), ("live", r.get("live"))]))
    return out


def transform(a0, c8):
    pos = {h["cid"]: i for i, h in enumerate(a0["hits"])}
    return ([(pos.get(h["cid"]), h["sbid"] if "sbid" in h else (h["sb"]["cid"] if h["sb"] else None)) for h in c8["hits"]],
            a0["conf"] == c8["conf"])


def main():
    res = OrderedDict()
    for split in os.environ.get("SPLITS", "dev2 rd v7").split():
        qs = [json.loads(l) for l in open(QS[split]) if l.strip()]
        if split == "v7":
            qs = [q for q in qs if q["category"] != "book-detail"]
        qby = {q["id"]: q for q in qs}
        da, a0 = load_full(V + f"{split}-A0.full.json")
        dc, c8 = load_full(V + f"{split}-CORR8.full.json")
        section(f"{split}: my runs (binary {dc['bin_sha256'][:12]}), {len(a0)} A0 lists, {len(c8)} CORR8 lists")
        P(f"A0 config: {da['config']!r}\nCORR8 config: {dc['config']!r}")
        P(f"store unchanged by my search pass: A0 {da['store_unchanged']}, CORR8 {dc['store_unchanged']}")
        P("status corrections A0:", {k: da['status']['corrections'].get(k) for k in ('enabled', 'params_hash', 'detector', 'application', 'supersessions', 'possible_conflicts')})
        P("status corrections C8:", {k: dc['status']['corrections'].get(k) for k in ('enabled', 'params_hash', 'detector', 'application', 'supersessions', 'possible_conflicts')})

        # (2) capture vs the harness's stored lists of the same run
        for arm, lst in (("A0", a0), ("CORR8", c8)):
            _, hl, _ = load_harness(V + f"{split}-{arm}.json")
            pj = project(lst)
            diff = [k for k in hl if proj_sig(hl[k]) != proj_sig(pj[k])]
            P(f"capture check {arm}: my full-JSON pass vs the harness's stored lists: {len(diff)} of {len(hl)} differ {diff[:5]}")

        # (1) invariants and changed lists
        i3, i4, moved, marked = invariants(a0, c8)
        P(f"I3 (CORR8 list = permutation of A0's, same confidence; A0 unmarked) violations: {len(i3)} {i3[:5]}")
        P(f"I4 (confidence none -> identical, unmarked) violations: {len(i4)} {i4[:5]}")
        changed = sorted(set(moved) | set(marked))
        P(f"lists CORR8 changes: {len(changed)} (reordered {len(moved)}, marked only {len(set(marked) - set(moved))})")
        for key in changed:
            P(f"  {key[0]}@{key[1]}: A0 {fmt_list(a0[key])}\n  {' ' * len(key[0])}   C8 {fmt_list(c8[key])}")

        sa, sc = scores(split, qs, a0), scores(split, qs, c8)
        rows = {"dev2": dev2_rows, "rd": rd_rows, "v7": v7_rows}[split]()
        cmp_ = compare_rows(rows, qs, sa, sc)
        lost = {n: l for n, (l, g) in cmp_.items() if l}
        gained = {n: g for n, (l, g) in cmp_.items() if g}
        rep = compare_rows(REPORTED[split], qs, sa, sc)
        P(f"lost questions (CORR8 vs A0, {len(rows)} loss rows): {lost or 'none'}")
        P(f"gains: {gained or 'none'}")
        P(f"reported (not losses): {dict((n, x) for n, x in rep.items() if x[0] or x[1]) or 'no change'}")
        out = OrderedDict(lost=lost, gained=gained, changed=[f"{a}@{b}" for a, b in changed], i3=len(i3), i4=len(i4))

        if split == "dev2":
            for k in (5, 10):
                wa = sorted(q["id"] for q in qs if q["category"] == "correction-true" and sa[(q["id"], k)]["win"])
                wc = sorted(q["id"] for q in qs if q["category"] == "correction-true" and sc[(q["id"], k)]["win"])
                g, l = sorted(set(wc) - set(wa)), sorted(set(wa) - set(wc))
                P(f"correction-true win@{k}: A0 {len(wa)}/16 -> CORR8 {len(wc)}/16; +{len(g)} {g} / -{len(l)} {l}; McNemar p {mcnemar(len(g), len(l)):.3f}")
                out[f"win@{k}"] = (len(wa), len(wc), g, l)
                # false supersessions: trap's original marked, or rank flip vs A0
                fs = []
                for q in qs:
                    if q["category"] != "correction-trap":
                        continue
                    x, y = sa[(q["id"], k)], sc[(q["id"], k)]
                    flip = x["above"] and y["trap"] is not None and (y["orig"] is None or y["trap"] < y["orig"])
                    if y["orig_marked"] or flip or y["any_mark_from_trap"]:
                        fs.append((q["id"], "marked" if y["orig_marked"] else "", "flip" if flip else "", "trap-mark" if y["any_mark_from_trap"] else ""))
                P(f"false supersessions @{k} (trap original marked, rank flip below trap vs A0, or any hit marked by the trap passage): {len(fs)} {fs}")
                out[f"false_sup@{k}"] = fs
                tm = [q["id"] for q in qs if q["category"] == "correction-trap" and sc[(q["id"], k)]["marks"]]
                P(f"  trap questions with any mark in the CORR8 list @{k}: {tm}")
            st = [q for q in qs if q["category"] == "still-true"]
            h1a = [q["id"] for q in st if sa[(q["id"], 5)]["hit1"]]
            h1c = [q["id"] for q in st if sc[(q["id"], 5)]["hit1"]]
            ret = [i for i in h1a if i in h1c]
            mk = {k: [q["id"] for q in st if sc[(q["id"], k)]["marked"]] for k in (5, 10)}
            P(f"still-true hit@1: A0 {len(h1a)}/12 -> CORR8 {len(h1c)}/12; retention {len(ret)}/{len(h1a)}; marked still-true facts @5 {mk[5]} @10 {mk[10]}")
            out["still_true"] = (len(h1a), len(h1c), len(ret), mk)
            ct = [q for q in qs if q["category"] == "correction-true"]
            P("correction-true per question (K=5 then 10): new/stale rank, win, stale marked, marked by new, mark names stale")
            for q in ct:
                row = []
                for k in (5, 10):
                    x, y = sa[(q["id"], k)], sc[(q["id"], k)]
                    row.append(f"A0 {x['new']}/{x['stale']}{' W' if x['win'] else ''} C8 {y['new']}/{y['stale']}{' W' if y['win'] else ''}"
                               f"{' M' if y['stale_marked'] else ''}{'n' if y['stale_marked_by_new'] else ''}{'s' if y['mark_names_stale'] else ''}")
                P(f"  {q['id']} ({q.get('learned_as', '') or ('note' if str(q.get('doc','')).startswith('note:') else 'file')}, cue {q.get('cue')!r}): " + " | ".join(row))
            # my scorer vs the harness flags (same run)
            for arm, sco in (("A0", sa), ("CORR8", sc)):
                _, _, fl = load_harness(V + f"dev2-{arm}.json")
                bad = []
                for q in qs:
                    for k in (5, 10):
                        f, s = fl[(q["id"], k)], sco[(q["id"], k)]
                        c = q["category"]
                        pairs = []
                        if c == "correction-true":
                            pairs = [(f.get("new_rank"), s["new"]), (f.get("stale_rank"), s["stale"]), (bool(f.get("win")), s["win"]),
                                     (bool(f.get("stale_marked")), s["stale_marked"]), (bool(f.get("stale_marked_by_new")), s["stale_marked_by_new"]),
                                     (bool(f.get("stale_mark_names_stale")), s["mark_names_stale"])]
                        elif c == "correction-trap":
                            pairs = [(f.get("orig_rank"), s["orig"]), (f.get("trap_rank"), s["trap"]), (bool(f.get("orig_marked")), s["orig_marked"])]
                        elif c in ("still-true", "one-shot"):
                            pairs = [(f.get("rank"), s["rank"])]
                        elif c == "association":
                            pairs = [(bool(f.get("all_hops_hit")), s["all_hops"])]
                        elif c == "topic-summary":
                            pairs = [(round(f.get("coverage"), 6), round(s["facts"] / s["n"], 6))]
                        pairs.append((bool(f.get("abstained")), s["abst"]))
                        if any(a != b for a, b in pairs):
                            bad.append((q["id"], k, pairs))
                P(f"my DEV2 scorer vs the harness's flags ({arm}): {len(bad)} disagreements {bad[:3]}")
                if arm == "CORR8":
                    summ = json.load(open(V + "dev2-CORR8.json"))["phases"]["main"]["summary"]["lists"]
                    P("  harness summary lists (false supersessions / retention):",
                      {k: v for k, v in summ.items() if any(t in k for t in ("false_sup", "retention", "retained"))})
        if split == "rd":
            for k in (5, 10):
                wa = sorted(q["id"] for q in qs if q["category"] == "correction" and sa[(q["id"], k)]["win"])
                wc = sorted(q["id"] for q in qs if q["category"] == "correction" and sc[(q["id"], k)]["win"])
                g, l = sorted(set(wc) - set(wa)), sorted(set(wa) - set(wc))
                P(f"correction win@{k}: A0 {len(wa)}/10 -> CORR8 {len(wc)}/10; +{len(g)} {g} / -{len(l)} {l}; McNemar p {mcnemar(len(g), len(l)):.3f}")
                out[f"win@{k}"] = (len(wa), len(wc), g, l)
            _, _, fl = load_harness(V + "rd-CORR8.json")
            bad = [(q["id"], k) for q in qs for k in (5, 10) if q["category"] == "correction" and
                   (fl[(q["id"], k)].get("new_rank"), fl[(q["id"], k)].get("stale_rank")) != (sc[(q["id"], k)]["new"], sc[(q["id"], k)]["stale"])]
            P(f"my RD correction scorer vs harness flags (CORR8): {len(bad)} disagreements {bad}")

        # (4) records
        rc = records(dc["dream_list"])
        conf = [r for r in rc if r["status"] == "confirmed"]
        P(f"records in my CORR8 store: {len(rc)} ({len(conf)} confirmed); A0 store: {len(records(da['dream_list']))}")
        for r in rc:
            P(f"  {r['status']} {r['old']}<-{r['new']} cos {r['cos']} cue {r['cue']!r}@{r['cue_pos']} {r['vtype']} {r['file']} | "
              f"OLD {r['old_src']}: {r['old_sent'][:90]!r} | NEW {r['new_src']}: {r['new_sent'][:90]!r}")
        fz = {"dev2": "dev2-CORR8-r1.json", "rd": "rd-CORR8.json", "v7": "v7-CORR8.json"}[split]
        for label, path in (("merge", M + "lists/" + fz), ("frozen", F + "lists/" + fz)):
            if not os.path.exists(path):
                P(f"  {label} listing missing: {path}")
                continue
            other = records(json.load(open(path)))
            key = lambda r: (r["status"], r["old"], r["new"], r["old_sent"], r["new_sent"])  # noqa: E731
            mine, theirs = {key(r): r for r in rc}, {key(r): r for r in other}
            P(f"  vs {label} listing ({len(other)} records): only mine {[(k[1], k[2]) for k in mine if k not in theirs]}; "
              f"only {label} {[(k[1], k[2], k[0]) for k in theirs if k not in mine]}")
            for k in mine:
                if k in theirs and (mine[k]["cos"], mine[k]["cue"], mine[k]["cue_pos"]) != (theirs[k]["cos"], theirs[k]["cue"], theirs[k]["cue_pos"]):
                    P(f"    {k[1]}<-{k[2]}: cos/cue {label} {theirs[k]['cos']} {theirs[k]['cue']}@{theirs[k]['cue_pos']} -> mine {mine[k]['cos']} {mine[k]['cue']}@{mine[k]['cue_pos']}")
            for k in theirs:
                if k not in mine:
                    t = theirs[k]
                    P(f"    only {label}: {t['old']}<-{t['new']} cos {t['cos']} cue {t['cue']!r}@{t['cue_pos']} | OLD {t['old_sent'][:80]!r} | NEW {t['new_sent'][:80]!r}")

        # (3) vs the merge's runs and the frozen runs
        pa, pc = project(a0), project(c8)
        for label, d0, d8 in (("merge (corrections-v4-combined)", M + {"dev2": "dev2-A0-r1.json"}.get(split, f"{split}-A0.json"),
                               M + {"dev2": "dev2-CORR8-r1.json"}.get(split, f"{split}-CORR8.json")),
                              ("frozen CORR8 (corrections-v4, pre-fix)", F + {"dev2": "dev2-A0-r1.json"}.get(split, f"{split}-A0.json"),
                               F + {"dev2": "dev2-CORR8-r1.json"}.get(split, f"{split}-CORR8.json"))):
            _, fa, ffa = load_harness(d0)
            _, fc, ffc = load_harness(d8)
            keys = sorted(set(fc) & set(pc))
            da0 = [k for k in keys if proj_sig(fa[k]) != proj_sig(pa[k])]
            dc8 = [k for k in keys if proj_sig(fc[k]) != proj_sig(pc[k])]
            dc8_ids = [k for k in keys if proj_sig(fc[k], score=False) != proj_sig(pc[k], score=False)]
            P(f"\nvs {label}: A0 lists differ {len(da0)}/{len(keys)}; CORR8 lists differ {len(dc8)}/{len(keys)} "
              f"(ignoring scores: {len(dc8_ids)})")
            cats = OrderedDict()
            for k in dc8:
                tf = proj_sig(fa[k]) != proj_sig(fc[k])
                tn = proj_sig(pa[k]) != proj_sig(pc[k])
                a0d = proj_sig(fa[k]) != proj_sig(pa[k])
                if not tf and not tn:
                    cat = "corrections act in neither; A0 lists differ" if a0d else "?? corrections act in neither and A0 equal"
                else:
                    cat = f"corrections act: {label.split()[0]}={'y' if tf else 'n'}, mine={'y' if tn else 'n'}"
                    if tf and tn:
                        cat += "; same transformation" if transform(fa[k], fc[k]) == transform(pa[k], pc[k]) else "; DIFFERENT transformation"
                cats.setdefault(cat, []).append(k)
            for cat, ks in cats.items():
                P(f"  {cat}: {len(ks)}: " + ", ".join(f"{a}@{b}" for a, b in ks[:40]) + (" ..." if len(ks) > 40 else ""))
                if "act:" in cat:
                    for k in ks:
                        P(f"     {k[0]}@{k[1]}: {label.split()[0]} A0 {fmt_list(fa[k])}\n{' ' * (len(k[0]) + 10)}{label.split()[0]} C8 {fmt_list(fc[k])}\n"
                          f"{' ' * (len(k[0]) + 10)}mine A0 {fmt_list(pa[k])}\n{' ' * (len(k[0]) + 10)}mine C8 {fmt_list(pc[k])}")
            nohit = [k for k in da0 if not any(h["src"].startswith("note:") for h in fa[k]["hits"] + pa[k]["hits"])]
            P(f"  A0 differences without a note hit in either list: {len(nohit)} {[f'{a}@{b}' for a, b in nohit][:20]}")
            # question level: their harness flags vs my own scores
            if split == "dev2":
                for k in (5, 10):
                    w_f = sorted(q["id"] for q in qs if q["category"] == "correction-true" and ffc[(q["id"], k)].get("win"))
                    w_m = sorted(q["id"] for q in qs if q["category"] == "correction-true" and sc[(q["id"], k)]["win"])
                    P(f"  win@{k}: {label.split()[0]} {len(w_f)} {w_f} -> mine {len(w_m)} {w_m}")
                fl = OrderedDict()
                for name, flt, k, fn, d in dev2_rows() + REPORTED["dev2"]:
                    for q in qs:
                        if not select(q, flt):
                            continue
                        f = ffc[(q["id"], k)]
                        m = sc[(q["id"], k)]
                        fv = {"correction-true": lambda: f.get("win"), "correction-trap": lambda: f.get("orig_above_trap"),
                              "association": lambda: f.get("all_hops_hit"), "topic-summary": lambda: f.get("coverage"),
                              "one-shot": lambda: f.get("hit1") if name == "one-shot hit@1" else f.get("hit"),
                              "still-true": lambda: f.get("hit1")}.get(flt, lambda: f.get("abstained"))()
                        mv = fn(m)
                        if float(bool(fv) if not isinstance(fv, float) else fv) != float(mv):
                            fl.setdefault(name, []).append((q["id"], fv, mv))
                P(f"  question-level changes {label.split()[0]} CORR8 -> my CORR8: {dict(fl) or 'none'}")
            if split == "rd":
                for k in (5, 10):
                    w_f = sorted(q["id"] for q in qs if q["category"] == "correction" and ffc[(q["id"], k)].get("win"))
                    w_m = sorted(q["id"] for q in qs if q["category"] == "correction" and sc[(q["id"], k)]["win"])
                    P(f"  win@{k}: {label.split()[0]} {len(w_f)} {w_f} -> mine {len(w_m)} {w_m}")
        res[split] = out

    # (3b) frozen CORR8 re-run today with the frozen binary (full chunk texts), DEV2
    if os.path.exists(V + "fz-dev2-CORR8.full.json"):
        section("DEV2: frozen binary c988e13f re-run on 2026-12-01 (full chunk texts) vs my HEAD runs")
        qs = [json.loads(l) for l in open(QS["dev2"]) if l.strip()]
        dfa, fa = load_full(V + "fz-dev2-A0.full.json")
        dfc, fc = load_full(V + "fz-dev2-CORR8.full.json")
        _, a0 = load_full(V + "dev2-A0.full.json")
        _, c8 = load_full(V + "dev2-CORR8.full.json")
        P(f"frozen binary {dfc['bin_sha256'][:16]}; store unchanged by my pass: {dfa['store_unchanged']} {dfc['store_unchanged']}")
        for lab, lst, ref in (("A0", fa, F + "dev2-A0-r1.json"), ("CORR8", fc, F + "dev2-CORR8-r1.json")):
            _, hl, _ = load_harness(ref)
            pj = project(lst)
            diff = [k for k in hl if proj_sig(hl[k]) != proj_sig(pj[k])]
            P(f"re-run reproduces the committed frozen {lab} run (every stored field): {len(hl) - len(diff)} of {len(hl)}; differ {diff[:6]}")
        def fsig(v):  # full texts, no scores
            return (v["conf"], tuple((h["src"], h["text"], h["rel"], h["sb"]["cid"] if h["sb"] else None) for h in v["hits"]))
        def tsig(v):  # full texts in order only
            return tuple(h["text"] for h in v["hits"])
        keys = sorted(c8)
        d_all = [k for k in keys if full_sig(fc[k]) != full_sig(c8[k])]
        d_txt = [k for k in keys if tsig(fc[k]) != tsig(c8[k])]
        d_f = [k for k in keys if fsig(fc[k]) != fsig(c8[k])]
        P(f"CORR8 lists frozen vs mine: differ in any field {len(d_all)}/{len(keys)}; in (source, full text, relevance, mark) {len(d_f)}; in the ordered full texts alone {len(d_txt)}")
        cats = OrderedDict()
        for k in d_all:
            tf = full_sig(fa[k]) != full_sig(fc[k]); tn = full_sig(a0[k]) != full_sig(c8[k]); a0d = full_sig(fa[k]) != full_sig(a0[k])
            if not tf and not tn:
                cat = "corrections act in neither build; A0 lists differ" if a0d else "?? neither, A0 equal"
            else:
                cat = f"corrections act: frozen={'y' if tf else 'n'}, mine={'y' if tn else 'n'}"
                if tf and tn:
                    def tr(a, c):
                        pos = {h["text"]: i for i, h in enumerate(a["hits"])}
                        tx = {h["cid"]: h["text"] for h in c["hits"]}
                        return [(pos.get(h["text"]), (h["sb"]["statement"], h["sb"]["updates"]) if h["sb"] else None) for h in c["hits"]]
                    cat += "; same transformation (by full text, mark sentences)" if tr(fa[k], fc[k]) == tr(a0[k], c8[k]) else "; DIFFERENT transformation"
            cats.setdefault(cat, []).append(k)
        for cat, ks in cats.items():
            P(f"  {cat}: {len(ks)}: " + ", ".join(f"{a}@{b}" for a, b in ks))
        notes = [k for k in cats.get("corrections act in neither build; A0 lists differ", [])
                 if any(h["src"].startswith("note:") for h in fa[k]["hits"] + a0[k]["hits"])]
        P(f"  of the A0-only differences, with a note hit in either list: {len(notes)}")
        txt_a0 = [k for k in keys if tsig(fa[k]) != tsig(a0[k])]
        P(f"  A0 lists whose ordered full texts differ (frozen vs mine): {len(txt_a0)}: " + ", ".join(f"{a}@{b}" for a, b in txt_a0))
        sfa, sfc = scores("dev2", qs, fa), scores("dev2", qs, fc)
        sa, sc = scores("dev2", qs, a0), scores("dev2", qs, c8)
        P("  frozen CORR8 vs frozen A0 (re-run): lost " + str({n: l for n, (l, g) in compare_rows(dev2_rows(), qs, sfa, sfc).items() if l} or "none")
          + "; gained " + str({n: g for n, (l, g) in compare_rows(dev2_rows(), qs, sfa, sfc).items() if g}))
        ch = {n: x for n, x in compare_rows(dev2_rows() + REPORTED["dev2"], qs, sfc, sc).items() if x[0] or x[1]}
        P(f"  question level, frozen CORR8 -> my CORR8 (lost, gained): {ch}")
        cha = {n: x for n, x in compare_rows(dev2_rows() + REPORTED["dev2"], qs, sfa, sa).items() if x[0] or x[1]}
        P(f"  question level, frozen A0 -> my A0 (lost, gained): {cha}")
        for k in (5, 10):
            w = lambda S: sorted(q["id"] for q in qs if q["category"] == "correction-true" and S[(q["id"], k)]["win"])  # noqa: E731
            P(f"  win@{k}: frozen A0 {len(w(sfa))} {w(sfa)}; frozen CORR8 {len(w(sfc))} {w(sfc)}; my A0 {len(w(sa))}; my CORR8 {len(w(sc))} {w(sc)}")

    # (5) date independence
    section("date independence: CORR8 with local date 2026-12-02 (TZ=Pacific/Kiritimati) vs 2026-12-01")
    for split in [x for x in os.environ.get("SPLITS", "dev2 rd v7").split() if x != "v7"]:
        p = V + f"{split}-CORR8-tz.full.json"
        if not os.path.exists(p):
            P(f"{split}: no tz run")
            continue
        dt, lt = load_full(p)
        _, c8 = load_full(V + f"{split}-CORR8.full.json")
        dd = [k for k in c8 if full_sig(c8[k], dated=False) != full_sig(lt[k], dated=False)]
        ddat = [k for k in c8 if full_sig(c8[k]) != full_sig(lt[k])]
        titles = sorted({h["title"] for v in lt.values() for h in v["hits"] if h["src"].startswith("note:")})
        P(f"{split}: lists differ ignoring shown note titles/learned_at: {len(dd)}/{len(c8)} {dd[:5]}; "
          f"with them: {len(ddat)}; note titles shown in the tz run: {titles}; tz={dt['tz']}")
        r1 = [(r["status"], r["old"], r["new"], r["old_sent"], r["new_sent"], r["cos"], r["cue"]) for r in records(json.load(open(V + f"{split}-CORR8.full.json"))["dream_list"])]
        r2 = [(r["status"], r["old"], r["new"], r["old_sent"], r["new_sent"], r["cos"], r["cue"]) for r in records(dt["dream_list"])]
        P(f"{split}: records equal across dates: {r1 == r2} ({len(r1)} vs {len(r2)})")
    json.dump(res, open(V + "compare-summary.json", "w"), indent=1, default=str)


if __name__ == "__main__":
    main()
