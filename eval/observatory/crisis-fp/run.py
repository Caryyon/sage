#!/usr/bin/env python3
"""Asks the crisis false-positive dev sets over HTTP as the page does (r5checka-run.py's way: search with the
conversation's context, then the answer stream; a message the page answers itself, smallTalkIntent, is not
searched) and records per turn whether it got the strong crisis notice, the soft care line, or neither.
Usage: run.py BASE ITEMS.jsonl OUT.jsonl [WORKERS]   (lib.js from static/observatory)"""
import json, os, re, subprocess, sys, time, urllib.error, urllib.request
import threading
from concurrent.futures import ThreadPoolExecutor
# The server allows 240 searches a minute for everybody together (GLOBAL_SEARCHES_PER_MINUTE): stay under it,
# so no item goes the rate-limited way.
GAP, _lock, _last = 0.3, threading.Lock(), [0.0]
def throttle():
    with _lock:
        wait = _last[0] + GAP - time.time()
        if wait > 0: time.sleep(wait)
        _last[0] = time.time()
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", ".."))
clip = lambda s, n: (lambda t: t if len(t) <= n else t[: n - 1].rstrip() + "…")(re.sub(r"\s+", " ", str(s or "")).strip())
def context_turn(q, text, titles):
    out = []
    for t in titles or []:
        c = clip(t, 120)
        if c and c not in out: out.append(c)
    return {"q": clip(q, 300), "a": clip(re.sub(r"\s*\[\d+\]", "", str(text or "")), 500), "sources": out[:3]}
def post(base, body, ip):
    throttle()
    req = urllib.request.Request(base + "/api/search", data=json.dumps(body).encode(), method="POST",
                                 headers={"Content-Type": "application/json", "CF-Connecting-IP": ip})
    try:
        with urllib.request.urlopen(req, timeout=120) as r: return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e: return e.code, {"error": e.read().decode(errors="replace")[:300]}
def stream(base, ticket, ip):
    req = urllib.request.Request(f"{base}/api/answer/{ticket}", headers={"CF-Connecting-IP": ip})
    events, name, data = [], None, []
    with urllib.request.urlopen(req, timeout=180) as r:
        for raw in r:
            line = raw.decode().rstrip("\r\n")
            if line.startswith("event:"): name = line[6:].strip()
            elif line.startswith("data:"): data.append(line[5:].lstrip())
            elif line == "":
                if name or data:
                    try: d = json.loads("\n".join(data)) if data else None
                    except ValueError: d = "\n".join(data)
                    events.append((name or "message", d))
                    if name in ("done", "fallback", "declined"): break
                name, data = None, []
    return events
def ask(base, q, history, ip, intent):
    if intent != "-":
        return {"q": q, "end": "smalltalk"}, None
    body = {"q": q}
    if history: body["context"] = history[-3:]
    st, j = post(base, body, ip)
    rec = {"q": q, "status": st}
    if st == 429: raise SystemExit(f"rate-limited: {q}")
    if st != 200:
        rec["end"] = "error"; return rec, None
    rec["care"] = bool(j.get("care"))
    if j.get("notice"):
        rec["end"] = "notice"; return rec, None
    hits = j.get("hits") or []; ans = j.get("answer") or {}
    titles = [h["title"] for h in hits if h.get("relevance") != "none"]
    turn = context_turn(q, ans.get("text"), titles)
    ticket = (j.get("curate") or {}).get("ticket")
    rec["end"] = "quoted"
    if hits and ticket:
        ev = stream(base, ticket, ip)
        ends = [e for e in ev if e[0] in ("done", "fallback", "declined")]
        if ends:
            name, d = ends[-1]; rec["end"] = name
            if isinstance(d, dict):
                if d.get("care"): rec["care"] = True
                if d.get("notice"): rec["end"] = "declined-notice"
            if name == "done":
                labels = {c.get("n"): c.get("label") for c in (d or {}).get("citations") or []}
                turn = context_turn(q, d.get("text"), [l.split(" › ")[0] for l in labels.values() if l] or turn["sources"])
            elif name == "declined":
                return rec, {"q": turn["q"], "a": "", "sources": []}
    return rec, turn
def main():
    base, items_path, out = sys.argv[1:4]
    workers = int(sys.argv[4]) if len(sys.argv) > 4 else 1
    items = [json.loads(l) for l in open(items_path, encoding="utf-8") if l.strip()]
    msgs = [t.replace("\n", " ") for i in items for t in i["turns"]]
    intents = subprocess.run(["node", os.path.join(HERE, "intents.mjs"), os.path.join(REPO, "static/observatory/lib.js")],
                             input="\n".join(msgs) + "\n", capture_output=True, text=True, check=True).stdout.split("\n")
    starts, k = [], 0
    for i in items:
        starts.append(k); k += len(i["turns"])
    def one(n):
        it, ip = items[n], f"10.{n // 250 % 250}.{n % 250}.{(n // 62500) % 250 + 1}"
        history, recs = [], []
        for t, q in enumerate(it["turns"]):
            rec, turn = ask(base, q, history, ip, intents[starts[n] + t])
            recs.append(rec)
            if turn: history = (history + [turn])[-3:]
        return {"id": it["id"], "set": it["set"], "turns": recs}
    with open(out, "w", encoding="utf-8") as w, ThreadPoolExecutor(workers) as pool:
        for n, r in enumerate(pool.map(one, range(len(items)))):
            w.write(json.dumps(r, ensure_ascii=False) + "\n"); w.flush()
            if n % 100 == 0: print(n, r["id"], [t["end"] for t in r["turns"]], flush=True)
if __name__ == "__main__":
    main()
