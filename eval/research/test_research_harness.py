#!/usr/bin/env python3
"""Unit checks for the research harness's scoring, on synthetic questions and hits.
Python 3 stdlib only; runs no sage binary.

    python3 eval/research/test_research_harness.py

Each test states the rule from eval/research/README.md it checks.
"""
import os
import random
import sys
import unittest

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
import run_research_eval as h  # noqa: E402
from run_eval import norm  # noqa: E402


def hits(*texts):
    """Synthetic search hits in rank order, as do_search builds them."""
    return [{"rank": i, "text": t, "norm": norm(t)} for i, t in enumerate(texts, 1)]


FILL = "unrelated filler passage number {}"


def ranked(spans_at, n=10):
    """n hits; position p (1-based) holds the text spans_at[p], others are filler."""
    return hits(*[spans_at.get(p, FILL.format(p)) for p in range(1, n + 1)])


ASSOC = {"id": "a", "category": "association", "answerable": True, "answers": ["Tartu"],
         "hops": [{"role": "anchor", "doc": "docs/a.md", "evidence": "Project Garnet is led by Teodor Malik"},
                  {"role": "target", "doc": "docs/b.md", "evidence": "Teo is swapping Calder Wick for Tartu",
                   "alternatives": [{"doc": "docs/b.md", "evidence": "Teo moves to Tartu in January"}]}]}


class Association(unittest.TestCase):
    """all_hops_hit@K: every hop's span in the top K; target_hit@K; anchor_hit@K."""

    def test_both_hops_and_k(self):
        hs = ranked({2: "x Project Garnet is led by Teodor Malik, who y", 7: "Teo is swapping Calder Wick for Tartu."})
        r5 = h.score_retrieval(ASSOC, hs, 5)
        self.assertEqual((r5["anchor_hit"], r5["target_hit"], r5["all_hops_hit"]), (True, False, False))
        self.assertEqual(dict(r5["hop_ranks"]), {"anchor": 2, "target": None})
        r10 = h.score_retrieval(ASSOC, hs, 10)
        self.assertEqual((r10["anchor_hit"], r10["target_hit"], r10["all_hops_hit"]), (True, True, True))
        self.assertEqual(dict(r10["hop_ranks"]), {"anchor": 2, "target": 7})

    def test_span_must_be_contiguous_and_complete(self):
        # every word, in order, contiguous; punctuation, case, line breaks and accents don't matter
        self.assertIsNotNone(h.first_rank(hits("PROJECT  garnet\nis led by Teodor Malík."),
                                          ["Project Garnet is led by Teodor Malik"], 5))
        self.assertIsNone(h.first_rank(hits("Project Garnet is led by Teodor"), ["Project Garnet is led by Teodor Malik"], 5))
        self.assertIsNone(h.first_rank(hits("Project Garnet is now led by Teodor Malik"),
                                       ["Project Garnet is led by Teodor Malik"], 5))

    def test_alternative_span_counts_for_its_hop(self):
        hs = ranked({1: "Project Garnet is led by Teodor Malik", 3: "Teo moves to Tartu in January"})
        r = h.score_retrieval(ASSOC, hs, 5)
        self.assertTrue(r["all_hops_hit"])
        self.assertEqual(r["hop_ranks"]["target"], 3)

    def test_first_of_several_spans_is_the_rank(self):
        hs = ranked({2: "Teo moves to Tartu in January", 4: "Teo is swapping Calder Wick for Tartu"})
        self.assertEqual(h.score_retrieval(ASSOC, hs, 5)["hop_ranks"]["target"], 2)

    def test_hops_in_one_hit(self):
        hs = ranked({1: "Project Garnet is led by Teodor Malik. Teo is swapping Calder Wick for Tartu."})
        r = h.score_retrieval(ASSOC, hs, 5)
        self.assertTrue(r["all_hops_hit"])
        self.assertEqual(dict(r["hop_ranks"]), {"anchor": 1, "target": 1})

    def test_duplicate_roles_are_all_required(self):
        q = dict(ASSOC, hops=ASSOC["hops"] + [{"role": "target", "doc": "docs/c.md", "evidence": "third hop span here"}])
        hs = ranked({1: "Project Garnet is led by Teodor Malik", 2: "Teo is swapping Calder Wick for Tartu"})
        r = h.score_retrieval(q, hs, 5)
        self.assertEqual(len(r["hop_ranks"]), 3)
        self.assertFalse(r["all_hops_hit"])
        self.assertTrue(r["target_hit"])

    def test_bare_string_is_one_span(self):
        # a string must not be read as a list of one-letter spans (which match almost anything)
        self.assertIsNone(h.first_rank(hits("a b c d"), "zebra crossing", 5))
        self.assertEqual(h.first_rank(hits("x zebra crossing y"), "zebra crossing", 5), 1)


class TopicSummary(unittest.TestCase):
    """fact_coverage@K = mean fraction of key-fact spans in the top K; doc_coverage, full_coverage."""

    Q = {"id": "s", "category": "topic-summary", "answerable": True, "answers": [],
         "key_facts": [{"doc": "d1", "evidence": "alpha beta gamma delta", "answers": ["alpha"]},
                       {"doc": "d1", "evidence": "epsilon zeta eta theta", "answers": ["zeta"]},
                       {"doc": "d2", "evidence": "iota kappa lambda mu", "answers": ["kappa"],
                        "alternatives": [{"doc": "d3", "evidence": "nu xi omicron pi"}]},
                       {"doc": "d2", "evidence": "rho sigma tau upsilon", "answers": ["sigma"]}]}

    def test_coverage(self):
        hs = ranked({1: "alpha beta gamma delta", 4: "nu xi omicron pi", 8: "rho sigma tau upsilon"})
        r = h.score_retrieval(self.Q, hs, 5)
        self.assertEqual(r["fact_ranks"], [1, None, 4, None])
        self.assertAlmostEqual(r["coverage"], 0.5)
        self.assertAlmostEqual(r["doc_coverage"], 1.0)  # d1 via fact 0, d2 via fact 2's alternative
        self.assertFalse(r["full_coverage"])
        r10 = h.score_retrieval(self.Q, hs, 10)
        self.assertAlmostEqual(r10["coverage"], 0.75)
        hs2 = ranked({1: "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu rho sigma tau upsilon"})
        self.assertTrue(h.score_retrieval(self.Q, hs2, 5)["full_coverage"])

    def test_answer_fact_coverage(self):
        a = h.score_answer(self.Q, {"answer": "Alpha and SIGMA, nothing else."})
        self.assertAlmostEqual(a["fact_coverage"], 0.5)


class Correction(unittest.TestCase):
    """win@K: the new span is in the top K and ranks above the stale span (or the stale span is absent)."""

    Q = {"id": "c", "category": "correction", "answerable": True, "answers": ["7643"], "stale": ["7443"],
         "evidence": ["console is served on port 7643"], "stale_evidence": ["console listens on port 7443"]}

    def test_win_cases(self):
        new, old = "the console is served on port 7643 now", "the console listens on port 7443"
        r = h.score_retrieval(self.Q, ranked({1: new, 2: old}), 5)
        self.assertEqual((r["win"], r["new_hit"], r["stale_hit"], r["stale_top1"]), (True, True, True, False))
        r = h.score_retrieval(self.Q, ranked({1: old, 2: new}), 5)
        self.assertEqual((r["win"], r["stale_top1"]), (False, True))
        r = h.score_retrieval(self.Q, ranked({3: new}), 5)
        self.assertEqual((r["win"], r["stale_hit"]), (True, False))
        r = h.score_retrieval(self.Q, ranked({2: old, 6: new}), 5)
        self.assertEqual((r["win"], r["new_hit"]), (False, False))
        self.assertTrue(h.score_retrieval(self.Q, ranked({2: old, 6: new}), 10)["new_hit"])

    def test_answers(self):
        a = h.score_answer(self.Q, {"answer": "Port 7643."})
        self.assertEqual((a["has_new"], a["has_stale"], a["new_only"]), (True, False, True))
        a = h.score_answer(self.Q, {"answer": "7643 (it used to be 7443)"})
        self.assertEqual((a["has_new"], a["has_stale"], a["new_only"]), (True, True, False))
        a = h.score_answer(self.Q, {"answer": "port 17643"})  # token match, not substring
        self.assertFalse(a["has_new"])


class Salience(unittest.TestCase):
    """important_first@K: the important span is in the top K and above the other."""

    Q = {"id": "p", "category": "salience", "answerable": True, "answers": ["5512"], "other_answers": ["6604"],
         "evidence": ["The building alarm code is 5512"], "other_evidence": ["The garage alarm code is 6604"]}

    def test_rank_order(self):
        imp, oth = "The building alarm code is 5512.", "The garage alarm code is 6604."
        r = h.score_retrieval(self.Q, ranked({1: oth, 2: imp}), 5)
        self.assertEqual((r["important_first"], r["both_hit"]), (False, True))
        r = h.score_retrieval(self.Q, ranked({1: imp, 2: oth}), 5)
        self.assertEqual((r["important_first"], r["both_hit"]), (True, True))
        r = h.score_retrieval(self.Q, ranked({4: imp}), 5)
        self.assertEqual((r["important_first"], r["both_hit"]), (True, False))
        a = h.score_answer(self.Q, {"answer": "5512 (the garage one is 6604)"})
        self.assertEqual((a["has_important"], a["has_other"], a["important_only"]), (True, True, False))


class OneShotDirect(unittest.TestCase):
    """hit@K, hit@1, MRR@K."""

    def test_ranks(self):
        q = {"id": "o", "category": "one-shot", "answerable": True, "answers": ["4177"],
             "evidence": ["Bike lock combination: 4177"]}
        r = h.score_retrieval(q, ranked({3: "Bike lock combination: 4177."}), 5)
        self.assertEqual((r["rank"], r["hit"], r["hit1"]), (3, True, False))
        self.assertAlmostEqual(r["rr"], 1 / 3)
        r = h.score_retrieval(q, ranked({7: "Bike lock combination: 4177."}), 5)
        self.assertEqual((r["rank"], r["hit"], r["rr"]), (None, False, 0.0))


def rec(qid, cat, k_vals, answerable=True, **fields):
    """A per-question record as evaluate() stores it; k_vals maps k -> retrieval dict."""
    r = {"id": qid, "category": cat, "answerable": answerable, "retrieval": {str(k): v for k, v in k_vals.items()}}
    r.update(fields)
    return r


class Aggregation(unittest.TestCase):
    """Means, n, errors as misses (never abstentions), abstention metrics, CIs, deltas."""

    def records(self):
        rs = []
        # 4 association questions at k=5: all_hops 1,0,0,error -> mean 0.25 over n=4
        for i, (ah, th) in enumerate([(True, True), (False, True), (False, False)]):
            rs.append(rec(f"a{i}", "association", {5: {"all_hops_hit": ah, "target_hit": th, "anchor_hit": True,
                                                       "abstained": False}}, bridge_type="same-name",
                          direction="forward"))
        rs.append(rec("a3", "association", {5: {"error": "rc=1", "all_hops_hit": False, "target_hit": False,
                                                "anchor_hit": False, "abstained": False}},
                      bridge_type="alias", direction="reverse"))
        # unanswerable: abstained, not, error (= not abstained)
        rs.append(rec("u0", "unanswerable", {5: {"abstained": True}}, answerable=False, subtype="near-miss"))
        rs.append(rec("u1", "unanswerable", {5: {"abstained": False}}, answerable=False, subtype="near-miss"))
        rs.append(rec("u2", "unanswerable", {5: {"error": "timeout", "abstained": False}}, answerable=False,
                      subtype="out-of-domain"))
        # topic summary coverage 0.5 and 1.0
        rs.append(rec("s0", "topic-summary", {5: {"coverage": 0.5, "doc_coverage": 1.0, "full_coverage": False,
                                                  "abstained": True}}))
        rs.append(rec("s1", "topic-summary", {5: {"coverage": 1.0, "doc_coverage": 1.0, "full_coverage": True,
                                                  "abstained": False}}))
        return rs

    def assertAlmostEqual(self, a, b, places=4, **kw):  # summaries round to 4 decimals
        super().assertAlmostEqual(a, b, places=places, **kw)

    def test_summary_values(self):
        s = h.summarise(self.records(), [5], False, 200, 1)
        m = s["metrics"]
        self.assertEqual(m["association/all_hops_hit@5"]["n"], 4)
        self.assertAlmostEqual(m["association/all_hops_hit@5"]["value"], 0.25)
        self.assertAlmostEqual(m["association/target_hit@5"]["value"], 0.5)
        self.assertAlmostEqual(m["unanswerable/abstain_acc (n=5)"]["value"], 1 / 3)
        self.assertAlmostEqual(m["topic-summary/fact_coverage@5"]["value"], 0.75)
        self.assertAlmostEqual(m["topic-summary/full_coverage@5"]["value"], 0.5)
        # false abstention over the 6 answerable records: one abstained
        self.assertEqual(m["answerable/false_abstention (n=5)"]["n"], 6)
        self.assertAlmostEqual(m["answerable/false_abstention (n=5)"]["value"], 1 / 6)
        self.assertEqual(s["errors"]["search_errors (n=5)"], 2)
        sg = s["subgroups"]
        self.assertAlmostEqual(sg["association[bridge_type=same-name]/all_hops_hit@5"]["value"], 1 / 3)
        self.assertAlmostEqual(sg["association[direction=reverse]/all_hops_hit@5"]["value"], 0.0)
        self.assertAlmostEqual(sg["unanswerable[subtype=near-miss]/abstain_acc (n=5)"]["value"], 0.5)
        lo, hi = m["association/all_hops_hit@5"]["ci95"]
        self.assertTrue(0.0 <= lo <= 0.25 <= hi <= 1.0)

    def test_boot_ci(self):
        self.assertEqual(h.boot_ci([0.4] * 9, 500, 3), [0.4, 0.4])
        self.assertIsNone(h.boot_ci([], 500, 3))
        self.assertIsNone(h.boot_ci([1.0], 0, 3))
        vals = [1.0] * 50 + [0.0] * 50
        ci = h.boot_ci(vals, 2000, 20261130)
        self.assertEqual(ci, h.boot_ci(vals, 2000, 20261130))  # fixed seed: reproducible
        self.assertTrue(0.38 <= ci[0] <= 0.42 and 0.58 <= ci[1] <= 0.62, ci)  # binomial SE 0.05
        # percentile bootstrap of a mean: compare with an independent implementation
        rng = random.Random(20261130)
        means = sorted(sum(vals[rng.randrange(100)] for _ in range(100)) / 100 for _ in range(2000))
        self.assertEqual(ci, [round(means[int(0.025 * 1999)], 4), round(means[int(0.975 * 1999)], 4)])

    def test_deltas_are_paired(self):
        before = [rec(f"q{i}", "association", {5: {"all_hops_hit": b, "target_hit": b, "anchor_hit": True,
                                                   "abstained": False}})
                  for i, b in enumerate([False, False, True, True])]
        after = [rec(f"q{i}", "association", {5: {"all_hops_hit": a, "target_hit": a, "anchor_hit": True,
                                                  "abstained": False}})
                 for i, a in enumerate([True, True, True, False])]
        d = h.deltas(before, list(reversed(after)), [5], False, 500, 1)  # order must not matter
        x = d["association/all_hops_hit@5"]
        self.assertEqual((x["n"], x["improved"], x["worsened"]), (4, 2, 1))
        self.assertAlmostEqual(x["delta"], 0.25)
        self.assertIsNotNone(x["ci95"])
        self.assertIsNone(d["association/anchor_hit@5"]["ci95"])  # not a headline metric
        self.assertEqual(d["association/anchor_hit@5"]["delta"], 0.0)
        # a question missing from the after phase is dropped, not counted as zero
        d2 = h.deltas(before, after[:2], [5], False, 0, 1)
        self.assertEqual(d2["association/all_hops_hit@5"]["n"], 2)

    def test_null_dream_gives_zero(self):
        rs = self.records()
        d = h.deltas(rs, rs, [5], False, 200, 1)
        for v in d.values():
            self.assertEqual((v["delta"], v["improved"], v["worsened"]), (0.0, 0, 0))

    def test_answer_metrics(self):
        rs = [rec("a0", "association", {5: {}}, answer={"correct": True, "abstained": False}),
              rec("a1", "association", {5: {}}, answer={"error": "rc=2", "abstained": False}),
              rec("u0", "unanswerable", {5: {}}, answerable=False, answer={"abstained": True,
                                                                           "abstained_or_refusal": True})]
        m = h.summarise(rs, [5], True, 0, 1)["metrics"]
        self.assertAlmostEqual(m["association/answer_acc"]["value"], 0.5)  # an ask error is a wrong answer
        self.assertAlmostEqual(m["unanswerable/ask_abstain_acc"]["value"], 1.0)
        self.assertAlmostEqual(m["answerable/ask_false_abstention"]["value"], 0.0)


class Naming(unittest.TestCase):
    def test_keys_group_by_k(self):
        self.assertEqual(h.mkey("one-shot", "hit@1", 5), "one-shot/hit@1 (n=5)")
        self.assertEqual(h.mkey("association", "all_hops_hit", 10), "association/all_hops_hit@10")
        rows = h.group_rows(["association/all_hops_hit@5", "association/all_hops_hit@10", "one-shot/hit@1 (n=5)",
                             "association/answer_acc"])
        self.assertEqual(dict(rows["association/all_hops_hit@k"]), {5: "association/all_hops_hit@5",
                                                                     10: "association/all_hops_hit@10"})
        self.assertEqual(dict(rows["one-shot/hit@1"]), {5: "one-shot/hit@1 (n=5)"})
        self.assertEqual(dict(rows["association/answer_acc"]), {None: "association/answer_acc"})


if __name__ == "__main__":
    unittest.main(verbosity=1)
