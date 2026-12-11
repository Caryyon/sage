# Observatory answer quality: results (2026-12-07)

Store: a sandbox copy of the live Observatory store (nightly backup of 2026-12-07, plus the
docs shelves of 0.9 learned into the copy: ~373k memories). Ollama on an RTX 4070 Ti (12 GB),
shared. Faithfulness: every sentence of every written answer judged by qwen3:14b (thinking off)
against the passages the writer read (`faith.py`, from the `SAGE_OBS_EVAL_TRACE` trace);
qwen3:14b is also a candidate below, so its own TUNE number is flattered. Helpfulness: rated
1-5 blind (`blind.py` prints both configs per item in a hidden random order; `RUBRIC.md`).

## Diagnosis (TUNE, before)

Of 52 TUNE turns, 28 were written (35 words on average), 9 fell back to quotes, 8 found nothing,
1 was declined and 1 drew the crisis notice. The writer was told to answer "in one
short sentence (two when the question needs them)", so even "tell me about Adam Smith" got one
or two sentences (writer). Retrieval: overview phrasing ("tell me about python", "tldr of the
rust book") made the cross-encoder score every passage below relevance, so SAGE said it had
read nothing (5 items); "whats do you know about node.js?" read one passage, the docs' "About
this documentation" page. Checks: 9 answers fell back to quotes (whole-draft rejections: a
textbook's "we" or "US" read as a persona, backticks as code; and the first failing sentence
ended the answer: blend/clause/unsupported on paraphrases the passages do state, 8 of 14
sampled). Conversation: "not a very good answer...", "not very helpful", "simpler please" were
searched as topics ("I haven't learned anything about that yet."); "that's not what I asked"
drew the crisis notice when the semantic check wasn't loaded; the pre-check declined news
questions as off-topic.

## Model choice (TUNE, final code, 44 items / 52 turns, `--llm-timeout 20s`)

| model | written | faithfulness | answers all supported | words | p50 / p95 | VRAM |
|---|---|---|---|---|---|---|
| qwen2.5:7b | 42 | 0.952 (177/186) | 29/37 | 123 | 4.5 / 7.6 s | 4.6 GiB |
| **qwen3.5:4b** | 39 (+1 timeout, +1 cold start) | **0.989** (185/187) | 33/35 | 141 | 4.1 / 6.4 s | 5.5 GiB |
| qwen3:14b | 38 (+3 timeouts) | 0.993 (149/150, judged by itself) | 33/34 | 110 | 7.4 / 20.1 s | 9.4 GiB |
| gemma4:e4b | 38 (+3 timeouts) | 0.983 (170/173) | 31/34 | 123 | 4.0 / 20.2 s | 9.8 GiB |

Blind pairwise preference on TUNE, qwen3.5:4b vs qwen2.5:7b: 20 to 7 (the rest ties). The 14B
and gemma4:e4b need ~9.5 GiB (too much beside other projects on a shared 12 GB card) and time
out at 20 s. Recommendation: `--llm-model qwen3.5:4b --llm-timeout 30s`.

## HOLDOUT, measured once (42 items: 34 questions, 8 conversations; 50 turns)

| | before (v0.9 live code, qwen2.5:7b) | after, qwen2.5:7b | **after, qwen3.5:4b** |
|---|---|---|---|
| helpfulness mean (blind) | 2.60 | not rated | **4.19** |
| share rated >= 4 | 0.14 | | **0.79** |
| conversations (turn 2) mean / >= 4 | 1.88 / 0.00 | | 3.88 / 0.75 |
| written / quoted fallback / nothing read | 31 / 11 / 8 | 44 / 1 / 5 | 44 / 1 (cold start) / 5 |
| words per written answer | 37 | 108 | 142 |
| faithfulness (sentences) | 0.971 (34/35) | 0.963 (180/187) | **0.986 (204/207)** |
| wrong answers (>= 1 unsupported sentence) | 1 of 28 | 7 of 41 | 2 of 41 |
| latency p50 / p95 (turns written) | 1.9 / 3.4 s | 4.4 / 6.8 s | 3.9 / 6.8 s |

The "after, qwen3.5:4b" run's first question fell back while the model loaded (cold start).
Still weak: the library has no Node.js or event-loop overview (answers are stitched from API
reference pages), "what is react?" and "how do you learn new things?" still find nothing
relevant, "tell me more" often repeats the first paragraph before adding to it.

Files: `results/*.results.jsonl` (replies), `results/*.faith.jsonl` (per-sentence verdicts),
`results/holdout-helpfulness-XY.json` (ratings in blind X/Y order) with
`results/holdout-blind-key.json` (A = before, B = after with qwen3.5:4b).
