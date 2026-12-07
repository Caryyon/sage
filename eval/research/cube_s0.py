#!/usr/bin/env python3
"""Memory Cube stage S0 analysis (docs/research/memory-cube-design.md §12.5).

Python 3 stdlib only. Works on the output of the research binary `sage-cube-oracle`
(src/bin/sage_cube_oracle.rs) and scores with the harness's own normalisation and scoring
(eval/run_eval.py `norm`/`contains`, eval/research/run_research_eval.py `score_retrieval`), so
"contains a span" means exactly what it means in the research eval.

  gold      chunk dump + questions -> the chunk ids holding each gold span (and alternatives)
  verify    the oracle's plain hits against a harness results JSON (same hits, same order?)
  report    S0 items 1-5 for a research split, the prefilter choice and the go/kill rule
  exposure  S0 item 5 for the v0.7 dev split
  cues      the correction cue list against the split's timeline

Dev split only: refuses to read anything under ~/sage-eval-sealed.
"""

import argparse
import json
import math
import os
import re
import statistics
import sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
sys.path.insert(0, HERE)
from run_eval import norm, contains  # noqa: E402
from run_research_eval import score_retrieval, gold_spans  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
L_SEED = -1.6
# The 11 actionable questions registered in §1.4 (computed from the first baseline run).
REGISTERED_11 = ["rd-a07", "rd-a11", "rd-a16", "rd-a20", "rd-a26", "rd-a12", "rd-a23", "rd-a14", "rd-a13", "rd-a01",
                 "rd-a19"]
SCORERS = [("dense", "rank_dense", "F-dense"), ("residual", "rank_res", "F-residual"),
           ("idf_residual", "rank_idf_res", "F-idf-residual")]
CUES = ["changed to", "has changed", "is now", "are now", "now", "no longer", "moved to", "is moving to", "will now",
        "instead of", "updated to", "revised", "rescheduled", "corrected", "correction", "change notice", "replaces",
        "supersedes"]


def refuse_sealed(*paths):
    for p in paths:
        if p and os.path.realpath(p).startswith(SEALED):
            raise SystemExit(f"refusing to read {p}: the sealed split is for S5 only")


def load_jsonl(p):
    with open(p, encoding="utf-8") as f:
        return [json.loads(l) for l in f if l.strip()]


def load_chunks(p):
    return {c["id"]: c for c in load_jsonl(p)}


# --------------------------------------------------------------------------
# gold
# --------------------------------------------------------------------------

def cmd_gold(a):
    refuse_sealed(a.chunks, a.questions)
    chunks = load_chunks(a.chunks)
    cn = {cid: norm(c["text"]) for cid, c in chunks.items()}

    def ids(spans):
        ss = [norm(s) for s in spans if s and norm(s)]
        return sorted(cid for cid, t in cn.items() if any(contains(t, s) for s in ss))

    out = {}
    for q in load_jsonl(a.questions):
        cat = q["category"]
        facts = []
        if cat == "association":
            for h in q["hops"]:
                facts.append({"role": h["role"], "ids": ids(gold_spans(h))})
        elif cat == "topic-summary":
            for i, f in enumerate(q["key_facts"]):
                facts.append({"role": "fact", "i": i, "ids": ids(gold_spans(f))})
        elif cat == "correction":
            facts += [{"role": "new", "ids": ids(q["evidence"])}, {"role": "stale", "ids": ids(q["stale_evidence"])}]
        elif cat == "salience":
            facts += [{"role": "important", "ids": ids(q["evidence"])}, {"role": "other", "ids": ids(q["other_evidence"])}]
        elif q.get("evidence"):
            facts.append({"role": "evidence", "ids": ids(q["evidence"])})
            if q.get("stale"):
                facts.append({"role": "stale_value", "ids": ids(q["stale"])})
        missing = [f["role"] for f in facts if not f["ids"]]
        out[q["id"]] = {"category": cat, "facts": facts, "missing": missing}
    n_missing = sum(1 for v in out.values() if v["missing"])
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)
    print(f"gold for {len(out)} questions -> {a.out}; questions with a span in no chunk: {n_missing}")
    for k, v in out.items():
        if v["missing"]:
            print(f"  {k}: no chunk holds {v['missing']}")


# --------------------------------------------------------------------------
# helpers on the oracle trace
# --------------------------------------------------------------------------

def hits_for(ids, chunks):
    return [{"rank": i + 1, "norm": norm(chunks[c]["text"]), "chunk_id": c} for i, c in enumerate(ids)]


def first_rank_ids(ids_in_order, gold_ids):
    for i, c in enumerate(ids_in_order, 1):
        if c in gold_ids:
            return i
    return None


def fact_ids(g, role):
    s = set()
    for f in g["facts"]:
        if f["role"] == role:
            s.update(f["ids"])
    return s


def lost_by_removal(q, before_ids, after_ids, chunks, k=5):
    """Per §12.2: does dropping a hit (and appending nothing useful) lose this question?"""
    if q["category"] == "unanswerable":
        return False, "confidence is copied (I3)"
    b = score_retrieval(q, hits_for(before_ids, chunks), k)
    aa = score_retrieval(q, hits_for(after_ids, chunks), k)
    cat = q["category"]
    if cat == "association":
        return (b["all_hops_hit"] and not aa["all_hops_hit"]) or (b["anchor_hit"] and not aa["anchor_hit"]) or \
            (b["target_hit"] and not aa["target_hit"]), f"hops {b['hop_ranks']} -> {aa['hop_ranks']}"
    if cat == "topic-summary":
        nb = sum(r is not None for r in b["fact_ranks"])
        na = sum(r is not None for r in aa["fact_ranks"])
        return na < nb, f"facts {nb} -> {na}"
    if cat == "correction":
        return b["win"] and not aa["win"], f"win {b['win']} -> {aa['win']}"
    if cat == "salience":
        return b["important_first"] and not aa["important_first"], f"imp_first {b['important_first']} -> {aa['important_first']}"
    if cat in ("one-shot", "direct"):
        return b["hit"] and not aa["hit"], f"hit {b['hit']} -> {aa['hit']} (rank {b['rank']} -> {aa['rank']})"
    return False, ""


def fmt(x, nd=2):
    if x is None:
        return "-"
    if isinstance(x, float):
        if math.isnan(x):
            return "nan"
        return f"{x:+.{nd}f}" if nd and x < 0 or (nd and x > 0) else f"{x:.{nd}f}"
    return str(x)


def logit(x):
    return "-" if x is None else f"{x:+.2f}"


# --------------------------------------------------------------------------
# verify against a harness run
# --------------------------------------------------------------------------

def cmd_verify(a):
    refuse_sealed(a.trace, a.baseline, a.chunks)
    chunks = load_chunks(a.chunks)
    tr = json.load(open(a.trace))
    base = json.load(open(a.baseline))
    if "phases" in base:
        bq = {q["id"]: q for q in base["phases"]["main"]["questions"]}
    else:
        bq = {q["id"]: q for q in base["questions"]}
    diffs = 0
    checked = 0
    for q in tr["questions"]:
        b = bq.get(q["id"])
        if not b:
            continue
        for k, ids in (("5", [h["chunk_id"] for h in q["hits"]]), ("10", [h["chunk_id"] for h in q["head10"]])):
            if "phases" in base:
                r = (b.get("retrieval") or {}).get(k)
            else:  # eval/run_eval.py results: one search at K = 5
                r = b if k == "5" else None
            if r is None:
                continue
            bh = r.get("hits") or []
            mine = [(os.path.basename(chunks[c]["source"]) if not chunks[c]["source"].startswith("note:")
                     else chunks[c]["source"], chunks[c]["text"]) for c in ids]
            ok = len(bh) == len(mine)
            for (src, text), h in zip(mine, bh):
                ht = h.get("text") or ""
                hs = h.get("source") or ""
                if not text.startswith(ht[:200]) or (hs and os.path.basename(hs) != os.path.basename(src)):
                    ok = False
            checked += 1
            if not ok:
                diffs += 1
                print(f"DIFF {q['id']} K={k}")
                for (src, text), h in zip(mine, bh):
                    print(f"   mine {src}: {text[:70]!r}\n   base {h.get('source')}: {(h.get('text') or '')[:70]!r}")
        conf_b = ((b.get("retrieval") or {}).get("5") or {}).get("confidence") if "phases" in base else b.get("confidence")
        if conf_b is not None and conf_b != q["confidence"]:
            diffs += 1
            print(f"DIFF {q['id']} confidence {q['confidence']} vs {conf_b}")
    print(f"verify: {checked} result lists checked, {diffs} differences")


# --------------------------------------------------------------------------
# report (research split)
# --------------------------------------------------------------------------

def cmd_report(a):
    refuse_sealed(a.trace, a.chunks, a.gold, a.questions)
    chunks = load_chunks(a.chunks)
    tr = json.load(open(a.trace))
    gold = json.load(open(a.gold))
    qs = {q["id"]: q for q in load_jsonl(a.questions)}
    recs = {q["id"]: q for q in tr["questions"]}
    out = {"funnel": {}, "assoc": [], "exposure": [], "scorers": {}}
    lines = []
    P = lines.append

    # ---- item 1: reach (seed logits) ----
    P("## Item 1: seeds and reach (logits from the oracle, K = 5)\n")
    P("| id | bridge | conf | anchor rank | anchor logit | target rank (top 10) | all hops @5 | seeds (rank: logit) | class |")
    P("|---|---|---|---|---|---|---|---|---|")
    funnel = {"none": [], "passes": [], "anchor_not_top3": [], "actionable_seed": [], "actionable_noseed": []}
    assoc_ids = [i for i, q in qs.items() if q["category"] == "association"]
    info = {}
    for qid in assoc_ids:
        r, q, g = recs[qid], qs[qid], gold[qid]
        anchors, targets = fact_ids(g, "anchor"), fact_ids(g, "target")
        head = [h["chunk_id"] for h in r["head10"]]
        hit5 = [h["chunk_id"] for h in r["hits"]]
        logits = {h["chunk_id"]: h["logit"] for h in r["head10"]}
        ar = first_rank_ids(head, anchors)
        tr10 = first_rank_ids(head, targets)
        sc = score_retrieval(q, hits_for(hit5, chunks), 5)
        a_logit = logits.get(head[ar - 1]) if ar else None
        seed_ranks = [f"{hit5.index(s) + 1}: {logit(logits.get(s))}" for s in r["seeds"]]
        anchor_seed = any(s in anchors for s in r["seeds"])
        if r["confidence"] == "none":
            cls = "none"
        elif sc["all_hops_hit"]:
            cls = "passes"
        elif not ar or ar > 3:
            cls = "anchor_not_top3"
        elif anchor_seed:
            cls = "actionable_seed"
        else:
            cls = "actionable_noseed"
        funnel[cls].append(qid)
        info[qid] = {"cls": cls, "anchor_rank": ar, "anchor_logit": a_logit, "target_rank10": tr10,
                     "anchor_seed": anchor_seed}
        P(f"| {qid} | {q['bridge']['type']} | {r['confidence']} | {ar or '-'} | {logit(a_logit)} | {tr10 or '-'} | "
          f"{'yes' if sc['all_hops_hit'] else 'no'} | {'; '.join(seed_ranks) or '-'} | {cls} |")
    P("")
    act = funnel["actionable_seed"] + funnel["actionable_noseed"]
    P(f"Funnel: 26 questions; confidence none {len(funnel['none'])}; already pass {len(funnel['passes'])} "
      f"({', '.join(funnel['passes'])}); anchor not in the top 3 {len(funnel['anchor_not_top3'])} "
      f"({', '.join(funnel['anchor_not_top3'])}); actionable {len(act)}, of which with the anchor as a seed "
      f"{len(funnel['actionable_seed'])}.")
    reg_set, now_set = set(REGISTERED_11), set(funnel["actionable_seed"])
    P(f"Recomputed actionable-with-seed set vs the 11 registered in §1.4: only registered "
      f"{sorted(reg_set - now_set) or 'none'}; only recomputed {sorted(now_set - reg_set) or 'none'}.\n")
    out["funnel"] = funnel

    # ---- items 2-4 per association question ----
    P("## Items 2-4: extractability, prefilter rank, judge\n")
    P("Target rank = rank of the best gold target chunk among the question's candidates under each scorer "
      "(`-` = not a candidate). r_b = bridged judge logit; other = r_b of the other candidate in that scorer's "
      "top 2; ℓ_d = logit of the hit `slot()` would remove; ℓ(q,t) = the plain query's logit for the target.\n")
    P("| id | class | O1 (concept, via) | O1 strict | #cand | rank dense / res / idf-res | r_b(t) | ℓ(q,t) | slot rank (ℓ_d) | "
      "other r_b (dense / res / idf-res) | U |")
    P("|---|---|---|---|---|---|---|---|---|---|---|")
    positives = {s[0]: [] for s in SCORERS}
    top2 = {s[0]: [] for s in SCORERS}
    rows = []
    for qid in assoc_ids:
        r, q, g = recs[qid], qs[qid], gold[qid]
        targets = fact_ids(g, "target")
        cands = r["candidates"]
        tc = [c for c in cands if c["chunk_id"] in targets]
        o1 = r["o1"] or {}
        pairs = o1.get("pairs") or []
        o1s = "; ".join(sorted({f"{p['concept']}→{p['matched']} ({p['via']})" for p in pairs})) or "no"
        slot = r["slot"]
        l_d = slot["logit"] if slot else None
        best_t = None
        ranks = {}
        for name, key, _ in SCORERS:
            rs = [c[key] for c in tc if c.get(key)]
            ranks[name] = min(rs) if rs else None
        if tc:
            best_t = max(tc, key=lambda c: (c["r_b"] if c["r_b"] is not None else -99))
        rb_t = best_t["r_b"] if best_t else None
        lq_t = best_t["l_plain"] if best_t else None
        if not best_t and r.get("target_judge"):
            tj = max(r["target_judge"], key=lambda x: x["r_b"])
            rb_t, lq_t = tj["r_b"], tj["l_plain"]
        others = {}
        pos = {}
        for name, key, _ in SCORERS:
            p2 = r["p2"][name]
            in2 = [c for c in cands if c["chunk_id"] in p2]
            t_in = [c for c in in2 if c["chunk_id"] in targets]
            o_in = [c for c in in2 if c["chunk_id"] not in targets]
            others[name] = o_in[0]["r_b"] if o_in else None
            ok = False
            if t_in and slot is not None and r["confidence"] != "none" and not r["topic_intent"]:
                t = max(t_in, key=lambda c: c["r_b"] if c["r_b"] is not None else -99)
                if t["r_b"] is not None and t["r_b"] >= max(L_SEED, l_d if l_d is not None else -1e9) and \
                        all(t["r_b"] > (o["r_b"] if o["r_b"] is not None else -1e9) for o in o_in):
                    ok = True
            pos[name] = ok
            if ok:
                positives[name].append(qid)
            if t_in:
                top2[name].append(qid)
        rows.append({"id": qid, "class": info[qid]["cls"], "o1": bool(o1.get("shared")), "o1_strict": bool(o1.get("strict")),
                     "o1_pairs": pairs, "n_cand": len(cands), "ranks": ranks, "r_b_target": rb_t, "l_plain_target": lq_t,
                     "slot": slot, "others": others, "positive": pos, "u": r["u_mass"],
                     "anchor_rank": info[qid]["anchor_rank"], "confidence": r["confidence"]})
        P(f"| {qid} | {info[qid]['cls']} | {o1s} | {'yes' if o1.get('strict') else 'no'} | {len(cands)} | "
          f"{ranks['dense'] or '-'} / {ranks['residual'] or '-'} / {ranks['idf_residual'] or '-'} | {logit(rb_t)} | "
          f"{logit(lq_t)} | {(str(slot['rank']) + ' (' + logit(l_d) + ')') if slot else 'none'} | "
          f"{logit(others['dense'])} / {logit(others['residual'])} / {logit(others['idf_residual'])} | {r['u_mass']:.2f} |")
    P("")
    out["assoc"] = rows

    # ---- prefilter choice and the oracle-positive count ----
    P("## Prefilter choice and oracle-positive questions\n")
    P("| scorer | target in top 2 (registered 11) | oracle-positive (registered 11) | target in top 2 (all 26) | "
      "oracle-positive (all 26) | oracle-positive (recomputed actionable) |")
    P("|---|---|---|---|---|---|")
    summary = {}
    for name, key, label in SCORERS:
        t11 = [x for x in top2[name] if x in REGISTERED_11]
        p11 = [x for x in positives[name] if x in REGISTERED_11]
        prc = [x for x in positives[name] if x in funnel["actionable_seed"]]
        summary[name] = {"top2_11": t11, "pos_11": p11, "top2_26": top2[name], "pos_26": positives[name], "pos_recomputed": prc}
        P(f"| {label} | {len(t11)} ({', '.join(t11) or '-'}) | {len(p11)} ({', '.join(p11) or '-'}) | {len(top2[name])} | "
          f"{len(positives[name])} | {len(prc)} |")
    P("")
    # tie-break registered in the S0 implementation notes (before any S0 number)
    simple = {"dense": 0, "residual": 1, "idf_residual": 2}
    ranked = sorted(summary, key=lambda n: (-len(summary[n]["top2_11"]), -len(summary[n]["pos_11"]),
                                            -len(summary[n]["top2_26"]), simple[n]))
    chosen = ranked[0]
    npos = len(summary[chosen]["pos_11"])
    go = npos >= 6
    P(f"Frozen prefilter (most targets in the top 2 on the registered 11; tie-breaks as registered): **{chosen}**.")
    P(f"Oracle-positive on the registered 11 with it: **{npos}** -> **{'GO' if go else 'K0 (kill)'}** "
      f"(Go iff >= 6).\n")
    out["scorers"] = summary
    out["chosen"] = chosen
    out["n_positive"] = npos
    out["go"] = go

    # ---- what would pass after insertion (anchor kept?) ----
    P("Oracle-positive questions after insertion (the slot removed, the target appended at rank 5):\n")
    for qid in summary[chosen]["pos_26"]:
        r, q = recs[qid], qs[qid]
        hit5 = [h["chunk_id"] for h in r["hits"]]
        d = r["slot"]["rank"] - 1
        t = [c for c in r["candidates"] if c["chunk_id"] in fact_ids(gold[qid], "target") and c["chunk_id"] in r["p2"][chosen]]
        after = hit5[:d] + hit5[d + 1:] + [t[0]["chunk_id"]]
        sc = score_retrieval(q, hits_for(after, chunks), 5)
        P(f"- {qid}: all hops @5 after insertion = {sc['all_hops_hit']} (hops {sc['hop_ranks']})")
    P("")

    # ---- item 5: exposure on research dev ----
    P("## Item 5: what `slot()` would remove (research dev, every question)\n")
    P("| id | category | conf | topic intent | seeds | slot rank | removed hit holds gold? | loss if removed |")
    P("|---|---|---|---|---|---|---|---|")
    exp_losses = []
    for qid, q in qs.items():
        r = recs[qid]
        hit5 = [h["chunk_id"] for h in r["hits"]]
        slot = r["slot"]
        if not slot:
            P(f"| {qid} | {q['category']} | {r['confidence']} | {r['topic_intent']} | {len(r['seeds'])} | none | - | - |")
            continue
        d = slot["rank"] - 1
        after = hit5[:d] + hit5[d + 1:]
        holds = [f["role"] for f in gold[qid]["facts"] if slot["chunk_id"] in f["ids"]]
        lost, why = lost_by_removal(q, hit5, after, chunks)
        acted = r["confidence"] != "none" and not r["topic_intent"] and len(r["seeds"]) > 0
        if lost:
            exp_losses.append((qid, acted, why))
        P(f"| {qid} | {q['category']} | {r['confidence']} | {r['topic_intent']} | {len(r['seeds'])} | {slot['rank']} | "
          f"{', '.join(holds) or 'no'} | {('**' + why + '**') if lost else 'none'} |")
    P("")
    P(f"Questions that would lose something if their slot hit were removed: {len(exp_losses)}; of these, where the "
      f"cube could act (confidence not none, no topic intent, a seed): "
      f"{[x[0] for x in exp_losses if x[1]] or 'none'}; elsewhere: {[x[0] for x in exp_losses if not x[1]] or 'none'}.\n")
    out["exposure_losses"] = exp_losses

    # ---- cheap judge data ----
    P("## Cheap judge (no reranker): standardised F-residual\n")
    cheap = []
    for qid, q in qs.items():
        r = recs[qid]
        if r["confidence"] == "none" or r["topic_intent"] or not r["seeds"] or not r["candidates"] or not r["slot"]:
            continue
        fr = [c["f_res"] for c in r["candidates"]]
        mu = statistics.fmean(fr)
        sd = statistics.pstdev(fr) if len(fr) > 1 else 0.0
        p2 = [c for c in r["candidates"] if c["chunk_id"] in r["p2"][chosen]]
        b = max(p2, key=lambda c: (c["f_res"], -c["chunk_id"]))
        z = (b["f_res"] - mu) / sd if sd > 0 else 0.0
        is_t = q["category"] == "association" and b["chunk_id"] in fact_ids(gold[qid], "target")
        cheap.append({"id": qid, "z": z, "f_res": b["f_res"], "target": is_t, "n": len(fr)})
    grid_z = [None, 0.0, 0.5, 1.0, 1.5, 2.0]
    grid_c = [None, 0.3, 0.4, 0.5, 0.6]
    best = None
    table = []
    for zt in grid_z:
        for ct in grid_c:
            acc = [c for c in cheap if (zt is None or c["z"] >= zt) and (ct is None or c["f_res"] >= ct)]
            tp = sum(c["target"] for c in acc)
            fp = len(acc) - tp
            key = (tp - fp, -1 if zt is None else zt, -1 if ct is None else ct)
            table.append((zt, ct, tp, fp))
            if best is None or key > best[0]:
                best = (key, zt, ct, tp, fp)
    P(f"Questions where the cheap judge would be asked (conf not none, no topic intent, a seed, a candidate, a slot): "
      f"{len(cheap)}; b* (top-1 F-residual of the frozen prefilter's top 2) is the target in "
      f"{sum(c['target'] for c in cheap)}.\n")
    P("| z_min | c_min | targets accepted | non-targets accepted |")
    P("|---|---|---|---|")
    for zt, ct, tp, fp in table:
        P(f"| {zt} | {ct} | {tp} | {fp} |")
    P("")
    P(f"Chosen (max targets − non-targets, ties to the higher thresholds): z_min = {best[1]}, c_min = {best[2]} "
      f"({best[3]} targets, {best[4]} non-targets accepted, in sample).\n")
    out["cheap"] = {"rows": cheap, "z_min": best[1], "c_min": best[2], "tp": best[3], "fp": best[4]}

    text = "\n".join(lines)
    with open(a.out_md, "w", encoding="utf-8") as f:
        f.write(text + "\n")
    with open(a.out_json, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1, default=str)
    print(text)


# --------------------------------------------------------------------------
# exposure on the v0.7 dev split
# --------------------------------------------------------------------------

def cmd_exposure(a):
    refuse_sealed(a.trace, a.chunks, a.gold, a.questions)
    chunks = load_chunks(a.chunks)
    tr = json.load(open(a.trace))
    gold = json.load(open(a.gold))
    qs = {q["id"]: q for q in load_jsonl(a.questions)}
    lines = ["| id | category | conf | seeds | slot rank | removed hit holds gold? | evidence rank before -> after |",
             "|---|---|---|---|---|---|---|"]
    losses = []
    n_slot = 0
    for r in tr["questions"]:
        qid = r["id"]
        q, g = qs[qid], gold[qid]
        hit5 = [h["chunk_id"] for h in r["hits"]]
        ev = fact_ids(g, "evidence")
        before = first_rank_ids(hit5, ev)
        slot = r["slot"]
        if not slot:
            lines.append(f"| {qid} | {q['category']} | {r['confidence']} | {len(r['seeds'])} | none | - | {before or '-'} |")
            continue
        n_slot += 1
        d = slot["rank"] - 1
        after_ids = hit5[:d] + hit5[d + 1:]
        after = first_rank_ids(after_ids, ev)
        holds = [f["role"] for f in g["facts"] if slot["chunk_id"] in f["ids"]]
        lost = before is not None and after is None
        acted = r["confidence"] != "none" and not r["topic_intent"] and len(r["seeds"]) > 0
        if lost:
            losses.append((qid, acted))
        moved = f"{before or '-'} -> {after or '-'}"
        lines.append(f"| {qid} | {q['category']} | {r['confidence']} | {len(r['seeds'])} | {slot['rank']} | "
                     f"{', '.join(holds) or 'no'} | {('**' + moved + '**') if lost else moved} |")
    text = "\n".join(lines)
    text += (f"\n\nv0.7 dev: {len(tr['questions'])} questions, a slot on {n_slot}; evidence lost from the top 5 if the "
             f"slot hit were removed: {[x[0] for x in losses] or 'none'} "
             f"(where the cube could act: {[x[0] for x in losses if x[1]] or 'none'}).\n")
    with open(a.out_md, "w", encoding="utf-8") as f:
        f.write(text)
    print(text)


# --------------------------------------------------------------------------
# cues
# --------------------------------------------------------------------------

def cue_hits(text):
    t = " " + re.sub(r"\s+", " ", text.lower()) + " "
    return [c for c in CUES if re.search(r"(?<![a-z0-9])" + re.escape(c) + r"(?![a-z0-9])", t)]


def cmd_cues(a):
    refuse_sealed(a.split_dir)
    tl = load_jsonl(os.path.join(a.split_dir, "timeline.jsonl"))
    qs = load_jsonl(os.path.join(a.split_dir, "questions.jsonl"))
    corr_steps = {q["correction_step"]: q["id"] for q in qs if q["category"] == "correction"}
    lines = ["| step | kind | correction question | cues found |", "|---|---|---|---|"]
    missed, false_cue = [], []
    for st in tl:
        if st["action"] == "remember":
            text = st["text"]
        else:
            with open(os.path.join(a.split_dir, st["path"]), encoding="utf-8") as f:
                text = f.read()
        hits = cue_hits(text)
        cq = corr_steps.get(st["id"])
        if cq and not hits:
            missed.append(cq)
        if not cq and hits:
            false_cue.append(st["id"])
        lines.append(f"| {st['id']} | {st['action']}{' (important)' if st.get('important') else ''} | {cq or '-'} | "
                     f"{', '.join(hits) or '-'} |")
    docs = sorted(os.listdir(os.path.join(a.split_dir, "docs")))
    with_cue = []
    for d in docs:
        with open(os.path.join(a.split_dir, "docs", d), encoding="utf-8") as f:
            h = cue_hits(f.read())
        if h:
            with_cue.append(f"{d} ({', '.join(h)})")
    text = "\n".join(lines)
    text += (f"\n\nCorrecting sources without a cue: {missed or 'none'}. Later memories that are not corrections but "
             f"carry a cue (direction only matters after a one-slot frame conflict, S3): {false_cue or 'none'}. "
             f"Corpus documents (learned first) with a cue: {len(with_cue)} of {len(docs)}.\n")
    with open(a.out_md, "w", encoding="utf-8") as f:
        f.write(text)
    print(text)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("gold")
    g.add_argument("--chunks", required=True)
    g.add_argument("--questions", required=True)
    g.add_argument("--out", required=True)
    v = sub.add_parser("verify")
    v.add_argument("--trace", required=True)
    v.add_argument("--chunks", required=True)
    v.add_argument("--baseline", required=True)
    r = sub.add_parser("report")
    for k in ("trace", "chunks", "gold", "questions", "out_md", "out_json"):
        r.add_argument("--" + k.replace("_", "-"), dest=k, required=True)
    e = sub.add_parser("exposure")
    for k in ("trace", "chunks", "gold", "questions", "out_md"):
        e.add_argument("--" + k.replace("_", "-"), dest=k, required=True)
    c = sub.add_parser("cues")
    c.add_argument("--split-dir", required=True)
    c.add_argument("--out-md", dest="out_md", required=True)
    a = ap.parse_args()
    {"gold": cmd_gold, "verify": cmd_verify, "report": cmd_report, "exposure": cmd_exposure, "cues": cmd_cues}[a.cmd](a)


if __name__ == "__main__":
    main()
