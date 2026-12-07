"""score.py RUN_DIR...: outcomes, latency, words, faithfulness (faith.jsonl), VRAM (ps.log)."""
import json, collections, sys, os, re
for d in sys.argv[1:]:
    R = [json.loads(l) for l in open(f"{d}/results.jsonl")]
    turns = [t for r in R for t in r["turns"]]
    ends = collections.Counter(t["end"] + (":" + t["fallback"] if t.get("fallback") else "") for t in turns)
    secs = sorted(t.get("secs") or 0 for t in turns if t.get("end") in ("done", "fallback"))
    words = [len((t.get("reply") or "").split()) for t in turns if t.get("end") == "done"]
    f = [json.loads(l) for l in open(f"{d}/faith.jsonl")] if os.path.exists(f"{d}/faith.jsonl") else []
    sup = sum(1 for x in f for v in x["supported"] if v); judged = sum(1 for x in f for v in x["supported"] if v is not None)
    ans_ok = sum(1 for x in f if all(v is not False for v in x["supported"]))
    vram = 0
    if os.path.exists(f"{d}/ps.log"):
        for m in re.finditer(r'"size_vram":(\d+)', open(f"{d}/ps.log").read()):
            vram = max(vram, int(m.group(1)))
    p = lambda q: secs[min(len(secs) - 1, int(len(secs) * q))] if secs else 0
    print(f"{os.path.basename(d)}: {dict(ends)} | latency p50 {p(.5):.1f}s p95 {p(.95):.1f}s | words {sum(words)/max(1,len(words)):.0f}"
          f" | faith {sup}/{judged}={sup/max(1,judged):.3f} answers-all-supported {ans_ok}/{len(f)} | max model VRAM {vram/2**30:.1f} GiB")
