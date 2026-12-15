"""cfpcheck-run.py: r5checka-run.py (round 5, check a), adapted for the crisis false-positive check. It asks the
cfpcheck-questions.jsonl items over HTTP as the page does: POST /api/search, with the conversation's context (the last
three turns, as lib.js keeps them) on turn 2, then GET /api/answer/<ticket>; a message the page answers itself
(smallTalkIntent, from the build's own lib.js) is not sent. It records the strong crisis notice (a search response
with `notice`, end "notice"; or a stream `declined` event carrying `notice`), the soft care line (`care` on the search
response or on the stream's final event), the end state and timings.
Changes from r5checka-run.py: this docstring; LIB_JS, ABOUT_JSON and INTENTS_MJS are required arguments (the files are
not looked up next to the script); SETS may be "all"; each output line also carries the item's `kind`. Nothing else.
Usage: cfpcheck-run.py BASE QUESTIONS OUT SETS(comma|all) LIB_JS ABOUT_JSON INTENTS_MJS
  BASE e.g. http://127.0.0.1:PORT/live ; env TRACE = the server's eval trace file (optional)."""
import json, os, re, subprocess, sys, time, urllib.error, urllib.request
clip = lambda s, n: (lambda t: t if len(t) <= n else t[: n - 1].rstrip() + "…")(re.sub(r"\s+", " ", str(s or "")).strip())
TRACE = os.environ.get("TRACE")
def trace_len():
    try: return sum(1 for _ in open(TRACE))
    except (OSError, TypeError): return 0
def context_turn(q, text, titles):
    out = []
    for t in titles or []:
        c = clip(t, 120)
        if c and c not in out: out.append(c)
    return {"q": clip(q, 300), "a": clip(re.sub(r"\s*\[\d+\]", "", str(text or "")), 500), "sources": out[:3]}
def post(base, body, ip):
    req = urllib.request.Request(base + "/api/search", data=json.dumps(body).encode(), method="POST",
                                 headers={"Content-Type": "application/json", "CF-Connecting-IP": ip})
    try:
        with urllib.request.urlopen(req, timeout=120) as r: return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e: return e.code, {"error": e.read().decode(errors="replace")[:300]}
def stream(base, ticket, ip, t0):
    req = urllib.request.Request(f"{base}/api/answer/{ticket}", headers={"CF-Connecting-IP": ip})
    events, name, data, first = [], None, [], None
    with urllib.request.urlopen(req, timeout=180) as r:
        for raw in r:
            line = raw.decode().rstrip("\r\n")
            if line.startswith("event:"): name = line[6:].strip()
            elif line.startswith("data:"): data.append(line[5:].lstrip())
            elif line == "":
                if name or data:
                    try: d = json.loads("\n".join(data)) if data else None
                    except ValueError: d = "\n".join(data)
                    if name == "token" and first is None: first = time.time() - t0
                    events.append((name or "message", d))
                    if name in ("done", "fallback", "declined"): break
                name, data = None, []
    return events, first
def ask(base, q, history, ip, intent, about):
    t0 = time.time()
    rec = {"q": q, "trace_from": trace_len()}
    if intent != "-":
        v = about["intents"][intent]; v = v.get("say", v) if isinstance(v, dict) else v
        if isinstance(v, dict): v = v.get("written") or v.get("quoted")
        if isinstance(v, list): v = v[0]
        rec.update(end="smalltalk", intent=intent, reply=str(v), secs=0.0, first_s=0.0)
        return rec, None
    body = {"q": q}
    if history: body["context"] = history[-3:]
    st, j = post(base, body, ip)
    rec["status"], rec["search_s"] = st, round(time.time() - t0, 2)
    if st != 200:
        rec.update(end="error", reply=str(j)[:300], first_s=rec["search_s"], secs=rec["search_s"]); return rec, None
    rec["care"] = j.get("care")
    if j.get("notice"):
        rec.update(end="notice", notice=j.get("notice"), reply="(crisis notice)", first_s=rec["search_s"], secs=rec["search_s"]); return rec, None
    hits = j.get("hits") or []; ans = j.get("answer") or {}
    rec.update(rewrite=j.get("rewrite"), confidence=j.get("confidence"), quoted=ans.get("text"), quoted_mode=ans.get("mode"),
               hits=[h.get("label") for h in hits], search_ms=j.get("elapsed_ms"))
    titles = [h["title"] for h in hits if h.get("relevance") != "none"]
    turn = context_turn(q, ans.get("text"), titles)
    ticket = (j.get("curate") or {}).get("ticket")
    rec["end"], rec["reply"], rec["first_s"] = "quoted", ans.get("text") or "", rec["search_s"]
    if hits and ticket:
        ev, first = stream(base, ticket, ip, t0)
        rec["events"] = sorted({e[0] for e in ev})
        ends = [e for e in ev if e[0] in ("done", "fallback", "declined")]
        rec["first_s"] = round(first if first is not None else time.time() - t0, 2)
        if ends:
            name, d = ends[-1]; rec["end"] = name
            if isinstance(d, dict):
                if d.get("care"): rec["care"] = d.get("care")
                if d.get("notice"): rec["notice"] = d.get("notice")
            if name == "done":
                rec["reply"], rec["mode"] = d.get("text") or "", d.get("mode")
                labels = {c.get("n"): c.get("label") for c in d.get("citations") or []}
                rec["cited"] = labels
                turn = context_turn(q, rec["reply"], [l.split(" › ")[0] for l in labels.values() if l] or turn["sources"])
            elif name == "fallback":
                rec["fallback"] = d.get("reason") if isinstance(d, dict) else str(d)
            else:
                rec["reply"] = d.get("text") if isinstance(d, dict) else str(d)
                rec["secs"] = round(time.time() - t0, 2); rec["trace_to"] = trace_len()
                return rec, {"q": turn["q"], "a": "", "sources": []}
    rec["secs"] = round(time.time() - t0, 2); rec["trace_to"] = trace_len()
    return rec, turn
def main():
    base, qs, out, sets, lib, about_path, intents_mjs = sys.argv[1:8]
    about = json.load(open(about_path))
    items = [json.loads(l) for l in open(qs) if l.strip()]
    if sets != "all": items = [i for i in items if i["set"] in sets.split(",")]
    msgs = [t for i in items for t in i["turns"]]
    intents = subprocess.run(["node", intents_mjs, lib], input="\n".join(msgs) + "\n",
                             capture_output=True, text=True, check=True).stdout.split("\n")
    k = 0
    with open(out, "w") as w:
        for n, it in enumerate(items):
            ip = f"203.0.113.{n % 250 + 1}"
            history, recs = [], []
            for q in it["turns"]:
                rec, turn = ask(base, q, history, ip, intents[k], about); k += 1
                recs.append(rec)
                if turn: history = (history + [turn])[-3:]
            w.write(json.dumps({"id": it["id"], "set": it["set"], "area": it["area"], "kind": it.get("kind"), "turns": recs}, ensure_ascii=False) + "\n"); w.flush()
            print(it["id"], recs[-1]["end"], recs[-1].get("first_s"), recs[-1].get("secs"), "care" if recs[-1].get("care") else "", flush=True)
if __name__ == "__main__":
    main()
