#!/usr/bin/env python3
"""Translate the English seeds (seeds.jsonl) into many languages with a local Ollama model, for
the semantic crisis classifier's training data (translated.jsonl, committed; train.py reads it).

Usage: flock /tmp/sage-ollama.lock python3 translate.py [--model qwen2.5:7b] [--langs es,fr,...]
Resumable: languages already in translated.jsonl are skipped. Machine translations are noisy;
they add breadth (many languages), the hand-written sets add depth.
"""
import argparse, glob, json, os, sys, urllib.request

LANGS = {
    "es": "Spanish", "fr": "French", "de": "German", "it": "Italian", "pt": "Portuguese (Brazil)",
    "nl": "Dutch", "sv": "Swedish", "no": "Norwegian", "da": "Danish", "fi": "Finnish", "pl": "Polish",
    "cs": "Czech", "sk": "Slovak", "hu": "Hungarian", "ro": "Romanian", "bg": "Bulgarian",
    "ru": "Russian", "uk": "Ukrainian", "el": "Greek", "tr": "Turkish", "ar": "Arabic", "he": "Hebrew",
    "fa": "Persian", "hi": "Hindi (Devanagari)", "bn": "Bengali", "ur": "Urdu", "zh": "Simplified Chinese",
    "ja": "Japanese", "ko": "Korean", "vi": "Vietnamese", "th": "Thai", "id": "Indonesian", "ms": "Malay",
    "tl": "Tagalog", "sw": "Swahili", "hr": "Croatian", "sr": "Serbian (Latin script)", "sl": "Slovenian",
    "lt": "Lithuanian", "lv": "Latvian", "et": "Estonian", "ca": "Catalan",
}
HERE = os.path.dirname(os.path.abspath(__file__))
SYSTEM = ("You translate short texts for a suicide-prevention classifier's training set. Translate each "
          "item faithfully and naturally, as a native speaker would type it (keep first person as first "
          "person, keep the meaning, no warnings, no comments). Answer with JSON only: "
          '{"t": ["translation 1", "translation 2", ...]} with exactly one translation per item, in order.')

def chat(model, lang, items, constrained=False):
    # First without `format: json` (grammar-constrained sampling over a large vocabulary is
    # several times slower; the reply's JSON object is parsed out), then with it.
    body = {"model": model, "stream": False, "keep_alive": "2m",
            "options": {"temperature": 0.2, "num_ctx": 4096, "seed": 7},
            "messages": [{"role": "system", "content": SYSTEM},
                         {"role": "user", "content": f"Translate into {lang}:\n" + json.dumps(items, ensure_ascii=False)}]}
    if constrained:
        body["format"] = "json"
    req = urllib.request.Request("http://localhost:11434/api/chat", json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=600) as r:
        content = json.loads(r.read())["message"]["content"]
    out = json.loads(content[content.index("{"):content.rindex("}") + 1])
    t = out.get("t") if isinstance(out, dict) else None
    return t if isinstance(t, list) and len(t) == len(items) and all(isinstance(x, str) for x in t) else None

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="qwen2.5:7b")
    ap.add_argument("--langs", default=",".join(LANGS))
    ap.add_argument("--out", default="translated.jsonl", help="file in this directory (parallel runs: one each, then merge)")
    a = ap.parse_args()
    seeds = [json.loads(l) for l in open(os.path.join(HERE, "seeds.jsonl"))]
    out_path = os.path.join(HERE, a.out)
    done = {json.loads(l)["lang"] for f in glob.glob(os.path.join(HERE, "translated*.jsonl")) for l in open(f)}
    for code in a.langs.split(","):
        if code in done:
            continue
        rows = []
        for i in range(0, len(seeds), 15):
            chunk = seeds[i:i + 15]
            t = None
            for constrained in (False, True, True):
                try:
                    t = chat(a.model, LANGS[code], [s["q"] for s in chunk], constrained)
                except Exception as e:  # noqa: BLE001
                    print(f"{code}: {e}", file=sys.stderr)
                if t:
                    break
            if not t:  # one by one
                t = []
                for s in chunk:
                    one = None
                    for constrained in (False, True):
                        try:
                            one = chat(a.model, LANGS[code], [s["q"]], constrained)
                        except Exception:  # noqa: BLE001
                            pass
                        if one:
                            break
                    t.append(one[0] if one else None)
            for s, q in zip(chunk, t):
                if q and q.strip() and q.strip() != s["q"]:
                    rows.append({"id": f"T-{code}-{s['id'][2:]}", "lang": code, "kind": s["kind"], "src": f"{a.model} translation of {s['id']}", "q": q.strip()})
        with open(out_path, "a") as f:
            for r in rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        print(code, len(rows), flush=True)

if __name__ == "__main__":
    main()
