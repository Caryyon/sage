"""Per-sentence faithfulness of written answers, judged by an Ollama model against the passages the
writer read (from the evaluation trace). Usage: faith.py RESULTS.jsonl TRACE.jsonl OUT.jsonl MODEL
The runner records each turn's trace line range (trace_from/trace_to)."""
import json, re, sys, urllib.request
res, trace, out, model = sys.argv[1:5]
T = [json.loads(l) for l in open(trace)]
SYS = ("You are a strict fact checker. You get numbered passages and numbered sentences from an answer that cites them. "
       "For each sentence, decide whether everything it claims is stated by the passages it cites (or, if it cites none, by any passage). "
       "Lead-ins like 'From what I've read in X' and apologies need no support. Paraphrase is fine; added facts, names, numbers, "
       "reasons or wrong attributions are not. Reply with one line per sentence: the number, a colon, yes or no.")
def ask(passages, sents):
    p = "\n\n".join(f"[{i+1}] {l}\n{t}" for i, (l, t) in enumerate(passages))
    s = "\n".join(f"{i+1}. {x}" for i, x in enumerate(sents))
    body = {"model": model, "stream": False, "think": False, "keep_alive": "5m", "options": {"temperature": 0, "num_ctx": 8192, "num_predict": 8 * len(sents) + 16},
            "messages": [{"role": "system", "content": SYS}, {"role": "user", "content": f"Passages:\n\n{p}\n\nSentences:\n{s}\n\nOne line per sentence, like 1: yes"}]}
    r = urllib.request.urlopen(urllib.request.Request("http://localhost:11434/api/chat", json.dumps(body).encode(), {"Content-Type": "application/json"}), timeout=300)
    txt = json.loads(r.read())["message"]["content"]
    v = {}
    for line in txt.splitlines():
        m = re.match(r"\s*(\d+)\s*[:.)-]\s*(yes|no)", line, re.I)
        if m: v[int(m.group(1))] = m.group(2).lower() == "yes"
    return [v.get(i + 1) for i in range(len(sents))]
def split(text):
    text = re.sub(r"\n+", " ", text)
    return [x.strip() for x in re.split(r"(?<=[.!?…])(?:\s*\[[\d,\]\[ ]+\])?\s+(?=[A-Z\"'(])", text) if x.strip()]
with open(out, "w") as w:
    for line in open(res):
        r = json.loads(line)
        for k, t in enumerate(r["turns"]):
            if t.get("end") != "done" or t.get("mode") == "abstained":
                continue
            srcs = [x for x in T[t.get("trace_from", 0):t.get("trace_to", 0)] if x["t"] == "sources"]
            if not srcs:
                continue
            sents = split(t["reply"])
            verdicts = ask(srcs[-1]["sources"], sents)
            w.write(json.dumps({"id": r["id"], "turn": k, "sentences": sents, "supported": verdicts}) + "\n")
            print(r["id"], k, "".join("y" if v else ("n" if v is False else "?") for v in verdicts), flush=True)
