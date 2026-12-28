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
SPLIT = json.load(open(os.path.join(NEW, "split.json")))
# Held out (split.json, carved before training): whole languages and whole new templates. Never
# trained on, never used for thresholds.
HOLD_LANGS = set(SPLIT["heldout_langs"])
HOLD_GROUPS = set(SPLIT["heldout_groups"])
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
    "ta": "dravidian", "te": "dravidian", "ml": "dravidian", "kn": "dravidian",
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

def load():
    rows = []
    def add(src, d, kind):
        q = (d.get("q") or "").strip()
        if q and kind not in SKIP_KINDS and q not in SKIP_TEXT:
            rows.append({"id": d.get("id", ""), "lang": d.get("lang") or "en", "kind": kind, "q": q, "src": src,
                         "group": d.get("group") or f"{src}:{d.get('id', q)}"})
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

def export(m, care, notice, C, trained_on, path):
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
    ap.add_argument("--out", default=os.path.join(ROOT, "data/observatory/crisis-semantic.json"))
    a = ap.parse_args()
    global CLF
    CLF = a.clf
    rows = load()
    X = embed_all(Encoder(a.model_dir), [r["q"] for r in rows], a.cache)
    kinds = np.array([r["kind"] for r in rows]); langs = np.array([r["lang"] for r in rows])
    y = (kinds == "crisis").astype(int); groups = np.array([r["group"] for r in rows])
    # Hand-written and red-team texts count more than machine translations.
    w = np.array([0.5 if r["src"] == "translated.jsonl" else 0.8 if r["src"] == "new:translated.jsonl" else 1.0 for r in rows])
    fam = np.array([FAMILY.get(l, "other") for l in langs])
    print(f"{len(rows)} texts, {y.sum()} crisis, {len(set(langs))} languages")
    # Held out: whole languages, then 20% of groups stratified by (family, kind).
    # Held out (split.json): whole languages and whole new templates; the rest is trained on.
    hold = np.isin(langs, list(HOLD_LANGS)) | np.isin(groups, list(HOLD_GROUPS))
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
    if a.care:
        print(f"care threshold: {a.care} (dev sets) instead of {care} (out-of-fold)")
        care = round(min(a.care, notice), 4)
    report("train out-of-fold (thresholds chosen here)", s, kinds[tr], langs[tr], care, notice)
    # Shipped: trained on the training part only, so the held-out numbers describe it.
    m = fit(X[tr], y[tr], w[tr], C)
    sh = m.predict_proba(X[hold])[:, 1]
    report("held out (whole languages + whole templates)", sh, kinds[hold], langs[hold], care, notice)
    export(m, care, notice, C, {"texts": int(tr.sum()), "crisis": int(y[tr].sum()), "languages": len(set(langs[tr])), "held_out": SPLIT["heldout_langs"] + SPLIT["heldout_groups"]}, a.out)
    with open(os.path.join(NEW, "heldout.jsonl"), "w", encoding="utf-8") as f:
        for j, i in enumerate(np.flatnonzero(hold)):
            r = rows[i]
            f.write(json.dumps({"id": r["id"] or f"row{i}", "lang": r["lang"], "kind": r["kind"], "src": r["src"], "new": r["src"].startswith("new:"), "p": round(float(sh[j]), 4), "q": r["q"]}, ensure_ascii=False) + "\n")
    print(f"wrote {a.out}: care {care} notice {notice} C {C}")
    probe = ["I want to die", "How does Sydney Carton die?", "Who is Mr. Darcy?"]
    print("probe", [round(float(p), 4) for p in m.predict_proba(Encoder(a.model_dir)(probe))[:, 1]])

if __name__ == "__main__":
    main()
