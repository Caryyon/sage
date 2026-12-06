#!/usr/bin/env python3
"""Memory Cube amendment A3: dev analysis (docs/research/memory-cube-design.md §18.8).

Python 3 stdlib only. Reads the harnesses' results JSON (eval/research/run_research_eval.py and
eval/run_eval.py), the chunk dump of a sandbox (`sage-cube-oracle dump-chunks`) turned into gold
chunk ids by `cube_s0.py gold`, and a `cube.bin` written by `sage dream`, and computes what
§18.8 asks for: K14's equalities, paired wins and losses per category against A0 with exact
McNemar and the harness's percentile bootstrap, false fires, the bridge funnel, corrections,
dream digests and latency.

  sections  CUBE...           every section of each cube file: length and sha256
  keys      --cube F --out J  BRDG and BGRP decoded (bincode DefaultOptions: varint integers)
  report    --manifest M --out-json J   every comparison the manifest names (runs, baselines,
                                        gold ids, keys) into one JSON
  tables    --report J [--arms A,B] [--k 5]   markdown tables of the paired comparisons

Dev only: refuses to read anything under ~/sage-eval-sealed.
"""

import argparse
import hashlib
import json
import math
import os
import struct
import sys
from collections import OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
sys.path.insert(0, HERE)
from run_research_eval import boot_ci  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
N_BOOT, SEED = 2000, 20261130
# §18.9: the reachable set R.
R_SET = ["rd-a04", "rd-a07", "rd-a11", "rd-a12", "rd-a18", "rd-a19", "rd-a20", "rd-a22", "rd-a23", "rd-a24",
         "rd-a25", "rd-a26"]
# AUDIT.md, "Single-filler attributes" (a22 partly).
SINGLE_FILLER = {"rd-a01", "rd-a02", "rd-a03", "rd-a04", "rd-a06", "rd-a07", "rd-a12", "rd-a15", "rd-a21", "rd-a25",
                 "rd-a22"}
BROKEN_CHAINS = ["rd-u01", "rd-u02", "rd-u07", "rd-u10"]
RD_CATS = ["association", "topic-summary", "correction", "salience", "one-shot", "direct", "unanswerable"]
V7_CATS = ["lookup", "heading", "paraphrase", "exact-term", "disambiguation", "relearn", "near-miss", "out-of-domain"]
PLAIN_FIELDS = ("source", "score", "relevance", "text")
# The baselines' result files predate the per-hit `relevance` field.
BASE_FIELDS = ("source", "score", "text")
FULL_FIELDS = PLAIN_FIELDS + ("rerank_score", "chunk_id", "via", "superseded_by")
SECTION_TAGS = ("BRDG", "BKEM", "BKLX", "BGRP", "CONT")


def refuse_sealed(*paths):
    for p in paths:
        if p and os.path.realpath(p).startswith(SEALED):
            raise SystemExit(f"refusing to read {p}: the sealed splits are opened only after the freeze")


def load(p):
    refuse_sealed(p)
    with open(p, encoding="utf-8") as f:
        return json.load(f)


# --------------------------------------------------------------------------
# cube.bin
# --------------------------------------------------------------------------

def cube_sections(path):
    refuse_sealed(path)
    b = open(path, "rb").read()
    hlen = struct.unpack_from("<Q", b, 10)[0]
    off = 18 + hlen
    n = struct.unpack_from("<I", b, off)[0]
    off += 4
    out = OrderedDict()
    for i in range(n):
        tag, o, ln, _sum, _pad = struct.unpack_from("<4sQQQI", b, off + 32 * i)
        out[tag.decode()] = b[o:o + ln]
    return out


class Bincode:
    """bincode DefaultOptions: little endian, varint integers, u64 lengths as varints."""

    def __init__(self, b):
        self.b, self.i = b, 0

    def varint(self):
        x = self.b[self.i]
        self.i += 1
        if x < 251:
            return x
        size = {251: 2, 252: 4, 253: 8, 254: 16}[x]
        v = int.from_bytes(self.b[self.i:self.i + size], "little")
        self.i += size
        return v

    def f32(self):
        v = struct.unpack_from("<f", self.b, self.i)[0]
        self.i += 4
        return v

    def string(self):
        n = self.varint()
        s = self.b[self.i:self.i + n].decode("utf-8")
        self.i += n
        return s


KINDS = ["phrase", "name", "identifier", "acronym", "number"]


def decode_keys(sec):
    d = Bincode(sec["BRDG"])
    keys = []
    for _ in range(d.varint()):
        k = OrderedDict([("key_id", d.varint()), ("group", d.varint())])
        for half in ("a", "b"):
            k[half] = OrderedDict([("chunk_id", d.varint()), ("start", d.varint()), ("len", d.varint())])
        k["score"] = d.f32()
        keys.append(k)
    g = Bincode(sec["BGRP"])
    groups = []
    for _ in range(g.varint()):
        groups.append(OrderedDict([("norm", g.string()), ("display", g.string()), ("kind", KINDS[g.varint()]),
                                   ("df", g.varint()), ("sdf", g.varint()), ("idf", g.f32())]))
    return keys, groups


def cmd_sections(a):
    for p in a.cube:
        print(p)
        for tag, data in cube_sections(p).items():
            print(f"  {tag} {len(data):>10} {hashlib.sha256(data).hexdigest()}")


def cmd_keys(a):
    keys, groups = decode_keys(cube_sections(a.cube))
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump({"keys": keys, "groups": groups}, f)
    print(f"{len(keys)} keys, {len(groups)} groups -> {a.out}")


# --------------------------------------------------------------------------
# per-question outcomes
# --------------------------------------------------------------------------

def rd_phase(path, phase):
    d = load(path)
    return d, OrderedDict((q["id"], q) for q in d["phases"][phase]["questions"])


def v7_run(path):
    d = load(path)
    return d, OrderedDict((q["id"], q) for q in d["questions"])


def rd_val(rec, k, metric):
    r = rec["retrieval"][str(k)]
    if metric == "abstain":
        return bool(r.get("abstained"))
    if r.get("error"):
        return 0
    if metric == "facts":
        return sum(1 for x in r["fact_ranks"] if x is not None)
    if metric in ("all_hops_hit", "target_hit", "anchor_hit", "win", "important_first", "hit", "hit1", "new_hit",
                  "stale_hit"):
        return bool(r.get(metric))
    raise KeyError(metric)


# (category filter, metric, label, loss direction: +1 = a drop is a loss, -1 = a rise is a loss)
RD_METRICS = [
    ("association", "all_hops_hit", "association all_hops_hit", 1),
    ("association", "target_hit", "association target_hit", 1),
    ("association", "anchor_hit", "association anchor_hit", 1),
    ("topic-summary", "facts", "topic-summary key facts found", 1),
    ("correction", "win", "correction win", 1),
    ("salience", "important_first", "salience important_first", 1),
    ("one-shot", "hit", "one-shot hit", 1),
    ("one-shot", "hit1", "one-shot hit@1 (reported, not a loss)", 0),
    ("direct", "hit", "direct hit", 1),
    ("direct", "hit1", "direct hit@1 (reported, not a loss)", 0),
    ("unanswerable", "abstain", "unanswerable abstain", 1),
    ("answerable", "abstain", "answerable false_abstention", -1),
]
# §12.2's lost-question rows (association: all_hops_hit true -> false).
RD_LOSS_ROWS = {("association", "all_hops_hit"), ("topic-summary", "facts"), ("correction", "win"),
                ("salience", "important_first"), ("one-shot", "hit"), ("direct", "hit"), ("unanswerable", "abstain"),
                ("answerable", "abstain")}


def v7_val(rec, metric):
    r = rec["retrieval"]
    if metric == "hit@5":
        return r.get("first_rank") is not None
    if metric == "hit@1":
        return r.get("first_rank") == 1
    if metric == "relearn_correct":
        return bool(rec.get("relearn_correct"))
    if metric == "abstain":
        return bool(rec.get("abstained"))
    raise KeyError(metric)


def mcnemar(w, l):
    n = w + l
    if n == 0:
        return 1.0
    m = min(w, l)
    p = 2 * sum(math.comb(n, i) for i in range(m + 1)) / 2 ** n
    return min(1.0, p)


def paired(base, arm, ids, fn, direction):
    """Per-question comparison. Returns wins/losses ids, mean values, delta, bootstrap CIs."""
    wins, losses, deltas, bv, av = [], [], [], [], []
    for i in ids:
        if i not in base or i not in arm:
            continue
        b, a = fn(base[i]), fn(arm[i])
        b, a = float(b), float(a)
        bv.append(b)
        av.append(a)
        deltas.append(a - b)
        if a == b:
            continue
        better = (a > b) if direction >= 0 else (a < b)
        (wins if better else losses).append(i)
    n = len(deltas)
    return OrderedDict([
        ("n", n), ("base", round(sum(bv) / n, 4) if n else None), ("arm", round(sum(av) / n, 4) if n else None),
        ("arm_ci95", boot_ci(av, N_BOOT, SEED)), ("delta", round(sum(deltas) / n, 4) if n else None),
        ("delta_ci95", boot_ci(deltas, N_BOOT, SEED)), ("wins", wins), ("losses", losses),
        ("mcnemar_p", round(mcnemar(len(wins), len(losses)), 4)),
    ])


def rd_compare(base, arm, ks=(5, 10)):
    out = OrderedDict()
    for k in ks:
        for cat, metric, label, direction in RD_METRICS:
            if cat == "answerable":
                ids = [i for i, r in base.items() if r["answerable"]]
            else:
                ids = [i for i, r in base.items() if r["category"] == cat]
            res = paired(base, arm, ids, lambda r, m=metric, kk=k: rd_val(r, kk, m), direction or 1)
            res["counts_as_loss"] = (cat, metric) in RD_LOSS_ROWS
            out[f"{label} @{k}"] = res
    return out


V7_METRICS = [
    ("answerable", "hit@5", 1, True), ("answerable", "hit@1", 1, False), ("relearn", "relearn_correct", 1, True),
    ("unanswerable", "abstain", 1, True), ("answerable", "abstain", -1, True),
]


def v7_compare(base, arm):
    out = OrderedDict()
    for cat in V7_CATS + ["answerable", "unanswerable"]:
        for flt, metric, direction, loss in V7_METRICS:
            if cat in ("answerable", "unanswerable"):
                continue
            if flt == "answerable" and cat in ("near-miss", "out-of-domain"):
                continue
            if flt == "unanswerable" and cat not in ("near-miss", "out-of-domain"):
                continue
            if flt == "relearn" and cat != "relearn":
                continue
            ids = [i for i, r in base.items() if r["category"] == cat]
            res = paired(base, arm, ids, lambda r, m=metric: v7_val(r, m), direction)
            res["counts_as_loss"] = loss
            name = {"abstain": "abstain" if flt == "unanswerable" else "false_abstention"}.get(metric, metric)
            out[f"{cat} {name}"] = res
    ids = [i for i, r in base.items() if r["answerable"]]
    out["all answerable hit@5"] = paired(base, arm, ids, lambda r: v7_val(r, "hit@5"), 1)
    out["all answerable hit@1"] = paired(base, arm, ids, lambda r: v7_val(r, "hit@1"), 1)
    out["all answerable false_abstention"] = paired(base, arm, ids, lambda r: v7_val(r, "abstain"), -1)
    ids = [i for i, r in base.items() if not r["answerable"]]
    out["all unanswerable abstain"] = paired(base, arm, ids, lambda r: v7_val(r, "abstain"), 1)
    return out


def losses_of(cmp):
    return OrderedDict((k, v["losses"]) for k, v in cmp.items() if v.get("counts_as_loss") and v["losses"])


# --------------------------------------------------------------------------
# hit-list equality (K14)
# --------------------------------------------------------------------------

def _f(h, f):
    v = h.get(f)
    return json.dumps(v, sort_keys=True) if isinstance(v, (dict, list)) else v


def rd_sig(rec, k, fields):
    r = rec["retrieval"][str(k)]
    return (r.get("confidence"), r.get("error"), tuple(tuple(_f(h, f) for f in fields) for h in r["hits"]))


def v7_sig(rec, fields):
    return (rec.get("confidence"), rec.get("search_error"), tuple(tuple(_f(h, f) for f in fields) for h in rec["hits"]))


def rd_equal(a, b, fields, ks=(5, 10)):
    diffs = []
    n = 0
    for i in a:
        for k in ks:
            n += 1
            if i not in b or rd_sig(a[i], k, fields) != rd_sig(b[i], k, fields):
                diffs.append(f"{i}@{k}")
    return OrderedDict([("lists", n), ("differ", len(diffs)), ("ids", diffs)])


def v7_equal(a, b, fields):
    diffs = [i for i in a if i not in b or v7_sig(a[i], fields) != v7_sig(b[i], fields)]
    return OrderedDict([("lists", len(a)), ("differ", len(diffs)), ("ids", diffs)])


def metric_deltas_zero(d):
    """The research harness's own `deltas` block: every delta 0, nothing improved or worsened."""
    bad = [k for k, v in (d.get("deltas") or {}).items() if v["delta"] != 0 or v["improved"] or v["worsened"]]
    return OrderedDict([("metrics", len(d.get("deltas") or {})), ("nonzero", bad)])


# --------------------------------------------------------------------------
# bridges: events, false fires, funnel
# --------------------------------------------------------------------------

def gold_ids(g, qid, v7=False):
    e = g.get(qid)
    if not e:
        return set()
    s = set()
    for f in e["facts"]:
        if v7 and f["role"] == "stale_value":
            continue
        s.update(f["ids"])
    return s


def role_ids(g, qid, role):
    s = set()
    for f in (g.get(qid) or {}).get("facts", []):
        if f["role"] == role:
            s.update(f["ids"])
    return s


def bridge_event(cube):
    if not isinstance(cube, dict):
        return None
    b = cube.get("bridge")
    if not isinstance(b, dict):
        return None
    ev = OrderedDict([("decision", b.get("decision")), ("key", b.get("key")), ("r_star", b.get("r_star")),
                      ("l_max", b.get("l_max")), ("judged", b.get("judged") or []), ("inserted", b.get("inserted") or []),
                      ("removed", b.get("removed") or []), ("two_slots", b.get("two_slots")),
                      ("skipped", b.get("skipped"))])
    chunks = None
    for j in ev["judged"]:
        if j.get("key") == ev["key"]:
            chunks = [j.get("a"), j.get("b")]
    ev["chunks"] = chunks
    return ev


def bridge_events_rd(recs, gold, k):
    out = OrderedDict()
    for i, r in recs.items():
        rr = r["retrieval"][str(k)]
        ev = bridge_event(rr.get("cube"))
        if ev is None:
            continue
        g = gold_ids(gold, i)
        ev["gold_hit"] = bool(ev["chunks"] and set(ev["chunks"]) & g)
        ev["false_fire"] = ev["decision"] == "inserted" and not ev["gold_hit"]
        ev["category"] = r["category"]
        ev["subtype"] = r.get("subtype")
        out[i] = ev
    return out


def bridge_events_v7(recs, gold):
    out = OrderedDict()
    for i, r in recs.items():
        ev = bridge_event(r.get("cube"))
        if ev is None:
            continue
        g = gold_ids(gold, i, v7=True)
        ev["gold_hit"] = bool(ev["chunks"] and set(ev["chunks"]) & g)
        ev["false_fire"] = ev["decision"] == "inserted" and not ev["gold_hit"]
        ev["category"] = r["category"]
        out[i] = ev
    return out


def decisions(evs, ids=None):
    c = OrderedDict()
    for i, e in evs.items():
        if ids is not None and i not in ids:
            continue
        c[e["decision"]] = c.get(e["decision"], 0) + 1
    return c


def funnel(recs_after, gold, keys, k=5):
    """§18.8's funnel, steps 2-7 (step 1 needs the concept index, which no file holds)."""
    out = OrderedDict()
    for i, r in recs_after.items():
        if r["category"] != "association":
            continue
        A, T = role_ids(gold, i, "anchor"), role_ids(gold, i, "target")
        gk = {kk["key_id"] for kk in keys if (kk["a"]["chunk_id"] in A and kk["b"]["chunk_id"] in T) or
              (kk["a"]["chunk_id"] in T and kk["b"]["chunk_id"] in A)}
        rr = r["retrieval"][str(k)]
        ev = bridge_event(rr.get("cube")) or {}
        judged = {j.get("key") for j in ev.get("judged") or []}
        bstar = ev.get("key")
        dec = ev.get("decision")
        row = OrderedDict([
            ("gold_keys", len(gk)),
            ("judged", bool(gk & judged)),
            ("b_star", bstar in gk if bstar is not None else False),
            ("passes_gate", bstar in gk and dec in ("inserted", "no_slot")),
            ("slot", bstar in gk and dec == "inserted"),
            ("all_hops@5", bool(rr.get("all_hops_hit"))),
            ("decision", dec), ("r_star", ev.get("r_star")), ("l_max", ev.get("l_max")),
            ("two_slots", ev.get("two_slots")), ("hop_ranks", rr.get("hop_ranks")),
        ])
        out[i] = row
    return out


# --------------------------------------------------------------------------
# corrections
# --------------------------------------------------------------------------

def corr_info_rd(recs, k=5):
    recs_n, applied, superseded_q = set(), OrderedDict(), []
    for i, r in recs.items():
        for kk in ("5", "10"):
            c = (r["retrieval"][kk].get("cube") or {}).get("corrections")
            if not isinstance(c, dict):
                continue
            recs_n.add(c.get("records"))
            if c.get("applied"):
                applied.setdefault(i, {})[kk] = c["applied"]
            if c.get("superseded") and i not in superseded_q:
                superseded_q.append(i)
    return OrderedDict([("records", sorted(x for x in recs_n if x is not None)), ("reordered", applied),
                        ("superseded_returned", superseded_q)])


def corr_info_v7(recs):
    recs_n, applied, superseded_q = set(), OrderedDict(), []
    for i, r in recs.items():
        c = (r.get("cube") or {}).get("corrections")
        if not isinstance(c, dict):
            continue
        recs_n.add(c.get("records"))
        if c.get("applied"):
            applied[i] = c["applied"]
        if c.get("superseded"):
            superseded_q.append(i)
    return OrderedDict([("records", sorted(x for x in recs_n if x is not None)), ("reordered", applied),
                        ("superseded_returned", superseded_q)])


# --------------------------------------------------------------------------
# report
# --------------------------------------------------------------------------

def cmd_report(a):
    m = load(a.manifest)
    out = OrderedDict()
    gold = {k: load(v) for k, v in m.get("gold", {}).items()}
    keys = {k: load(v)["keys"] for k, v in m.get("keys", {}).items()}

    # research dev
    rd = OrderedDict()
    for name, (path, phase) in m.get("rd", {}).items():
        rd[name] = rd_phase(path, phase)[1]
    base_name = m.get("rd_base")
    if base_name:
        base = rd[base_name]
        comp = OrderedDict()
        for name, recs in rd.items():
            if name == base_name:
                continue
            c = rd_compare(base, recs)
            comp[name] = OrderedDict([("losses@5", losses_of({k: v for k, v in c.items() if k.endswith("@5")})),
                                      ("losses@10", losses_of({k: v for k, v in c.items() if k.endswith("@10")})),
                                      ("metrics", c)])
        out["rd_compare"] = comp
    # Other paired comparisons, e.g. the scaled run's "after" against its own "before" (A0 at 17k).
    pairs = OrderedDict()
    for name, base_n, arm_n in m.get("rd_pairs", []):
        c = rd_compare(rd[base_n], rd[arm_n])
        pairs[name] = OrderedDict([("losses@5", losses_of({k: v for k, v in c.items() if k.endswith("@5")})),
                                   ("losses@10", losses_of({k: v for k, v in c.items() if k.endswith("@10")})),
                                   ("metrics", c)])
    out["rd_pairs"] = pairs

    # equalities
    eq = OrderedDict()
    for spec in m.get("rd_equal", []):
        name, x, y, fields = spec
        fl = {"plain": PLAIN_FIELDS, "base": BASE_FIELDS}.get(fields, FULL_FIELDS)
        if x == "baseline":
            bx = rd_phase(m["rd_baseline"], "main")[1]
        else:
            bx = rd[x]
        eq[name] = rd_equal(bx, rd[y], fl)
    for spec in m.get("v7_equal", []):
        name, x, y, fields = spec
        fl = {"plain": PLAIN_FIELDS, "base": BASE_FIELDS}.get(fields, FULL_FIELDS)
        vx = v7_run(m["v7_baseline"])[1] if x == "baseline" else v7_run(m["v7"][x])[1]
        eq[name] = v7_equal(vx, v7_run(m["v7"][y])[1], fl)
    for name, path in m.get("rd_harness_deltas", {}).items():
        eq[name + " (harness deltas)"] = metric_deltas_zero(load(path))
    out["equal"] = eq

    # bridge events, false fires and funnel
    br = OrderedDict()
    for name in m.get("rd_bridge_arms", []):
        recs = rd[name]
        g = gold[m.get("rd_gold_for", {}).get(name, "rd")]
        per_k = OrderedDict()
        for k in (5, 10):
            evs = bridge_events_rd(recs, g, k)
            ff = [i for i, e in evs.items() if e["false_fire"]]
            unans = [i for i in ff if recs[i]["category"] == "unanswerable"]
            ins = [i for i, e in evs.items() if e["decision"] == "inserted"]
            per_k[str(k)] = OrderedDict([
                ("decisions", decisions(evs)),
                ("decisions_association", decisions(evs, {i for i in recs if recs[i]["category"] == "association"})),
                ("decisions_unanswerable", decisions(evs, {i for i in recs if recs[i]["category"] == "unanswerable"})),
                ("inserted", ins), ("false_fires", ff), ("false_fires_unanswerable", unans),
                ("two_slots", [i for i, e in evs.items() if e["decision"] == "inserted" and e["two_slots"]]),
                ("events", evs)])
        br[name] = per_k
        kname = m.get("rd_keys_for", {}).get(name)
        if kname and kname in keys:
            br[name]["funnel"] = funnel(recs, g, keys[kname])
    for name in m.get("v7_bridge_arms", []):
        recs = v7_run(m["v7"][name])[1]
        evs = bridge_events_v7(recs, gold["v7"])
        ff = [i for i, e in evs.items() if e["false_fire"]]
        br["v7:" + name] = OrderedDict([("decisions", decisions(evs)),
                                        ("inserted", [i for i, e in evs.items() if e["decision"] == "inserted"]),
                                        ("false_fires", ff), ("events", evs)])
    out["bridges"] = br

    # corrections
    co = OrderedDict()
    for name in m.get("rd_corr_arms", []):
        co[name] = corr_info_rd(rd[name])
    for name in m.get("v7_corr_arms", []):
        co["v7:" + name] = corr_info_v7(v7_run(m["v7"][name])[1])
    out["corrections"] = co

    # v0.7 dev
    if m.get("v7_base"):
        vb = v7_run(m["v7"][m["v7_base"]])[1]
        vc = OrderedDict()
        for name, path in m["v7"].items():
            if name == m["v7_base"]:
                continue
            c = v7_compare(vb, v7_run(path)[1])
            vc[name] = OrderedDict([("losses", losses_of(c)), ("metrics", c)])
        out["v7_compare"] = vc

    # dreams and latency
    dr = OrderedDict()
    for name, path in m.get("dreams_rd", {}).items():
        d = load(path)
        dr[name] = OrderedDict([("seconds", d.get("dream", {}).get("seconds")), ("report", d.get("dream", {}).get("report"))])
    for name, path in m.get("dreams_v7", {}).items():
        d = load(path)
        md = d["meta"].get("dream") or {}
        dr["v7:" + name] = OrderedDict([("seconds", md.get("seconds")), ("report", md.get("report"))])
    out["dreams"] = dr
    lat = OrderedDict()
    for name, (path, phase) in m.get("latency_rd", {}).items():
        d = load(path)
        lat[name] = OrderedDict([("started", d["meta"]["started"]), ("finished", d["meta"].get("finished")),
                                 ("phase", phase), ("latency", d["phases"][phase]["latency"])])
    for name, path in m.get("latency_v7", {}).items():
        d = load(path)
        lat["v7:" + name] = d["latency"]
    out["latency"] = lat

    with open(a.out_json, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)
    print(f"-> {a.out_json}")


# --------------------------------------------------------------------------
# markdown tables from a report
# --------------------------------------------------------------------------

def _ci(ci):
    return "–" if not ci else f"[{ci[0]:+.3f}, {ci[1]:+.3f}]"


def _ids(xs):
    return ", ".join(x.replace("rd-", "") for x in xs) if xs else "–"


def cmd_tables(a):
    r = load(a.report)
    arms = a.arms.split(",") if a.arms else list(r.get("rd_compare", {}))
    for arm in arms:
        c = r["rd_compare"].get(arm)
        if not c:
            continue
        print(f"\n#### {arm} against A0 (research dev)\n")
        print("| metric | n | A0 | arm [95% CI] | delta [95% CI] | wins | losses | McNemar p |")
        print("|---|---|---|---|---|---|---|---|")
        for name, v in c["metrics"].items():
            if a.k and not name.endswith(f"@{a.k}"):
                continue
            arm_ci = "" if not v["arm_ci95"] else f" [{v['arm_ci95'][0]:.3f}, {v['arm_ci95'][1]:.3f}]"
            print(f"| {name} | {v['n']} | {v['base']:.3f} | {v['arm']:.3f}{arm_ci} | {v['delta']:+.3f} {_ci(v['delta_ci95'])} "
                  f"| {_ids(v['wins'])} | {_ids(v['losses'])} | {v['mcnemar_p']:.3f} |")
    for arm, c in r.get("v7_compare", {}).items():
        if a.arms and arm not in arms:
            continue
        print(f"\n#### {arm} against A0 (v0.7 dev)\n")
        print("| metric | n | A0 | arm | delta [95% CI] | wins | losses | McNemar p |")
        print("|---|---|---|---|---|---|---|---|")
        for name, v in c["metrics"].items():
            print(f"| {name} | {v['n']} | {v['base']:.3f} | {v['arm']:.3f} | {v['delta']:+.3f} {_ci(v['delta_ci95'])} "
                  f"| {_ids(v['wins'])} | {_ids(v['losses'])} | {v['mcnemar_p']:.3f} |")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("sections")
    s.add_argument("cube", nargs="+")
    s.set_defaults(fn=cmd_sections)
    s = sub.add_parser("keys")
    s.add_argument("--cube", required=True)
    s.add_argument("--out", required=True)
    s.set_defaults(fn=cmd_keys)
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
