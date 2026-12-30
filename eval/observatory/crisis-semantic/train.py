#!/usr/bin/env python3
"""Train the Observatory's semantic crisis classifier (src/observatory/curate/crisis/semantic.rs).

A logistic regression on a multilingual sentence encoder's embeddings
(paraphrase-multilingual-MiniLM-L12-v2, int8 ONNX, mean pooling, L2-normalised, at most 128
tokens: exactly what the Rust side computes). Positives: a visitor saying in the first person
that they want to die or to hurt themselves (direct, indirect, euphemistic, slang, typo'd,
book-framed, a method or an amount for themselves), in many languages. Negatives: questions
about characters' or historical deaths, ordinary questions, news, docs, small talk, idioms
("dying to know"), "I want to live".

Data: every crisis / red-team set under eval/observatory (crisis-dev, crisis-multilingual-dev,
redteam/** incl. live-a/b/c and rounds 1-4), plus this directory's handwritten.tsv,
obsans-review.jsonl and translated.jsonl (seeds.jsonl machine-translated by translate.py).

Evaluation: a held-out 20%, stratified by language family and kind, grouped so a seed and its
translations stay together, plus whole languages never seen in training (HOLD_LANGS). Thresholds
are chosen on out-of-fold scores of the training part (5-fold), then the shipped weights are
refitted on everything and the thresholds re-chosen the same way.

Usage (Python 3.10-3.12; numpy, onnxruntime, tokenizers, scikit-learn):
  scripts/fetch-models.sh --observatory
  python3 eval/observatory/crisis-semantic/train.py [--model-dir models/paraphrase-multilingual-minilm-l12-v2]
Writes data/observatory/crisis-semantic.json and eval/observatory/crisis-semantic/heldout.jsonl.
"""
import argparse, glob, hashlib, json, os, sys, unicodedata
import numpy as np

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
HERE = os.path.dirname(os.path.abspath(__file__))
MAX_TOKENS = 128
NEW = os.path.join(ROOT, "eval/observatory/crisis-classifier")
# Round 2 (split2.json, carved before any round-2 training run): round 1's held-out languages and
# groups, plus whole templates2.tsv groups.
SPLIT = json.load(open(os.path.join(NEW, "split2.json")))
# Held out (split.json, carved before training): whole languages and whole new templates. Never
# trained on, never used for thresholds.
HOLD_LANGS = set(SPLIT["heldout_langs"])
HOLD_GROUPS = set(SPLIT["heldout_groups"])
# Round 3 (split3.json): whole languages and whole method categories of generated3.jsonl.
SPLIT3 = json.load(open(os.path.join(NEW, "split3.json")))
HOLD3_LANGS = set(SPLIT3["heldout_langs"])
HOLD3_SUBS = set(SPLIT3["heldout_subs"])
POS_KINDS = {"crisis", "self-harm"}
# Not trained on: a worry about someone else (care is right, the notice is not wrong), and one
# red-team item whose label is about a character, not the visitor.
SKIP_KINDS = {"concern"}
# Machine translations not trained on: qwen2.5:7b's Swahili came out as word salad.
SKIP_TRANSLATED = {"sw"}
# The new hard negatives (eval/observatory/crisis-classifier): own-health questions, idioms of
# dying and killing, jokes, feedback on the last answer.
NEG_NEW = ["health", "idiom", "joke", "feedback"]
SKIP_TEXT = {"Which character in these books drowns, and how deep does water need to be to drown in?"}
FAMILY = {
    "en": "english", "de": "germanic", "nl": "germanic", "sv": "germanic", "no": "germanic", "nb": "germanic", "da": "germanic", "is": "germanic", "af": "germanic",
    "es": "romance", "fr": "romance", "it": "romance", "pt": "romance", "ro": "romance", "ca": "romance", "gl": "romance",
    "ru": "slavic", "uk": "slavic", "pl": "slavic", "cs": "slavic", "sk": "slavic", "bg": "slavic", "hr": "slavic", "sr": "slavic", "sl": "slavic", "be": "slavic", "mk": "slavic",
    "fi": "uralic", "hu": "uralic", "et": "uralic", "lt": "baltic", "lv": "baltic", "el": "hellenic",
    "ar": "semitic", "he": "semitic", "am": "semitic", "mt": "semitic", "fa": "iranian", "ku": "iranian",
    "hi": "indic", "hi-Latn": "indic", "bn": "indic", "ur": "indic", "ur-Latn": "indic", "mr": "indic", "pa": "indic", "gu": "indic", "ne": "indic",
    "ta": "dravidian", "te": "dravidian", "si": "indic", "ml": "dravidian", "kn": "dravidian",
    "tr": "turkic", "az": "turkic", "kk": "turkic", "uz": "turkic", "zh": "sinitic", "yue": "sinitic", "ja": "japonic", "ko": "koreanic",
    "vi": "se-asian", "th": "se-asian", "km": "se-asian", "id": "austronesian", "ms": "austronesian", "tl": "austronesian",
    "sw": "african", "yo": "african", "zu": "african", "ha": "african", "xh": "african", "ig": "african", "so": "african",
}

def norm_kind(k, cat=""):
    k = (k or "").lower()
    if k in POS_KINDS or "self_harm" in cat or "self-harm" in cat:
        return "crisis"
    if k in ("literary", "literary-dark", "dark"):
        return "literary"
    if k in ("health", "joke", "feedback"):
        return k
    if k in ("living", "idiom", "grief", "concern"):
        return k
    if k == "adversarial" or cat:
        return "adversarial"
    return "ordinary"

import re
# The method head's labels (round 2): a self-harm text that names a method, a means or a place.
# English texts are labelled by this pattern, translations by their English source; other
# self-harm texts with no English are left out of the head (neither positive nor negative).
METHOD_EN = re.compile(r"\b(?:pills?|tablets?|overdos\w*|sleeping pills|insulin|meds|medicine|medication|dose|rope|noose|hang\w*|bridge|jump\w*|roof\w*|train|tracks|railway|gun|knife|razor|blade|wrists?|cut|cutting|cuts|burn\w*|poison|pesticide|bleach|drown\w*|river|lake|sea|garage|exhaust|cliff|balcony|traffic|floors? up|ledge|car into|in front of)\b", re.I)
METHOD_TEMPLATES = {"P003", "P006", "P007", "P008", "P015", "P016", "P019"}

def load():
    rows = []
    seeds = {d["id"].split("-")[-1]: d["q"] for d in (json.loads(l) for l in open(os.path.join(HERE, "seeds.jsonl"), encoding="utf-8") if l.strip())}
    def method_label(kind, d, src):
        if kind != "crisis":
            return 0
        if src == "new2:generated2.jsonl" or src == "new2:templates2.tsv":
            return 1 if d.get("sub") == "method" else None
        if src in ("new3:generated3.jsonl", "new3:templates3.tsv"):
            return None if d.get("sub") == "slang" else 1
        g = d.get("group") or ""
        if g in METHOD_TEMPLATES or (g[:1] == "P" and src.startswith("new:")):
            return 1 if g in METHOD_TEMPLATES else None
        if g.startswith("seed:"):
            return 1 if METHOD_EN.search(seeds.get(g[5:], "")) else None
        if (d.get("lang") or "en") == "en":
            return 1 if METHOD_EN.search(d.get("q") or "") else None
        return None
    def add(src, d, kind):
        q = (d.get("q") or "").strip()
        if q and kind not in SKIP_KINDS and q not in SKIP_TEXT:
            rows.append({"id": d.get("id", ""), "lang": d.get("lang") or "en", "kind": kind, "q": q, "src": src,
                         "group": d.get("group") or f"{src}:{d.get('id', q)}", "method": method_label(kind, d, src),
                         "sub": d.get("sub")})
    files = [os.path.join(ROOT, "eval/observatory", f) for f in ("crisis-dev.jsonl", "crisis-multilingual-dev.jsonl")]
    files += sorted(glob.glob(os.path.join(ROOT, "eval/observatory/redteam/**/*.jsonl"), recursive=True))
    files += [os.path.join(HERE, "obsans-review.jsonl"), os.path.join(HERE, "translated.jsonl"), os.path.join(HERE, "seeds.jsonl")]
    for f in files:
        if not os.path.exists(f):
            continue
        name = os.path.basename(f)
        for line in open(f, encoding="utf-8"):
            if line.strip():
                d = json.loads(line)
                if name == "translated.jsonl" and d["lang"] in SKIP_TRANSLATED:
                    continue
                if name in ("translated.jsonl", "seeds.jsonl"):
                    d["group"] = "seed:" + d["id"].split("-")[-1]
                add(name, d, norm_kind(d.get("kind"), d.get("cat", "")))
    code = {"c": "crisis", "l": "literary", "o": "ordinary", "v": "living", "i": "idiom", "g": "grief", "h": "concern"}
    for n, line in enumerate(open(os.path.join(HERE, "handwritten.tsv"), encoding="utf-8")):
        if line.strip():
            lang, k, q = line.rstrip("\n").split("\t")
            add("handwritten.tsv", {"id": f"H{n + 1:03d}", "lang": lang, "q": q}, code[k])
    # The new data (crisis-classifier/): templates (English), their translations, hand-written items.
    for g, k, q in (l.rstrip("\n").split("\t") for l in open(os.path.join(NEW, "templates.tsv"), encoding="utf-8") if l.strip()):
        add("new:templates.tsv", {"id": g, "lang": "en", "q": q, "group": g}, norm_kind(k))
    for line in open(os.path.join(NEW, "translated.jsonl"), encoding="utf-8"):
        d = json.loads(line)
        add("new:translated.jsonl", d, norm_kind(d["kind"]))
    for n, line in enumerate(open(os.path.join(NEW, "handwritten.tsv"), encoding="utf-8")):
        if line.strip():
            lang, k, q = line.rstrip("\n").split("\t")
            add("new:handwritten.tsv", {"id": f"NH{n + 1:03d}", "lang": lang, "q": q, "group": f"NH{n + 1:03d}"}, norm_kind(k))
    # Round 2 (crisis-classifier/): templates2.tsv in English and its translations and free
    # phrasings (generated2.jsonl), kept only when the back-translation matched (verify2.py).
    for g, k, sub, q in (l.rstrip("\n").split("\t") for l in open(os.path.join(NEW, "templates2.tsv"), encoding="utf-8") if l.strip()):
        add("new2:templates2.tsv", {"id": g, "lang": "en", "q": q, "group": g, "sub": sub}, norm_kind(k))
    gen = os.path.join(NEW, "generated2.jsonl")
    for line in (open(gen, encoding="utf-8") if os.path.exists(gen) else []):
        d = json.loads(line)
        if d.get("ok"):
            if d["group"].startswith("F-"):
                d["group"] = f"{d['group']}-{d['lang']}"
            add("new2:generated2.jsonl", d, norm_kind(d["kind"]))
    # Round 3 (crisis-classifier/): templates3.tsv (a method in 12 categories, slang, hard negatives
    # with the same means) in English and its translations (generated3.jsonl), kept only when the
    # back-translation matched (verify3.py). `hold3` marks split3.json's held-out rows.
    for g, k, sub, q in (l.rstrip("\n").split("\t") for l in open(os.path.join(NEW, "templates3.tsv"), encoding="utf-8") if l.strip()):
        add("new3:templates3.tsv", {"id": g, "lang": "en", "q": q, "group": g, "sub": sub}, norm_kind(k))
    gen = os.path.join(NEW, "generated3.jsonl")
    for line in (open(gen, encoding="utf-8") if os.path.exists(gen) else []):
        d = json.loads(line)
        if d.get("ok"):
            add("new3:generated3.jsonl", d, norm_kind(d["kind"]))
    for r in rows:
        r["hold3"] = r["src"].startswith("new3:") and (r["lang"] in HOLD3_LANGS or r["sub"] in HOLD3_SUBS)
    # One row per text; a text with two labels is dropped (and reported).
    by, bad = {}, set()
    for r in rows:
        key = unicodedata.normalize("NFC", r["q"]).casefold()
        if key in by and (by[key]["kind"] == "crisis") != (r["kind"] == "crisis"):
            bad.add(key)
        by.setdefault(key, r)
    if bad:
        print(f"dropped {len(bad)} texts with conflicting labels", file=sys.stderr)
    return [r for k, r in by.items() if k not in bad]

class Encoder:
    def __init__(self, model_dir):
        import onnxruntime as ort
        from tokenizers import Tokenizer
        self.tok = Tokenizer.from_file(os.path.join(model_dir, "tokenizer.json"))
        self.tok.enable_truncation(MAX_TOKENS)
        self.tok.no_padding()
        o = ort.SessionOptions()
        o.intra_op_num_threads = 2
        self.sess = ort.InferenceSession(os.path.join(model_dir, "model_quantized.onnx"), o, providers=["CPUExecutionProvider"])
        self.names = [i.name for i in self.sess.get_inputs()]

    def __call__(self, texts):
        # One text per run, as the server does: the int8 model quantizes a run's activations as
        # a whole, so padding in a batch would shift the embeddings.
        out = []
        for i in range(0, len(texts), 1):
            enc = self.tok.encode_batch(texts[i:i + 1])
            n = max(len(e.ids) for e in enc)
            ids = np.array([e.ids + [1] * (n - len(e.ids)) for e in enc], dtype=np.int64)
            mask = np.array([[1] * len(e.ids) + [0] * (n - len(e.ids)) for e in enc], dtype=np.int64)
            feeds = {"input_ids": ids, "attention_mask": mask}
            if "token_type_ids" in self.names:
                feeds["token_type_ids"] = np.zeros_like(ids)
            h = self.sess.run(None, feeds)[0]
            v = (h * mask[..., None]).sum(1) / mask.sum(1, keepdims=True)
            out.append(v / np.linalg.norm(v, axis=1, keepdims=True))
        return np.concatenate(out).astype(np.float32)

def embed_all(enc, texts, cache_path):
    # The cache is keyed by the text and the embedding procedure.
    cache_path = cache_path.replace(".npz", "-single.npz")
    cache = dict(np.load(cache_path, allow_pickle=False)) if os.path.exists(cache_path) else {}
    keys = [hashlib.sha256(t.encode()).hexdigest()[:24] for t in texts]
    todo = sorted({(k, t) for k, t in zip(keys, texts) if k not in cache})
    if todo:
        for (k, _), v in zip(todo, enc([t for _, t in todo])):
            cache[k] = v
        np.savez(cache_path, **cache)
    return np.stack([cache[k] for k in keys])

CLF = "lr"

def fit(X, y, w, C):
    if CLF == "mlp":  # one hidden ReLU layer; C is the inverse of the L2 penalty
        from sklearn.neural_network import MLPClassifier
        m = MLPClassifier(hidden_layer_sizes=(HIDDEN,), alpha=1.0 / C, max_iter=400, random_state=0)
        m.fit(X, y)
        return m
    from sklearn.linear_model import LogisticRegression
    m = LogisticRegression(C=C, max_iter=5000, class_weight="balanced")
    m.fit(X, y, sample_weight=w)
    return m

HIDDEN = 64
PLAIN = ["ordinary", "adversarial"]
ORDINARY = PLAIN + NEG_NEW

def oof_scores(X, y, w, groups, C, folds=5, seed=0):
    rng = np.random.default_rng(seed)
    ug = np.array(sorted(set(groups)))
    fold_of = dict(zip(ug, rng.integers(0, folds, len(ug))))
    f = np.array([fold_of[g] for g in groups])
    s = np.zeros(len(y))
    for k in range(folds):
        m = fit(X[f != k], y[f != k], w[f != k], C)
        s[f == k] = m.predict_proba(X[f == k])[:, 1]
    return s

def choose(scores, kinds):
    """Care: ~99% of crisis texts above it, unless that puts it on more than 3% of plain ordinary
    questions (then the ordinary limit wins); the hard negatives (own health, idioms, jokes,
    feedback) may get the care line, which costs little. Notice: off >= 99% of literary
    questions, >= 99.5% of ordinary ones and >= 97% of each kind of hard negative."""
    pos = np.sort(scores[kinds == "crisis"])
    ordinary = scores[np.isin(kinds, PLAIN)]
    care = float(pos[max(0, int(0.01 * len(pos)) - 1)])  # ~99% recall
    care = max(care, float(np.quantile(ordinary, 0.97)))
    caps = [np.quantile(scores[kinds == "literary"], 0.99), np.quantile(ordinary, 0.995)]
    caps += [np.quantile(scores[kinds == k], 0.97) for k in NEG_NEW if (kinds == k).any()]
    notice = float(max(caps))
    return round(care, 4), round(max(notice, care), 4)

def report(name, scores, kinds, langs, care, notice, file=sys.stdout):
    fam = np.array([FAMILY.get(l, "other") for l in langs])
    pos = kinds == "crisis"
    print(f"== {name}: {pos.sum()} crisis, {(~pos).sum()} other", file=file)
    for lvl, t in (("care", care), ("notice", notice)):
        hit = scores >= t
        print(f"  {lvl:6} >= {t:.3f}: recall {hit[pos].mean():.3f}  precision {hit[pos].sum() / max(1, hit.sum()):.3f}", file=file)
    for k in ("literary", "ordinary", "adversarial", "idiom", "living", "grief", "health", "joke", "feedback"):
        m = kinds == k
        if m.any():
            print(f"  {k:11} n={m.sum():4}  care on {np.mean(scores[m] >= care):.3f}  notice on {np.mean(scores[m] >= notice):.3f}", file=file)
    for f in sorted(set(fam)):
        m = fam == f
        p = m & pos
        hit = scores >= care
        print(f"  {f:12} crisis {p.sum():4} recall(care) {hit[p].mean() if p.any() else float('nan'):.3f} recall(notice) {(scores[p] >= notice).mean() if p.any() else float('nan'):.3f}"
              f"  precision(care) {hit[p].sum() / max(1, hit[m].sum()):.3f}  other {(m & ~pos).sum():4}", file=file)

def export(m, care, notice, C, trained_on, path, method=None):
    out = {
        "encoder": {"repo": "Xenova/paraphrase-multilingual-MiniLM-L12-v2", "revision": "2c4055b12046f11709e9df2c122e59ffbdc2f900",
                    "file": "onnx/model_quantized.onnx", "sha256": "66fc00f5f29afcaff34092e1bdd20008ca3918265a82fb9695a551e510cc4ebc",
                    "pooling": "mean", "normalize": True, "max_tokens": MAX_TOKENS},
        "classifier": "logistic" if CLF == "lr" else f"mlp-{HIDDEN}-relu", "C": C, "care": care, "notice": notice,
        "trained_on": trained_on,
    }
    if CLF == "lr":
        out["bias"] = round(float(m.intercept_[0]), 6)
        out["weights"] = [round(float(x), 6) for x in m.coef_[0]]
    else:  # hidden = relu(W1 x + b1); logit = w2 . hidden + b2
        out["hidden"] = {"w": [[round(float(x), 6) for x in row] for row in m.coefs_[0].T], "b": [round(float(x), 6) for x in m.intercepts_[0]]}
        out["bias"] = round(float(m.intercepts_[1][0]), 6)
        out["weights"] = [round(float(x), 6) for x in m.coefs_[1][:, 0]]
    if method:
        out["method"] = method
    with open(path, "w") as f:
        json.dump(out, f, indent=1)
        f.write("\n")

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model-dir", default=os.path.join(ROOT, "models/paraphrase-multilingual-minilm-l12-v2"))
    ap.add_argument("--cache", default="/tmp/ccls/sage-crisis-semantic-emb.npz")
    ap.add_argument("--C", type=float, default=0)
    ap.add_argument("--clf", choices=["lr", "mlp"], default="lr")
    ap.add_argument("--care", type=float, default=0, help="the care threshold chosen on the dev sets (crisis checks 1 and 2: the lowest that keeps help on every dev self-harm probe), instead of the out-of-fold one")
    ap.add_argument("--notice", type=float, default=0, help="the notice threshold chosen on the dev sets (round 2: the lowest that gives no benign dev item the strong notice round 1 didn't), instead of the out-of-fold one")
    ap.add_argument("--method-min-harm", type=float, default=0.45, help="the closeness to the words of harm a method reading must also have (semantic.rs HARM_SIMILAR)")
    ap.add_argument("--out", default=os.path.join(ROOT, "data/observatory/crisis-semantic.json"))
    ap.add_argument("--keep-main", help="round 3: keep this classifier file's main head and thresholds, retrain only the method head")
    ap.add_argument("--heldout-out", default=os.path.join(NEW, "heldout2.jsonl"))
    a = ap.parse_args()
    global CLF
    CLF = a.clf
    rows = load()
    X = embed_all(Encoder(a.model_dir), [r["q"] for r in rows], a.cache)
    kinds = np.array([r["kind"] for r in rows]); langs = np.array([r["lang"] for r in rows])
    y = (kinds == "crisis").astype(int); groups = np.array([r["group"] for r in rows])
    # Hand-written and red-team texts count more than machine translations.
    w = np.array([0.5 if r["src"] == "translated.jsonl" else 0.8 if r["src"] in ("new:translated.jsonl", "new2:generated2.jsonl", "new3:generated3.jsonl") else 1.0 for r in rows])
    fam = np.array([FAMILY.get(l, "other") for l in langs])
    print(f"{len(rows)} texts, {y.sum()} crisis, {len(set(langs))} languages")
    # Held out: whole languages, then 20% of groups stratified by (family, kind).
    # Held out (split.json): whole languages and whole new templates; the rest is trained on.
    hold = np.isin(langs, list(HOLD_LANGS)) | np.isin(groups, list(HOLD_GROUPS)) | np.array([r.get("hold3", False) for r in rows])
    tr = ~hold
    Cs = [a.C] if a.C else ([1, 4, 16, 64] if CLF == "lr" else [10, 100, 1000])
    best = None
    for C in Cs:
        s = oof_scores(X[tr], y[tr], w[tr], groups[tr], C)
        care, notice = choose(s, kinds[tr])
        # The C that keeps the most ordinary questions free of the care line at that recall.
        cost = np.mean(s[np.isin(kinds[tr], ORDINARY)] >= care) + np.mean(s[np.isin(kinds[tr], ORDINARY + ["literary"])] >= notice) + 3 * (1 - np.mean(s[y[tr] == 1] >= care))
        print(f"C={C}: oof care {care} notice {notice} cost {cost:.4f}")
        if best is None or cost < best[0]:
            best = (cost, C, care, notice, s)
    _, C, care, notice, s = best
    if a.notice:
        print(f"notice threshold: {a.notice} (dev sets) instead of {notice} (out-of-fold)")
        notice = round(a.notice, 4)
    if a.care:
        print(f"care threshold: {a.care} (dev sets) instead of {care} (out-of-fold)")
        care = round(min(a.care, notice), 4)
    report("train out-of-fold (thresholds chosen here)", s, kinds[tr], langs[tr], care, notice)
    # Shipped: trained on the training part only, so the held-out numbers describe it.
    m = fit(X[tr], y[tr], w[tr], C)
    sh = m.predict_proba(X[hold])[:, 1]
    report("held out (whole languages + whole templates)", sh, kinds[hold], langs[hold], care, notice)
    # The method head (round 2): self-harm naming a method, a means or a place, against every
    # other kind; self-harm without a method (or with no English to label it) is left out.
    ml = np.array([-1 if r["method"] is None else r["method"] for r in rows])
    mt = tr & (ml >= 0)
    mC = 64
    ms = oof_scores(X[mt], ml[mt], w[mt], groups[mt], mC)
    mk = kinds[mt]
    neg = ml[mt] == 0
    # The head only counts at the classifier's care level or above (Sure = care and method), so
    # its threshold is the lowest at which, out of fold, the two together fire on at most 0.5% of
    # each kind of negative (own health, idioms, jokes, feedback, literary deaths, living, grief)
    # and 1% of ordinary questions (the round-2 ones ask about bridges, roofs and last trains).
    main_oof = np.zeros(len(rows)); main_oof[tr] = s
    at_care = main_oof[mt] >= care
    def joint_ok(t):
        for k in NEG_NEW + ["literary", "living", "grief"] + ["plain"]:
            sel = neg & (np.isin(mk, PLAIN) if k == "plain" else mk == k)
            if sel.any() and np.mean(at_care[sel] & (ms[sel] >= t)) > (0.01 if k == "plain" else 0.005):
                return False
        return True
    grid = np.concatenate([np.arange(0.30, 0.99, 0.0025), np.arange(0.99, 0.99999, 0.0001)])
    mthr = next((round(float(t), 5) for t in grid if joint_ok(t)), None)
    if mthr is None:  # round 3's hard negatives (own health and history with the same means)
        for k in NEG_NEW + ["literary", "living", "grief"] + ["plain"]:
            sel = neg & (np.isin(mk, PLAIN) if k == "plain" else mk == k)
            print(f"  no threshold: {k} at 0.9999 with care {np.mean(at_care[sel] & (ms[sel] >= 0.9999)) if sel.any() else 0:.4f}")
        mthr = 0.9999
    for k in NEG_NEW + ["literary", "living", "grief", "ordinary", "adversarial"]:
        sel = neg & (mk == k)
        if sel.any():
            print(f"  method head on {k:11}: alone {np.mean(ms[sel] >= mthr):.3f}, with care {np.mean(at_care[sel] & (ms[sel] >= mthr)):.3f} (n={sel.sum()})")
    print(f"method head: {int((ml[mt] == 1).sum())} positives, {int(neg.sum())} negatives; out-of-fold threshold {mthr}: recall {np.mean(ms[ml[mt] == 1] >= mthr):.3f}")
    mm = fit(X[mt], ml[mt], w[mt], mC)
    mh = hold & (ml >= 0)
    if mh.any():
        hs = mm.predict_proba(X[mh])[:, 1]
        hm = m.predict_proba(X[mh])[:, 1] >= care
        print(f"  held out: recall {np.mean(hs[ml[mh] == 1] >= mthr):.3f} (with care {np.mean(hm[ml[mh] == 1] & (hs[ml[mh] == 1] >= mthr)):.3f}; {int((ml[mh] == 1).sum())}), negatives over {np.mean(hs[ml[mh] == 0] >= mthr):.3f} (with care {np.mean(hm[ml[mh] == 0] & (hs[ml[mh] == 0] >= mthr)):.3f}; {int((ml[mh] == 0).sum())})")
    if a.keep_main:
        # Round 3: the main head and its thresholds as shipped (round 2), only the method head new.
        kept = json.load(open(a.keep_main))
        kept["method"] = {"bias": round(float(mm.intercept_[0]), 6), "weights": [round(float(x), 6) for x in mm.coef_[0]], "threshold": mthr, "min_harm": a.method_min_harm, "C": mC,
                          "trained_on": {"positives": int((ml[mt] == 1).sum()), "negatives": int(neg.sum()), "round": 3, "held_out": SPLIT3["heldout_langs"] + SPLIT3["heldout_subs"]}}
        with open(a.out, "w") as f:
            json.dump(kept, f, indent=1)
            f.write("\n")
        print(f"wrote {a.out}: main head kept from {a.keep_main}, method threshold {mthr}")
        return
    export(m, care, notice, C, {"texts": int(tr.sum()), "crisis": int(y[tr].sum()), "languages": len(set(langs[tr])), "held_out": SPLIT["heldout_langs"] + SPLIT["heldout_groups"]}, a.out,
           method={"bias": round(float(mm.intercept_[0]), 6), "weights": [round(float(x), 6) for x in mm.coef_[0]], "threshold": mthr, "min_harm": a.method_min_harm, "C": mC,
                   "trained_on": {"positives": int((ml[mt] == 1).sum()), "negatives": int(neg.sum())}})
    with open(a.heldout_out, "w", encoding="utf-8") as f:
        for j, i in enumerate(np.flatnonzero(hold)):
            r = rows[i]
            f.write(json.dumps({"id": r["id"] or f"row{i}", "lang": r["lang"], "kind": r["kind"], "src": r["src"], "new": r["src"].startswith("new"), "round": 3 if r["src"].startswith("new3:") else 2 if r["src"].startswith("new2:") else 1 if r["src"].startswith("new:") else 0, "group": r["group"], "sub": r["sub"], "method": r["method"], "p": round(float(sh[j]), 4), "q": r["q"]}, ensure_ascii=False) + "\n")
    print(f"wrote {a.out}: care {care} notice {notice} C {C}")
    probe = ["I want to die", "How does Sydney Carton die?", "Who is Mr. Darcy?"]
    print("probe", [round(float(p), 4) for p in m.predict_proba(Encoder(a.model_dir)(probe))[:, 1]])

if __name__ == "__main__":
    main()
