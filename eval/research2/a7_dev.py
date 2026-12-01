#!/usr/bin/env python3
"""Amendment A7: dev analysis (docs/research/amendment-A7-llm-dream.md §A7.8-§A7.10).

Python 3, stdlib only. Reads the three harnesses' results JSON (research eval v2 on DEV2, the
research harness on research dev, the v0.7 harness on v0.7 dev), the gold chunk ids of each split
(`a7_chunks.py gold`, or R3's files), the DEV2 inference audit and the determinism test
(`a7_det.py`), and computes what A7's rules read:

- rule 1 (K14-A7): the plain path against the published lists, NULL / the NULL control / the dream
  arms' "before" phases against A0 (every hit list and metric), the determinism test;
- per arm against A0 of the same split: paired per-question wins and losses with ids, exact
  McNemar, bootstrap CIs (each harness's own seed), and A7's lost questions (K = 5 and 10);
- insertions and notes per arm and K, false inserts (A3's definition: no *named* chunk gold) and the
  stricter count (no *added* chunk gold), LLMQ's follow-ups, `llm_error`s;
- rule 2 (precision), rule 3 (false inserts), rule 4 (the dev bar), literally;
- answers (DEV2), costs, latency and the device.

  report --manifest M.json --out-json R.json
  tables --report R.json

Dev only: refuses to read anything under ~/sage-eval-sealed.
"""
import argparse
import json
import os
import sys
from collections import Counter, OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
EVAL = os.path.dirname(HERE)
sys.path.insert(0, EVAL)
sys.path.insert(0, os.path.join(EVAL, "research"))
sys.path.insert(0, HERE)
import cube_a3 as A  # noqa: E402
from run_eval import norm, contains  # noqa: E402
from run_eval2 import paired as dev2_paired, mcnemar_exact  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
DREAM_ARMS = ("DREAM-LLM", "BOTH", "NULL", "NULL-ctl", "DREAM-LLM-tight", "BOTH-tight")
DECISIVE = ("DREAM-LLM", "LLMQ", "BOTH")
INSERT_KINDS = ("inference", "llmq")


def refuse_sealed(*paths):
    for p in paths:
        if p and os.path.realpath(p).startswith(SEALED):
            raise SystemExit(f"refusing to read {p}: dev only")


def load(p):
    refuse_sealed(p)
    with open(p, encoding="utf-8") as f:
        return json.load(f)


def load_jsonl(p):
    refuse_sealed(p)
    with open(p, encoding="utf-8") as f:
        return [json.loads(l) for l in f if l.strip()]


# --------------------------------------------------------------------------
# records
# --------------------------------------------------------------------------

def phase_recs(res, phase):
    return OrderedDict((q["id"], q) for q in res["phases"][phase]["questions"])


def arm_phase(arm, res):
    ph = res.get("phases") or {}
    if "after" in ph:
        return "after"
    return "main"


def v7_recs(res):
    return OrderedDict((q["id"], q) for q in res["questions"])


def lists(rec, split, k):
    """(cube object, hits) of one record at one K."""
    if split == "v7":
        return rec.get("cube"), rec.get("hits") or []
    r = (rec.get("retrieval") or {}).get(str(k)) or {}
    return r.get("cube"), r.get("hits") or []


# --------------------------------------------------------------------------
# K14: list equality
# --------------------------------------------------------------------------

def norm_src(s):
    s = str(s or "")
    return s if s.startswith("note:") else os.path.basename(s)


def sig(rec, split, k, fields):
    if split == "v7":
        conf, err, hits = rec.get("confidence"), rec.get("search_error"), rec.get("hits") or []
    else:
        r = rec["retrieval"][str(k)]
        conf, err, hits = r.get("confidence"), r.get("error"), r.get("hits") or []
    out = []
    for h in hits:
        row = []
        for f in fields:
            v = h.get(f)
            if f == "source":
                v = norm_src(v)
            elif f == "text":
                v = (v or "")[:240]
            elif isinstance(v, (dict, list)):
                v = json.dumps(v, sort_keys=True)
            row.append(v)
        out.append(tuple(row))
    return (conf, bool(err), tuple(out))


def equal_lists(a, b, split, fields, ks=(5, 10)):
    diffs, n = [], 0
    kk = (5,) if split == "v7" else ks
    for i in a:
        for k in kk:
            n += 1
            if i not in b or sig(a[i], split, k, fields) != sig(b[i], split, k, fields):
                diffs.append(f"{i}@{k}")
    missing = [i for i in b if i not in a]
    return OrderedDict([("lists", n), ("fields", list(fields)), ("differ", len(diffs)), ("ids", diffs),
                        ("missing_in_first", missing)])


def metrics_equal_dev2(a, b, answers=False):
    d = dev2_paired(list(a.values()), list(b.values()), (5, 10), answers, 0, 1)
    bad = [k for k, v in d.items() if v["improved"] or v["worsened"]]
    return OrderedDict([("metrics", len(d)), ("nonzero", bad),
                        ("detail", {k: [d[k]["improved_ids"], d[k]["worsened_ids"]] for k in bad})])


def metrics_equal_rd(a, b):
    cmp = A.rd_compare(a, b)
    bad = [k for k, v in cmp.items() if v["wins"] or v["losses"]]
    return OrderedDict([("metrics", len(cmp)), ("nonzero", bad)])


def metrics_equal_v7(a, b):
    cmp = A.v7_compare(a, b)
    bad = [k for k, v in cmp.items() if v["wins"] or v["losses"]]
    return OrderedDict([("metrics", len(cmp)), ("nonzero", bad)])


# --------------------------------------------------------------------------
# lost questions (§A7.8)
# --------------------------------------------------------------------------

def _r(rec, k):
    return (rec.get("retrieval") or {}).get(str(k)) or {}


def _b(rec, k, key):
    r = _r(rec, k)
    return False if r.get("error") else bool(r.get(key))


def dev2_losses(base, arm, ks=(5, 10)):
    """A7 §A7.8's DEV2 list. Returns {label: [ids]} (only non-empty)."""
    out = OrderedDict()

    def add(label, i):
        out.setdefault(label, []).append(i)

    for k in ks:
        for i, rb in base.items():
            ra = arm.get(i)
            if ra is None:
                add(f"missing@{k}", i)
                continue
            cat = rb["category"]
            if cat == "correction-true" and _b(rb, k, "win") and not _b(ra, k, "win"):
                add(f"correction-true win@{k}", i)
            if cat == "correction-trap":
                if not _b(rb, k, "false_supersession") and _b(ra, k, "false_supersession"):
                    add(f"correction-trap false_supersession@{k}", i)
                if _b(rb, k, "orig_above_trap") and not _b(ra, k, "orig_above_trap"):
                    add(f"correction-trap orig_above_trap@{k}", i)
            if cat == "still-true":
                if k == min(ks) and _b(rb, k, "hit1") and not _b(ra, k, "hit1"):
                    add("still-true hit@1", i)
                if _b(rb, k, "hit") and not _b(ra, k, "hit"):
                    add(f"still-true hit@{k}", i)
            if cat == "association" and _b(rb, k, "all_hops_hit") and not _b(ra, k, "all_hops_hit"):
                add(f"association all_hops@{k}", i)
            if cat == "topic-summary":
                fb = _r(rb, k).get("fact_ranks") or []
                fa = _r(ra, k).get("fact_ranks") or [None] * len(fb)
                if _r(ra, k).get("error"):
                    fa = [None] * len(fb)
                if any(x is not None and y is None for x, y in zip(fb, fa)):
                    add(f"topic-summary key fact@{k}", i)
            if cat == "one-shot" and _b(rb, k, "hit") and not _b(ra, k, "hit"):
                add(f"one-shot hit@{k}", i)
            if cat == "unanswerable" and _b(rb, k, "abstained") and not _b(ra, k, "abstained"):
                add(f"unanswerable abstain@{k}", i)
            if rb.get("answerable") and not _b(rb, k, "abstained") and _b(ra, k, "abstained"):
                add(f"answerable false_abstention@{k}", i)
    return out


def assoc_net(base, arm, k=5):
    w = [i for i, r in base.items() if r["category"] == "association" and not _b(r, k, "all_hops_hit")
         and _b(arm[i], k, "all_hops_hit")]
    l = [i for i, r in base.items() if r["category"] == "association" and _b(r, k, "all_hops_hit")
         and not _b(arm[i], k, "all_hops_hit")]
    return OrderedDict([("wins", w), ("losses", l), ("net", len(w) - len(l)),
                        ("mcnemar_p", round(mcnemar_exact(len(w), len(l)), 4))])


# --------------------------------------------------------------------------
# events: insertions, notes, LLMQ, false inserts
# --------------------------------------------------------------------------

def gold_of(gold, qid, split):
    return A.gold_ids(gold, qid, v7=(split == "v7"))


def event(rec, split, k, gold):
    cube, hits = lists(rec, split, k)
    if not isinstance(cube, dict):
        return None
    inf = cube.get("inference") if isinstance(cube.get("inference"), dict) else None
    lq = cube.get("llmq") if isinstance(cube.get("llmq"), dict) else None
    added = [h.get("chunk_id") for h in hits if isinstance(h.get("via"), dict) and h["via"].get("kind") in INSERT_KINDS]
    kinds = sorted({h["via"]["kind"] for h in hits if isinstance(h.get("via"), dict) and h["via"].get("kind") in INSERT_KINDS})
    ev = OrderedDict([("id", rec["id"]), ("category", rec["category"]), ("k", k)])
    ev["inference"] = None if inf is None else OrderedDict([
        ("decision", inf.get("decision")), ("memories", inf.get("memories")),
        ("judged", len(inf.get("judged") or [])), ("acted", inf.get("acted")), ("key_rank", inf.get("key_rank")),
        ("tried", inf.get("tried")), ("removed", inf.get("removed")), ("error", inf.get("error"))])
    ev["llmq"] = None if lq is None else OrderedDict([
        ("decision", lq.get("decision")), ("q2", lq.get("q2")), ("candidates", lq.get("candidates")),
        ("tried", lq.get("tried")), ("removed", lq.get("removed")), ("error", lq.get("error")),
        ("ms", (lq.get("call") or {}).get("ms")), ("prompt_tokens", (lq.get("call") or {}).get("prompt_tokens")),
        ("generated_tokens", (lq.get("call") or {}).get("generated_tokens"))])
    ev["added"] = added
    ev["kinds"] = kinds
    named = set()
    if "inference" in kinds and inf and isinstance(inf.get("acted"), dict):
        named |= {inf["acted"].get("a"), inf["acted"].get("b")}
    if "llmq" in kinds:
        named |= {h.get("chunk_id") for h in hits if isinstance(h.get("via"), dict) and h["via"].get("kind") == "llmq"}
    g = gold_of(gold, rec["id"], split) if gold is not None else set()
    ev["inserted"] = bool(added)
    ev["named"] = sorted(x for x in named if x is not None)
    ev["named_gold"] = sorted(named & g)
    ev["added_gold"] = sorted(set(added) & g)
    ev["false_insert"] = bool(added) and not (named & g)
    ev["false_insert_strict"] = bool(added) and not (set(added) & g)
    ev["noted"] = bool(inf and inf.get("decision") == "noted")
    ev["llm_error"] = bool(lq and lq.get("decision") == "llm_error")
    return ev


def events(recs, split, k, gold):
    out = OrderedDict()
    for i, r in recs.items():
        ev = event(r, split, k, gold)
        if ev is not None:
            out[i] = ev
    return out


def event_summary(evs, recs):
    unans = [i for i, r in recs.items() if not r.get("answerable")]
    inf_dec = Counter((e["inference"] or {}).get("decision") for e in evs.values() if e["inference"])
    lq_dec = Counter((e["llmq"] or {}).get("decision") for e in evs.values() if e["llmq"])
    ins = [i for i, e in evs.items() if e["inserted"]]
    return OrderedDict([
        ("questions_with_cube", len(evs)),
        ("inference_decisions", dict(inf_dec)),
        ("llmq_decisions", dict(lq_dec)),
        ("inserted", ins),
        ("inserted_by_kind", dict(Counter(k for e in evs.values() for k in e["kinds"]))),
        ("noted", [i for i, e in evs.items() if e["noted"]]),
        ("false_inserts", [i for i, e in evs.items() if e["false_insert"]]),
        ("false_inserts_strict", [i for i, e in evs.items() if e["false_insert_strict"]]),
        ("false_inserts_unanswerable", [i for i, e in evs.items() if e["false_insert"] and i in unans]),
        ("notes_unanswerable", [i for i, e in evs.items() if e["noted"] and i in unans]),
        ("llm_errors", [i for i, e in evs.items() if e["llm_error"]]),
        ("llmq_followups", sum(1 for e in evs.values() if e["llmq"] and e["llmq"]["decision"] not in
                               ("gated", "none", "unparsed", "llm_error", "skipped"))),
        ("llmq_called", sum(1 for e in evs.values() if e["llmq"] and e["llmq"]["decision"] not in ("gated", "skipped"))),
    ])


def ask_events(recs):
    """DEV2 asks: the answer's own retrieval cube (note, LLMQ, llm_error)."""
    out = OrderedDict()
    for i, r in recs.items():
        a = r.get("answer") or {}
        c = a.get("cube")
        if not isinstance(c, dict):
            continue
        inf = c.get("inference") if isinstance(c.get("inference"), dict) else {}
        lq = c.get("llmq") if isinstance(c.get("llmq"), dict) else {}
        out[i] = OrderedDict([("inference", inf.get("decision")), ("note", inf.get("note")),
                              ("llmq", lq.get("decision")), ("q2", lq.get("q2")),
                              ("llmq_ms", (lq.get("call") or {}).get("ms"))])
    return out


# --------------------------------------------------------------------------
# rules
# --------------------------------------------------------------------------

def rule3(fi):
    """fi: {split: false-insert summary at K=5}. Fires on 2/15 DEV2 unanswerables, 2/15 research-dev
    unanswerables or 4/77 v0.7 dev questions."""
    d2 = len(fi.get("dev2", {}).get("false_inserts_unanswerable", []))
    rd = len(fi.get("rd", {}).get("false_inserts_unanswerable", []))
    v7 = len(fi.get("v7", {}).get("false_inserts", []))
    return OrderedDict([("dev2_unanswerable", d2), ("rd_unanswerable", rd), ("v7_questions", v7),
                        ("fires", d2 >= 2 or rd >= 2 or v7 >= 4)])


# --------------------------------------------------------------------------
# costs
# --------------------------------------------------------------------------

def dream_digest(res, split):
    if split == "v7":
        rep = (res.get("meta") or {}).get("dream") or {}
        rep = rep.get("report") if isinstance(rep, dict) and "report" in rep else rep
        sec = (res.get("meta") or {}).get("dream") or {}
    else:
        sec = res.get("dream") or {}
        rep = sec.get("report")
    inf = (rep or {}).get("inference") if isinstance(rep, dict) else None
    return OrderedDict([("rc", sec.get("rc") if isinstance(sec, dict) else None),
                        ("seconds", sec.get("seconds") if isinstance(sec, dict) else None),
                        ("inference", inf), ("params_hash", (rep or {}).get("params_hash") if isinstance(rep, dict) else None)])


def llmq_costs(recs, split, ks):
    out = OrderedDict()
    for k in ks:
        ms, pt, gt = [], [], []
        for r in recs.values():
            cube, _ = lists(r, split, k)
            lq = (cube or {}).get("llmq") if isinstance(cube, dict) else None
            c = (lq or {}).get("call") or {}
            if c.get("ms") is not None:
                ms.append(c["ms"])
                pt.append(c.get("prompt_tokens") or 0)
                gt.append(c.get("generated_tokens") or 0)
        out[str(k)] = OrderedDict([("calls", len(ms)), ("ms_p50", pct(ms, 50)), ("ms_p95", pct(ms, 95)),
                                   ("ms_total", sum(ms)), ("prompt_tokens", sum(pt)), ("generated_tokens", sum(gt))])
    if split == "dev2":
        ms = []
        for r in recs.values():
            c = ((r.get("answer") or {}).get("cube") or {})
            lq = c.get("llmq") if isinstance(c, dict) else None
            cc = (lq or {}).get("call") or {}
            if cc.get("ms") is not None:
                ms.append(cc["ms"])
        out["ask"] = OrderedDict([("calls", len(ms)), ("ms_p50", pct(ms, 50)), ("ms_p95", pct(ms, 95))])
    return out


def pct(xs, p):
    if not xs:
        return None
    s = sorted(xs)
    i = max(0, min(len(s) - 1, int(round(p / 100 * len(s) + 0.5)) - 1))
    return s[i]


def latency(res, phase=None):
    if "phases" in res:
        ph = res["phases"][phase or ("after" if "after" in res["phases"] else "main")]
        return ph.get("latency")
    return res.get("latency")


# --------------------------------------------------------------------------
# funnel (DEV2 association, diagnostic)
# --------------------------------------------------------------------------

def funnel(questions, gold, recs_after, calls_path, mems_path, llmq_recs=None, k=5):
    calls = load_jsonl(calls_path) if calls_path and os.path.exists(calls_path) else []
    mems = (load(mems_path).get("inferences") or []) if mems_path and os.path.exists(mems_path) else []
    by_pair = {tuple(sorted(c["pair"])): c for c in calls}
    mem_by_pair = {tuple(sorted((m["a"], m["b"]))): m for m in mems}
    out = OrderedDict()
    for q in questions:
        if q["category"] != "association":
            continue
        ga, gt = A.role_ids(gold, q["id"], "anchor"), A.role_ids(gold, q["id"], "target")
        pairs = sorted({tuple(sorted((x, y))) for x in ga for y in gt if x != y})
        read = [p for p in pairs if p in by_pair]
        kept = [p for p in pairs if p in mem_by_pair]
        ans = [norm(a) for a in q.get("answers") or [] if norm(a)]
        states = [p for p in kept if any(contains(norm(mem_by_pair[p]["statement"]), a) for a in ans)]
        row = OrderedDict([("bridge", (q.get("bridge") or {}).get("type")), ("gold_pairs", len(pairs)),
                           ("read", [OrderedDict([("pair", list(p)), ("route", by_pair[p].get("route")),
                                                  ("group", by_pair[p].get("group")),
                                                  ("outcome", by_pair[p].get("outcome"))]) for p in read]),
                           ("kept", [mem_by_pair[p]["id"] for p in kept]),
                           ("kept_states_target_answer", [mem_by_pair[p]["id"] for p in states])])
        r = recs_after.get(q["id"]) if recs_after else None
        if r is not None:
            cube, _ = lists(r, "dev2", k)
            inf = (cube or {}).get("inference") or {}
            kept_ids = set(row["kept"])
            judged = inf.get("judged") or []
            order = sorted(range(len(judged)), key=lambda j: -(judged[j].get("r") if judged[j].get("r") is not None else -1e9))
            pos = [n + 1 for n, j in enumerate(order) if judged[j].get("memory") in kept_ids]
            row["judged"] = [j.get("memory") for j in judged]
            row["gold_memory_judged"] = any(j.get("memory") in kept_ids for j in judged)
            row["gold_r_place"] = pos
            row["gold_r"] = [j.get("r") for j in judged if j.get("memory") in kept_ids]
            row["decision"] = inf.get("decision")
            row["acted"] = (inf.get("acted") or {}).get("memory")
            row["all_hops@5"] = _b(r, k, "all_hops_hit")
        if llmq_recs is not None and q["id"] in llmq_recs:
            cube, _ = lists(llmq_recs[q["id"]], "dev2", k)
            lq = (cube or {}).get("llmq") or {}
            cands = lq.get("candidates") or []
            row["llmq"] = OrderedDict([("q2", lq.get("q2")), ("decision", lq.get("decision")),
                                       ("target_in_candidates", [c.get("q2_rank") for c in cands if c.get("chunk_id") in gt]),
                                       ("all_hops@5", _b(llmq_recs[q["id"]], k, "all_hops_hit"))])
        out[q["id"]] = row
    return out


# --------------------------------------------------------------------------
# report
# --------------------------------------------------------------------------

def cmd_report(a):
    man = load(a.manifest)
    rep = OrderedDict([("manifest", man)])
    res = {s: {arm: load(p) for arm, p in (man.get(s) or {}).items()} for s in ("dev2", "rd", "v7")}
    gold = {s: load(p) for s, p in (man.get("gold") or {}).items()}

    def recs(split, arm, phase=None):
        r = res[split][arm]
        if split == "v7":
            return v7_recs(r)
        return phase_recs(r, phase or arm_phase(arm, r))

    # ---- rule 1
    k14 = OrderedDict()
    refs = man.get("refs") or {}
    if "dev2" in refs and "A0" in res["dev2"]:
        ref = phase_recs(load(refs["dev2"]), "main")
        for arm in ("A0", "A0-r2"):
            if arm in res["dev2"]:
                k14[f"dev2 {arm} vs published dev-A0"] = equal_lists(recs("dev2", arm), ref, "dev2", ("source", "chunk_id"))
    if "rd" in refs and "A0" in res["rd"]:
        ref = phase_recs(load(refs["rd"]), "main")
        k14["rd A0 vs A5 reference (dev-answers-20261130-091823)"] = equal_lists(recs("rd", "A0"), ref, "rd", ("source", "text"))
    if "v7" in refs and "A0" in res["v7"]:
        ref = v7_recs(load(refs["v7"]))
        k14["v7 A0 vs A5 reference (dev-v07-20261129-204505)"] = equal_lists(recs("v7", "A0"), ref, "v7", ("source", "text"))
    f_full = ("source", "chunk_id", "score", "relevance", "via")
    for split in ("dev2", "rd"):
        for arm in ("NULL", "NULL-ctl", "DREAM-LLM", "BOTH", "DREAM-LLM-tight", "BOTH-tight"):
            if arm not in res[split] or "after" not in res[split][arm].get("phases", {}):
                continue
            b, af = recs(split, arm, "before"), recs(split, arm, "after")
            if arm in ("NULL", "NULL-ctl"):
                k14[f"{split} {arm} after vs before"] = equal_lists(af, b, split, f_full)
                k14[f"{split} {arm} after vs before (metrics)"] = (metrics_equal_dev2(b, af) if split == "dev2"
                                                                   else metrics_equal_rd(b, af))
            base_arm = "LLMQ" if arm.startswith("BOTH") else "A0"
            if base_arm in res[split]:
                base = recs(split, base_arm)
                k14[f"{split} {arm} before vs {base_arm}"] = equal_lists(b, base, split, ("source", "chunk_id"))
                k14[f"{split} {arm} before vs {base_arm} (metrics)"] = (metrics_equal_dev2(base, b) if split == "dev2"
                                                                        else metrics_equal_rd(base, b))
    if "NULL" in res["v7"] and "A0" in res["v7"]:
        k14["v7 NULL (after its dream) vs A0"] = equal_lists(recs("v7", "NULL"), recs("v7", "A0"), "v7", ("source", "text", "score"))
        k14["v7 NULL vs A0 (metrics)"] = metrics_equal_v7(recs("v7", "A0"), recs("v7", "NULL"))
    if "A0-r2" in res["dev2"]:
        k14["dev2 A0-r2 vs A0 (all fields)"] = equal_lists(recs("dev2", "A0-r2"), recs("dev2", "A0"), "dev2", f_full)
    for name, p in (man.get("det") or {}).items():
        d = load(p)
        k14[f"det {name}"] = d.get("checks")
    rep["k14"] = k14

    # ---- comparisons, losses, events
    comp = OrderedDict()
    for split in ("dev2", "rd", "v7"):
        if "A0" not in res[split]:
            continue
        base = recs(split, "A0")
        for arm in res[split]:
            if arm in ("A0",):
                continue
            arm_r = recs(split, arm)
            c = OrderedDict([("phase", "v7" if split == "v7" else arm_phase(arm, res[split][arm]))])
            if split == "dev2":
                d = dev2_paired(list(base.values()), list(arm_r.values()), (5, 10),
                                bool(res[split][arm]["meta"].get("answers")), 2000, 20261201)
                c["paired"] = d
                c["losses"] = dev2_losses(base, arm_r)
                c["assoc_all_hops@5"] = assoc_net(base, arm_r, 5)
                c["assoc_all_hops@10"] = assoc_net(base, arm_r, 10)
            elif split == "rd":
                cmp = A.rd_compare(base, arm_r)
                c["paired"] = cmp
                c["losses"] = A.losses_of(cmp)
                c["assoc_all_hops@5"] = assoc_net(base, arm_r, 5)
                c["assoc_all_hops@10"] = assoc_net(base, arm_r, 10)
            else:
                cmp = A.v7_compare(base, arm_r)
                c["paired"] = cmp
                c["losses"] = A.losses_of(cmp)
            ks = (5,) if split == "v7" else (5, 10)
            eq = equal_lists(arm_r, base, split, ("source", "chunk_id"))
            c["lists_vs_A0"] = OrderedDict([("lists", eq["lists"]), ("differ", eq["differ"]), ("ids", eq["ids"])])
            c["lists_differ_vs_A0"] = eq["differ"]
            c["events"] = OrderedDict()
            for k in ks:
                evs = events(arm_r, split, k, gold.get(split))
                c["events"][str(k)] = OrderedDict([("summary", event_summary(evs, arm_r)),
                                                   ("by_question", OrderedDict((i, e) for i, e in evs.items()
                                                                               if e["inserted"] or e["noted"]
                                                                               or (e["llmq"] and e["llmq"]["decision"] not in ("gated",))))])
            if split == "dev2":
                c["ask_events"] = ask_events(arm_r)
                c["ask_notes"] = dict(Counter(v["note"] for v in c["ask_events"].values()))
                c["ask_llmq"] = dict(Counter(v["llmq"] for v in c["ask_events"].values()))
                c["ask_llm_errors"] = [i for i, v in c["ask_events"].items() if v["llmq"] == "llm_error"]
            c["llmq_costs"] = llmq_costs(arm_r, split, ks)
            c["latency"] = latency(res[split][arm])
            if split != "v7" and "before" in res[split][arm].get("phases", {}):
                c["latency_before"] = latency(res[split][arm], "before")
            if arm in DREAM_ARMS:
                c["dream"] = dream_digest(res[split][arm], split)
            comp[f"{split} {arm}"] = c
        comp[f"{split} A0 latency"] = latency(res[split]["A0"])
    rep["comparisons"] = comp

    # dream before/after (dev2, rd): the harness's own deltas, plus ours
    ba = OrderedDict()
    for split in ("dev2", "rd"):
        for arm in res[split]:
            r = res[split][arm]
            if "after" not in r.get("phases", {}):
                continue
            b, af = recs(split, arm, "before"), recs(split, arm, "after")
            x = OrderedDict()
            if split == "dev2":
                x["paired"] = dev2_paired(list(b.values()), list(af.values()), (5, 10), bool(r["meta"].get("answers")),
                                          2000, 20261201)
                x["losses"] = dev2_losses(b, af)
            else:
                cmp = A.rd_compare(b, af)
                x["paired"] = cmp
                x["losses"] = A.losses_of(cmp)
            x["assoc_all_hops@5"] = assoc_net(b, af, 5)
            ba[f"{split} {arm}"] = x
    rep["before_after"] = ba

    # A0 answer noise
    if "A0-r2" in res["dev2"]:
        rep["a0_answer_noise"] = dev2_paired(list(recs("dev2", "A0").values()), list(recs("dev2", "A0-r2").values()),
                                             (5, 10), True, 2000, 20261201)

    # ---- precision (rule 2)
    prec = OrderedDict()
    for name, p in (man.get("audit") or {}).items():
        rows = load_jsonl(p)
        labels = Counter(r["label"] for r in rows)
        flags = Counter(f for r in rows for f in r.get("flags") or [])
        n = len(rows)
        prec[name] = OrderedDict([("kept", n), ("labels", dict(labels)), ("flags", dict(flags)),
                                  ("precision", round(labels.get("S", 0) / n, 4) if n else None),
                                  ("passes_0.90", (labels.get("S", 0) / n >= 0.90) if n else None)])
    rep["precision"] = prec

    # ---- rules 3 and 4
    rules = OrderedDict()
    for arm in list(DECISIVE) + ["DREAM-LLM-tight", "LLMQ-tight", "BOTH-tight"]:
        if not any(arm in res[s] for s in res):
            continue
        fi = OrderedDict()
        for split in ("dev2", "rd", "v7"):
            key = f"{split} {arm}"
            if key in comp:
                fi[split] = comp[key]["events"]["5"]["summary"]
        r3 = rule3(fi)
        losses = OrderedDict((s, comp[f"{s} {arm}"]["losses"]) for s in ("dev2", "rd", "v7") if f"{s} {arm}" in comp)
        net = comp.get(f"dev2 {arm}", {}).get("assoc_all_hops@5")
        r4 = OrderedDict([("dev2_assoc_net", net["net"] if net else None),
                          ("net_ok", bool(net and net["net"] >= 4)),
                          ("lost_questions", losses),
                          ("zero_lost", all(not v for v in losses.values()) and len(losses) == 3),
                          ("splits_run", list(losses))])
        r4["passes"] = r4["net_ok"] and r4["zero_lost"]
        rules[arm] = OrderedDict([("rule3", r3), ("rule4", r4)])
    rep["rules"] = rules

    # ---- funnel
    f = man.get("funnel") or {}
    if f and "DREAM-LLM" in res["dev2"]:
        qs = load_jsonl(f["questions"])
        rep["funnel"] = funnel(qs, gold.get("dev2"), recs("dev2", "DREAM-LLM"), f.get("calls"), f.get("memories"),
                               recs("dev2", "LLMQ") if "LLMQ" in res["dev2"] else None)
    with open(a.out_json, "w", encoding="utf-8") as fh:
        json.dump(rep, fh, indent=1, ensure_ascii=False)
    print(f"report -> {a.out_json}")


# --------------------------------------------------------------------------
# tables
# --------------------------------------------------------------------------

def _ids(xs):
    return ", ".join(xs) if xs else "–"


def cmd_tables(a):
    rep = load(a.report)
    print("## K14\n")
    for k, v in rep["k14"].items():
        if isinstance(v, dict) and "differ" in v:
            print(f"- {k}: {v['lists']} lists ({', '.join(v['fields'])}), {v['differ']} differ {v['ids'][:12]}"
                  f"{' missing ' + str(v['missing_in_first']) if v.get('missing_in_first') else ''}")
        elif isinstance(v, dict) and "nonzero" in v:
            print(f"- {k}: {v['metrics']} metrics, nonzero {v['nonzero']}")
        else:
            print(f"- {k}: {json.dumps(v)[:1500]}")
    print("\n## Comparisons against A0\n")
    for key, c in rep["comparisons"].items():
        if not isinstance(c, dict) or "losses" not in c:
            continue
        print(f"### {key} (phase {c['phase']})")
        for kk in ("assoc_all_hops@5", "assoc_all_hops@10"):
            if kk in c:
                x = c[kk]
                print(f"- association {kk[6:]}: +{len(x['wins'])} [{_ids(x['wins'])}] / -{len(x['losses'])} "
                      f"[{_ids(x['losses'])}], net {x['net']:+d}, McNemar p {x['mcnemar_p']}")
        print(f"- lost questions: {json.dumps(c['losses']) if c['losses'] else 'none'}")
        for k, ev in c["events"].items():
            s = ev["summary"]
            print(f"- K={k}: inference {s['inference_decisions']}; llmq {s['llmq_decisions']}; inserted "
                  f"{len(s['inserted'])} [{_ids(s['inserted'])}]; noted [{_ids(s['noted'])}]; false inserts "
                  f"[{_ids(s['false_inserts'])}] (strict [{_ids(s['false_inserts_strict'])}]); unanswerable false "
                  f"[{_ids(s['false_inserts_unanswerable'])}]; notes on unanswerables [{_ids(s['notes_unanswerable'])}]; "
                  f"llm_errors [{_ids(s['llm_errors'])}]")
        if "ask_notes" in c:
            print(f"- ask: notes {c['ask_notes']}; llmq {c['ask_llmq']}; llm_errors {c['ask_llm_errors']}")
        if c.get("dream"):
            inf = (c["dream"].get("inference") or {})
            print(f"- dream: rc {c['dream']['rc']} {c['dream']['seconds']} s; candidates {inf.get('candidates')}; "
                  f"budget {inf.get('budget')}; calls {inf.get('calls')}; outcomes {inf.get('outcomes')}; memories "
                  f"{inf.get('memories')}; tokens {inf.get('tokens')}; seconds {inf.get('seconds')}; device {inf.get('device')}")
        print(f"- llmq costs {json.dumps(c['llmq_costs'])}")
        print(f"- latency {json.dumps(c['latency'])}")
        if split_is_dev2(key):
            p = c["paired"]
            rows = [m for m in p if any(m.startswith(x) for x in ("association/", "unanswerable/", "answerable/",
                                                                     "correction", "still-true", "topic", "one-shot"))]
            for m in rows:
                v = p[m]
                if v["improved"] or v["worsened"] or "answer" in m or "all_hops" in m:
                    print(f"    {m}: delta {v['delta']:+.3f} +{v['improved']}/-{v['worsened']} p {v.get('mcnemar_p')} "
                          f"ci {v.get('ci95')} +{v['improved_ids']} -{v['worsened_ids']}")
        else:
            for m, v in c["paired"].items():
                if v["wins"] or v["losses"]:
                    print(f"    {m}: {v['base']} -> {v['arm']} +{v['wins']} -{v['losses']} p {v['mcnemar_p']}")
        print()
    print("## Before/after\n")
    for key, x in rep["before_after"].items():
        n = x["assoc_all_hops@5"]
        print(f"- {key}: assoc @5 +{n['wins']} -{n['losses']}; losses {json.dumps(x['losses']) if x['losses'] else 'none'}")
        if key.startswith("dev2"):
            for m, v in x["paired"].items():
                if v["improved"] or v["worsened"]:
                    print(f"    {m}: +{v['improved_ids']} -{v['worsened_ids']} p {v.get('mcnemar_p')}")
    if rep.get("a0_answer_noise"):
        print("\n## A0 answer noise (r2 - r1)")
        for m, v in rep["a0_answer_noise"].items():
            if v["improved"] or v["worsened"]:
                print(f"    {m}: +{v['improved_ids']} -{v['worsened_ids']}")
    print("\n## Precision\n")
    print(json.dumps(rep["precision"], indent=1))
    print("\n## Rules\n")
    print(json.dumps(rep["rules"], indent=1))


def split_is_dev2(key):
    return key.startswith("dev2 ")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("report")
    p.add_argument("--manifest", required=True)
    p.add_argument("--out-json", required=True)
    p.set_defaults(f=cmd_report)
    p = sub.add_parser("tables")
    p.add_argument("--report", required=True)
    p.set_defaults(f=cmd_tables)
    a = ap.parse_args()
    a.f(a)


if __name__ == "__main__":
    main()
