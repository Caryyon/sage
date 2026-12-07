#!/usr/bin/env python3
"""Memory Cube amendment A5: dev analysis (docs/research/memory-cube-design.md §20.5).

Python 3 stdlib only. Reads the harnesses' results JSON, the gold chunk ids of R3 (`cube_s0.py
gold` over a chunk dump; chunk ids are the same in every sandbox of a split), decoded bridge keys
(`cube_a3.py keys`) and `sage cube review --json --text` output, and computes what §20.5 asks
for on top of §18.8 (cube_a3.py):

- K14 (rule 1): hit-list equalities, including the A3 reproduction (1(a)), and per question the
  judged keys and their r against R3's BRIDGE (1(c));
- paired per-question comparisons against A0 (wins, losses, exact McNemar, bootstrap CIs);
- GB5' events: the `tried` keys, `key_rank`, insertions, false fires (the inserted key's chunks
  against §18.8's gold chunks) and §20.5's funnel;
- CORR5: every supersession record, true or false (§20.3), FS1 (salience pairs) and FS2 (the
  questions a false record reorders or annotates), per split;
- dreams, learning time and latency.

  report    --manifest M --out-json J
  tables    --report J [--arms A,B] [--k 5]

Dev only: refuses to read anything under ~/sage-eval-sealed.
"""

import argparse
import json
import os
import sys
from collections import OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import cube_a3 as A  # noqa: E402

load = A.load


# --------------------------------------------------------------------------
# GB5' bridge events
# --------------------------------------------------------------------------

def r_order(judged):
    """The judged keys in decreasing r, stable on the recorded (fused) order (A5 reading 12)."""
    idx = sorted(range(len(judged)), key=lambda i: -judged[i]["r"])
    return [judged[i] for i in idx]


def bridge_event5(cube):
    if not isinstance(cube, dict):
        return None
    b = cube.get("bridge")
    if not isinstance(b, dict):
        return None
    judged = b.get("judged") or []
    jmap = {j["key"]: j for j in judged}
    dec = b.get("decision")
    ins_key = b.get("inserted_key", b.get("key")) if dec == "inserted" else None
    ev = OrderedDict([
        ("decision", dec), ("gate", cube.get("gate")), ("b_star", b.get("key")), ("r_star", b.get("r_star")),
        ("l_max", b.get("l_max")), ("inserted_key", ins_key), ("key_rank", b.get("key_rank")),
        ("l_ref", b.get("l_ref")), ("judged", judged), ("tried", b.get("tried") or []),
        ("inserted", b.get("inserted") or []), ("removed", b.get("removed") or []),
        ("two_slots", b.get("two_slots")), ("skipped", b.get("skipped")),
    ])
    ev["chunks"] = [jmap[ins_key]["a"], jmap[ins_key]["b"]] if ins_key in jmap else None
    return ev


def events5(recs, gold, k=None, v7=False):
    out = OrderedDict()
    for i, r in recs.items():
        cube = r.get("cube") if v7 else r["retrieval"][str(k)].get("cube")
        ev = bridge_event5(cube)
        if ev is None:
            continue
        g = A.gold_ids(gold, i, v7=v7)
        ev["gold_hit"] = bool(ev["chunks"] and set(ev["chunks"]) & g)
        ev["inserted_gold"] = sorted(set(ev["inserted"]) & g)
        ev["false_fire"] = ev["decision"] == "inserted" and not ev["gold_hit"]
        ev["category"] = r["category"]
        ev["subtype"] = r.get("subtype")
        out[i] = ev
    return out


def bridge_summary(evs, recs):
    ff = [i for i, e in evs.items() if e["false_fire"]]
    return OrderedDict([
        ("decisions", A.decisions(evs)),
        ("decisions_association", A.decisions(evs, {i for i in recs if recs[i]["category"] == "association"})),
        ("decisions_unanswerable", A.decisions(evs, {i for i in recs if recs[i]["category"] in
                                                     ("unanswerable", "near-miss", "out-of-domain")})),
        ("inserted", [i for i, e in evs.items() if e["decision"] == "inserted"]),
        ("false_fires", ff),
        ("false_fires_unanswerable", [i for i in ff if recs[i]["category"] in ("unanswerable", "near-miss",
                                                                              "out-of-domain")]),
        ("two_slots", [i for i, e in evs.items() if e["decision"] == "inserted" and e["two_slots"]]),
        ("key_rank_gt1", [i for i, e in evs.items() if e["decision"] == "inserted" and (e["key_rank"] or 1) > 1]),
        ("events", evs),
    ])


def funnel5(recs, gold, keys, k=5):
    """§20.5's funnel per association question: a gold key exists; it is judged; its place in the r
    order; the first key over the floor with a slot and whether it is gold; whether that key passes
    GB5'; whether the inserted key is gold; all hops in the top k."""
    out = OrderedDict()
    for i, r in recs.items():
        if r["category"] != "association":
            continue
        an, tg = A.role_ids(gold, i, "anchor"), A.role_ids(gold, i, "target")
        gk = {kk["key_id"] for kk in keys if (kk["a"]["chunk_id"] in an and kk["b"]["chunk_id"] in tg) or
              (kk["a"]["chunk_id"] in tg and kk["b"]["chunk_id"] in an)}
        rr = r["retrieval"][str(k)]
        ev = bridge_event5(rr.get("cube")) or {}
        judged = ev.get("judged") or []
        order = r_order(judged)
        gpos = [p + 1 for p, j in enumerate(order) if j["key"] in gk]
        tried = ev.get("tried") or []
        first_slot = next((t for t in tried if t.get("reason") in ("inserted", "below_margin")), None)
        gold_tried = [OrderedDict([("key", t["key"]), ("pos", p + 1), ("r", t.get("r")), ("l_ref", t.get("l_ref")),
                                   ("reason", t.get("reason"))]) for p, t in enumerate(tried) if t["key"] in gk]
        out[i] = OrderedDict([
            ("R", i in A.R_SET), ("gold_keys", len(gk)), ("judged", bool(gpos)),
            ("gold_r_pos", gpos[0] if gpos else None),
            ("gold_r", next((j["r"] for j in order if j["key"] in gk), None)),
            ("b_star_gold", ev.get("b_star") in gk if ev.get("b_star") is not None else False),
            ("first_slot_key", first_slot["key"] if first_slot else None),
            ("first_slot_gold", bool(first_slot and first_slot["key"] in gk)),
            ("first_slot_passes", bool(first_slot and first_slot.get("reason") == "inserted")),
            ("inserted_key", ev.get("inserted_key")),
            ("inserted_gold", ev.get("inserted_key") in gk if ev.get("inserted_key") is not None else False),
            ("gold_tried", gold_tried), ("decision", ev.get("decision")), ("key_rank", ev.get("key_rank")),
            ("two_slots", ev.get("two_slots")), ("all_hops", bool(rr.get("all_hops_hit"))),
            ("hop_ranks", rr.get("hop_ranks")),
        ])
    return out


def judged_equal(a, b, ks=(5, 10), v7=False):
    """Rule 1(c): per question (and K), the judged keys with their r, fused rank and chunks, and b*,
    r*, l_max, the skip counts, equal between two runs (to the recorded precision)."""
    def sig(rec, k):
        cube = rec.get("cube") if v7 else rec["retrieval"][str(k)].get("cube")
        b = (cube or {}).get("bridge") or {}
        j = tuple((x.get("key"), x.get("r"), x.get("fused_rank"), x.get("a"), x.get("b")) for x in b.get("judged") or [])
        return (j, b.get("key"), b.get("r_star"), b.get("l_max"), json.dumps(b.get("skipped"), sort_keys=True),
                b.get("decision") in ("gated", "none_eligible"))
    diffs, n, nj = [], 0, 0
    for i in a:
        for k in ((None,) if v7 else ks):
            n += 1
            sa = sig(a[i], k)
            nj += len(sa[0])
            if i not in b or sa != sig(b[i], k):
                diffs.append(i if v7 else f"{i}@{k}")
    return OrderedDict([("lists", n), ("judged_keys", nj), ("differ", len(diffs)), ("ids", diffs)])


# --------------------------------------------------------------------------
# CORR5: records, true / false, FS1, FS2
# --------------------------------------------------------------------------

def corr_truth(gold_rd):
    """(old, new) -> correction question id for the true pairs; salience pairs as frozensets."""
    true_pairs, sal = {}, {}
    for q, e in gold_rd.items():
        if e["category"] == "correction":
            new = A.role_ids(gold_rd, q, "new")
            old = A.role_ids(gold_rd, q, "stale")
            for o in old:
                for n in new:
                    true_pairs[(o, n)] = q
        elif e["category"] == "salience":
            for x in A.role_ids(gold_rd, q, "important"):
                for y in A.role_ids(gold_rd, q, "other"):
                    sal[frozenset((x, y))] = q
    return true_pairs, sal


def classify_records(review, gold_rd, split):
    true_pairs, sal = corr_truth(gold_rd) if split == "rd" else ({}, {})
    out = []
    for r in review.get("records", []):
        x = OrderedDict((k, r.get(k)) for k in ("section", "status", "origin", "detector", "vtype", "old", "new",
                                                 "old_source", "new_source", "old_span", "new_span", "concept",
                                                 "cue", "cue_pos", "cosine", "live", "old_sentence", "new_sentence"))
        q = true_pairs.get((r["old"], r["new"]))
        x["question"] = q
        x["salience_pair"] = sal.get(frozenset((r["old"], r["new"])))
        x["true"] = bool(r["status"] == "confirmed" and q)
        x["false_confirmed"] = r["status"] == "confirmed" and not q
        out.append(x)
    return out


def touched(recs, v7=False):
    """Per question: the (old, new) pairs its returned lists (every K) reorder or annotate."""
    out = OrderedDict()
    for i, r in recs.items():
        cubes = [r.get("cube")] if v7 else [r["retrieval"][k].get("cube") for k in sorted(r["retrieval"])]
        pairs = set()
        for c in cubes:
            co = (c or {}).get("corrections") or {}
            for a in co.get("applied") or []:
                pairs.add((a["old"], a["new"]))
            for s in co.get("superseded") or []:
                pairs.add((s["chunk_id"], s["by"]))
        if pairs:
            out[i] = sorted(pairs)
    return out


def corr5(review, gold_rd, recs, split, n_questions):
    rows = classify_records(review, gold_rd, split)
    true_set = {(x["old"], x["new"]) for x in rows if x["true"]}
    t = touched(recs, v7=(split == "v7"))
    false_q = OrderedDict((i, [p for p in ps if tuple(p) not in true_set]) for i, ps in t.items())
    false_q = OrderedDict((i, ps) for i, ps in false_q.items() if ps)
    true_q = OrderedDict((i, [p for p in ps if tuple(p) in true_set]) for i, ps in t.items())
    true_q = OrderedDict((i, ps) for i, ps in true_q.items() if ps)
    conf = [x for x in rows if x["status"] == "confirmed"]
    sus = [x for x in rows if x["status"] == "suspect"]
    found = sorted({x["question"] for x in rows if x["true"]})
    sal_conf = sorted({x["salience_pair"] for x in conf if x["salience_pair"]})
    sal_sus = sorted({x["salience_pair"] for x in sus if x["salience_pair"]})
    limit = 3 if split == "v7" else 4
    return OrderedDict([
        ("records", len(rows)), ("confirmed", len(conf)), ("suspect", len(sus)),
        ("true_confirmed", len([x for x in rows if x["true"]])), ("false_confirmed", len([x for x in conf if not x["true"]])),
        ("corrections_found", found),
        ("salience_confirmed", sal_conf), ("salience_suspect", sal_sus),
        ("FS1", not sal_conf) if split == "rd" else ("FS1", None),
        ("questions_touched", list(t)), ("questions_touched_by_false", false_q),
        ("questions_touched_by_true", true_q),
        ("FS2", len(false_q) <= limit), ("FS2_limit", f"<= {limit} of {n_questions}"),
        ("rows", rows),
    ])


# --------------------------------------------------------------------------
# report
# --------------------------------------------------------------------------

def cmd_report(a):
    m = load(a.manifest)
    out = OrderedDict()
    gold = {k: load(v) for k, v in m.get("gold", {}).items()}
    keys = {k: load(v)["keys"] for k, v in m.get("keys", {}).items()}
    rd = OrderedDict((name, A.rd_phase(p, ph)[1]) for name, (p, ph) in m.get("rd", {}).items())
    v7 = OrderedDict((name, A.v7_run(p)[1]) for name, p in m.get("v7", {}).items())

    # paired comparisons against A0
    comp = OrderedDict()
    base = rd[m["rd_base"]]
    for name in m.get("rd_compare", []):
        c = A.rd_compare(base, rd[name])
        comp[name] = OrderedDict([("losses@5", A.losses_of({k: v for k, v in c.items() if k.endswith("@5")})),
                                  ("losses@10", A.losses_of({k: v for k, v in c.items() if k.endswith("@10")})),
                                  ("metrics", c)])
    for name, b, x in m.get("rd_pairs", []):
        c = A.rd_compare(rd[b], rd[x])
        comp[name] = OrderedDict([("losses@5", A.losses_of({k: v for k, v in c.items() if k.endswith("@5")})),
                                  ("losses@10", A.losses_of({k: v for k, v in c.items() if k.endswith("@10")})),
                                  ("metrics", c)])
    out["rd_compare"] = comp
    vc = OrderedDict()
    if m.get("v7_base") in v7:
        vb = v7[m["v7_base"]]
        for name in m.get("v7_compare", []):
            c = A.v7_compare(vb, v7[name])
            vc[name] = OrderedDict([("losses", A.losses_of(c)), ("metrics", c)])
    out["v7_compare"] = vc

    # K14 equalities
    eq = OrderedDict()
    fl = {"plain": A.PLAIN_FIELDS, "base": A.BASE_FIELDS, "full": A.FULL_FIELDS}
    for name, x, y, f in m.get("rd_equal", []):
        bx = A.rd_phase(m["rd_baseline"], "main")[1] if x == "baseline" else rd[x]
        eq[name] = A.rd_equal(bx, rd[y], fl[f])
    for name, x, y, f in m.get("v7_equal", []):
        vx = A.v7_run(m["v7_baseline"])[1] if x == "baseline" else v7[x]
        eq[name] = A.v7_equal(vx, v7[y], fl[f])
    for name, x, y in m.get("rd_judged_equal", []):
        eq[name] = judged_equal(rd[x], rd[y])
    for name, x, y in m.get("v7_judged_equal", []):
        eq[name] = judged_equal(v7[x], v7[y], v7=True)
    for name, path in m.get("rd_harness_deltas", {}).items():
        eq[name + " (harness deltas)"] = A.metric_deltas_zero(load(path))
    out["equal"] = eq

    # bridges
    br = OrderedDict()
    for name in m.get("rd_bridge_arms", []):
        recs = rd[name]
        br[name] = OrderedDict((str(k), bridge_summary(events5(recs, gold["rd"], k), recs)) for k in (5, 10))
        if name in m.get("rd_funnel", []):
            br[name]["funnel"] = funnel5(recs, gold["rd"], keys["rd"])
    for name in m.get("v7_bridge_arms", []):
        recs = v7[name]
        br["v7:" + name] = bridge_summary(events5(recs, gold["v7"], v7=True), recs)
    out["bridges"] = br

    # corrections
    co = OrderedDict()
    for name, spec in m.get("corr", {}).items():
        split = spec["split"]
        recs = rd[spec["run"]] if split == "rd" else v7[spec["run"]]
        co[name] = corr5(load(spec["review"]), gold["rd"], recs, split, len(recs))
    out["corrections"] = co

    # dreams, learning, latency
    dr = OrderedDict()
    for name, path in m.get("dreams_rd", {}).items():
        d = load(path)
        dr[name] = OrderedDict([("seconds", d.get("dream", {}).get("seconds")), ("report", d.get("dream", {}).get("report"))])
    for name, path in m.get("dreams_v7", {}).items():
        md = load(path)["meta"].get("dream") or {}
        dr["v7:" + name] = OrderedDict([("seconds", md.get("seconds")), ("report", md.get("report"))])
    for name, path in m.get("dreams_det", {}).items():
        dr["det:" + name] = OrderedDict([("report", load(path))])
    out["dreams"] = dr
    le = OrderedDict()
    for name, path in m.get("learn_rd", {}).items():
        lr = load(path)["learn"]
        le[name] = OrderedDict([("corpus_s", lr["corpus"]["seconds"]), ("timeline_s", lr.get("timeline_seconds")),
                                ("total_s", round(lr["corpus"]["seconds"] + (lr.get("timeline_seconds") or 0), 3))])
    out["learn"] = le
    lat = OrderedDict()
    for name, (path, phase) in m.get("latency_rd", {}).items():
        d = load(path)
        cms = [((q["retrieval"]["5"].get("cube") or {}).get("cube_ms")) for q in d["phases"][phase]["questions"]]
        cms = sorted(x for x in cms if x is not None)
        lat[name] = OrderedDict([("started", d["meta"]["started"]), ("phase", phase), ("latency", d["phases"][phase]["latency"]),
                                 ("cube_ms_p50", cms[len(cms) // 2] if cms else None),
                                 ("cube_ms_max", cms[-1] if cms else None)])
    out["latency"] = lat

    with open(a.out_json, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)
    print(f"-> {a.out_json}")


def cmd_tables(a):
    A.cmd_tables(a)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("report")
    s.add_argument("--manifest", required=True)
    s.add_argument("--out-json", required=True)
    s.set_defaults(fn=cmd_report)
    s = sub.add_parser("tables")
    s.add_argument("--report", required=True)
    s.add_argument("--arms", default="")
    s.add_argument("--k", default="")
    s.set_defaults(fn=cmd_tables)
    a = ap.parse_args()
    a.fn(a)


if __name__ == "__main__":
    main()
