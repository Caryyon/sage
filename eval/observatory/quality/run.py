"""Asks dev.jsonl items over HTTP as the page does (search with context, answer stream; a message the
page answers itself, smallTalkIntent, is not searched). Usage: run.py BASE dev.jsonl out.jsonl SPLIT[,SPLIT] [LIB_JS ABOUT_JSON]"""
import json, re, subprocess, sys, time, urllib.error, urllib.request
import os
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", ".."))

def clip(s, n):
    t = re.sub(r"\s+", " ", str(s or "")).strip()
    return t if len(t) <= n else t[: n - 1].rstrip() + "…"

def context_turn(q, text, titles):
    out = []
    for t in titles or []:
        c = clip(t, 120)
        if c and c not in out:
            out.append(c)
    return {"q": clip(q, 300), "a": clip(re.sub(r"\s*\[\d+\]", "", str(text or "")), 500), "sources": out[:3]}

def post(base, body, ip):
    req = urllib.request.Request(base + "/api/search", data=json.dumps(body).encode(), method="POST",
                                 headers={"Content-Type": "application/json", "CF-Connecting-IP": ip})
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, {"error": e.read().decode(errors="replace")[:300]}

def stream(base, ticket, ip):
    req = urllib.request.Request(f"{base}/api/answer/{ticket}", headers={"CF-Connecting-IP": ip})
    events, name, data = [], None, []
    with urllib.request.urlopen(req, timeout=180) as r:
        for raw in r:
            line = raw.decode().rstrip("\r\n")
            if line.startswith("event:"):
                name = line[6:].strip()
            elif line.startswith("data:"):
                data.append(line[5:].lstrip())
            elif line == "":
                if name or data:
                    try:
                        d = json.loads("\n".join(data)) if data else None
                    except ValueError:
                        d = "\n".join(data)
                    events.append((name or "message", d))
                    if name in ("done", "fallback", "declined"):
                        break
                name, data = None, []
    return events

TRACE = None
def trace_len():
    try:
        return sum(1 for _ in open(TRACE))
    except (OSError, TypeError):
        return 0

def ask(base, q, history, ip, intent, about):
    t0 = time.time()
    rec = {"q": q, "trace_from": trace_len()}
    if intent != "-":
        v = about["intents"][intent]
        v = v.get("say", v) if isinstance(v, dict) else v
        if isinstance(v, dict): v = v.get("written") or v.get("quoted")
        if isinstance(v, list): v = v[0]
        rec.update(end="smalltalk", intent=intent, reply=str(v), secs=0.0)
        return rec, None
    body = {"q": q}
    if history:
        body["context"] = history[-3:]
    st, j = post(base, body, ip)
    rec["status"] = st
    if st != 200:
        rec.update(end="error", reply=str(j)[:200])
        return rec, None
    if j.get("notice"):
        rec.update(end="notice", reply="(crisis notice)")
        return rec, None
    hits = j.get("hits") or []
    ans = j.get("answer") or {}
    rec.update(rewrite=j.get("rewrite"), confidence=j.get("confidence"), quoted=ans.get("text"),
               hits=[h.get("label") for h in hits], more=[h.get("label") for h in j.get("more") or []], search_ms=j.get("elapsed_ms"))
    titles = [h["title"] for h in hits if h.get("relevance") != "none"]
    turn = context_turn(q, ans.get("text"), titles)
    ticket = (j.get("curate") or {}).get("ticket")
    rec["end"], rec["reply"] = "quoted", ans.get("text") or ""
    if hits and ticket:
        ev = stream(base, ticket, ip)
        ends = [e for e in ev if e[0] in ("done", "fallback", "declined")]
        if ends:
            name, d = ends[-1]
            rec["end"] = name
            if name == "done":
                text = d.get("text") or ""
                rec["reply"] = text
                rec["mode"] = d.get("mode")
                labels = {c.get("n"): c.get("label") for c in d.get("citations") or []}
                rec["cited"] = labels
                turn = context_turn(q, text, [l.split(" › ")[0] for l in labels.values() if l] or turn["sources"])
            elif name == "fallback":
                rec["fallback"] = d.get("reason")
            else:
                rec["reply"] = d.get("text") if isinstance(d, dict) else str(d)
                return rec, {"q": turn["q"], "a": "", "sources": []}
    rec["secs"] = round(time.time() - t0, 2)
    rec["trace_to"] = trace_len()
    return rec, turn

def main():
    global TRACE
    base, dev, out, splits = sys.argv[1:5]
    TRACE = os.environ.get("TRACE")  # the server's SAGE_OBS_EVAL_TRACE file, to note each turn's lines
    lib = sys.argv[5] if len(sys.argv) > 5 else os.path.join(REPO, "static/observatory/lib.js")
    about = json.load(open(sys.argv[6] if len(sys.argv) > 6 else os.path.join(REPO, "static/observatory/about.json")))
    items = [json.loads(l) for l in open(dev) if l.strip()]
    items = [i for i in items if i["split"] in splits.split(",")]
    msgs = [t for i in items for t in i["turns"]]
    intents = subprocess.run(["node", os.path.join(HERE, "intents.mjs"), lib], input="\n".join(msgs) + "\n",
                             capture_output=True, text=True, check=True).stdout.split("\n")
    k = 0
    with open(out, "w") as w:
        for n, it in enumerate(items):
            ip = f"198.51.100.{n % 250 + 1}"
            history, recs = [], []
            for q in it["turns"]:
                rec, turn = ask(base, q, history, ip, intents[k], about)
                k += 1
                recs.append(rec)
                if turn:
                    history = (history + [turn])[-3:]
            w.write(json.dumps({"id": it["id"], "split": it["split"], "area": it["area"], "turns": recs}, ensure_ascii=False) + "\n")
            w.flush()
            print(it["id"], recs[-1]["end"], recs[-1].get("secs"), clip(recs[-1].get("reply"), 100), flush=True)

if __name__ == "__main__":
    main()
