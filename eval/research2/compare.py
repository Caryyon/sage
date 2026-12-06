#!/usr/bin/env python3
"""Paired comparison of two run_eval2.py results on the same split (e.g. A0 vs CORR5): for every
metric, per-question B - A with the questions that improved and worsened, a bootstrap 95% CI
of the mean difference and, for 0/1 metrics, the exact McNemar p. Python 3 stdlib only.

  python3 eval/research2/compare.py --a A0.json --b CORR5.json [--phase main] [--metrics win@5,...]

If either run was quiet (a sealed split), only ids and numbers are printed, as always.
"""

import argparse
import json
import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from run_eval2 import paired, print_paired  # noqa: E402


def phase(res, name):
    ph = res.get("phases") or {}
    if name:
        return ph[name]
    return ph.get("main") or ph.get("after") or ph.get("before")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--a", required=True, help="baseline results JSON")
    ap.add_argument("--b", required=True, help="variant results JSON")
    ap.add_argument("--phase-a")
    ap.add_argument("--phase-b")
    ap.add_argument("--metrics", help="comma-separated substrings; only matching metrics are printed")
    ap.add_argument("--bootstrap", type=int, default=2000)
    ap.add_argument("--seed", type=int, default=20261201)
    ap.add_argument("--json-out")
    args = ap.parse_args()
    a, b = json.load(open(args.a)), json.load(open(args.b))
    if os.path.basename(str(a["meta"]["split_dir"]).rstrip("/")) != os.path.basename(str(b["meta"]["split_dir"]).rstrip("/")):
        raise SystemExit("the two runs are on different splits")
    ks = sorted(set(a["meta"]["ks"]) & set(b["meta"]["ks"]))
    answers = bool(a["meta"].get("answers") and b["meta"].get("answers"))
    d = paired(phase(a, args.phase_a)["questions"], phase(b, args.phase_b)["questions"], ks, answers,
               args.bootstrap, args.seed)
    if args.metrics:
        want = [m.strip() for m in args.metrics.split(",") if m.strip()]
        d = {k: v for k, v in d.items() if any(w in k for w in want)}
    print(f"A = {os.path.basename(args.a)} ({a['meta'].get('config_files')}, variant {a['meta'].get('variant')})")
    print(f"B = {os.path.basename(args.b)} ({b['meta'].get('config_files')}, variant {b['meta'].get('variant')})")
    print_paired(d, "B - A")
    print("\nchanged questions (ids):")
    for k, v in d.items():
        if v["improved"] or v["worsened"]:
            print(f"  {k}: +{v['improved_ids']} -{v['worsened_ids']}")
    if args.json_out:
        with open(args.json_out, "w") as f:
            json.dump(d, f, indent=1)


if __name__ == "__main__":
    main()
