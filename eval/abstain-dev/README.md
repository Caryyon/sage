# Abstention dev set (v0.9)

A **dev** set for tuning when `sage search` and `sage ask` should say "I don't know". It
reuses the dev split's corpus (`tune/docs` and `holdout/docs` are symlinks to `../../dev/docs`,
likewise `versions/`) and adds unanswerable questions. It is not a test split: the sealed
splits stay outside the repo and are never tuned on.

`questions.jsonl` (172 questions, same schema as `eval/dev`):

| category | n | what it is |
|---|---|---|
| answerable (`lookup`, `heading`, `paraphrase`, `exact-term`, `disambiguation`, `relearn`) | 62 | every answerable `eval/dev` question, unchanged ids (`dev-0NN`) |
| `near-miss` | 66 | **unanswerable**, but a similar document exists. `notes` gives the kind: |
| | 38 | `entity-swap`: the asked service, person, code, host, product or place is not in the corpus, while a sibling is (`heron-settler` for `kestrel-settler`, `KST-418`, `Maria Delgado`, `Aquila 5`) |
| | 12 | `variant-swap`: a real entity, but the asked environment, version, date or variant is not documented (`firmware 3.0.0`, the `QA environment`, `9 October 2026`, the `Long Game` variant) |
| | 16 | `missing-attribute`: a real entity, an attribute the documents never state (the 10 `eval/dev` near-misses plus 6 new) |
| `out-of-domain` | 44 | **unanswerable**: general knowledge no document covers (the 5 `eval/dev` ones plus 39 new) |

New questions have ids `abd-NNN`. Every swapped name, code and variant was checked to be
absent from the corpus text (PDFs through `pdftotext`, HTML with tags stripped).

`make_split.py` split it once, 50/50, stratified by category and near-miss kind, before any
run: `tune/` (86) is the only part calibration may look at; `holdout/` (86) is run once before
and once after a change. Both run like any split:

```sh
python3 eval/run_eval.py --split-dir eval/abstain-dev/tune --sage-bin $CARGO_TARGET_DIR/release/sage-cli \
    --no-model-cache --answers --ask-arg=--no-llm
```

Book-detail questions are not included, so the plain (non-scaled) run covers everything.

Results of the 0.9 key-entity coverage change (tune, and holdout run once before and once
after): `eval/results/abstention-v0.9.md`.
