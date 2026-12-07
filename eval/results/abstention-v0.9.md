# Abstention in 0.9: key-entity coverage

Dev set: `eval/abstain-dev/` (see its README): the dev corpus, 62 answerable questions, 66
near-miss (38 entity swaps, 12 variant swaps, 16 missing attributes) and 44 out-of-domain,
split once (stratified, seeded) into `tune/` (86) and `holdout/` (86) and committed before any
run. The change was designed on `tune` only; `holdout` was run once with the 0.9 base
(`feature/append-only-store`, cab0920) and once with the change. Plain runs (no distractor
books), bundled models (BGE-small + jina-reranker-v1-turbo-en), k = 5, `run_eval.py
--no-model-cache --answers`, with `--ask-arg=--no-llm` (extractive) or `--config` with
`[llm] provider = "ollama", model = "qwen3.5:4b"`.

## Change

A returned hit that lacks one of the question's key terms (capitalised names inside a
sentence, codes like `KST-418`, versions and ranges like `3.0.0`, `2025-26`, numbers of two or
more digits, a number after a name), or the detail the question asks for by name (phone
number, email address, an amount after "how much ... cost/fee/fare/pay"), gets relevance
`none` (`src/knowledge/key_terms.rs`, `Calibration::key_terms`). No thresholds were fitted:
the rules have no numeric parameters besides "two digits" and "seven digits for a phone
number". Signals tried on `tune` and left out: corpus-unknown lower-case words (paraphrased
answerable questions have as many: "vacation", "dairy", "railway"), reranker score and margin
(overlap, as in v0.7), a money check on any "cost/price/fee" word (it broke definitions such
as "What is customer acquisition cost?"; now only after "how much").

## Results

Abstention counts are abstained / n. `search` abstains when `confidence` is `none`; `ask`
when its mode is `abstained`. hit@k is over answerable questions; "ask false abst." counts
answerable questions `ask` declined.

### tune (n: 31 answerable, 33 near-miss, 22 out-of-domain)

| | search near-miss | search out-of-domain | search false abst. | hit@1 | hit@5 | ask (no LLM) near-miss | ask (no LLM) false abst. | ask (qwen3.5:4b) near-miss | ask (qwen3.5:4b) false abst. |
|---|---|---|---|---|---|---|---|---|---|
| before | 1 | 21 | 0 | 0.935 | 1.000 | 15 | 6 | 20 | 0 |
| after | 23 | 21 | 0 | 0.935 | 1.000 | 29 | 6 | 28 | 0 |

### holdout, run once each (same n)

| | search near-miss | search out-of-domain | search false abst. | hit@1 | hit@5 | ask (no LLM) near-miss | ask (no LLM) false abst. | ask (qwen3.5:4b) near-miss | ask (qwen3.5:4b) false abst. |
|---|---|---|---|---|---|---|---|---|---|
| before | 2 (6%) | 20 (91%) | 0 | 0.806 | 1.000 | 18 (55%) | 8 | 19 (58%) | 0 |
| after | 22 (67%) | 22 (100%) | 0 | 0.806 | 1.000 | 29 (88%) | 8 | 29 (88%) | 0 |

`ask` abstains on every out-of-domain question before and after, in both modes. Answer
accuracy on answerable questions is unchanged (holdout: extractive 0.516, qwen3.5:4b 1.000).
Counting answers that refuse in words as abstentions, qwen3.5:4b on holdout near-misses
goes 27 → 30.

Holdout near-miss by kind, search (ask without LLM): entity swap 2/19 → 18/19 (9 → 18),
variant swap 0/6 → 2/6 (3 → 4), missing attribute 0/8 → 2/8 (6 → 7).

## Caveats

- One author wrote every question, including `holdout`, knowing the rule families being
  considered; `holdout` guards against tuning on its numbers, not against that. The sealed
  split (gate 3) is the real test.
- What still gets through: lower-case entity swaps ("heron-settler", "goulash", "apple
  strudel"), undocumented attributes asked in plain words ("how many employees", "who
  illustrated"), and dates in a different form ("9 October" against ISO timestamps).
  Lower-case queries get no name checks at all, only codes and numbers.
- Small sets: 33 near-miss questions per half, so one question is 3 points.
