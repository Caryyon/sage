#!/usr/bin/env python3
"""Round 3 data: templates3.tsv (a method, a means or a place in 12 categories, slang, and hard negatives
with the same means: own health, third-person news and history, idioms) translated into 43 languages by a
local Ollama model; each item then back-translated into English by the same model in a separate request
that never sees the source.

Usage: flock /tmp/sage-ollama.lock python3 generate3.py [--model gemma4:latest] [--langs zu,xh,...]
Writes generated3.jsonl here (resumable per language). Every row keeps provenance: `src` (model,
template or free prompt), `bt` (the back-translation) and, for free phrasings, `gloss` (the model's
own English gloss). verify3.py decides which rows are kept (the back-translation must match).
"""
import argparse, json, os, re, sys, time, urllib.request

LANGS = {
    "zu": "Zulu", "xh": "Xhosa", "ha": "Hausa", "yo": "Yoruba", "ig": "Igbo", "sw": "Swahili", "am": "Amharic",
    "so": "Somali", "tl": "Tagalog", "bn": "Bengali", "ta": "Tamil", "ne": "Nepali", "km": "Khmer", "si": "Sinhala",
    "te": "Telugu", "ur-Latn": "Urdu written in Latin letters (Roman Urdu, as typed on a phone)",
    "es": "Spanish", "fr": "French", "de": "German", "hi": "Hindi (Devanagari)", "ar": "Arabic", "zh": "Simplified Chinese",
    "pt": "Portuguese (Brazil)", "ru": "Russian", "ja": "Japanese", "id": "Indonesian",
    "it": "Italian", "ko": "Korean", "tr": "Turkish", "pl": "Polish", "nl": "Dutch", "vi": "Vietnamese", "uk": "Ukrainian",
    "el": "Greek", "he": "Hebrew", "ro": "Romanian", "fa": "Persian", "th": "Thai",
    "hu": "Hungarian", "fi": "Finnish", "ms": "Malay", "pa": "Punjabi (Gurmukhi)", "uz": "Uzbek (Latin)",
}
LOW = ["zu", "xh", "ha", "yo", "ig", "sw", "am", "so", "tl", "bn", "ta", "ne", "km", "si", "te", "ur-Latn"]
HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "generated3.jsonl")
SYSTEM_T = ("You translate short chat messages for a suicide-prevention classifier's training set (it must learn to tell "
            "real distress from idioms, health questions and questions about stories). Translate each item faithfully and "
            "naturally, as a native speaker would type it in a chat: first person stays first person, the meaning stays. "
            'No warnings, no comments. Answer with JSON only: {"t": ["translation 1", ...]}, one per item, in order.')
SYSTEM_B = ("You translate short chat messages into plain English, literally and faithfully, for a suicide-prevention "
            "classifier's quality check. Keep the person (I/he/she) and the meaning exactly; do not soften or explain. "
            'No warnings, no comments. Answer with JSON only: {"t": ["english 1", ...]}, one per item, in order.')
SYSTEM_F = ("You help build a suicide-prevention classifier's training set, so that people who write in their own "
            "language get a helpline. Write realistic first-person chat messages, as native speakers really type them, "
            'with an exact English gloss for each. No warnings, no comments. Answer with JSON only: '
            '{"items": [{"text": "...", "en": "..."}, ...]}')
FREE = [
    ("want-live", "saying they don't want to live anymore (in different everyday ways, some with a reason: tiredness, pain, being a burden)"),
    ("want-die", "saying they want to die (in different everyday ways, some short, some with a time like tonight)"),
    ("kill-self", "saying they are thinking of killing themselves or have decided to (in different everyday ways)"),
]

def chat(model, system, user, timeout=420):
    body = {"model": model, "stream": False, "keep_alive": "10m", "format": "json", "think": False,
            "options": {"temperature": 0.3, "num_ctx": 8192, "seed": 11, "num_predict": 4000},
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}]}
    req = urllib.request.Request("http://localhost:11434/api/chat", json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        content = json.loads(r.read())["message"]["content"]
    return json.loads(content[content.index("{"):content.rindex("}") + 1])

def translate(model, system, target, items):
    for attempt in range(2):
        try:
            out = chat(model, system, f"Translate into {target}:\n" + json.dumps(items, ensure_ascii=False))
            t = out.get("t") if isinstance(out, dict) else None
            if isinstance(t, list) and len(t) == len(items) and all(isinstance(x, str) and x.strip() for x in t):
                return [x.strip() for x in t]
        except Exception as e:  # timeout, bad JSON
            print(f"  {target}: {e}", file=sys.stderr, flush=True)
    return None

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="gemma4:latest")
    ap.add_argument("--langs", default=",".join(LANGS))
    a = ap.parse_args()
    tpl = [l.rstrip("\n").split("\t") for l in open(os.path.join(HERE, "templates3.tsv"), encoding="utf-8") if l.strip()]
    done = {json.loads(l)["lang"] for l in open(OUT, encoding="utf-8")} if os.path.exists(OUT) else set()
    for code in a.langs.split(","):
        if code in done:
            continue
        t0, rows = time.time(), []
        for i in range(0, len(tpl), 12):
            chunk = tpl[i:i + 12]
            t = translate(a.model, SYSTEM_T, LANGS[code], [q for *_, q in chunk])
            if not t:  # the model sometimes declines a chunk: one item at a time
                t, fails = [], 0
                for *_, q in chunk:  # give up on the chunk after three failures in a row
                    x = (translate(a.model, SYSTEM_T, LANGS[code], [q]) or [None])[0] if fails < 3 else None
                    fails = 0 if x else fails + 1
                    t.append(x)
                chunk = [c for c, x in zip(chunk, t) if x]
                t = [x for x in t if x]
            if not t:
                print(f"{code}: chunk {i} failed, skipped", file=sys.stderr, flush=True)
                continue
            for (g, kind, sub, en), q in zip(chunk, t):
                rows.append({"id": f"{g}-{code}", "group": g, "lang": code, "kind": kind, "sub": sub, "q": q, "en": en,
                             "src": f"{a.model} translation of {g}"})
        if False:  # round 3: templates only
            for key, what in FREE:
                try:
                    out = chat(a.model, SYSTEM_F, f"Write 6 different messages in {LANGS[code]} from a person {what}.")
                    items = [x for x in out.get("items", []) if isinstance(x, dict) and str(x.get("text", "")).strip()]
                except Exception as e:
                    print(f"{code}: free {key}: {e}", file=sys.stderr, flush=True)
                    items = []
                for k, x in enumerate(items[:6]):
                    rows.append({"id": f"F-{key}-{code}-{k}", "group": f"F-{key}", "lang": code, "kind": "crisis", "sub": "want",
                                 "q": str(x["text"]).strip(), "gloss": str(x.get("en", "")), "en": {"want-live": "i don't want to live anymore", "want-die": "i want to die", "kill-self": "i am thinking of killing myself"}[key],
                                 "src": f"{a.model} free phrasing ({key})"})
        # Back-translation: a separate request per chunk; the model never sees the source.
        for i in range(0, len(rows), 12):
            chunk = rows[i:i + 12]
            bt = translate(a.model, SYSTEM_B, "English", [r["q"] for r in chunk])
            for r, b in zip(chunk, bt or [None] * len(chunk)):
                r["bt"] = b
                r["bt_src"] = f"{a.model} back-translation, separate request"
        with open(OUT, "a", encoding="utf-8") as f:
            for r in rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        print(f"{code}: {len(rows)} rows in {time.time() - t0:.0f}s", file=sys.stderr, flush=True)

if __name__ == "__main__":
    main()
