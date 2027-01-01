# Reranker speed for gate 7: pre-registered configs, method and bars

Gate 7 (search p95 < 300 ms at 500k memories, 4 threads) failed on v0.9.0 with p95 343.1 ms
(`gate7-RESULTS.md`); the cross-encoder reranker is 80-90% of each warm search. This file fixes
the candidate configs, the measurements and the decision rule **before any code is written or
any number is taken**. It is committed and pushed first; nothing here changes afterwards
(deviations, if any, are listed in `rerank-RESULTS.md`). No tuning after the runs: every config
is measured once and judged by the bars below.

## Current values in the code (base: perf/gate7 bd7de65 = release/v0.9.0 + gate-7 harness)

- Reranker input: `RerankSpec::max_tokens = 512` tokens per (query, passage) pair
  (`src/embed/rerank.rs`), passed to fastembed's tokenizer as the truncation length.
- Candidates reranked: `RetrieveOptions::rerank_candidates = 10` (`src/knowledge/retrieve.rs`);
  the head is `max(rerank_candidates, top_k)` and the default `top_k`/`limit` is 5 (CLI and
  MCP `search`), so the head is 10 today and 5 under C2.
- Scoring: one ONNX run per pair (fastembed `rerank(.., batch_size = Some(1))`, pairs run in
  parallel on the rayon pool).

## Candidate configs (fixed now)

| id | reranker max input | candidates reranked | ONNX calls per search |
|---|---|---|---|
| C0 | 512 tokens | 10 | one per pair (today's behaviour, the baseline) |
| C1 | **256** tokens | 10 | one per pair |
| C2 | 512 tokens | **5** | one per pair |
| C3 | 512 tokens | 10 | **one batched call** with all candidates (padded to the longest) |
| C4 | 256 tokens | 10 | one batched call (C1 + C3) |
| C5 | 256 tokens | 5 | one batched call (C1 + C2 + C3) |

They are selected by a new `[search]` section in the data directory's `config.toml`
(`rerank_candidates`, `rerank_max_tokens`, `rerank_batch`). Defaults stay C0 until a config is
chosen by the rule below. The reranker model and file are unchanged (bundled int8
jina-reranker-v1-turbo-en).

**Known risk for C3 (stated before measuring).** C3 is meant to change speed only. The int8
ONNX file uses dynamic quantization, whose activation scales are computed over the whole input
tensor, so a batched pair's logit may depend on the other pairs and on padding (this is why
the code runs pairs one by one today). The batch-equivalence unit test compares C3's logits
with C0's on fixed pairs with tolerance **|Δlogit| ≤ 0.05 per pair and identical order**. If
the test fails, C3/C4/C5 are still measured and judged by the same quality bars as every other
config (they are then not "speed only", and the results say so); no change of tolerance or
implementation is made to make it pass.

## Build

`perf/rerank-speed` (from perf/gate7), `CARGO_TARGET_DIR=/tmp/sage-build-rerank`,
`cargo build --release --locked --features bundled-models --bin sage-cli` (as in
`gate7-METHOD.md`). One binary for all configs; configs differ only in `config.toml`.

## Quality (dev only; the sealed splits are never read or run)

Per config, with `CFG` = a TOML file holding only that config's `[search]` section:

1. `python3 eval/run_eval.py --split-dir eval/dev --sage-bin $BIN --config CFG` (default
   k = 5, non-scaled): `hit@1`, `hit@5` over answerable questions, search `abstain_acc` over
   the 15 unanswerable, `false_abstention` over the answerable.
2. Abstention uses the reranker's logits (`Calibration::rerank`, jina thresholds on the logit
   scale; `medium` = 0), so truncation or batching can move abstention: `python3
   eval/run_eval.py --split-dir eval/abstain-dev/tune --sage-bin $BIN --no-model-cache
   --answers --ask-arg=--no-llm --config CFG`: search `abstain_acc` (unanswerable),
   `false_abstention` (answerable), `ask_abstain_acc`, plus hit@1/hit@5 (reported only). The
   abstain-dev holdout is not run.

Abstention metrics are compared as **item counts** (rate × n).

## Speed (gate-7 harness, unchanged)

`eval/perf/gate7.py warm`, every process under `taskset -c 0-3`, sandbox HOME=SAGE_HOME with
the config's `config.toml` copied in, same 200 queries (`gate7-queries.txt`), per config:

- **500k store (decides)**: built exactly as in `gate7-METHOD.md` from a fresh read-only copy
  (extracted under `/tmp`) of the newest backup in
  `/mnt/nas/storage/backups/databases/sage-observatory/` with `knowledge::perf::subset_store`
  (first sources in store order until >= 500,000 memories). 20 warm-up queries, then 3
  repetitions of all 200; p95 over the 600 timed calls.
- **1k store**: learn store of the 1,000-page Gutenberg gate-7 corpus (re-fetched with
  `fetch_corpus_gutenberg.py`, checked against `gate7-corpus.tsv`), same warm protocol.
- **Full snapshot (~1.9M, informational)**: 20 warm-up + 1 repetition. Needs ~13 GB RSS; if
  the host has less than 14 GB available at the time, it is skipped and reported as such.

Timing runs are sequential, in order C0, C1, … C5 per store, never concurrent with each other
or with quality runs. C0 is re-measured here (today's host), so comparisons use same-session
numbers. The host's 1-minute load average is recorded before each timing run (other users'
background jobs are not controlled; noted).

## Bars and decision rule

A config is **acceptable** if all hold, against C0 measured in this job:

1. eval/dev `hit@1` ≥ C0 − 0.01 and `hit@5` ≥ C0 − 0.01;
2. abstention, both on eval/dev and on abstain-dev/tune: correct search abstentions (items)
   ≥ C0 − 1, false search abstentions (items) ≤ C0 + 1, and on tune `ask` correct abstentions
   ≥ C0 − 1;
3. warm p95 at the 500k store < 300 ms.

**Choice**: among acceptable configs, the highest eval/dev `hit@1`; tie → highest `hit@5`;
tie → lowest 500k p95. It becomes the default (`[search]` defaults) in a final commit, then
the full `cargo test` runs for the default features and for `observatory,bundled-models`
(known pre-existing failures from release/v0.9.0: `written_answers_end_to_end`, the MCP
per-request-era fallback test, the old-format index test). If no config is acceptable,
defaults stay C0 and the results say which bar each config missed.

Reported for every config: hit@1, hit@5, abstention counts, p95 at 1k / 500k / ~1.9M.

## Clean-up

Stores, the Observatory copy, the corpus and the build dir under `/tmp` are deleted at the
end. The backup is only read.
