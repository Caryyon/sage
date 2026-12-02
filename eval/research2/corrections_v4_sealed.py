#!/usr/bin/env python3
"""Amendment A8 (CORR8), the sealed stage: docs/research/memory-cube-design.md §22.7 rule 4.

Reads the three quiet run_eval2.py results of sealed2 (A0, CORR8 with --reference A0, CORR5 with
--reference A0) and prints **aggregates only**: counts, paired wins and losses as numbers, exact
McNemar p, bootstrap CIs, and the decision. No question id, span, text, hit or answer is printed
or written. Python 3 stdlib only; it runs nothing.

  python3 eval/research2/corrections_v4_sealed.py --a0 A0.json --corr8 CORR8.json --corr5 CORR5.json \
      [--confirmed8 N --confirmed5 N] [--out aggregates.json]

The pass rule (§22.7 rule 4): correction-true win@5, wins - losses against A0, >= +3; false
supersessions on at most 1 trap question at K = 5 and at most 1 at K = 10; no lost question in
any category (DEV2's definition, §21.8, at K = 5 and 10).
"""

import argparse
import json
import os
import sys
from collections import OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import run_eval2  # noqa: E402

BOOT, SEED = 2000, 20261201
KS = [5, 10]
# §21.8's lost questions: (metric key of run_eval2.paired, the direction that is a loss)
LOSS = [("correction-true/win@5", -1), ("correction-true/win@10", -1),
        ("correction-trap/orig_above_trap@5", -1), ("correction-trap/orig_above_trap@10", -1),
        ("still-true/hit@1", -1),
        ("association/all_hops@5", -1), ("association/all_hops@10", -1),
        ("topic-summary/fact_coverage@5", -1), ("topic-summary/fact_coverage@10", -1),
        ("one-shot/hit@5", -1), ("one-shot/hit@10", -1),
        ("unanswerable/abstain (n=5)", -1), ("unanswerable/abstain (n=10)", -1),
        ("answerable/false_abstention (n=5)", +1), ("answerable/false_abstention (n=10)", +1)]
HEADLINE = ["correction-true/win@5", "correction-true/win@10", "correction-trap/orig_above_trap@5",
            "correction-trap/orig_above_trap@10", "still-true/hit@1"]


def load(p):
    with open(p, encoding="utf-8") as f:
        return json.load(f)


def qs(res):
    return res["phases"]["main"]["questions"]


def counts(res):
    """Per-arm counts, no ids."""
    rec = qs(res)
    lists = res["phases"]["main"]["summary"]["lists"]

    def n(cat, k, key):
        return sum(1 for r in rec if r["category"] == cat and (r["retrieval"].get(str(k)) or {}).get(key))
    out = OrderedDict()
    out["questions"] = len(rec)
    out["by_category"] = OrderedDict(sorted((c, sum(1 for r in rec if r["category"] == c)) for c in {r["category"] for r in rec}))
    out["correction_true_win@5"] = n("correction-true", 5, "win")
    out["correction_true_win@10"] = n("correction-true", 10, "win")
    out["still_true_hit@1"] = n("still-true", 5, "hit1")
    out["trap_orig_above_trap@5"] = n("correction-trap", 5, "orig_above_trap")
    out["trap_orig_above_trap@10"] = n("correction-trap", 10, "orig_above_trap")
    out["false_supersessions"] = {k: len(lists.get(f"false_supersessions@{k}") or []) for k in KS}
    out["stale_marked@5"] = n("correction-true", 5, "stale_marked")
    out["still_true_marked@5"] = n("still-true", 5, "marked")
    out["errors"] = dict(res["phases"]["main"]["summary"].get("errors") or {})
    lat = res["phases"]["main"].get("latency") or {}
    out["latency"] = {k: v for k, v in lat.items() if not isinstance(v, (list, dict))}
    return out


def paired_aggregates(a0, arm):
    p = run_eval2.paired(qs(a0), qs(arm), KS, False, BOOT, SEED)
    head = OrderedDict()
    for key in HEADLINE:
        m = p.get(key)
        if m:
            head[key] = OrderedDict([("n", m["n"]), ("improved", m["improved"]), ("worsened", m["worsened"]),
                                     ("net", m["improved"] - m["worsened"]), ("delta", m["delta"]),
                                     ("ci95", m.get("ci95")), ("mcnemar_p", m.get("mcnemar_p"))])
    lost = OrderedDict()
    for key, direction in LOSS:
        m = p.get(key)
        if m:
            lost[key] = m["worsened"] if direction < 0 else m["improved"]
    return head, lost


def decide(arm_counts, head, lost):
    net = head["correction-true/win@5"]["net"]
    fs = arm_counts["false_supersessions"]
    total_lost = sum(lost.values())
    items = OrderedDict([
        ("win@5 net >= +3", net >= 3),
        ("false supersessions <= 1 at K = 5", fs[5] <= 1),
        ("false supersessions <= 1 at K = 10", fs[10] <= 1),
        ("no lost question", total_lost == 0),
    ])
    return items, all(items.values())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--a0", required=True)
    ap.add_argument("--corr8", required=True)
    ap.add_argument("--corr5", required=True)
    ap.add_argument("--confirmed8", type=int, help="Confirmed records in CORR8's store (from its listing)")
    ap.add_argument("--confirmed5", type=int, help="Confirmed records in CORR5's store (from its listing)")
    ap.add_argument("--out")
    a = ap.parse_args()
    a0, c8, c5 = load(a.a0), load(a.corr8), load(a.corr5)
    for r in (a0, c8, c5):
        if not r["meta"].get("quiet"):
            raise SystemExit("expected quiet (sealed) runs")
    rep = OrderedDict()
    rep["meta"] = OrderedDict((n, {k: r["meta"].get(k) for k in ("sage_version", "config_files", "reference", "ks", "quiet",
                                                                  "started", "finished", "pause_seconds")})
                              for n, r in (("A0", a0), ("CORR8", c8), ("CORR5", c5)))
    rep["counts"] = OrderedDict((n, counts(r)) for n, r in (("A0", a0), ("CORR8", c8), ("CORR5", c5)))
    for name, arm in (("CORR8", c8), ("CORR5", c5)):
        head, lost = paired_aggregates(a0, arm)
        rep[f"{name}_vs_A0"] = OrderedDict([("paired", head), ("lost_by_metric", lost), ("lost_total", sum(lost.values()))])
    head8, _ = paired_aggregates(c5, c8)
    rep["CORR8_vs_CORR5"] = head8
    if a.confirmed8 is not None:
        rep["confirmed_records"] = {"CORR8": a.confirmed8, "CORR5": a.confirmed5}
    items, ok = decide(rep["counts"]["CORR8"], rep["CORR8_vs_A0"]["paired"], rep["CORR8_vs_A0"]["lost_by_metric"])
    rep["decision"] = OrderedDict([("items", items), ("CORR8 passes", ok)])
    _, ok5 = decide(rep["counts"]["CORR5"], rep["CORR5_vs_A0"]["paired"], rep["CORR5_vs_A0"]["lost_by_metric"])
    rep["CORR5 would pass (reported)"] = ok5
    text = json.dumps(rep, indent=1)
    print(text)
    if a.out:
        with open(a.out, "w", encoding="utf-8") as f:
            f.write(text + "\n")


if __name__ == "__main__":
    main()
