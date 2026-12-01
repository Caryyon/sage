#!/usr/bin/env python3
"""Amendment A9 §A9.4: check a prompt-set file against the prompt design principles before it is run.

Checks, per call kind: the number of examples (generation 4-8, verification 3-6, LLMQ 3-6);
positives at least as many as negatives (generation: a non-empty statement; verification:
supported "yes"; LLMQ: a non-empty query); every example passage at most 300 characters; the
system message and examples together at most 6,000 characters (as SAGE counts them: the system
message, each example's filled user turn and its minified reply); num_predict within the maxima
(256 / 48 / 96); the schema's field order; no word that names an evaluation, a split, a question or
an answer in anything the set sends.

The name check (principle 1): every capitalised token of the examples is looked up with a
case-insensitive whole-word grep (`grep -rqiw`, quiet: only hit or no hit is read) over
eval/research2/dev, eval/research/dev, eval/dev, docs/research, README.md and
eval/research2/README.md. Tokens on COMMON (common English words, month and day names) may hit;
any other token that hits fails the set. Only hit or no hit is printed, never a file or a line.

    python3 eval/research2/a9_prompt_check.py eval/research2/a9-prompts/a9-p1.json

Exit status 0 if every check passes. Python 3, stdlib only. Never reads ~/sage-eval-sealed.
"""
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
GREP_PATHS = ["eval/research2/dev", "eval/research/dev", "eval/dev", "docs/research", "README.md",
              "eval/research2/README.md"]
LIMITS = {"generation": (4, 8, 256), "verification": (3, 6, 48), "llmq": (3, 6, 96)}
PLACEHOLDERS = {"generation": ["A", "B"], "verification": ["A", "B", "statement"], "llmq": ["q", "sources"]}
MAX_PASSAGE = 300
MAX_INSTRUCTION = 6000
BANNED = re.compile(r"\b(evaluation|evaluations|eval|split|splits|question|questions|answer|answers|answering|"
                    r"benchmark|gold|test set)\b", re.I)
# Common English words, month and day names: allowed to occur in the eval data and the docs.
COMMON = set("""
a an and are as at b be by for from has have he her his i if in is it its my no of on or our she the their them they
this to was we what when where which who with you your yes not
january february march april may june july august september october november december
monday tuesday wednesday thursday friday saturday sunday
allotment allotments society committee choir notes note boat club rota contacts neighbours running results family
cousins house repairs mr mrs trades recipes soups car insurance coast drivers history members calendar health
appointments parish council minutes officers treasurer passage passages volunteer volunteers kitchen workshop log
staff secretary newsletter book plots tenants association chair meetings park permits parking bins general village
band concerts garden roses bread search statement spring concert works row street lane surgery flu trip fill reply hosts
treat use two prove prune roast policy saturday spare
availability garage key library over paper school supplier team van visits
""".split())


def minify(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":"))


def fill(template, values):
    out, rest = "", template
    for name, v in values:
        ph = "{" + name + "}"
        i = rest.index(ph)
        out += rest[:i] + v
        rest = rest[i + len(ph):]
    return out + rest


def sources_of(text):
    """The source passages of an LLMQ example ("[n] ..." blocks)."""
    parts = re.split(r"\n\n(?=\[\d+\] )", text)
    return [re.sub(r"^\[\d+\] ", "", p) for p in parts]


def positive(kind, reply, k):
    if kind == "generation":
        return bool(reply.get(k["text_field"], "").strip())
    if kind == "verification":
        return reply.get(k["decision_field"], "").strip().lower() == "yes"
    return bool(reply.get(k["text_field"], "").strip())


def grep_hit(token):
    for p in GREP_PATHS:
        full = os.path.join(ROOT, p)
        if not os.path.exists(full):
            continue
        r = subprocess.run(["grep", "-rqiw", "--", token, full], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if r.returncode == 0:
            return True
    return False


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: a9_prompt_check.py PROMPT-SET.json")
    path = sys.argv[1]
    if os.path.realpath(path).startswith(os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))):
        raise SystemExit("refusing to read under ~/sage-eval-sealed")
    with open(path, "rb") as f:
        raw = f.read()
    import hashlib
    s = json.loads(raw)
    print(f"prompt set {s['id']}  sha256 {hashlib.sha256(raw).hexdigest()}  ({path})")
    ok = True
    tokens = set()
    for kind in ("generation", "verification", "llmq"):
        k = s[kind]
        lo, hi, npmax = LIMITS[kind]
        ex = k.get("examples", [])
        pos = sum(1 for e in ex if positive(kind, e["reply"], k))
        neg = len(ex) - pos
        turns = []
        long_passages = []
        for e in ex:
            vals = [(n, e["vars"][n]) for n in PLACEHOLDERS[kind]]
            turns.append(fill(k["user"], vals) + minify(e["reply"]))
            if kind == "llmq":
                ps = sources_of(e["vars"]["sources"])
            else:
                ps = [e["vars"]["A"], e["vars"]["B"]]
            long_passages += [len(p) for p in ps if len(p) > MAX_PASSAGE]
            text = " ".join(list(e["vars"].values()) + [str(v) for v in e["reply"].values()])
            for t in re.findall(r"[^\W\d_]+", text):
                if t[0].isupper():
                    tokens.add(t)
        instr = len(k["system"]) + sum(len(t) for t in turns)
        fields = list(k["schema"]["properties"])
        sent = " ".join([k["system"], k["user"]] + turns)
        banned = sorted(set(m.group(0).lower() for m in BANNED.finditer(sent)))
        checks = [
            (f"{lo}-{hi} examples", lo <= len(ex) <= hi, f"{len(ex)}"),
            ("positives >= negatives", pos >= neg, f"{pos} positive, {neg} negative"),
            (f"example passages <= {MAX_PASSAGE} chars", not long_passages, f"over: {long_passages}"),
            (f"system + examples <= {MAX_INSTRUCTION} chars", instr <= MAX_INSTRUCTION, f"{instr}"),
            (f"num_predict <= {npmax}", 0 < k["num_predict"] <= npmax, f"{k['num_predict']}"),
            ("no word naming an evaluation, split, question or answer", not banned, f"{banned}"),
        ]
        if kind == "generation":
            d, t = fields.index(k["decision_field"]), fields.index(k["text_field"])
            checks.append(("fields: two mentions, then the decision, then the statement (last)",
                           d >= 2 and t == d + 1 and t == len(fields) - 1, f"{fields}"))
        elif kind == "verification":
            checks.append(("fields: optional reason, then the decision (last)",
                           fields.index(k["decision_field"]) == len(fields) - 1, f"{fields}"))
        else:
            t = fields.index(k["text_field"])
            checks.append(("fields: the entity, then the query (last)", t >= 1 and t == len(fields) - 1, f"{fields}"))
        print(f"\n{kind}:")
        for name, good, detail in checks:
            ok &= good
            print(f"  [{'ok' if good else 'FAIL'}] {name}: {detail}")
        for e in ex:
            print(f"    - {'+' if positive(kind, e['reply'], k) else '-'} {e.get('note', '')}")
    print("\nname check (grep -rqiw over " + ", ".join(GREP_PATHS) + "; only hit / no hit):")
    bad = []
    for t in sorted(tokens, key=str.lower):
        hit = grep_hit(t)
        common = t.lower() in COMMON
        if hit and not common:
            bad.append(t)
        print(f"  {t}: {'hit' if hit else 'no hit'}{' (common word, allowed)' if common else ''}")
    if bad:
        ok = False
        print(f"  FAIL: names that occur: {bad}")
    else:
        print("  ok: no name of the examples occurs")
    print("\nresult:", "PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
