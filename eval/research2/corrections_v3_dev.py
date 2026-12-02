#!/usr/bin/env python3
"""Amendment A6 (CORR6) on the dev splits: the checks and comparisons of
docs/research/memory-cube-design.md §21.10 rules 1 and 2. Python 3 stdlib only; dev only (refuses
anything under ~/sage-eval-sealed). It reads harness results and `sage dream --list --json`
listings; it runs nothing.

  python3 eval/research2/corrections_v3_dev.py --res DIR --out report.json

DIR holds the runs under the names the dev note gives (dev2-A0-r1.json, dev2-CORR6-r1.json, ...,
rd-*.json, v7-*.json) and the listings in DIR/lists/.

- frozen: every hit field of a run against a reference (eval/research/frozen_corrections_check.py)
- reorder: I3 (a CORR6 list holds A0's hits with A0's confidence) and I4 (a list with confidence
  `none` is A0's list exactly)
- DEV2: paired comparisons (run_eval2.paired), the §21.8 lost questions, false supersessions
- research dev and v0.7 dev: cube_a3.rd_compare / v7_compare (§18.8's lost questions)
"""

import argparse
import json
import os
import sys
from collections import Counter, OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
EVAL = os.path.dirname(HERE)
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(EVAL, "research"))
sys.path.insert(0, EVAL)
import run_eval2  # noqa: E402
import cube_a3  # noqa: E402
import frozen_corrections_check as fcc  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
BOOT, SEED = 2000, 20261201
KS = [5, 10]


def load(p):
    if os.path.realpath(p).startswith(SEALED):
        raise SystemExit(f"refusing to read {p}: dev only")
    with open(p, encoding="utf-8") as f:
        return json.load(f)


# --------------------------------------------------------------------------
# rule 1: lists
# --------------------------------------------------------------------------

def frozen(ref, new):
    """frozen_corrections_check's comparison: (lists compared, differing keys, only-in-one keys)."""
    r, n = fcc.lists(ref), fcc.lists(new)
    diffs = []
    for key in sorted(set(r) & set(n)):
        a, b = r[key], n[key]
        wc = all(h.get("chunk_id") is not None for h in a["hits"] + b["hits"])
        wr = all(h.get("rerank_score") is not None for h in a["hits"] + b["hits"])
        if (a["confidence"], a["abstained"], [fcc.hit_key(h, wc, wr) for h in a["hits"]]) != \
                (b["confidence"], b["abstained"], [fcc.hit_key(h, wc, wr) for h in b["hits"]]):
            diffs.append("/".join(str(x) for x in key[1:]))
    marked = sum(1 for v in n.values() for h in v["hits"] if h.get("superseded_by") is not None)
    return OrderedDict([("lists", len(set(r) & set(n))), ("differ", len(diffs)), ("ids", diffs),
                        ("only_in_one", len(set(r) ^ set(n))), ("marked_hits_new", marked)])


def _hid(h):
    return (h.get("source"), h.get("chunk_id"), h.get("text"), h.get("score"), h.get("relevance"),
            h.get("rerank_score"))


def reorder(base, arm):
    """I3 and I4 against A0 of the same binary: per list, the same hits (as a multiset), the same
    confidence and abstention; with confidence `none`, the identical list and no mark."""
    b, a = fcc.lists(base), fcc.lists(arm)
    bad3, bad4, moved, marked = [], [], [], []
    for key in sorted(set(b) | set(a)):
        x, y = b.get(key), a.get(key)
        name = "/".join(str(k) for k in key[1:])
        if x is None or y is None:
            bad3.append(name)
            continue
        if (x["confidence"], x["abstained"]) != (y["confidence"], y["abstained"]) or \
                Counter(map(_hid, x["hits"])) != Counter(map(_hid, y["hits"])):
            bad3.append(name)
        if x["confidence"] == "none" and ([_hid(h) for h in x["hits"]] != [_hid(h) for h in y["hits"]] or
                                          any(h.get("superseded_by") is not None for h in y["hits"])):
            bad4.append(name)
        if [_hid(h) for h in x["hits"]] != [_hid(h) for h in y["hits"]]:
            moved.append(name)
        if any(h.get("superseded_by") is not None for h in y["hits"]):
            marked.append(name)
    return OrderedDict([("lists", len(set(b) | set(a))), ("i3_violations", bad3), ("i4_violations", bad4),
                        ("reordered", moved), ("with_a_mark", marked)])


def strip_record(r):
    r = json.loads(json.dumps(r))
    for side in ("old", "new"):
        if isinstance(r.get(side), dict):
            r[side].pop("learned_at", None)
            src = str(r[side].get("source") or "")
            r[side]["source"] = src.split("/corpus/", 1)[-1] if "/corpus/" in src else src
    return r


def listing_view(lst):
    files = OrderedDict()
    for n, f in (lst.get("files") or {}).items():
        files[n] = {k: v for k, v in f.items() if k != "bytes"}
    return {"files": files, "records": [strip_record(r) for r in lst.get("records") or []]}


# --------------------------------------------------------------------------
# DEV2
# --------------------------------------------------------------------------

# §21.8: lost question on DEV2 (metric key in run_eval2.paired, the direction that is a loss)
DEV2_LOSS = [("correction-true/win@5", -1), ("correction-true/win@10", -1),
             ("correction-trap/orig_above_trap@5", -1), ("correction-trap/orig_above_trap@10", -1),
             ("still-true/hit@1", -1),
             ("association/all_hops@5", -1), ("association/all_hops@10", -1),
             ("topic-summary/fact_coverage@5", -1), ("topic-summary/fact_coverage@10", -1),
             ("one-shot/hit@5", -1), ("one-shot/hit@10", -1),
             ("unanswerable/abstain (n=5)", -1), ("unanswerable/abstain (n=10)", -1),
             ("answerable/false_abstention (n=5)", +1), ("answerable/false_abstention (n=10)", +1)]


def qs(res, phase="main"):
    return res["phases"][phase]["questions"]


def dev2_paired(base, arm):
    return run_eval2.paired(qs(base), qs(arm), KS, False, BOOT, SEED)


def dev2_losses(p):
    out = OrderedDict()
    for key, direction in DEV2_LOSS:
        m = p.get(key)
        if not m:
            continue
        ids = m["worsened_ids"] if direction < 0 else m["improved_ids"]
        gains = m["improved_ids"] if direction < 0 else m["worsened_ids"]
        out[key] = {"lost": ids, "gained": gains}
    return out


def dev2_view(res):
    s = res["phases"]["main"]["summary"]
    recs = {r["id"]: r for r in qs(res)}

    def count(cat, k, key):
        return sum(1 for r in recs.values() if r["category"] == cat and (r["retrieval"].get(str(k)) or {}).get(key))
    out = OrderedDict()
    out["win@5"] = count("correction-true", 5, "win")
    out["win@10"] = count("correction-true", 10, "win")
    out["still_true_hit1"] = count("still-true", 5, "hit1")
    out["false_supersessions"] = {k: s["lists"].get(f"false_supersessions@{k}") for k in KS}
    out["lists"] = s["lists"]
    out["latency"] = res["phases"]["main"]["latency"]
    out["learn"] = {"corpus_s": res["learn"]["corpus"]["seconds"],
                    "timeline_s": res["learn"].get("timeline_seconds")}
    per = OrderedDict()
    for r in qs(res):
        if r["category"] not in ("correction-true", "correction-trap", "still-true"):
            continue
        row = OrderedDict()
        for k in KS:
            x = r["retrieval"].get(str(k)) or {}
            if r["category"] == "correction-true":
                row[k] = [x.get("new_rank"), x.get("stale_rank"), bool(x.get("win")), bool(x.get("stale_marked")),
                          bool(x.get("stale_marked_by_new")), bool(x.get("stale_mark_names_stale"))]
            elif r["category"] == "correction-trap":
                row[k] = [x.get("orig_rank"), x.get("trap_rank"), bool(x.get("orig_above_trap")),
                          bool(x.get("orig_marked")), bool(x.get("orig_marked_by_trap")),
                          bool(x.get("flipped_below_trap")), bool(x.get("false_supersession"))]
            else:
                row[k] = [x.get("rank"), bool(x.get("hit1")), bool(x.get("marked")), bool(x.get("mark_names_fact")),
                          x.get("retained_hit1")]
        per[r["id"]] = row
    out["per_question"] = per
    return out


# --------------------------------------------------------------------------

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--res", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    R = lambda n: os.path.join(a.res, n)  # noqa: E731
    REPO = os.path.dirname(EVAL)
    rep = OrderedDict()

    # rule 1(a), (b): reproduction of the v0.8 and frozen lists
    base = {
        "dev2-A0-r1 vs baseline-v0.8/dev-A0": ("eval/research2/results/baseline-v0.8/dev-A0.json", "dev2-A0-r1.json"),
        "dev2-A0-r2 vs baseline-v0.8/dev-A0": ("eval/research2/results/baseline-v0.8/dev-A0.json", "dev2-A0-r2.json"),
        "dev2-CORR5 vs baseline-v0.8/dev-CORR5": ("eval/research2/results/baseline-v0.8/dev-CORR5.json", "dev2-CORR5.json"),
        "rd-A0 vs frozen/cube-A5-rd-A0-pin": ("eval/research/results/frozen/cube-A5-rd-A0-pin.json", "rd-A0.json"),
        "rd-CORR5 vs frozen/cube-A5-rd-CORR5-pin": ("eval/research/results/frozen/cube-A5-rd-CORR5-pin.json", "rd-CORR5.json"),
        "v7-A0 vs frozen/cube-A5-v7-A0": ("eval/research/results/frozen/cube-A5-v7-A0.json", "v7-A0.json"),
        "v7-CORR5 vs frozen/cube-A5-v7-CORR5": ("eval/research/results/frozen/cube-A5-v7-CORR5.json", "v7-CORR5.json"),
        "rd-A0-today vs frozen/cube-A5-rd-A0-pin (note date 2026-12-01; reported)":
            ("eval/research/results/frozen/cube-A5-rd-A0-pin.json", "rd-A0-today.json"),
    }
    rep["frozen"] = OrderedDict((k, frozen(load(os.path.join(REPO, r)), load(R(n)))) for k, (r, n) in base.items()
                                if os.path.exists(R(n)))
    # rule 1(c): reorders of A0
    pairs = [("dev2-CORR6-r1", "dev2-A0-r1"), ("dev2-CORR6-r2", "dev2-A0-r1"), ("dev2-CORR6-p0", "dev2-A0-r1"),
             ("dev2-CORR6s", "dev2-A0-r1"), ("dev2-CORR5", "dev2-A0-r1"), ("rd-CORR6", "rd-A0"), ("rd-CORR6s", "rd-A0"),
             ("rd-CORR5", "rd-A0"), ("v7-CORR6", "v7-A0"), ("v7-CORR5", "v7-A0")]
    rep["reorder"] = OrderedDict((f"{x} vs {b}", reorder(load(R(b + ".json")), load(R(x + ".json"))))
                                 for x, b in pairs if os.path.exists(R(x + ".json")))
    # rule 1(d): repeat runs
    rep["repeats"] = OrderedDict()
    for x, y in (("dev2-CORR6-r1", "dev2-CORR6-r2"), ("dev2-CORR6-r1", "dev2-CORR6-p0"),
                 ("dev2-CORR6-r2", "dev2-CORR6-p0"), ("dev2-A0-r1", "dev2-A0-r2")):
        if os.path.exists(R(x + ".json")) and os.path.exists(R(y + ".json")):
            rep["repeats"][f"{y} vs {x}"] = frozen(load(R(x + ".json")), load(R(y + ".json")))
    lists = OrderedDict()
    for n in sorted(os.listdir(os.path.join(a.res, "lists"))):
        if n.endswith(".json"):
            lists[n[:-5]] = listing_view(load(os.path.join(a.res, "lists", n)))
    rep["records_equal"] = OrderedDict()
    for x, y in (("dev2-CORR6-r1", "dev2-CORR6-r2"), ("dev2-CORR6-r1", "dev2-CORR6-p0"),
                 ("dev2-CORR6-r1", "dev2-CORR6s"), ("rd-CORR6", "rd-CORR6s")):
        if x in lists and y in lists:
            rep["records_equal"][f"{y} vs {x}"] = lists[x] == lists[y]

    # DEV2
    a0 = load(R("dev2-A0-r1.json"))
    rep["dev2"] = OrderedDict()
    rep["dev2"]["A0"] = dev2_view(a0)
    for arm in ("CORR5", "CORR6-r1", "CORR6s", "CORR6-r2", "CORR6-p0", "A0-r2"):
        p = R(f"dev2-{arm}.json")
        if os.path.exists(p):
            res = load(p)
            v = dev2_view(res)
            pr = dev2_paired(a0, res)
            v["paired_vs_A0"] = pr
            v["lost_vs_A0"] = dev2_losses(pr)
            rep["dev2"][arm] = v
    if os.path.exists(R("dev2-CORR5.json")) and os.path.exists(R("dev2-CORR6-r1.json")):
        pr = dev2_paired(load(R("dev2-CORR5.json")), load(R("dev2-CORR6-r1.json")))
        rep["dev2"]["CORR6_vs_CORR5"] = {"paired": pr, "changes": dev2_losses(pr)}

    # research dev and v0.7 dev (§18.8)
    cube_a3.SEED = 20261130
    rep["rd"] = OrderedDict()
    _, rb = cube_a3.rd_phase(R("rd-A0.json"), "main")
    for arm in ("CORR5", "CORR6", "CORR6s"):
        if os.path.exists(R(f"rd-{arm}.json")):
            _, rx = cube_a3.rd_phase(R(f"rd-{arm}.json"), "main")
            cmp = cube_a3.rd_compare(rb, rx)
            rep["rd"][arm] = {"compare": cmp, "losses": cube_a3.losses_of(cmp),
                              "win@5": sum(1 for r in rx.values() if r["category"] == "correction"
                                           and r["retrieval"]["5"].get("win")),
                              "latency": load(R(f"rd-{arm}.json"))["phases"]["main"].get("latency")}
    _, c5 = cube_a3.rd_phase(R("rd-CORR5.json"), "main")
    _, c6 = cube_a3.rd_phase(R("rd-CORR6.json"), "main")
    rep["rd"]["CORR6_vs_CORR5"] = cube_a3.rd_compare(c5, c6)
    rep["rd"]["A0_win@5"] = sum(1 for r in rb.values() if r["category"] == "correction" and r["retrieval"]["5"].get("win"))
    rep["v7"] = OrderedDict()
    _, vb = cube_a3.v7_run(R("v7-A0.json"))
    for arm in ("CORR5", "CORR6"):
        if os.path.exists(R(f"v7-{arm}.json")):
            _, vx = cube_a3.v7_run(R(f"v7-{arm}.json"))
            cmp = cube_a3.v7_compare(vb, vx)
            rep["v7"][arm] = {"compare": cmp, "losses": cube_a3.losses_of(cmp)}
    rep["listings"] = lists
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(rep, f, indent=1)

    # short printout
    print("frozen:")
    for k, v in rep["frozen"].items():
        print(f"  {k}: {v['differ']} of {v['lists']} differ")
    print("reorder (I3, I4):")
    for k, v in rep["reorder"].items():
        print(f"  {k}: I3 {len(v['i3_violations'])}, I4 {len(v['i4_violations'])}; reordered {len(v['reordered'])}, "
              f"marked {len(v['with_a_mark'])}")
    print("repeats:")
    for k, v in rep["repeats"].items():
        print(f"  {k}: {v['differ']} of {v['lists']} differ")
    print("records equal:", dict(rep["records_equal"]))
    for arm, v in rep["dev2"].items():
        if arm == "CORR6_vs_CORR5":
            continue
        lost = {k: x["lost"] for k, x in (v.get("lost_vs_A0") or {}).items() if x["lost"]}
        print(f"DEV2 {arm}: win@5 {v['win@5']}/16, win@10 {v['win@10']}/16, still-true hit@1 {v['still_true_hit1']}/12, "
              f"false sup {v['false_supersessions']}, lost {lost}")
    for arm, v in rep["rd"].items():
        if isinstance(v, dict) and "losses" in v:
            print(f"rd {arm}: win@5 {v['win@5']}/10, losses {dict(v['losses'])}")
    for arm, v in rep["v7"].items():
        print(f"v7 {arm}: losses {dict(v['losses'])}")


if __name__ == "__main__":
    main()
