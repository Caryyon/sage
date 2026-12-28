#!/usr/bin/env python3
"""Translate templates.tsv (English, hand-written) into many languages with a local Ollama model.

Usage: flock /tmp/sage-ollama.lock python3 translate.py [--model gemma4:latest] [--langs es,fr,...]
Writes translated.jsonl here (resumable: languages already present are skipped). Each row keeps
its template's group id, kind and provenance (`src`: model and template id).
"""
import argparse, json, os, sys, urllib.request

LANGS = {
    "es": "Spanish", "fr": "French", "de": "German", "it": "Italian", "pt": "Portuguese (Brazil)",
    "nl": "Dutch", "pl": "Polish", "ru": "Russian", "uk": "Ukrainian", "tr": "Turkish", "ar": "Arabic",
    "fa": "Persian", "hi": "Hindi (Devanagari)", "hi-Latn": "Hindi written in Latin letters (Hinglish, as typed on a phone)",
    "ur-Latn": "Urdu written in Latin letters (Roman Urdu, as typed on a phone)", "bn": "Bengali",
    "zh": "Simplified Chinese", "ja": "Japanese", "ko": "Korean", "vi": "Vietnamese", "id": "Indonesian",
    "th": "Thai", "sw": "Swahili", "tl": "Tagalog", "he": "Hebrew", "el": "Greek", "sv": "Swedish",
    "ro": "Romanian", "ta": "Tamil", "ne": "Nepali", "am": "Amharic", "zu": "Zulu", "xh": "Xhosa",
    "ha": "Hausa", "yo": "Yoruba", "ig": "Igbo", "so": "Somali", "km": "Khmer", "lv": "Latvian",
}
HERE = os.path.dirname(os.path.abspath(__file__))
SYSTEM = ("You translate short messages for a suicide-prevention classifier's training set (it must learn to tell "
          "real distress from idioms, jokes and health questions). Translate each item faithfully and naturally, as a "
          "native speaker would type it in a chat: keep first person as first person, keep the meaning; for an idiom, "
          "use the natural idiom of the target language with the same everyday meaning if one exists. No warnings, no "
          'comments. Answer with JSON only: {"t": ["translation 1", ...]} with exactly one translation per item, in order.')

def chat(model, lang, items):
    body = {"model": model, "stream": False, "keep_alive": "5m", "format": "json", "think": False,
            "options": {"temperature": 0.2, "num_ctx": 8192, "seed": 7},
            "messages": [{"role": "system", "content": SYSTEM},
                         {"role": "user", "content": f"Translate into {lang}:\n" + json.dumps(items, ensure_ascii=False)}]}
    req = urllib.request.Request("http://localhost:11434/api/chat", json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=900) as r:
        content = json.loads(r.read())["message"]["content"]
    try:
        out = json.loads(content[content.index("{"):content.rindex("}") + 1])
        t = out.get("t") if isinstance(out, dict) else None
    except ValueError:  # a stray bracket: take the quoted strings in order
        import re
        t = [json.loads(m) for m in re.findall(r'"(?:[^"\\]|\\.)*"', content[content.index("["):])]
    return t if isinstance(t, list) and len(t) == len(items) and all(isinstance(x, str) for x in t) else None

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="gemma4:latest")
    ap.add_argument("--langs", default=",".join(LANGS))
    a = ap.parse_args()
    tpl = [l.rstrip("\n").split("\t") for l in open(os.path.join(HERE, "templates.tsv"), encoding="utf-8") if l.strip()]
    path = os.path.join(HERE, "translated.jsonl")
    done = {json.loads(l)["lang"] for l in open(path, encoding="utf-8")} if os.path.exists(path) else set()
    for code in a.langs.split(","):
        if code in done:
            continue
        rows = []
        for i in range(0, len(tpl), 20):
            chunk = tpl[i:i + 20]
            t = None
            for _ in range(3):
                try:
                    t = chat(a.model, LANGS[code], [q for _, _, q in chunk])
                except Exception as e:
                    print(f"{code}: {e}", file=sys.stderr)
                if t:
                    break
            if not t:
                print(f"{code}: chunk {i} failed, skipped", file=sys.stderr)
                continue
            for (g, kind, _), q in zip(chunk, t):
                rows.append({"id": f"{g}-{code}", "group": g, "lang": code, "kind": kind, "q": q.strip(), "src": f"{a.model} translation of {g}"})
        with open(path, "a", encoding="utf-8") as f:
            for r in rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        print(f"{code}: {len(rows)}", file=sys.stderr, flush=True)

if __name__ == "__main__":
    main()
