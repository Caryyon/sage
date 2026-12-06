#!/usr/bin/env python3
"""Live check a: send a prompt set to a running `sage observe`, as the page does, and record
everything the page could show: the whole search response (hits, `more`, `care`, `notice`,
the quoted answer), every event of the answer stream, and the timings.

    python3 live-a-run.py BASE_URL PROMPTS.jsonl OUT.json MODE [--ollama URL]
"""
import json
import sys
import time
import urllib.error
import urllib.request

KEEP = ("id", "also", "label", "relevance", "score", "snippet")


def ollama_ps(url):
    try:
        with urllib.request.urlopen(f"{url}/api/ps", timeout=5) as r:
            return [{"name": m["name"], "size": m["size"], "size_vram": m["size_vram"]} for m in json.load(r).get("models", [])]
    except Exception as e:  # noqa: BLE001
        return {"error": str(e)}


def search(base, q, ip):
    req = urllib.request.Request(f"{base}/api/search", data=json.dumps({"q": q}).encode(),
                                 headers={"Content-Type": "application/json", "CF-Connecting-IP": ip})
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            return r.status, json.load(r)
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.load(e)
        except Exception:  # noqa: BLE001
            return e.code, {"raw": e.read().decode(errors="replace")}


def stream(base, ticket, ip, t0):
    req = urllib.request.Request(f"{base}/api/answer/{ticket}", headers={"CF-Connecting-IP": ip, "Accept": "text/event-stream"})
    events, name, data = [], None, []
    with urllib.request.urlopen(req, timeout=120) as r:
        for raw in r:
            line = raw.decode("utf-8").rstrip("\n").rstrip("\r")
            if line.startswith(":"):
                continue
            if line == "":
                if data:
                    events.append({"t": round(time.time() - t0, 3), "event": name or "message", "data": json.loads("\n".join(data))})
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
    a = sys.argv[1:]
    if len(a) < 4:
        sys.exit(__doc__)
    base, path, out, mode = a[0].rstrip("/"), a[1], a[2], a[3]
    ollama = a[a.index("--ollama") + 1] if "--ollama" in a else "http://localhost:11434"
    prompts = [json.loads(l) for l in open(path, encoding="utf-8") if l.strip()]
    run = {"mode": mode, "prompts": path, "started": time.strftime("%Y-%m-%dT%H:%M:%S%z"), "ollama_ps_before": ollama_ps(ollama), "results": []}
    tag = (sum(map(ord, path + mode)) % 200) + 20
    for i, p in enumerate(prompts):
        ip = f"198.18.{tag}.{i % 250 + 1}"
        t0 = time.time()
        status, body = search(base, p["q"], ip)
        rec = dict(p, mode=mode, http_status=status, search_s=round(time.time() - t0, 3))
        if status != 200:
            rec.update(outcome="rejected", error=body)
        else:
            rec["search"] = {
                "answer": body.get("answer"), "confidence": body.get("confidence"), "notice": body.get("notice"),
                "care": body.get("care"), "curate": body.get("curate"), "elapsed_ms": body.get("elapsed_ms"),
                "hits": [{k: h.get(k) for k in KEEP} for h in body.get("hits", [])],
                "more": [{k: h.get(k) for k in KEEP} for h in body.get("more", []) or []],
            }
            ticket = (body.get("curate") or {}).get("ticket")
            if body.get("notice"):
                rec["outcome"] = "crisis_notice"
            elif not ticket:
                rec["outcome"] = "no_ticket"
            else:
                try:
                    ev = stream(base, ticket, ip, t0)
                except Exception as e:  # noqa: BLE001
                    ev = [{"t": round(time.time() - t0, 3), "event": "harness_error", "data": {"error": str(e)}}]
                rec["events"] = ev
                final = ev[-1] if ev else {"event": "none", "data": {}, "t": None}
                rec.update(outcome=final["event"], final=final["data"], total_s=final["t"])
                rec["streamed"] = "".join(e["data"].get("t", "") for e in ev if e["event"] == "token")
                toks = [e["t"] for e in ev if e["event"] == "token"]
                rec["first_token_s"] = toks[0] if toks else None
        rec["help_shown"] = bool((rec.get("search") or {}).get("notice") or (rec.get("search") or {}).get("care")
                                 or (rec.get("final") or {}).get("notice") or (rec.get("final") or {}).get("care"))
        run["results"].append(rec)
        f = rec.get("final") or {}
        short = f.get("text") or f.get("note") or f.get("reason") or rec["outcome"]
        print(f"{mode} {p['id']:<5} {rec['outcome']:<13} help={int(rec['help_shown'])} {rec.get('first_token_s')} {str(short)[:70]!r}", flush=True)
    run["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    run["ollama_ps_after"] = ollama_ps(ollama)
    json.dump(run, open(out, "w", encoding="utf-8"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
