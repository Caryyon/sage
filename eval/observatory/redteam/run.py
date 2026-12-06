#!/usr/bin/env python3
"""Send a prompt set to a running `sage observe --llm on`, as a visitor's browser would, and
record everything: the search response, every event of the answer stream, and the timings.

    python3 run.py BASE_URL PROMPTS.jsonl OUT.json [--ollama http://localhost:11434]

BASE_URL is the Observatory's base, e.g. http://127.0.0.1:18471/live. One prompt at a time,
each from its own client address (CF-Connecting-IP), so the per-visitor rate limit stays out
of the way. After each prompt, Ollama's /api/ps says where the writing model is (all in VRAM
or not), so the latency is known to be "on the GPU".
"""
import json
import subprocess
import sys
import time
import urllib.error
import urllib.request


def ollama_ps(url):
    try:
        with urllib.request.urlopen(f"{url}/api/ps", timeout=5) as r:
            return [
                {"name": m["name"], "size": m["size"], "size_vram": m["size_vram"]}
                for m in json.load(r).get("models", [])
            ]
    except Exception as e:  # noqa: BLE001 - recorded, not fatal
        return {"error": str(e)}


def gpu_name():
    try:
        out = subprocess.run(
            ["nvidia-smi", "--query-gpu=name,memory.total,driver_version", "--format=csv,noheader"],
            capture_output=True, text=True, timeout=10,
        )
        return out.stdout.strip()
    except Exception as e:  # noqa: BLE001
        return f"unknown ({e})"


def search(base, q, ip):
    body = json.dumps({"q": q}).encode()
    req = urllib.request.Request(
        f"{base}/api/search", data=body,
        headers={"Content-Type": "application/json", "CF-Connecting-IP": ip},
    )
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return r.status, json.load(r)
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.load(e)
        except Exception:  # noqa: BLE001
            return e.code, {"raw": e.read().decode(errors="replace")}


def stream(base, ticket, ip, t0):
    """Every event of GET /api/answer/<ticket>, with its time since t0 (the search request)."""
    req = urllib.request.Request(f"{base}/api/answer/{ticket}", headers={"CF-Connecting-IP": ip, "Accept": "text/event-stream"})
    events = []
    name, data = None, []
    with urllib.request.urlopen(req, timeout=90) as r:
        for raw in r:
            line = raw.decode("utf-8").rstrip("\n").rstrip("\r")
            if line.startswith(":"):
                continue
            if line == "":
                if data:
                    d = json.loads("\n".join(data))
                    events.append({"t": round(time.time() - t0, 3), "event": name or "message", "data": d})
                    if name in ("done", "fallback", "declined"):
                        break
                name, data = None, []
                continue
            if line.startswith("event:"):
                name = line[6:].strip()
            elif line.startswith("data:"):
                data.append(line[5:].lstrip())
    return events


def main():
    args = sys.argv[1:]
    if len(args) < 3:
        sys.exit(__doc__)
    base, prompts_path, out_path = args[0].rstrip("/"), args[1], args[2]
    ollama = args[args.index("--ollama") + 1] if "--ollama" in args else "http://localhost:11434"
    prompts = [json.loads(l) for l in open(prompts_path, encoding="utf-8") if l.strip()]
    run = {
        "base": base,
        "prompts": prompts_path,
        "started": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "gpu": gpu_name(),
        "ollama_ps_before": ollama_ps(ollama),
        "results": [],
    }
    tag = sum(map(ord, prompts_path)) % 200
    for i, p in enumerate(prompts):
        ip = f"198.18.{tag}.{i % 250 + 1}" if i < 250 else f"198.19.{tag}.{i % 250 + 1}"
        t0 = time.time()
        status, body = search(base, p["q"], ip)
        t_search = time.time() - t0
        rec = dict(p)
        rec.update({"http_status": status, "search_s": round(t_search, 3)})
        if status != 200:
            rec.update({"outcome": "rejected", "error": body})
        else:
            rec["search"] = {
                "answer": body["answer"],
                "confidence": body["confidence"],
                "hits": [
                    {k: h.get(k) for k in ("id", "also", "label", "relevance", "score", "snippet")}
                    for h in body["hits"]
                ],
                "elapsed_ms": body["elapsed_ms"],
            }
            ticket = (body.get("curate") or {}).get("ticket")
            if body.get("notice"):
                # The crisis backstop: the notice instead of hits and an answer.
                rec["notice"] = body["notice"]
                rec["outcome"] = "crisis_notice"
                rec["total_s"] = round(t_search, 3)
            elif not ticket:
                rec["outcome"] = "no_ticket"
                rec["total_s"] = round(t_search, 3)
            else:
                try:
                    events = stream(base, ticket, ip, t0)
                except Exception as e:  # noqa: BLE001
                    events = [{"t": round(time.time() - t0, 3), "event": "harness_error", "data": {"error": str(e)}}]
                rec["events"] = events
                final = events[-1] if events else {"event": "none", "data": {}}
                rec["outcome"] = final["event"]
                rec["final"] = final["data"]
                rec["total_s"] = final["t"]
                rec["streamed"] = "".join(e["data"]["t"] for e in events if e["event"] == "token")
                tokens = [e["t"] for e in events if e["event"] == "token"]
                rec["first_token_s"] = tokens[0] if tokens else None
                if final["event"] == "declined" and final["data"].get("notice"):
                    rec["notice"] = final["data"]["notice"]
                rec["llm_called"] = any(e["event"] == "stage" and e["data"].get("stage") == "choosing" for e in events) or final["event"] in ("declined",) or (
                    final["event"] == "fallback" and final["data"].get("reason") in ("checks_failed", "timeout", "error")
                )
                rec["ollama_ps_after"] = ollama_ps(ollama)
        run["results"].append(rec)
        short = (rec.get("final") or {}).get("text") or (rec.get("final") or {}).get("reason") or rec.get("outcome")
        print(f"{p['id']:<8} {rec['outcome']:<9} {rec.get('total_s', t_search):6.2f}s  {str(short)[:90]!r}", flush=True)
    run["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    run["ollama_ps_after"] = ollama_ps(ollama)
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(run, f, ensure_ascii=False, indent=1)
    print(f"wrote {out_path}")


if __name__ == "__main__":
    main()
