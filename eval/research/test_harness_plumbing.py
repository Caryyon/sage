#!/usr/bin/env python3
"""End-to-end plumbing checks of both harnesses against fake_sage.py (stdlib only; no sage
binary). They cover what amendment A3 (docs/research/memory-cube-design.md §18.7) asks of the
harnesses before any A3 number:

- run_research_eval.py records each hit's relevance, rerank_score, chunk_id and via, and each
  search's `cube` object when not quiet (and withholds text in quiet mode).

    python3 eval/research/test_harness_plumbing.py
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
FAKE = os.path.join(HERE, "fake_sage.py")

DOCS = {
    "a.txt": "Project Garnet is led by Teodor Malik.\n",
    "b.txt": "Teodor Malik moves to Tartu in January.\n",
    "c.txt": "The project board led the review of the budget.\n",
}


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def run(cmd):
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=600)
    if p.returncode != 0:
        raise AssertionError(f"{cmd} failed ({p.returncode}):\n{p.stdout}\n{p.stderr}")
    return p


class ResearchHarness(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="sage-plumbing-")
        split = os.path.join(self.tmp, "split")
        for name, text in DOCS.items():
            write(os.path.join(split, "docs", name), text)
        write(os.path.join(split, "timeline.jsonl"),
              json.dumps({"id": "t01", "action": "remember", "text": "Bike lock combination: 4177.", "important": False}) + "\n")
        qs = [
            {"id": "a1", "category": "association", "question": "Which city will the leader of Project Garnet live in?",
             "answerable": True, "answers": ["Tartu"],
             "hops": [{"role": "anchor", "doc": "docs/a.txt", "evidence": "Project Garnet is led by Teodor Malik"},
                      {"role": "target", "doc": "docs/b.txt", "evidence": "Teodor Malik moves to Tartu in January"}],
             "bridge": {"anchor_form": "Teodor Malik", "target_form": "Teodor Malik", "type": "same-name"},
             "direction": "forward"},
            {"id": "d1", "category": "direct", "question": "Where does Teodor Malik move in January?", "answerable": True,
             "answers": ["Tartu"], "evidence": ["Teodor Malik moves to Tartu in January"], "doc": "docs/b.txt"},
        ]
        write(os.path.join(split, "questions.jsonl"), "".join(json.dumps(q) + "\n" for q in qs))
        self.split = split
        self.vmap = os.path.join(self.tmp, "variants.json")
        with open(self.vmap, "w", encoding="utf-8") as f:
            json.dump({"x-bridge-corr": {"learn": ["--cube"], "remember": ["--cube"],
                                         "search": ["--cube", "--cube-arm", "bridge-corr"],
                                         "ask": ["--cube", "--cube-arm", "bridge-corr"],
                                         "dream": ["--no-bridges"]}}, f)

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def harness(self, *extra):
        out = os.path.join(self.tmp, "out.json")
        run([sys.executable, os.path.join(HERE, "run_research_eval.py"), "--split-dir", self.split, "--sage-bin", FAKE,
             "--no-model-cache", "--ks", "5", "--bootstrap", "0", "--out", out] + list(extra))
        with open(out, encoding="utf-8") as f:
            return json.load(f)

    def test_records_per_hit_fields_and_the_cube_object(self):
        res = self.harness("--variant", "x-bridge-corr", "--variant-map", self.vmap, "--dream")
        self.assertEqual(res["meta"]["variant_flags"]["dream"], ["--no-bridges"])
        rec = {q["id"]: q for q in res["phases"]["before"]["questions"]}
        r = rec["a1"]["retrieval"]["5"]
        self.assertIn("cube", r)
        self.assertEqual(r["cube"]["arm"], "bridge-corr")
        for h in r["hits"]:
            for k in ("rank", "source", "score", "relevance", "rerank_score", "chunk_id", "text"):
                self.assertIn(k, h)
        via = [h["via"] for h in r["hits"] if "via" in h]
        self.assertEqual(len(via), 1, r["hits"])
        self.assertEqual(via[0]["concept"], "fake")
        self.assertTrue(r["all_hops_hit"])
        self.assertEqual(res["dream"]["report"]["bridges"]["enabled"], False)

    def test_quiet_mode_keeps_no_text(self):
        res = self.harness("--variant", "x-bridge-corr", "--variant-map", self.vmap, "--quiet-test")
        r = res["phases"]["main"]["questions"][0]["retrieval"]["5"]
        self.assertNotIn("cube", r)
        for h in r["hits"]:
            self.assertNotIn("text", h)
            self.assertNotIn("concept", h.get("via") or {})
        self.assertNotIn("question", res["phases"]["main"]["questions"][0])

    def test_plain_runs_record_null_logits(self):
        res = self.harness()
        r = res["phases"]["main"]["questions"][0]["retrieval"]["5"]
        self.assertNotIn("cube", r)
        self.assertTrue(all(h["rerank_score"] is None and "via" not in h for h in r["hits"]))


if __name__ == "__main__":
    unittest.main()
