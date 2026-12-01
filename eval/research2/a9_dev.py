#!/usr/bin/env python3
"""Amendment A9 §A9.2: the development evaluation of one full iteration, on research dev and v0.7 dev.

Reads the iteration's result files (the split's shared A0, DREAM2 with --dream, LLMQ2), the gold
chunk ids (R3's files) and, for DREAM2, the research-dev precision audit, and computes what the
development gate reads, per arm:

- research dev association all_hops@5 wins - losses against A0 (>= +2), and @10 (reported);
- lost questions (A7's definitions, §A7.8): research dev at K = 5 and 10, v0.7 dev at K = 5 (zero);
- false inserts (A3's definition, no *named* chunk gold; the stricter count reported): at most 1 of
  the 15 research-dev unanswerables and at most 3 of the 77 v0.7 dev questions;
- DREAM2: at least one kept statement and precision >= 0.90 on the research-dev audit (every kept
  statement if at most 40, else 40 drawn with seed 20261201);
- and, reported: the K14 checks (DREAM2's "before" phase against A0), insertions, notes, LLMQ's
  follow-ups, the research-dev gold-pair funnel, the dream digest and LLMQ's costs.

  report  --manifest M.json --out-json R.json     M: {"iteration": "I1", "rd": {"A0": .., "DREAM2": .., "LLMQ2": ..},
                                                       "v7": {...}, "gold": {"rd": .., "v7": ..}, "questions": {"rd": ..},
                                                       "calls": {"rd": SANDBOX/cube.infer.jsonl}, "audit": {"rd": A.jsonl}}
  sample  --calls SANDBOX/cube.infer.jsonl [--n 40]   the audit sample (kept statements; seed 20261201)
  gate    --report R.json                          the gate lines
  select  --reports R1.json R2.json ... [--out-json S.json]   §A9.2's selection per arm

Python 3, stdlib only. Dev only: refuses anything under ~/sage-eval-sealed and never opens DEV2.
"""
import argparse
import json
import os
import random
import sys
from collections import Counter, OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
EVAL = os.path.dirname(HERE)
sys.path.insert(0, EVAL)
sys.path.insert(0, os.path.join(EVAL, "research"))
sys.path.insert(0, HERE)
import a7_dev as D  # noqa: E402
import cube_a3 as A  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
DEV2 = os.path.realpath(os.path.join(HERE, "dev"))
SEED = 20261201
GATE = {"rd_net": 2, "rd_false_inserts": 1, "v7_false_inserts": 3, "precision": 0.90}


def guard(p):
    rp = os.path.realpath(p)
    if rp.startswith(SEALED) or rp.startswith(DEV2):
        raise SystemExit(f"refusing to read {p}: development reads research dev and v0.7 dev only")
    return p


def load(p):
    with open(guard(p), encoding="utf-8") as f:
        return json.load(f)


def load_jsonl(p):
    with open(guard(p), encoding="utf-8") as f:
        return [json.loads(l) for l in f if l.strip()]


def kept_calls(calls_path):
    return [c for c in load_jsonl(calls_path) if c.get("outcome") == "kept"]


def audit_sample(calls, n=40, seed=SEED):
    """Every kept statement if at most n, else n drawn with the seed (in pair order)."""
    if len(calls) <= n:
        return list(calls)
    idx = sorted(random.Random(seed).sample(range(len(calls)), n))
    return [calls[i] for i in idx]


def precision(audit):
    if not audit:
        return None
    s = sum(1 for a in audit if a.get("label") == "S")
    return OrderedDict([("audited", len(audit)), ("S", s), ("precision", round(s / len(audit), 4)),
                        ("labels", dict(Counter(a.get("label") for a in audit))),
                        ("flags", dict(Counter(f for a in audit for f in a.get("flags") or [])))])


def rd_funnel(questions, gold, calls, after, k=5, llmq=None):
    by_pair = {tuple(sorted(c["pair"])): c for c in calls}
    out = OrderedDict()
    for q in questions:
        if q["category"] != "association":
            continue
        ga, gt = A.role_ids(gold, q["id"], "anchor"), A.role_ids(gold, q["id"], "target")
        pairs = sorted({tuple(sorted((x, y))) for x in ga for y in gt if x != y})
        read = [p for p in pairs if p in by_pair]
        row = OrderedDict([("bridge", (q.get("bridge") or {}).get("type")),
                           ("read", [OrderedDict([("pair", list(p)), ("route", by_pair[p].get("route")),
                                                  ("outcome", by_pair[p].get("outcome")),
                                                  ("statement", by_pair[p].get("statement"))]) for p in read])])
        if after is not None and q["id"] in after:
            cube, _ = D.lists(after[q["id"]], "rd", k)
            inf = (cube or {}).get("inference") or {}
            row["decision"] = inf.get("decision")
            row["acted"] = inf.get("acted")
            row["all_hops@5"] = D._b(after[q["id"]], k, "all_hops_hit")
        if llmq is not None and q["id"] in llmq:
            cube, _ = D.lists(llmq[q["id"]], "rd", k)
            lq = (cube or {}).get("llmq") or {}
            cands = lq.get("candidates") or []
            row["llmq"] = OrderedDict([("q2", lq.get("q2")), ("decision", lq.get("decision")),
                                       ("target_in_candidates", [c.get("q2_rank") for c in cands if c.get("chunk_id") in gt]),
                                       ("all_hops@5", D._b(llmq[q["id"]], k, "all_hops_hit"))])
        out[q["id"]] = row
    return out


def arm_report(split, base, arm_r, gold, ks):
    c = OrderedDict()
    if split == "rd":
        cmp = A.rd_compare(base, arm_r)
        c["assoc_all_hops@5"] = D.assoc_net(base, arm_r, 5)
        c["assoc_all_hops@10"] = D.assoc_net(base, arm_r, 10)
    else:
        cmp = A.v7_compare(base, arm_r)
    c["losses"] = A.losses_of(cmp)
    c["paired"] = cmp
    eq = D.equal_lists(arm_r, base, split, ("source", "chunk_id"))
    c["lists_differ_vs_A0"] = eq["differ"]
    c["events"] = OrderedDict()
    for k in ks:
        evs = D.events(arm_r, split, k, gold)
        c["events"][str(k)] = OrderedDict([("summary", D.event_summary(evs, arm_r)),
                                           ("by_question", OrderedDict((i, e) for i, e in evs.items()
                                                                       if e["inserted"] or e["noted"]))])
    c["llmq_costs"] = D.llmq_costs(arm_r, split, ks)
    return c


def cmd_report(a):
    man = load(a.manifest)
    res = {s: {arm: load(p) for arm, p in (man.get(s) or {}).items()} for s in ("rd", "v7")}
    gold = {s: load(p) for s, p in (man.get("gold") or {}).items()}
    rep = OrderedDict([("iteration", man.get("iteration")), ("manifest", man)])
    arms = OrderedDict()
    for arm in ("DREAM2", "LLMQ2"):
        x = OrderedDict()
        for split in ("rd", "v7"):
            if arm not in res[split] or "A0" not in res[split]:
                continue
            r = res[split][arm]
            if split == "v7":
                base, arm_r = D.v7_recs(res[split]["A0"]), D.v7_recs(r)
                ks = (5,)
            else:
                base = D.phase_recs(res[split]["A0"], "main")
                arm_r = D.phase_recs(r, D.arm_phase(arm, r))
                ks = (5, 10)
            x[split] = arm_report(split, base, arm_r, gold.get(split), ks)
            if split == "rd" and "before" in r.get("phases", {}):
                b = D.phase_recs(r, "before")
                x["rd"]["k14_before_vs_A0"] = D.equal_lists(b, base, "rd", ("source", "chunk_id", "score"))
            if arm == "DREAM2":
                x[split]["dream"] = D.dream_digest(r, split)
        # The gate.
        g = OrderedDict()
        rd, v7 = x.get("rd"), x.get("v7")
        if rd and v7:
            g["rd_net@5"] = rd["assoc_all_hops@5"]["net"]
            g["rd_lost"] = rd["losses"]
            g["v7_lost"] = v7["losses"]
            fi_rd = rd["events"]["5"]["summary"]["false_inserts_unanswerable"]
            fi_v7 = v7["events"]["5"]["summary"]["false_inserts"]
            g["rd_false_inserts_unanswerable"] = fi_rd
            g["v7_false_inserts"] = fi_v7
            checks = [g["rd_net@5"] >= GATE["rd_net"], not g["rd_lost"], not g["v7_lost"],
                      len(fi_rd) <= GATE["rd_false_inserts"], len(fi_v7) <= GATE["v7_false_inserts"]]
            if arm == "DREAM2":
                kept = ((rd.get("dream") or {}).get("inference") or {}).get("memories", {}).get("kept", 0)
                audit_p = (man.get("audit") or {}).get("rd")
                pr = precision(load_jsonl(audit_p)) if audit_p and os.path.exists(audit_p) else None
                g["rd_kept"] = kept
                g["rd_precision"] = pr
                checks += [kept >= 1, bool(pr) and pr["precision"] >= GATE["precision"]]
            g["meets_gate"] = all(checks)
        x["gate"] = g
        arms[arm] = x
    rep["arms"] = arms
    qs = man.get("questions", {}).get("rd")
    if qs and "rd" in gold:
        questions = [json.loads(l) for l in open(guard(qs), encoding="utf-8") if l.strip()]
        calls = load_jsonl(man["calls"]["rd"]) if (man.get("calls") or {}).get("rd") else []
        after = D.phase_recs(res["rd"]["DREAM2"], "after") if "DREAM2" in res["rd"] else None
        llmq = D.phase_recs(res["rd"]["LLMQ2"], "main") if "LLMQ2" in res["rd"] else None
        rep["rd_funnel"] = rd_funnel(questions, gold["rd"], calls, after, 5, llmq)
    with open(a.out_json, "w", encoding="utf-8") as f:
        json.dump(rep, f, indent=1)
        f.write("\n")
    print_gate(rep)


def print_gate(rep):
    print(f"iteration {rep.get('iteration')}")
    for arm, x in rep["arms"].items():
        g = x.get("gate") or {}
        rd = x.get("rd") or {}
        v7 = x.get("v7") or {}
        a5 = rd.get("assoc_all_hops@5") or {}
        a10 = rd.get("assoc_all_hops@10") or {}
        print(f"  {arm}: meets gate = {g.get('meets_gate')}")
        print(f"    rd association all_hops@5: +{len(a5.get('wins', []))} {a5.get('wins')} / -{len(a5.get('losses', []))} "
              f"{a5.get('losses')} (net {a5.get('net')}, McNemar p {a5.get('mcnemar_p')}); @10 net {a10.get('net')}")
        print(f"    lost questions: rd {g.get('rd_lost')}  v7 {g.get('v7_lost')}")
        print(f"    false inserts: rd unanswerable {g.get('rd_false_inserts_unanswerable')}  v7 {g.get('v7_false_inserts')}")
        for split in ("rd", "v7"):
            s = ((x.get(split) or {}).get("events") or {}).get("5", {}).get("summary") or {}
            print(f"    {split} @5: inserted {len(s.get('inserted', []))} {s.get('inserted')}, noted {len(s.get('noted', []))}, "
                  f"strict false inserts {s.get('false_inserts_strict')}, inference {s.get('inference_decisions')}, "
                  f"llmq {s.get('llmq_decisions')}, follow-ups {s.get('llmq_followups')}/{s.get('llmq_called')}, "
                  f"llm errors {s.get('llm_errors')}")
            if "dream" in (x.get(split) or {}):
                inf = (x[split]["dream"].get("inference") or {})
                print(f"    {split} dream: calls {inf.get('calls')}, outcomes {inf.get('outcomes')}, kept "
                      f"{(inf.get('memories') or {}).get('kept')}, device {inf.get('device')}, seconds {inf.get('seconds')}")
        if "k14_before_vs_A0" in rd:
            print(f"    K14: rd before vs A0 lists differ: {rd['k14_before_vs_A0']['differ']}")
        if arm == "DREAM2":
            print(f"    rd kept {g.get('rd_kept')}, precision {g.get('rd_precision')}")


def cmd_gate(a):
    print_gate(load(a.report))


def selection_key(arm, rep):
    """§A9.2's selection, as a sort key (smaller is better): the highest research-dev association net, then fewer
    false inserts (research dev plus v0.7 dev), then the higher precision (DREAM2) or fewer LLM calls per search
    (LLMQ2), then the lower iteration number."""
    x = rep["arms"][arm]
    g = x["gate"]
    fi = len(g.get("rd_false_inserts_unanswerable") or []) + len(g.get("v7_false_inserts") or [])
    if arm == "DREAM2":
        third = -((g.get("rd_precision") or {}).get("precision") or 0.0)
    else:
        calls = n = 0
        for split in ("rd", "v7"):
            for k, c in ((x.get(split) or {}).get("llmq_costs") or {}).items():
                calls += c.get("calls") or 0
            n += sum(1 for _ in (x.get(split) or {}).get("llmq_costs") or {}) * (91 if split == "rd" else 77)
        third = calls / n if n else 0.0
    it = rep.get("iteration") or "I9"
    return (-g.get("rd_net@5", -99), fi, third, int(it[1:]))


def cmd_select(a):
    reps = [load(p) for p in a.reports]
    out = OrderedDict()
    for arm in ("DREAM2", "LLMQ2"):
        rows = [(r.get("iteration"), r["arms"][arm]["gate"].get("meets_gate"), selection_key(arm, r)) for r in reps if arm in r["arms"]]
        meeting = sorted((k, it) for it, m, k in rows if m)
        out[arm] = OrderedDict([("iterations", [OrderedDict([("iteration", it), ("meets_gate", m), ("key", k)]) for it, m, k in rows]),
                                ("selected", meeting[0][1] if meeting else None)])
        sel = out[arm]["selected"]
        print(f"{arm}: " + ", ".join(f"{it} {'meets' if m else 'fails'} (net {-k[0]}, false inserts {k[1]}, "
                                     f"{'precision' if arm == 'DREAM2' else 'calls per search'} {abs(k[2]):.3f})" for it, m, k in rows))
        print(f"  selected: {sel if sel else 'none: the arm stops in development (§A9.2)'}")
    if a.out_json:
        with open(a.out_json, "w", encoding="utf-8") as f:
            json.dump(out, f, indent=1)
            f.write("\n")


def cmd_sample(a):
    calls = kept_calls(a.calls)
    for c in audit_sample(calls, a.n):
        print(json.dumps(OrderedDict([("pair", c["pair"]), ("route", c.get("route")), ("group", c.get("group")),
                                      ("statement", c.get("statement"))]), ensure_ascii=False))
    print(f"# {min(len(calls), a.n)} of {len(calls)} kept statements", file=sys.stderr)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("report")
    r.add_argument("--manifest", required=True)
    r.add_argument("--out-json", required=True)
    g = sub.add_parser("gate")
    g.add_argument("--report", required=True)
    se = sub.add_parser("select")
    se.add_argument("--reports", nargs="+", required=True)
    se.add_argument("--out-json")
    s = sub.add_parser("sample")
    s.add_argument("--calls", required=True)
    s.add_argument("--n", type=int, default=40)
    a = ap.parse_args()
    {"report": cmd_report, "gate": cmd_gate, "sample": cmd_sample, "select": cmd_select}[a.cmd](a)


if __name__ == "__main__":
    main()
