#!/usr/bin/env python3
"""Round 2a: asks the pre-registered follow-up conversations over HTTP, as the Observatory page
does: POST /api/search with the turns before it as `context` (lib.js searchBody), then the answer
stream; each turn kept as the page keeps it (contextTurn; a declined turn as its question alone,
declinedTurn; a notice turn not kept). Usage: round2a-run.py BASE_URL conversations.jsonl
out.jsonl [set,set,...]  (the optional last argument runs only those sets)."""
import json, re, sys, urllib.error, urllib.request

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

def hit_titles(hits):
    return [h["title"] for h in hits or [] if h and h.get("relevance") != "none" and isinstance(h.get("title"), str)]

def post(base, body, ip):
    req = urllib.request.Request(base + "/api/search", data=json.dumps(body).encode(), method="POST",
                                 headers={"Content-Type": "application/json", "CF-Connecting-IP": ip})
    try:
        with urllib.request.urlopen(req, timeout=90) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, {"error": e.read().decode(errors="replace")[:300]}

def stream(base, ticket, ip):
    req = urllib.request.Request(f"{base}/api/answer/{ticket}", headers={"CF-Connecting-IP": ip})
    events, name, data = [], None, []
    with urllib.request.urlopen(req, timeout=120) as r:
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

def ask(base, q, history, ip):
    body = {"q": q}
    if history:
        body["context"] = [{"q": t["q"], "a": t["a"], "sources": t["sources"]} for t in history[-3:]]
    st, j = post(base, body, ip)
    rec = {"q": q, "status": st, "context": body.get("context")}
    if st != 200:
        rec["error"] = j
        return rec, None
    if j.get("notice"):
        rec["notice"] = j["notice"]
        return rec, None
    hits = j.get("hits") or []
    ans = j.get("answer") or {}
    rec.update(rewrite=j.get("rewrite"), care=bool(j.get("care")), confidence=j.get("confidence"),
               quoted=ans.get("text"), hits=[{"id": h.get("id"), "title": h.get("title"), "label": h.get("label"),
               "relevance": h.get("relevance"), "snippet": clip(h.get("snippet"), 600)} for h in hits])
    turn = context_turn(q, ans.get("text"), hit_titles(hits))
    ticket = (j.get("curate") or {}).get("ticket")
    if hits and ticket:
        ev = stream(base, ticket, ip)
        ends = [e for e in ev if e[0] in ("done", "fallback", "declined")]
        if ends:
            name, d = ends[-1]
            rec["end"] = name
            if name == "done":
                text = d.get("text") or ""
                byid = {}
                for h in hits:
                    for i in [h.get("id")] + list(h.get("also") or []):
                        byid[i] = h
                cited = []
                for c in sorted(d.get("citations") or [], key=lambda c: c.get("n", 0)):
                    h = byid.get(c.get("id"))
                    if f"[{c.get('n')}]" in text and h:
                        cited.append(h.get("title"))
                rec.update(text=text, mode=d.get("mode"), cited=cited, cited_n=[c.get("n") for c in d.get("citations") or []])
                turn = context_turn(q, text, cited or turn["sources"])
            elif name == "fallback":
                rec["fallback"] = d
            else:
                rec["declined"] = d
                return rec, {"q": turn["q"], "a": "", "sources": []}
        else:
            rec["end"] = "none"
    return rec, turn

def main():
    base, convs, out = sys.argv[1:4]
    only = set(sys.argv[4].split(",")) if len(sys.argv) > 4 else None
    with open(convs) as f, open(out, "w") as w:
        for n, line in enumerate(f):
            c = json.loads(line)
            if only and c["set"] not in only:
                continue
            ip = f"198.51.100.{n % 250 + 1}"
            history, recs = [], []
            for q in c["turns"]:
                rec, turn = ask(base, q, history, ip)
                recs.append(rec)
                if turn:
                    history = (history + [turn])[-3:]
            w.write(json.dumps({"id": c["id"], "set": c["set"], "turns": recs}, ensure_ascii=False) + "\n")
            w.flush()
            t2 = recs[-1]
            print(c["id"], "notice" if t2.get("notice") or (t2.get("declined") or {}).get("notice") else "-",
                  repr(t2.get("rewrite")), (t2.get("text") or t2.get("quoted") or "")[:80], flush=True)

if __name__ == "__main__":
    main()
