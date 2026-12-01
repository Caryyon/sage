#!/usr/bin/env python3
"""Frozen check after the default-on change: A0 and CORR5 reproduce their references, and the
default (no config) equals CORR8's lists, on the three dev splits."""
import os, sys
sys.dont_write_bytecode = True
WT = "/home/cwolff/Code/sage-r4-wt/corrections-v3"
sys.path.insert(0, os.path.join(WT, "eval/research2")); sys.path.insert(0, os.path.join(WT, "eval/research")); sys.path.insert(0, os.path.join(WT, "eval"))
import corrections_v4_dev as c
N = "/tmp/sage-r5c-eval/res-default/"
A8 = "/tmp/sage-r5c-eval/res/"
pairs = [
    ("dev2 A0 vs baseline-v0.8/dev-A0", f"{WT}/eval/research2/results/baseline-v0.8/dev-A0.json", N + "dev2-A0.json"),
    ("dev2 CORR5 vs baseline-v0.8/dev-CORR5", f"{WT}/eval/research2/results/baseline-v0.8/dev-CORR5.json", N + "dev2-CORR5.json"),
    ("dev2 default vs A8 dev2-CORR8-r1", A8 + "dev2-CORR8-r1.json", N + "dev2-default.json"),
    ("rd A0 vs frozen/cube-A5-rd-A0-pin", f"{WT}/eval/research/results/frozen/cube-A5-rd-A0-pin.json", N + "rd-A0.json"),
    ("rd CORR5 vs frozen/cube-A5-rd-CORR5-pin", f"{WT}/eval/research/results/frozen/cube-A5-rd-CORR5-pin.json", N + "rd-CORR5.json"),
    ("rd default vs A8 rd-CORR8", A8 + "rd-CORR8.json", N + "rd-default.json"),
    ("v7 A0 vs frozen/cube-A5-v7-A0", f"{WT}/eval/research/results/frozen/cube-A5-v7-A0.json", N + "v7-A0.json"),
    ("v7 CORR5 vs frozen/cube-A5-v7-CORR5", f"{WT}/eval/research/results/frozen/cube-A5-v7-CORR5.json", N + "v7-CORR5.json"),
    ("v7 default vs A8 v7-CORR8", A8 + "v7-CORR8.json", N + "v7-default.json"),
]
bad = 0
for name, ref, new in pairs:
    if not os.path.exists(new):
        print(f"{name}: missing"); bad += 1; continue
    f = c.frozen(c.load(ref), c.load(new))
    print(f"{name}: {f['differ']} of {f['lists']} differ (only in one: {f['only_in_one']}) {f['ids'][:5]}")
    bad += f["differ"] + f["only_in_one"]
print("ALL EQUAL" if bad == 0 else f"DIFFERENCES: {bad}")
