#!/usr/bin/env python3
"""Amendment A9 §A9.8: the dev decision rules, computed from the frozen runs' result files.

Committed with the freeze, before any A9 run on DEV2 (§A9.2 "The freeze"). Reads the result files of
the frozen runs (DEV2 with research eval v2; research dev and v0.7 dev with the older harnesses),
the reference lists, the gold chunk ids, the DEV2 inference audit and the determinism test, and
prints §A9.8's rules per decision arm, literally:

1. K14-A9 (bugs): the plain path against the references; NULL2's after against its before, the
   NULL2 control, DREAM2's "before" against A0 (every hit list and metric); the determinism test
   (a7_det.py's checks); and A9's additions: every dream digest and every LLMQ record carries the
   frozen prompt set's sha256, the frozen model and digest, `think: false` for a thinking model, and
   the frozen params_hash values (the frozen values are given in the manifest).
2. DREAM2: DEV2 precision >= 0.90 on every kept statement, with at least one kept.
3. False inserts within A3's limit, no tightening: at most 1 of the 15 DEV2 unanswerables, at most 1
   of the 15 research-dev unanswerables, at most 3 of the 77 v0.7 dev questions.
4. DEV2 association all_hops@5 wins - losses >= +4 of 26 against A0 (DREAM2: its "after" phase), and
   zero lost questions in any category on DEV2, research dev (K = 5 and 10) and v0.7 dev (K = 5).
5. Pass only if 1-4 hold.

The controls (DREAM2-7b, LLMQ2-7b) are computed the same way and reported; they can't pass.

  report --manifest M.json --out-json R.json
  M: {"dev2": {"A0": .., "DREAM2": .., "NULL2": .., "NULL2-ctl": .., "LLMQ2": .., "DREAM2-7b": .., "LLMQ2-7b": ..},
      "rd": {...}, "v7": {...}, "refs": {"dev2": .., "rd": .., "v7": ..}, "gold": {"dev2": .., "rd": .., "v7": ..},
      "audit": {"dev2": a9-dev2-inference-audit.jsonl}, "det": {"dev2": det.json},
      "frozen": {"DREAM2": {"prompts_sha256": .., "model": .., "model_digest": .., "think": .., "dream_params_hash": ..,
                            "search_params_hash": ..}, "LLMQ2": {...}}}

Python 3, stdlib only. Refuses anything under ~/sage-eval-sealed (the sealed stage has its own script).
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
import a7_dev as D  # noqa: E402
import cube_a3 as A  # noqa: E402

SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
DECISION_ARMS = ("DREAM2", "LLMQ2")
CONTROLS = {"DREAM2-7b": "DREAM2", "LLMQ2-7b": "LLMQ2"}
LIMITS = {"dev2_unanswerable": 1, "rd_unanswerable": 1, "v7_questions": 3, "dev2_net": 4, "precision": 0.90}


def load(p):
    if os.path.realpath(p).startswith(SEALED):
        raise SystemExit(f"refusing to read {p}: the DEV2 script reads dev results only")
    with open(p, encoding="utf-8") as f:
        return json.load(f)


def load_jsonl(p):
    if os.path.realpath(p).startswith(SEALED):
        raise SystemExit(f"refusing to read {p}")
    with open(p, encoding="utf-8") as f:
        return [json.loads(l) for l in f if l.strip()]


def recs(res, split, arm, phase=None):
    r = res[split][arm]
    if split == "v7":
        return D.v7_recs(r)
    return D.phase_recs(r, phase or D.arm_phase(arm, r))


def precision(audit, arm):
    rows = [a for a in audit if a.get("arm", "DREAM2") == arm]
    n = len(rows)
    s = sum(1 for a in rows if a.get("label") == "S")
    return OrderedDict([("kept_audited", n), ("S", s), ("precision", round(s / n, 4) if n else None),
                        ("labels", dict(Counter(a.get("label") for a in rows))),
                        ("flags", dict(Counter(f for a in rows for f in a.get("flags") or [])))])


def llmq_records(res, split, arm, ks):
    """Every LLMQ record of a run (cube.llmq), across K values."""
    out = []
    for r in recs(res, split, arm).values():
        for k in ks:
            cube, _ = D.lists(r, split, k)
            if isinstance(cube, dict):
                out.append(cube)
    return out


def frozen_checks(res, arm, frozen):
    """A9's rule-1 additions: the frozen set, model, digest, think flag and params_hash in every record."""
    out = OrderedDict()
    f = frozen.get(arm) or {}
    if not f:
        return out
    for split in ("dev2", "rd", "v7"):
        if arm not in res[split]:
            continue
        r = res[split][arm]
        if arm.startswith("DREAM2"):
            inf = (D.dream_digest(r, split).get("inference") or {})
            out[f"{split} dream prompts_sha256"] = inf.get("prompts_sha256") == f.get("prompts_sha256")
            out[f"{split} dream model"] = (inf.get("model"), inf.get("model_digest")) == (f.get("model"), f.get("model_digest"))
            out[f"{split} dream think"] = (inf.get("options") or {}).get("think") == f.get("think")
            if f.get("dream_params_hash"):
                out[f"{split} dream params_hash"] = inf.get("params_hash") == f.get("dream_params_hash")
        ks = (5,) if split == "v7" else (5, 10)
        cubes = llmq_records(res, split, arm, ks)
        if f.get("search_params_hash"):
            out[f"{split} search params_hash"] = all(c.get("params_hash") == f["search_params_hash"] for c in cubes)
        out[f"{split} search prompt_set"] = all((c.get("prompt_set") or {}).get("sha256") == f.get("prompts_sha256")
                                                for c in cubes)
        if arm.startswith("LLMQ2"):
            called = [c["llmq"] for c in cubes if isinstance(c.get("llmq"), dict) and c["llmq"].get("call")]
            out[f"{split} llmq calls carry the set"] = all((c.get("prompt_set") or {}).get("sha256") == f.get("prompts_sha256")
                                                           for c in called)
            out[f"{split} llmq model"] = all(c.get("model") == f.get("model") for c in called)
            out[f"{split} llmq errors"] = [c.get("error") for c in called if c.get("decision") == "llm_error"]
    return out


def rules(res, gold, audit, k14_common, frozen, arm, rule_of):
    out = OrderedDict()
    fc = frozen_checks(res, rule_of, frozen) if arm == rule_of else OrderedDict()
    bad_frozen = [k for k, v in fc.items() if v is False or (isinstance(v, list) and v)]
    out["rule1"] = OrderedDict([("common", k14_common), ("frozen", fc), ("frozen_failures", bad_frozen)])
    # 2. precision
    if rule_of == "DREAM2":
        p = precision(audit, arm)
        out["rule2"] = OrderedDict([("precision", p), ("holds", bool(p["kept_audited"]) and p["precision"] is not None
                                                        and p["precision"] >= LIMITS["precision"])])
    # 3. false inserts
    fi = OrderedDict()
    for split in ("dev2", "rd", "v7"):
        if arm in res[split]:
            evs = D.events(recs(res, split, arm), split, 5, gold.get(split))
            fi[split] = D.event_summary(evs, recs(res, split, arm))
    n = OrderedDict([("dev2_unanswerable", fi.get("dev2", {}).get("false_inserts_unanswerable", [])),
                     ("rd_unanswerable", fi.get("rd", {}).get("false_inserts_unanswerable", [])),
                     ("v7_questions", fi.get("v7", {}).get("false_inserts", []))])
    holds3 = all(len(v) <= LIMITS[k] for k, v in n.items()) and all(s in fi for s in ("dev2", "rd", "v7"))
    out["rule3"] = OrderedDict([("false_inserts", n), ("strict", {s: x.get("false_inserts_strict") for s, x in fi.items()}),
                                ("notes_unanswerable", {s: x.get("notes_unanswerable") for s, x in fi.items()}),
                                ("holds", holds3)])
    # 4. the dev bar
    base2, arm2 = recs(res, "dev2", "A0"), recs(res, "dev2", arm)
    net = D.assoc_net(base2, arm2, 5)
    lost = OrderedDict([("dev2", D.dev2_losses(base2, arm2))])
    if arm in res["rd"]:
        lost["rd"] = A.losses_of(A.rd_compare(recs(res, "rd", "A0"), recs(res, "rd", arm)))
    if arm in res["v7"]:
        lost["v7"] = A.losses_of(A.v7_compare(recs(res, "v7", "A0"), recs(res, "v7", arm)))
    holds4 = net["net"] >= LIMITS["dev2_net"] and not any(lost.values()) and len(lost) == 3
    out["rule4"] = OrderedDict([("dev2_assoc_all_hops@5", net), ("dev2_assoc_all_hops@10", D.assoc_net(base2, arm2, 10)),
                                ("lost", lost), ("holds", holds4)])
    rule1 = not bad_frozen and all(v.get("differ", 0) == 0 and not v.get("nonzero") for v in k14_common.values()
                                   if isinstance(v, dict) and ("differ" in v or "nonzero" in v))
    out["rule1"]["holds"] = rule1
    passed = rule1 and out.get("rule2", {"holds": True})["holds"] and holds3 and holds4
    out["pass"] = passed
    out["decision"] = "goes to SEALED2 (§A9.9)" if passed else "stops (§A9.8 rule 5)"
    if arm != rule_of:
        out["decision"] = "control: reported, no rule"
    return out


def cmd_report(a):
    man = load(a.manifest)
    res = {s: {arm: load(p) for arm, p in (man.get(s) or {}).items()} for s in ("dev2", "rd", "v7")}
    gold = {s: load(p) for s, p in (man.get("gold") or {}).items()}
    audit = load_jsonl(man["audit"]["dev2"]) if (man.get("audit") or {}).get("dev2") else []
    frozen = man.get("frozen") or {}
    k14 = OrderedDict()
    refs = man.get("refs") or {}
    if "dev2" in refs:
        k14["dev2 A0 vs published dev-A0"] = D.equal_lists(recs(res, "dev2", "A0"), D.phase_recs(load(refs["dev2"]), "main"),
                                                           "dev2", ("source", "chunk_id"))
    if "rd" in refs:
        k14["rd A0 vs reference"] = D.equal_lists(recs(res, "rd", "A0"), D.phase_recs(load(refs["rd"]), "main"), "rd",
                                                  ("source", "text"))
    if "v7" in refs:
        k14["v7 A0 vs reference"] = D.equal_lists(recs(res, "v7", "A0"), D.v7_recs(load(refs["v7"])), "v7", ("source", "text"))
    full = ("source", "chunk_id", "score", "relevance", "via")
    for split in ("dev2", "rd"):
        for arm in ("NULL2", "NULL2-ctl"):
            if arm in res[split] and "after" in res[split][arm].get("phases", {}):
                b, af = recs(res, split, arm, "before"), recs(res, split, arm, "after")
                k14[f"{split} {arm} after vs before"] = D.equal_lists(af, b, split, full)
                k14[f"{split} {arm} after vs before (metrics)"] = (D.metrics_equal_dev2(b, af) if split == "dev2"
                                                                   else D.metrics_equal_rd(b, af))
        for arm in ("DREAM2", "DREAM2-7b", "NULL2"):
            if arm in res[split] and "before" in res[split][arm].get("phases", {}):
                b, base = recs(res, split, arm, "before"), recs(res, split, "A0")
                k14[f"{split} {arm} before vs A0"] = D.equal_lists(b, base, split, ("source", "chunk_id"))
                k14[f"{split} {arm} before vs A0 (metrics)"] = (D.metrics_equal_dev2(base, b) if split == "dev2"
                                                                 else D.metrics_equal_rd(base, b))
    if "NULL2" in res["v7"] and "A0" in res["v7"]:
        k14["v7 NULL2 vs A0"] = D.equal_lists(recs(res, "v7", "NULL2"), recs(res, "v7", "A0"), "v7", ("source", "text", "score"))
    for name, p in (man.get("det") or {}).items():
        k14[f"det {name}"] = load(p).get("checks")
    rep = OrderedDict([("manifest", man), ("k14", k14), ("arms", OrderedDict())])
    for arm in DECISION_ARMS + tuple(CONTROLS):
        if arm in res["dev2"]:
            rep["arms"][arm] = rules(res, gold, audit, k14, frozen, arm, CONTROLS.get(arm, arm))
    with open(a.out_json, "w", encoding="utf-8") as f:
        json.dump(rep, f, indent=1)
        f.write("\n")
    print_rules(rep)


def print_rules(rep):
    print("§A9.8, per arm (the post hoc caveat: DEV2's result belongs to a configuration chosen after A7 failed on DEV2)")
    for arm, r in rep["arms"].items():
        print(f"\n{arm}: {r['decision']}")
        print(f"  rule 1 (K14-A9): holds = {r['rule1']['holds']}; frozen failures {r['rule1']['frozen_failures']}")
        if "rule2" in r:
            p = r["rule2"]["precision"]
            print(f"  rule 2 (precision): {p['S']}/{p['kept_audited']} = {p['precision']} -> holds = {r['rule2']['holds']}")
        fi = r["rule3"]["false_inserts"]
        print(f"  rule 3 (false inserts): DEV2 {len(fi['dev2_unanswerable'])}/15 {fi['dev2_unanswerable']}, research dev "
              f"{len(fi['rd_unanswerable'])}/15 {fi['rd_unanswerable']}, v0.7 dev {len(fi['v7_questions'])}/77 "
              f"{fi['v7_questions']} -> holds = {r['rule3']['holds']}")
        n = r["rule4"]["dev2_assoc_all_hops@5"]
        print(f"  rule 4: DEV2 association all_hops@5 +{len(n['wins'])} {n['wins']} / -{len(n['losses'])} {n['losses']} = "
              f"net {n['net']} (McNemar p {n['mcnemar_p']}); lost {dict((k, v) for k, v in r['rule4']['lost'].items() if v)} "
              f"-> holds = {r['rule4']['holds']}")
        print(f"  pass = {r['pass']}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("report")
    r.add_argument("--manifest", required=True)
    r.add_argument("--out-json", required=True)
    a = ap.parse_args()
    cmd_report(a)


if __name__ == "__main__":
    main()
