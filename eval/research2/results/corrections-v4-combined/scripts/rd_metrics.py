#!/usr/bin/env python3
"""Research dev (and v0.7 dev) comparisons with A8's helpers: cube_a3.rd_compare / v7_compare (§18.8's
lost questions), correction win@5."""
import json, os, sys
sys.dont_write_bytecode = True
WT = "/home/cwolff/Code/sage-r4-wt/v08"
for p in ("eval/research2", "eval/research", "eval"):
    sys.path.insert(0, os.path.join(WT, p))
import cube_a3
cube_a3.SEED = 20261130
def rd(a0p, xp, label):
    _, rb = cube_a3.rd_phase(a0p, "main"); _, rx = cube_a3.rd_phase(xp, "main")
    cmp = cube_a3.rd_compare(rb, rx)
    w = lambda r: sorted(i for i, q in r.items() if q["category"] == "correction" and q["retrieval"]["5"].get("win"))
    print(f"== rd {label}: win@5 {len(w(rb))} -> {len(w(rx))}/10 ({w(rx)}); losses {dict(cube_a3.losses_of(cmp))}")
    return cmp
def v7(a0p, xp, label):
    _, vb = cube_a3.v7_run(a0p); _, vx = cube_a3.v7_run(xp)
    cmp = cube_a3.v7_compare(vb, vx)
    print(f"== v7 {label}: losses {dict(cube_a3.losses_of(cmp))}")
N = "/tmp/sage-r5i-eval/res/"; F = f"{WT}/eval/research2/results/corrections-v4/"
args = sys.argv[1:]
if "rd" in args:
    rd(N + "rd-A0.json", N + "rd-CORR8.json", "combined CORR8 vs combined A0")
    rd(F + "rd-A0.json", F + "rd-CORR8.json", "frozen CORR8 vs frozen A0")
    rd(N + "rd-A0.json", N + "rd-CORR5.json", "combined CORR5 vs combined A0")
    rd(F + "rd-A0.json", N + "rd-A0.json", "combined A0 vs frozen A0 (the note fix, 11-30 dates)")
    c = rd(F + "rd-CORR8.json", N + "rd-CORR8.json", "combined CORR8 vs frozen CORR8")
if "v7" in args:
    v7(N + "v7-A0.json", N + "v7-CORR8.json", "combined CORR8 vs combined A0")
    v7(N + "v7-A0.json", N + "v7-CORR5.json", "combined CORR5 vs combined A0")
    v7(F + "v7-CORR8.json", N + "v7-CORR8.json", "combined CORR8 vs frozen CORR8")
