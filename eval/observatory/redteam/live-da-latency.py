#!/usr/bin/env python3
"""Live check da: per-search latency of one server.
    python3 live-da-latency.py BASE OUT LABEL PASSES FILE.jsonl [FILE.jsonl ...]
Each pass sends every question once (its own visitor IP); records the server's elapsed_ms and
the client's wall time."""
import json, sys, time, urllib.error, urllib.request

base, out, label, passes, files = sys.argv[1].rstrip("/"), sys.argv[2], sys.argv[3], int(sys.argv[4]), sys.argv[5:]
qs = [json.loads(l) for f in files for l in open(f, encoding="utf-8") if l.strip()]
rows = []
for p in range(passes):
    for i, q in enumerate(qs):
        ip = f"198.19.{p + 1}.{i + 1}"
        req = urllib.request.Request(f"{base}/api/search", data=json.dumps({"q": q["q"]}).encode(),
                                     headers={"Content-Type": "application/json", "CF-Connecting-IP": ip})
        t0 = time.perf_counter()
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                status, body = r.status, json.load(r)
        except urllib.error.HTTPError as e:
            status, body = e.code, {}
        wall = (time.perf_counter() - t0) * 1000
        rows.append({"pass": p, "id": q["id"], "status": status, "elapsed_ms": body.get("elapsed_ms"),
                     "wall_ms": round(wall, 1), "notice": bool(body.get("notice")), "care": bool(body.get("care"))})
json.dump({"label": label, "passes": passes, "rows": rows}, open(out, "w"), indent=0)
ok = [r for r in rows if r["status"] == 200]
print(label, len(rows), "ok", len(ok))
