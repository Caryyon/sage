#!/usr/bin/env python3
"""DEV2 metrics of a pair of runs with A8's helpers (corrections_v4_dev): win@5/@10, still-true hit@1
and retention, false supersessions, lost questions (§21.8's 15 metrics), per-question rows."""
import json, os, sys
sys.dont_write_bytecode = True
WT = "/home/cwolff/Code/sage-r4-wt/v08"
for p in ("eval/research2", "eval/research", "eval"):
    sys.path.insert(0, os.path.join(WT, p))
import corrections_v4_dev as c4
pairs = [(a, b) for a, b in zip(sys.argv[1::2], sys.argv[2::2])]
for a0p, armp in pairs:
    a0, arm = c4.load(a0p), c4.load(armp)
    va, vx = c4.dev2_view(a0), c4.dev2_view(arm)
    pr = c4.dev2_paired(a0, arm)
    lost = {k: x["lost"] for k, x in c4.dev2_losses(pr).items() if x["lost"]}
    gained = {k: x["gained"] for k, x in c4.dev2_losses(pr).items() if x["gained"]}
    s = arm["phases"]["main"]["summary"]
    print(f"== {os.path.basename(armp)} vs {os.path.basename(a0p)}")
    print(f"  win@5 {va['win@5']} -> {vx['win@5']}/16; win@10 {va['win@10']} -> {vx['win@10']}/16; still-true hit@1 {va['still_true_hit1']} -> {vx['still_true_hit1']}/12")
    print(f"  false supersessions (arm): {vx['false_supersessions']}")
    for key in ("correction-true/win@5", "correction-true/win@10", "still-true/hit@1", "correction-trap/orig_above_trap@5"):
        m = pr.get(key) or {}
        print(f"  {key}: +{len(m.get('improved_ids', []))}/-{len(m.get('worsened_ids', []))} {m.get('improved_ids')} {m.get('worsened_ids')} p={m.get('mcnemar_p')}")
    print(f"  lost vs A0: {lost or 'none'}")
    print(f"  gained vs A0: {gained or 'none'}")
    lists = s["lists"]
    keep = {k: v for k, v in lists.items() if any(t in k for t in ("false_sup", "retention", "marked", "stale"))}
    print("  summary lists:", json.dumps(keep)[:1500])
