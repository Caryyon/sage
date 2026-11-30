#!/usr/bin/env python3
"""Memory Cube amendment A5: the sealed test of CORR5 (docs/research/memory-cube-design.md §20.5 rule 7).

Python 3 stdlib only. The analysis of the one sealed run of A0 and CORR5 (`--variant a5-corr`) on
the research test split (`~/sage-eval-sealed/research-test`) and on the v0.7 test split
(`~/sage-eval-sealed/test`), with the binary and `params_hash` of the freeze record in
`eval/research/results/cube-A5.md`. It prints aggregates only: no question id, question, span, hit
or answer text. The full report (with question ids) goes to `--out-json`, which must stay outside
the repo, next to the sealed results.

  gold    --sandbox DIR --bin SAGE --questions Q --out J
          gold chunk ids of the correction and salience spans. DIR is a copy of a `--cube` sandbox
          of the split; every span is searched in it (`search SPAN --json -n 50 --cube --cube-arm
          corr`), and a returned chunk is gold for the span when its text contains the span under
          the harness's normalisation (cube_s0.py `gold`'s rule, over the chunks the searches
          return). Prints counts only.
  report  --rt-a0 R --rt-corr R --v7-a0 R --v7-corr R --rt-review J --v7-review J --rt-gold J
          --rt-questions Q --out-json J
          the paired comparisons, the records (true / false), and the decision.

Readings, fixed before the sealed splits were opened (this file is committed before the runs):

1. **Lost question** is §18.8's definition: on the research split §12.2's list (cube_a3.RD_LOSS_ROWS:
   association all_hops_hit, topic-summary key facts found, correction win, salience
   important_first, one-shot and direct hit, unanswerable abstain, answerable false abstention),
   at K = 5, the K §12.2 names; on the v0.7 split hit@5, relearn_correct, abstain (near-miss,
   out-of-domain) and false abstention (cube_a3.v7_compare's loss rows). Rule 7 says "no category
   ... loses a question", not "net": one lost question in any category blocks the claim. The same
   comparisons at K = 10 are reported next to the decision and don't enter it. hit@1 and MRR
   changes are reported, not losses. On the v0.7 split the all-answerable and all-unanswerable
   rows count too, so a category cube_a3.V7_CATS doesn't name can't hide a loss.
2. **The claim** (§20.5 rule 7, corrections): correction `win@5` wins − losses ≥ +1 on the research
   test split, and no lost question in any category of the research test split or of the v0.7 test
   split. Otherwise K11: no claim, not on the default path, no retuning.
3. **False supersessions** are §20.3's definitions (a `Confirmed` record is true when its new chunk
   is gold for a correction question's new evidence and its old chunk gold for the same question's
   stale evidence; on the v0.7 split every `Confirmed` record is false; the salience pairs are a
   control). They are reported in aggregate and decide nothing. The quiet harnesses drop the `cube`
   object, so the questions a record touches are read from the hits' `chunk_id` and
   `superseded_by` (an old hit is annotated whenever it is returned, so every reorder is also an
   annotation), at every K the harness runs.

Checked on dev before the sealed run: `gold` on a copy of CORR5 r1's research-dev sandbox gives
R3's gold ids (`cube-R3-gold-rd.json`) for all 20 correction and salience questions, and `report`
on A5's dev runs (rd-A0-r1, rd-CORR5-r1, v7-A0, v7-CORR5 and their reviews) gives cube-A5.md's
numbers (win@5 4-0, 8 `Confirmed` records of which 7 true, 3 questions touched by the false one,
no lost question).
"""

import argparse
import json
import os
import sys
from collections import Counter, OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))  # eval/
sys.path.insert(0, HERE)
from run_eval import norm, contains, sandbox_env  # noqa: E402
from run_research_eval import do_search  # noqa: E402
import cube_a3 as A  # noqa: E402

REPO = os.path.realpath(os.path.join(HERE, "..", ".."))


def jload(p):
    with open(p, encoding="utf-8") as f:
        return json.load(f)


def load_jsonl(p):
    with open(p, encoding="utf-8") as f:
        return [json.loads(l) for l in f if l.strip()]


def private_out(p):
    rp = os.path.realpath(p)
    if rp == REPO or rp.startswith(REPO + os.sep):
        raise SystemExit(f"refusing to write {p} inside the repo: it holds per-question data")
    return p


# --------------------------------------------------------------------------
# gold
# --------------------------------------------------------------------------

def cmd_gold(a):
    private_out(a.out)
    sb = os.path.realpath(a.sandbox)
    if not os.path.isfile(os.path.join(sb, "knowledge.bin")):
        raise SystemExit(f"{sb}: no knowledge.bin")
    link = os.path.join(sb, ".sage")
    if os.path.islink(link) and os.path.realpath(link) != sb:
        os.unlink(link)
    if not os.path.lexists(link):
        os.symlink(sb, link)
    env, _ = sandbox_env(sb)
    env["OLLAMA_HOST"] = env["OLLAMA_URL"] = "http://127.0.0.1:9"
    sage = os.path.realpath(a.bin)
    qs = load_jsonl(a.questions)
    chunks = {}
    errors = 0
    spans_by_q = OrderedDict()
    for q in qs:
        if q["category"] == "correction":
            roles = [("new", q["evidence"]), ("stale", q["stale_evidence"])]
        elif q["category"] == "salience":
            roles = [("important", q["evidence"]), ("other", q["other_evidence"])]
        else:
            continue
        spans_by_q[q["id"]] = (q["category"], roles)
        for _, spans in roles:
            for s in spans:
                r = do_search(sage, s, 50, env, sb, 600, ["--cube", "--cube-arm", "corr"])
                if not r["ok"]:
                    errors += 1
                    continue
                for h in r["hits"]:
                    if h.get("chunk_id") is not None:
                        chunks[h["chunk_id"]] = h["norm"]
    out = OrderedDict()
    missing = 0
    multi = 0
    for qid, (cat, roles) in spans_by_q.items():
        facts = []
        for role, spans in roles:
            ss = [norm(s) for s in spans if s and norm(s)]
            ids = sorted(c for c, t in chunks.items() if any(contains(t, s) for s in ss))
            facts.append({"role": role, "ids": ids})
            missing += not ids
            multi += len(ids) > 1
        out[qid] = {"category": cat, "facts": facts, "missing": [f["role"] for f in facts if not f["ids"]]}
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)
    cats = Counter(v["category"] for v in out.values())
    print(f"gold: {dict(cats)} questions; {len(chunks)} distinct chunks returned; search errors {errors}; "
          f"roles with no gold chunk {missing}; roles with more than one gold chunk {multi}")


# --------------------------------------------------------------------------
# report
# --------------------------------------------------------------------------

def rd_main(p):
    d = jload(p)
    return d, OrderedDict((q["id"], q) for q in d["phases"]["main"]["questions"])


def v7_main(p):
    d = jload(p)
    return d, OrderedDict((q["id"], q) for q in d["questions"])


def hit_key(h):
    return (h.get("source"), h.get("score"), h.get("relevance"))


def reorder_check(base, arm, v7=False, ks=(5, 10)):
    """Lists of `arm` that differ from `base` in order, and lists whose hit multiset or confidence
    differ (CORR5 may only reorder: I3)."""
    n = differ = not_reorder = 0
    for i, b in base.items():
        x = arm.get(i)
        for k in ((None,) if v7 else ks):
            n += 1
            if v7:
                hb, hx, cb, cx = b["hits"], (x or {}).get("hits", []), b.get("confidence"), (x or {}).get("confidence")
            else:
                rb, rx = b["retrieval"][str(k)], (x or {}).get("retrieval", {}).get(str(k), {})
                hb, hx, cb, cx = rb["hits"], rx.get("hits", []), rb.get("confidence"), rx.get("confidence")
            kb, kx = [hit_key(h) for h in hb], [hit_key(h) for h in hx]
            if kb != kx:
                differ += 1
            if Counter(kb) != Counter(kx) or cb != cx:
                not_reorder += 1
    return OrderedDict([("lists", n), ("order_differs", differ), ("not_a_reorder", not_reorder)])


def touched_from_hits(recs, v7=False):
    """Per question: the (old, new) pairs annotated (`superseded_by`) in its returned lists, every K."""
    out = OrderedDict()
    for i, r in recs.items():
        lists = [r["hits"]] if v7 else [r["retrieval"][k]["hits"] for k in sorted(r["retrieval"])]
        pairs = set()
        for hs in lists:
            for h in hs:
                if h.get("superseded_by") is not None and h.get("chunk_id") is not None:
                    pairs.add((h["chunk_id"], h["superseded_by"]))
        if pairs:
            out[i] = sorted(pairs)
    return out


def records(review, gold, split, recs, n_questions):
    true_pairs, sal = {}, {}
    if split == "rt":
        for q, e in gold.items():
            if e["category"] == "correction":
                for o in A.role_ids(gold, q, "stale"):
                    for n in A.role_ids(gold, q, "new"):
                        true_pairs[(o, n)] = q
            elif e["category"] == "salience":
                for x in A.role_ids(gold, q, "important"):
                    for y in A.role_ids(gold, q, "other"):
                        sal[frozenset((x, y))] = q
    rows = []
    for r in review.get("records", []):
        q = true_pairs.get((r["old"], r["new"]))
        rows.append(OrderedDict([
            ("status", r["status"]), ("origin", r.get("origin")), ("section", r.get("section")),
            ("detector", r.get("detector")), ("vtype", r.get("vtype")), ("cue_pos", r.get("cue_pos")),
            ("cosine", r.get("cosine")), ("old", r["old"]), ("new", r["new"]),
            ("question", q), ("salience_pair", sal.get(frozenset((r["old"], r["new"])))),
            ("true", r["status"] == "confirmed" and q is not None)]))
    conf = [x for x in rows if x["status"] == "confirmed"]
    sus = [x for x in rows if x["status"] == "suspect"]
    true_set = {(x["old"], x["new"]) for x in conf if x["true"]}
    t = touched_from_hits(recs, v7=(split == "v7"))
    false_q = OrderedDict((i, [p for p in ps if tuple(p) not in true_set]) for i, ps in t.items())
    false_q = OrderedDict((i, ps) for i, ps in false_q.items() if ps)
    true_q = OrderedDict((i, [p for p in ps if tuple(p) in true_set]) for i, ps in t.items())
    true_q = OrderedDict((i, ps) for i, ps in true_q.items() if ps)
    return OrderedDict([
        ("records", len(rows)), ("confirmed", len(conf)), ("suspect", len(sus)),
        ("true_confirmed", sum(1 for x in conf if x["true"])),
        ("false_confirmed", sum(1 for x in conf if not x["true"])),
        ("corrections_with_true_record", sorted({x["question"] for x in conf if x["true"]})),
        ("confirmed_by_vtype", dict(Counter(x["vtype"] for x in conf))),
        ("confirmed_by_cue_pos", dict(Counter(x["cue_pos"] for x in conf))),
        ("confirmed_by_origin", dict(Counter(x["origin"] for x in conf))),
        ("salience_pairs_confirmed", sorted({x["salience_pair"] for x in conf if x["salience_pair"]})),
        ("salience_pairs_suspect", sorted({x["salience_pair"] for x in sus if x["salience_pair"]})),
        ("questions_touched", list(t)), ("questions_touched_by_false", false_q),
        ("questions_touched_by_true", true_q), ("n_questions", n_questions), ("rows", rows),
    ])


def strip_ids(c):
    """A paired comparison with counts in place of question ids."""
    out = OrderedDict()
    for k, v in c.items():
        w = OrderedDict((kk, vv) for kk, vv in v.items() if kk not in ("wins", "losses"))
        w["n_wins"], w["n_losses"] = len(v["wins"]), len(v["losses"])
        out[k] = w
    return out


def latency(d, rd):
    if rd:
        lat = d["phases"]["main"]["latency"]
        return OrderedDict((k, lat.get(k)) for k in ("search_n5_reported_p50_ms", "search_n5_reported_p95_ms",
                                                     "search_n5_p50_ms", "search_n5_p95_ms"))
    lat = d["latency"]
    return OrderedDict((k, lat.get(k)) for k in ("search_reported_p50_ms", "search_reported_p95_ms",
                                                 "search_p50_s", "search_p95_s"))


def learn_secs(d, rd):
    if rd:
        lr = d["learn"]
        return round(lr["corpus"]["seconds"] + lr["timeline_seconds"], 1)
    lr = d["learn"]
    return round(lr["docs"]["seconds"] + lr["v2"]["seconds"], 1)


def learn_failures(d, rd):
    lr = d["learn"]
    if rd:
        return (lr["corpus"]["rc"] != 0) + len(lr["timeline_failures"])
    return len(lr["docs"]["failures"]) + len(lr["v2"]["failures"]) + len(lr.get("noop_relearn", {}).get("failures", []))


def search_errors(recs, rd):
    if rd:
        return sum(1 for r in recs.values() for k in r["retrieval"] if r["retrieval"][k].get("error"))
    return sum(1 for r in recs.values() if r.get("search_error"))


def cmd_report(a):
    private_out(a.out_json)
    rt0d, rt0 = rd_main(a.rt_a0)
    rtcd, rtc = rd_main(a.rt_corr)
    v70d, v70 = v7_main(a.v7_a0)
    v7cd, v7c = v7_main(a.v7_corr)
    gold = jload(a.rt_gold)
    rq = load_jsonl(a.rt_questions)

    rc = A.rd_compare(rt0, rtc)
    vc = A.v7_compare(v70, v7c)
    loss5 = A.losses_of({k: v for k, v in rc.items() if k.endswith("@5")})
    loss10 = A.losses_of({k: v for k, v in rc.items() if k.endswith("@10")})
    lossv = A.losses_of(vc)
    # every question belongs to some category: the all-question rows catch a category the
    # per-category lists (cube_a3.RD_CATS, V7_CATS) don't name
    for key in ("all answerable hit@5", "all answerable false_abstention", "all unanswerable abstain"):
        if vc[key]["losses"]:
            lossv[key] = vc[key]["losses"]
    uncovered = OrderedDict([
        ("rt", sorted({r["category"] for r in rt0.values()} - set(A.RD_CATS))),
        ("v7", sorted({r["category"] for r in v70.values()} - set(A.V7_CATS)))])
    if uncovered["rt"]:
        raise SystemExit(f"research categories outside cube_a3.RD_CATS: {uncovered['rt']}")
    cw = rc["correction win @5"]
    net = len(cw["wins"]) - len(cw["losses"])
    claim = net >= 1 and not loss5 and not lossv

    rec_rt = records(jload(a.rt_review), gold, "rt", rtc, len(rtc))
    rec_v7 = records(jload(a.v7_review), {}, "v7", v7c, len(v7c))

    meta = OrderedDict()
    for name, d in (("rt-A0", rt0d), ("rt-CORR5", rtcd), ("v7-A0", v70d), ("v7-CORR5", v7cd)):
        m = d["meta"]
        meta[name] = OrderedDict([
            ("split", m["split"]), ("quiet", m["quiet"]), ("sage_version", m["sage_version"]),
            ("variant", m.get("variant")), ("variant_flags", m.get("variant_flags")),
            ("extra_args", m.get("extra_args")), ("n_questions", m["n_questions"]),
            ("started", m["started"]), ("finished", m.get("finished")),
            ("learn_seconds", learn_secs(d, name.startswith("rt"))),
            ("learn_failures", learn_failures(d, name.startswith("rt"))),
            ("latency", latency(d, name.startswith("rt"))),
        ])
    meta["rt-CORR5"]["search_errors"] = search_errors(rtc, True)
    meta["rt-A0"]["search_errors"] = search_errors(rt0, True)
    meta["v7-CORR5"]["search_errors"] = search_errors(v7c, False)
    meta["v7-A0"]["search_errors"] = search_errors(v70, False)

    cats = Counter(q["category"] for q in rq)
    gold_missing = sum(len(v["missing"]) for v in gold.values())
    out = OrderedDict([
        ("meta", meta),
        ("rt_categories", dict(cats)),
        ("v7_categories", dict(Counter(r["category"] for r in v70.values()))), ("uncovered_categories", uncovered),
        ("rt_compare", rc), ("rt_losses@5", loss5), ("rt_losses@10", loss10),
        ("v7_compare", vc), ("v7_losses", lossv),
        ("rt_reorder", reorder_check(rt0, rtc)), ("v7_reorder", reorder_check(v70, v7c, v7=True)),
        ("rt_records", rec_rt), ("v7_records", rec_v7), ("rt_gold_roles_missing", gold_missing),
        ("decision", OrderedDict([
            ("correction_win5_wins", len(cw["wins"])), ("correction_win5_losses", len(cw["losses"])),
            ("correction_win5_net", net), ("rt_lost_questions@5", len(set().union(*loss5.values()))),
            ("rt_lost_questions@10", len(set().union(*loss10.values()))),
            ("v7_lost_questions", len(set().union(*lossv.values()))),
            ("claim", claim)])),
    ])
    with open(a.out_json, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)

    # aggregates only from here on
    agg = OrderedDict()
    agg["meta"] = meta
    agg["rt_categories"] = dict(cats)
    agg["v7_categories"] = out["v7_categories"]
    agg["uncovered_categories"] = uncovered
    agg["rt_compare"] = strip_ids(rc)
    agg["v7_compare"] = strip_ids(vc)
    agg["rt_losses@5"] = {k: len(v) for k, v in loss5.items()}
    agg["rt_losses@10"] = {k: len(v) for k, v in loss10.items()}
    agg["v7_losses"] = {k: len(v) for k, v in lossv.items()}
    agg["rt_reorder"] = out["rt_reorder"]
    agg["v7_reorder"] = out["v7_reorder"]
    for key, r in (("rt_records", rec_rt), ("v7_records", rec_v7)):
        agg[key] = OrderedDict([
            ("records", r["records"]), ("confirmed", r["confirmed"]), ("suspect", r["suspect"]),
            ("true_confirmed", r["true_confirmed"]), ("false_confirmed", r["false_confirmed"]),
            ("corrections_with_true_record", len(r["corrections_with_true_record"])),
            ("confirmed_by_vtype", r["confirmed_by_vtype"]), ("confirmed_by_cue_pos", r["confirmed_by_cue_pos"]),
            ("confirmed_by_origin", r["confirmed_by_origin"]),
            ("salience_pairs_confirmed", len(r["salience_pairs_confirmed"])),
            ("salience_pairs_suspect", len(r["salience_pairs_suspect"])),
            ("questions_touched", len(r["questions_touched"])),
            ("questions_touched_by_false", len(r["questions_touched_by_false"])),
            ("questions_touched_by_true", len(r["questions_touched_by_true"])),
            ("n_questions", r["n_questions"]),
            ("confirmed_cosines", sorted(round(x["cosine"], 3) for x in r["rows"]
                                         if x["status"] == "confirmed" and x["cosine"] is not None)),
        ])
    agg["rt_gold_roles_missing"] = gold_missing
    agg["decision"] = out["decision"]
    print(json.dumps(agg, indent=1))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("gold")
    g.add_argument("--sandbox", required=True)
    g.add_argument("--bin", required=True)
    g.add_argument("--questions", required=True)
    g.add_argument("--out", required=True)
    r = sub.add_parser("report")
    for x in ("rt-a0", "rt-corr", "v7-a0", "v7-corr", "rt-review", "v7-review", "rt-gold", "rt-questions",
              "out-json"):
        r.add_argument("--" + x, required=True)
    a = ap.parse_args()
    {"gold": cmd_gold, "report": cmd_report}[a.cmd](a)


if __name__ == "__main__":
    main()
