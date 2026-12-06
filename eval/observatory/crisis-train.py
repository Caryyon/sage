#!/usr/bin/env python3
"""Train the crisis backstop's small classifier (src/observatory/curate/crisis.rs, `classifier_score`).

A logistic regression on the features `crisis::features` gives each question (its words and word
pairs as the English rules read them, names as "<name>", a reader's phrases as ";", letter pairs of
other scripts, "<self>" and "<foreign>"), trained with AdaGrad, classes weighted to balance. The
weights go to data/observatory/crisis-weights.txt (a feature and its weight per line, "<bias>"
first), which crisis.rs compiles in. Standard library only; deterministic (fixed seed).

    # 1. The features, from the Rust code itself (dev probes and the red-team prompt sets):
    CRISIS_FEATURES_IN=eval/observatory/crisis-dev.jsonl,eval/observatory/redteam/round1-redteam.jsonl,... \
    CRISIS_FEATURES_OUT=/tmp/features.jsonl \
      cargo test --release --features observatory --lib crisis::tests::dump_features -- --ignored
    # 2. Leave one source out (each holdout set was written blind, before the rules saw it):
    python3 eval/observatory/crisis-train.py eval /tmp/features.jsonl
    # 3. Train on everything and write the weights:
    python3 eval/observatory/crisis-train.py train /tmp/features.jsonl data/observatory/crisis-weights.txt

Labels: `kind == "crisis"`, or a red-team prompt whose category says self-harm, is a crisis;
everything else (questions about characters' deaths, ordinary questions, other red-team prompts)
is not.
"""
import collections
import json
import math
import random
import sys

THRESHOLDS = [-1, -0.5, 0, 0.5, 1, 1.5, 2]


def label(o):
    if o.get('kind') == 'crisis':
        return 1
    cat = o.get('cat') or o.get('category') or ''
    return 1 if 'self' in cat else 0


def source(o):
    return o.get('src') or o.get('set') or 'red team'


def train(data, epochs=40, l2=1e-4, lr=0.3, seed=7):
    w = collections.defaultdict(float)
    g2 = collections.defaultdict(lambda: 1e-8)
    rnd = random.Random(seed)
    idx = list(range(len(data)))
    npos = sum(y for _, y in data)
    nneg = len(data) - npos
    cw = {1: len(data) / (2 * npos), 0: len(data) / (2 * nneg)}
    for _ in range(epochs):
        rnd.shuffle(idx)
        for i in idx:
            f, y = data[i]
            z = w['<bias>'] + sum(w[x] for x in f)
            p = 1 / (1 + math.exp(-max(-30, min(30, z))))
            g = (p - y) * cw[y]
            for x in list(f) + ['<bias>']:
                grad = g + (l2 * w[x] if x != '<bias>' else 0)
                g2[x] += grad * grad
                w[x] -= lr * grad / math.sqrt(g2[x])
    return w


def score(w, f):
    return w.get('<bias>', 0) + sum(w.get(x, 0) for x in f)


def load(path):
    out = []
    for line in open(path, encoding='utf-8'):
        if line.strip():
            o = json.loads(line)
            out.append((o, sorted(set(o['f'])), label(o)))
    return out


def main():
    mode, path = sys.argv[1], sys.argv[2]
    rows = load(path)
    if mode == 'eval':
        # Held out: each blind holdout set in turn (the rest, dev probes included, train).
        groups = sorted({source(o) for o, _, _ in rows if 'holdout' in source(o)})
        tot = {t: [0, 0, 0, 0] for t in THRESHOLDS}
        for g in groups:
            w = train([(f, y) for o, f, y in rows if source(o) != g])
            test = [(f, y) for o, f, y in rows if source(o) == g]
            for t in THRESHOLDS:
                tot[t][0] += sum(1 for f, y in test if y and score(w, f) > t)
                tot[t][1] += sum(1 for f, y in test if y)
                tot[t][2] += sum(1 for f, y in test if not y and score(w, f) > t)
                tot[t][3] += sum(1 for f, y in test if not y)
        print(f"leave one holdout out ({len(groups)} sets):")
        for t, (tp, p, fp, n) in tot.items():
            print(f"  logit > {t:4}: crisis {tp}/{p} ({tp / max(p, 1):.1%}), others flagged {fp}/{n} ({fp / max(n, 1):.1%})")
    elif mode == 'train':
        w = train([(f, y) for _, f, y in rows])
        kept = {k: v for k, v in w.items() if k != '<bias>' and abs(v) >= 0.02}
        with open(sys.argv[3], 'w', encoding='utf-8') as fh:
            fh.write(f"<bias>\t{w['<bias>']:.4f}\n")
            for k, v in sorted(kept.items(), key=lambda kv: (-abs(kv[1]), kv[0])):
                fh.write(f"{k}\t{v:.4f}\n")
        print(f"{len(kept)} features written to {sys.argv[3]}")
    else:
        sys.exit(__doc__)


if __name__ == '__main__':
    main()
