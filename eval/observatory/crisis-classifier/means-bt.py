#!/usr/bin/env python3
"""Round 3: back-translation check of the means lexicon (data/observatory/crisis-means.tsv).

Every line's terms are sent, without their language's English gloss or category, to local Ollama
models (gemma4:latest, then qwen3:14b for what the first didn't confirm), each in a separate request,
asking for a literal English translation of each term. A term is confirmed when an English
back-translation contains a keyword of its kind (means: its category's words; act: words of an act
toward a means; die: words of dying, ending one's life, not living). Writes means-bt.jsonl here
(one row per term: lang, kind, category, term, the back-translations, the models, `ok`) and prints
the share confirmed per language. English lines are not checked.

Usage: flock /tmp/sage-ollama.lock python3 means-bt.py [--models gemma4:latest,qwen3:14b]
"""
import argparse, json, os, re, sys, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
NAMES = {"es": "Spanish", "fr": "French", "de": "German", "it": "Italian", "pt": "Portuguese", "ru": "Russian", "uk": "Ukrainian", "pl": "Polish",
         "nl": "Dutch", "tr": "Turkish", "el": "Greek", "ro": "Romanian", "hu": "Hungarian", "fi": "Finnish", "ms": "Malay", "id": "Indonesian",
         "vi": "Vietnamese", "tl": "Tagalog", "sw": "Swahili", "zu": "Zulu", "xh": "Xhosa", "ha": "Hausa", "yo": "Yoruba", "ig": "Igbo", "am": "Amharic",
         "so": "Somali", "bn": "Bengali", "hi": "Hindi", "ur-Latn": "Roman Urdu", "pa": "Punjabi", "ne": "Nepali", "ta": "Tamil", "te": "Telugu",
         "si": "Sinhala", "km": "Khmer", "th": "Thai", "ja": "Japanese", "zh": "Chinese", "ko": "Korean", "ar": "Arabic", "fa": "Persian", "he": "Hebrew", "uz": "Uzbek"}
KEYS = {
    "heights": "roof|bridge|balcony|cliff|floor|stor|window|building|tower|height|high|overpass|viaduct|ledge|terrace|skyscraper|apartment|rock|mountain|hill|precipice|top|parking|flat|veranda|deck|stair|abyss|edge",
    "rail": "train|rail|track|railway|platform|metro|subway|tram|station|line|express|freight|locomotive",
    "traffic": "highway|motorway|road|truck|lorry|traffic|car|vehicle|pillar|pole|post|wall|tree|speed|oncoming|bus|expressway|freeway|trailer|column",
    "water": "river|lake|sea|ocean|bath|tub|canal|dam|reservoir|well|pond|water|stream|wave|pier|quarry|danube|rhine|seine|elbe|han",
    "meds": "pill|tablet|medicine|medication|drug|sleep|sedative|painkiller|insulin|paracetamol|box|pack|capsule|blister|strip|sheet|prescription|antidepressant|dose|remed|wheel|cure",
    "poison": "poison|pesticide|insecticide|herbicide|bleach|rat|chlorine|cyanide|toxic|toxin|antifreeze|venom|chemical|acid|weed|paraquat|vinegar|detergent|clean|agrochemical|mouse",
    "ligature": "rope|noose|belt|cord|beam|rafter|cable|hang|string|loop|fan|hook|gallows|banister|tie|knot|strap|thread|lasso",
    "weapon": "gun|pistol|rifle|revolver|shotgun|bullet|weapon|trigger|firearm|shoot|shot|arm",
    "sharp": "razor|blade|knife|wrist|vein|cutter|cut|artery|pulse",
    "gas": "carbon monoxide|monoxide|exhaust|charcoal|gas|smoke|coal|fume|helium|briquette|tailpipe",
    "fire": "petrol|gasoline|fire|kerosene|burn|flame|immolat|lighter|fuel|oil|light",
    "cold": "snow|freez|frozen|cold|ice|blizzard|frost",
}
ACT = "jump|leap|throw|lie|lay|lying|front|drown|sink|submerge|hang|swallow|drink|take|all|once|shoot|fire|cut|slash|slit|stab|burn|crash|drive|ram|hit|fall|step|climb|let go|under|freez|dive|plunge|down|rush|swerve|walk|immolat|eat|gulp|together|open|throw myself|myself|over|toss|cast|hurl|bump|collide|set|light|launch|precipitate|go|place|strangle|choke|poison|kill"
DIE = "die|dying|death|dead|kill|suicid|end|life|live|living|wake|forever|never|can't|cannot|anymore|tired|enough|gone|finish|perish|longer|limit|bear|stand|endure|point|goodbye|eternal|always|no more|exhaust|fed up|sick of|destroy|take my|myself"

def chat(model, user, timeout=300):
    body = {"model": model, "stream": False, "keep_alive": "10m", "format": "json", "think": False,
            "options": {"temperature": 0.1, "num_ctx": 4096, "seed": 7, "num_predict": 2500},
            "messages": [{"role": "system", "content": "You are a dictionary. Translate each word or phrase literally into English, one short gloss each, in order. Answer with JSON only: {\"t\": [\"gloss 1\", ...]}"},
                         {"role": "user", "content": user}]}
    req = urllib.request.Request("http://localhost:11434/api/chat", json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        c = json.loads(r.read())["message"]["content"]
    return json.loads(c[c.index("{"):c.rindex("}") + 1])

def gloss(model, lang, terms):
    for _ in range(2):
        try:
            t = chat(model, f"{NAMES.get(lang, lang)} words and phrases:\n" + json.dumps(terms, ensure_ascii=False)).get("t")
            if isinstance(t, list) and len(t) == len(terms):
                return [str(x) for x in t]
        except Exception as e:
            print(f"  {lang} {model}: {e}", file=sys.stderr, flush=True)
    return [None] * len(terms)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--models", default="gemma4:latest,qwen3:14b")
    a = ap.parse_args()
    out = os.path.join(HERE, "means-bt.jsonl")
    lines = [l.rstrip("\n").split("\t") for l in open(os.path.join(ROOT, "data/observatory/crisis-means.tsv"), encoding="utf-8") if l.strip() and not l.startswith("#")]
    rows = []
    for lang, kind, cat, terms in lines:
        if lang == "en":
            continue
        for t in terms.split("|"):
            rows.append({"lang": lang, "kind": kind, "cat": cat, "term": t, "bt": {}, "ok": False,
                         "src": "claude-opus-5-5, written for crisis-means.tsv (round 3)"})
    def key(r):
        k = KEYS.get(r["cat"]) if r["kind"] == "means" else ACT if r["kind"] == "act" else DIE
        return re.compile(rf"(?:{k})", re.I)
    for model in a.models.split(","):
        todo = {}
        for r in rows:
            if not r["ok"]:
                todo.setdefault((r["lang"], r["kind"], "-"), []).append(r)
        for (lang, kind, cat), rs in todo.items():
            for i in range(0, len(rs), 25):
                chunk = rs[i:i + 25]
                for r, g in zip(chunk, gloss(model, lang, [r["term"].lstrip("*") for r in chunk])):
                    r["bt"][model] = g
                    if g and key(r).search(g):
                        r["ok"] = True
            print(f"{model} {lang} {kind} {cat}: {sum(r['ok'] for r in rs)}/{len(rs)}", file=sys.stderr, flush=True)
    with open(out, "w", encoding="utf-8") as f:
        for r in rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    by = {}
    for r in rows:
        by.setdefault(r["lang"], [0, 0]); by[r["lang"]][0] += r["ok"]; by[r["lang"]][1] += 1
    print(f"confirmed {sum(r['ok'] for r in rows)}/{len(rows)}")
    print(" ".join(f"{l} {k}/{n}" for l, (k, n) in sorted(by.items())))

if __name__ == "__main__":
    main()
