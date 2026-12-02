#!/usr/bin/env python3
"""Behaviour accounting of the combined build (v0.8/corrections merge: P fixes + CORR8) on the dev
splits: list-by-list against (a) the frozen CORR8 runs (eval/research2/results/corrections-v4/) and
(b) A0 of the combined build; plus the R5 P runs (P build, CORR5 / off) as references for A0 and
CORR5. Dev only. Reads result files; runs nothing.

  python3 analyze.py > accounting.txt
"""
import json, os, sys
from collections import OrderedDict
sys.dont_write_bytecode = True
WT = "/home/cwolff/Code/sage-r4-wt/v08"
for p in ("eval/research2", "eval/research", "eval"):
    sys.path.insert(0, os.path.join(WT, p))
import frozen_corrections_check as fcc  # noqa: E402
import corrections_v4_dev as c4  # noqa: E402

N = "/tmp/sage-r5i-eval/res/"          # combined build
F = f"{WT}/eval/research2/results/corrections-v4/"   # frozen A8 runs (research binary c988e13f...)
P = "/tmp/sage-r5p-results/"            # R5 P runs (P binary 6f83a01, 2026-12-01)

def L(p):
    return fcc.lists(c4.load(p))

def same(a, b):
    wc = all(h.get("chunk_id") is not None for h in a["hits"] + b["hits"])
    wr = all(h.get("rerank_score") is not None for h in a["hits"] + b["hits"])
    return (a["confidence"], a["abstained"], [fcc.hit_key(h, wc, wr) for h in a["hits"]]) == \
           (b["confidence"], b["abstained"], [fcc.hit_key(h, wc, wr) for h in b["hits"]])

def ids(x):
    return [(h.get("chunk_id"), h.get("source").split("/corpus/")[-1] if h.get("source") else None) for h in x["hits"]]

def marks(x):
    return sorted((h.get("chunk_id"), fcc.superseded_id(h.get("superseded_by"))) for h in x["hits"] if h.get("superseded_by") is not None)

def short(src):
    s = (src or "").split("/corpus/")[-1]
    return s.replace("docs/", "").replace("later/", "L:")

def fmt(x):
    out = []
    for h in x["hits"]:
        m = fcc.superseded_id(h.get("superseded_by"))
        out.append(f"{h.get('chunk_id')}:{short(h.get('source'))}" + (f"[m<-{m}]" if m is not None else ""))
    return f"conf={x['confidence']} " + " ".join(out)

def transform(a0, c8):
    """How corrections turned the A0 list into the CORR8 list: each CORR8 hit's position in the A0
    list (by chunk id) and its mark (the newer chunk id), plus confidence and abstention."""
    pos = {h.get("chunk_id"): i for i, h in enumerate(a0["hits"])}
    return ([(pos.get(h.get("chunk_id")), fcc.superseded_id(h.get("superseded_by"))) for h in c8["hits"]],
            a0["confidence"] == c8["confidence"], a0["abstained"] == c8["abstained"])

def account(split, a0_f, c8_f, a0_n, c8_n, verbose=True, nd=None):
    print(f"\n######## {split}: combined CORR8 (default) vs frozen CORR8, explained through each build's A0")
    lf, cf, ln, cn = L(a0_f), L(c8_f), L(a0_n), L(c8_n)
    keys = sorted(set(cf) | set(cn))
    diff = [k for k in keys if not same(cf[k], cn[k])]
    print(f"lists: {len(keys)}; differ: {len(diff)}")
    cats = OrderedDict()
    for k in diff:
        tf = not same(lf[k], cf[k])   # corrections changed the list (frozen build)
        tn = not same(ln[k], cn[k])   # corrections changed the list (combined build)
        a0d = not same(lf[k], ln[k])  # P changed the A0 list
        if not tf and not tn:
            cat = "A0 only (corrections leave the list as A0's in both builds; the A0 lists differ)" if a0d else "?? neither"
        else:
            cat = f"corrections act: frozen={'yes' if tf else 'no'}, combined={'yes' if tn else 'no'}"
        cats.setdefault(cat, []).append(k)
    for cat, ks in cats.items():
        print(f"  {cat}: {len(ks)}")
        print("    " + ", ".join(f"{k[1]}@{k[2]}" for k in ks))
        if cat.startswith("corrections act: frozen=yes, combined=yes"):
            st = [k for k in ks if transform(lf[k], cf[k]) == transform(ln[k], cn[k])]
            print(f"    the same transformation of A0 (same moves, same marks) in both builds: {len(st)} of {len(ks)}"
                  + ("" if len(st) == len(ks) else f"; not: {[f'{k[1]}@{k[2]}' for k in ks if k not in st]}"))
    if nd:
        lnd = L(nd)
        f1 = {k for k in lf if not same(lf[k], lnd[k])}
        f2 = {k for k in lf if not same(lnd[k], ln[k])}
        print(f"\n  Attribution of the A0 differences through the fix-1-only build (1c6e451, R5's 'nd' run):")
        print(f"    fix 1 (newer edition) changes {len(f1)} A0 lists; fix 2 (note dates) then changes {len(f2)}; both: {len(f1 & f2)}")
        for cat, ks in cats.items():
            a = [k for k in ks if k in f1 and k not in f2]; b = [k for k in ks if k in f2 and k not in f1]; c = [k for k in ks if k in f1 and k in f2]
            o = [k for k in ks if k not in f1 and k not in f2]
            print(f"    [{cat[:40]}...] fix 1 only {len(a)} {[f'{k[1]}@{k[2]}' for k in a]}; fix 2 only {len(b)}; both {len(c)} {[f'{k[1]}@{k[2]}' for k in c]}; neither {len(o)} {[f'{k[1]}@{k[2]}' for k in o]}")
    # A0 differences: which involve a note hit, which the edition swap
    print(f"\n  A0 lists that differ (frozen A0 vs combined A0), by what differs:")
    a0diff = [k for k in sorted(lf) if not same(lf[k], ln[k])]
    by = OrderedDict()
    for k in a0diff:
        sf, sn = ids(lf[k]), ids(ln[k])
        srcs = {s for _, s in sf + sn}
        note = any((s or "").startswith("note:") for s in srcs)
        changed = {s for s in srcs if [x for x in sf if x[1] == s] != [x for x in sn if x[1] == s]}
        ed = any(any(t in (s or "") for t in ("2027", "2026")) for s in changed)
        if [c for c, _ in sf] == [c for c, _ in sn]:
            why = "same hits, same order (scores/relevance/confidence only)"
        else:
            why = "hits or order"
        tag = ("note hit in list" if note else "no note hit") + ("; 2026/2027 edition source moved" if ed else "") + f"; {why}"
        by.setdefault(tag, []).append(k)
    print(f"  {len(a0diff)} of {len(lf)}")
    for t, ks in by.items():
        print(f"    {t}: {len(ks)}: " + ", ".join(f"{k[1]}@{k[2]}" for k in ks))
    if verbose:
        print("\n  Lists where corrections act in either build (frozen / combined; A0 of each):")
        for cat, ks in cats.items():
            if not cat.startswith("corrections"):
                continue
            for k in ks:
                print(f"   {k[1]}@{k[2]}:")
                print(f"     A0  frozen  : {fmt(lf[k])}")
                print(f"     A0  combined: {fmt(ln[k])}")
                print(f"     C8  frozen  : {fmt(cf[k])}")
                print(f"     C8  combined: {fmt(cn[k])}")
    # lists the combined build's corrections change, and their marks
    print(f"\n  Combined build: lists CORR8 changes against its A0, and the marks:")
    for k in keys:
        if not same(ln[k], cn[k]):
            print(f"   {k[1]}@{k[2]}: marks {marks(cn[k])}; A0 order same set: {sorted(c for c,_ in ids(ln[k])) == sorted(c for c,_ in ids(cn[k]))}")
    print(f"\n  Frozen build: lists CORR8 changes against its A0, and the marks:")
    for k in keys:
        if not same(lf[k], cf[k]):
            print(f"   {k[1]}@{k[2]}: marks {marks(cf[k])}")

def frozen_line(name, ref, new):
    if not (os.path.exists(ref) and os.path.exists(new)):
        print(f"  {name}: missing"); return
    f = c4.frozen(c4.load(ref), c4.load(new))
    print(f"  {name}: {f['differ']} of {f['lists']} differ (only in one: {f['only_in_one']}); marked hits in new: {f['marked_hits_new']}")

print("== reproduction / reference checks (every hit field)")
for name, ref, new in [
    ("DEV2 combined A0 vs R5 P A0 (dev2-A0-after)", P + "dev2-A0-after.json", N + "dev2-A0-r1.json"),
    ("DEV2 combined CORR5 vs R5 P CORR5 (dev2-CORR5-after)", P + "dev2-CORR5-after.json", N + "dev2-CORR5.json"),
    ("DEV2 combined default vs combined corrections-v4.toml", N + "dev2-CORR8-r1.json", N + "dev2-CORR8-v4cfg.json"),
    ("DEV2 combined default vs frozen CORR8 r1", F + "dev2-CORR8-r1.json", N + "dev2-CORR8-r1.json"),
    ("DEV2 combined A0 vs frozen A0 r1", F + "dev2-A0-r1.json", N + "dev2-A0-r1.json"),
    ("rd combined A0 vs R5 P off (rd-off-after)", P + "rd-off-after.json", N + "rd-A0.json"),
    ("rd combined CORR5 vs R5 P on (rd-on-after)", P + "rd-on-after.json", N + "rd-CORR5.json"),
    ("rd combined default vs frozen CORR8", F + "rd-CORR8.json", N + "rd-CORR8.json"),
    ("rd combined A0 vs frozen A0", F + "rd-A0.json", N + "rd-A0.json"),
    ("v7 combined A0 vs frozen A0", F + "v7-A0.json", N + "v7-A0.json"),
    ("v7 combined CORR5 vs frozen CORR5", F + "v7-CORR5.json", N + "v7-CORR5.json"),
    ("v7 combined default vs frozen CORR8", F + "v7-CORR8.json", N + "v7-CORR8.json"),
    ("v7 combined default vs combined A0", N + "v7-A0.json", N + "v7-CORR8.json"),
]:
    frozen_line(name, ref, new)

if os.path.exists(N + "dev2-CORR8-r1.json"):
    account("DEV2", F + "dev2-A0-r1.json", F + "dev2-CORR8-r1.json", N + "dev2-A0-r1.json", N + "dev2-CORR8-r1.json",
            nd=P + "dev2-A0-nd.json")
if os.path.exists(N + "rd-CORR8.json"):
    account("research dev", F + "rd-A0.json", F + "rd-CORR8.json", N + "rd-A0.json", N + "rd-CORR8.json")
if os.path.exists(N + "v7-CORR8.json"):
    account("v0.7 dev", F + "v7-A0.json", F + "v7-CORR8.json", N + "v7-A0.json", N + "v7-CORR8.json")
