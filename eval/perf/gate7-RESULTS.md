# Gate 7 (speed): results on the v0.9.0 release candidate

Method: `gate7-METHOD.md` (pre-registered in 4fdefe0, pushed before any run). Build:
`release/v0.9.0` 0410495, `cargo build --release --locked --features bundled-models --bin
sage-cli` (`sage version`: `0.9.0`, `build features: bundled-models`). Every SAGE process ran
under `taskset -c 0-3` (2 P-cores + HT of an i7-13700KF desktop; **optimistic vs a real
laptop**, which may be 1.5-2x slower on compute-bound work). Raw numbers: see "Raw results".

## Verdict

| bar | measured (4 threads, desktop) | verdict |
|---|---|---|
| learn 1,000 pages < 5 min | **178.2 / 177.9 / 177.7 s** (3 fresh-store runs; 3,071 memories, 17 memories/s) | **PASS** (59% of the bar; a laptop 1.5-2x slower would land at ~4.5-6 min, so the margin is thin) |
| search p95 < 300 ms at 500k memories | **343.1 ms** (warm MCP `search`, default hybrid + reranker, 600 calls on a 500,034-memory real-data store; per repetition 342.1 / 337.2 / 344.2) | **FAIL** |
| RAM documented | peak RSS for learn and for search at 1k / 500k / 1.9M below; proposed docs diff at the end | **PASS** (once the diff is applied) |

Gate 7 is **not met**: search misses the bar by ~15%, and the cause is not scale (see
"Bottleneck").

## Deviations from the method

1. **Corpus.** The pre-registered Wikipedia fetch (`fetch_corpus.py`) was throttled by the
   Wikipedia API (HTTP 429 "too many requests" for unauthenticated clients, even at ~2
   requests/s) and never finished. Before the learn runs, the corpus was switched to
   public-domain Project Gutenberg books (`fetch_corpus_gutenberg.py`, committed in b3e40ee
   with the manifest before the learn runs): 4 books (Darwin *Origin of Species*, Plato *The
   Republic*, Marcus Aurelius *Meditations*, Einstein *Relativity*), same page rule, 1,000 pages,
   472,664 words, mean 473 words/page (426-586). sha256 per page: `gate7-corpus.tsv`. The query
   set was written for Wikipedia topics; relevance is not scored here, and every query still
   reranks 10 candidates, so the timed work is the same.
2. **Order.** The 500k and 1.9M search runs were taken before the corpus was ready (after the
   method commit); the learn runs and 1k-store searches came last. No other change.
3. The 1k store used for search is learn run 1's store, as planned.

## Raw results

### Learn (`sage learn <corpus> --json`, fresh store, page cache warm)

| run | wall | peak RSS | memories | store on disk |
|---|---|---|---|---|
| 1 | 178.23 s | 520.5 MiB | 3,071 | 8.35 MB |
| 2 | 177.90 s | 520.4 MiB | 3,071 | 8.35 MB |
| 3 | 177.72 s | 520.5 MiB | 3,071 | 8.35 MB |

### Search

| store | mode | n | p50 | p95 | p99 | max | start to first result | peak RSS |
|---|---|---|---|---|---|---|---|---|
| 1k (3,071 mem, 8.4 MB) | warm MCP, hybrid + rerank | 600 | 276.4 ms | **326.1 ms** | 352.7 ms | 371.8 ms | 0.8 s | 673 MiB |
| 1k | cold CLI, hybrid + rerank | 200 | 799.2 ms | 846.4 ms | 867.5 ms | 890.8 ms | - | 636 MiB |
| 1k | cold CLI, `--lexical-only` | 200 | 44.7 ms | 46.4 ms | 47.7 ms | 50.3 ms | - | 48 MiB |
| 500k (500,034 mem, 8,120 sources, 1.28 GB) | warm MCP, hybrid + rerank | 600 | 280.3 ms | **343.1 ms** | 376.1 ms | 426.9 ms | 6.4 s | 3,785 MiB |
| 500k | cold CLI, hybrid + rerank | 5 | 6,704 ms | 6,787 ms | - | 6,788 ms | - | 3,741 MiB |
| 500k | cold CLI, `--lexical-only` | 5 | 6,021 ms | 6,221 ms | - | 6,256 ms | - | 3,187 MiB |
| full snapshot (~1.93M mem, 4.95 GB) | warm MCP, hybrid + rerank | 200 | 312.4 ms | 382.1 ms | 411.9 ms | 430.8 ms | 45.7 s | 12,781 MiB |

500k store: the first 8,120 sources (in store order) of a read-only copy of the newest
Observatory backup, chunks/metadata/embeddings unchanged (`knowledge::perf::subset_store`).
The CLI read the Observatory format directly; the synthetic fallback was not needed.

## Bottleneck: the cross-encoder reranker, not the store size

`SAGE_TIMING=1` per-stage times of one search (`taskset -c 0-3`, after the store is loaded):

| stage | 1k store | 500k store |
|---|---|---|
| embed query | 7 ms | 7-8 ms |
| dense scan | 0.3-0.5 ms | 25-29 ms |
| BM25 | <0.1 ms | 0.3-2.8 ms |
| fuse + dedup | 0.5 ms | 0.5 ms |
| **rerank (10 pairs)** | **236-296 ms** | **187-277 ms** |
| store load + lexical index (cold only) | 27 ms | ~4,050 ms |

- The reranker (jina-reranker-v1-turbo-en int8, 10 (query, passage) pairs of up to 512 tokens,
  one ONNX run per pair) is **80-90% of a warm search at every size**. Even at 1k memories
  the p95 (326 ms) is over the bar. Going 1k → 500k adds only ~25 ms (dense scan); 500k →
  1.9M another ~40 ms.
- It is compute-bound: the same rerank took ~180 ms on 8 threads and ~135 ms on 16
  (`taskset -c 0-7` / `0-15`), so a real laptop would be slower, not faster, than these numbers.
- (perf / cargo-flamegraph are not installed on the host; the stage timings above are the
  built-in profiler.)

## Proposed fixes (not implemented here)

1. **Cap the reranker's input at 256 tokens per pair** (now 512; `RerankSpec::max_tokens`).
   Gutenberg/Observatory passages fill the window, and a 6-layer encoder's cost grows at least
   linearly with sequence length. Expected: rerank ~2x faster (~100-140 ms), warm p95 at 500k
   **~200 ms**. Must be checked on the dev split (hit@1 with the reranker was +0.10; the
   query and the passage start usually carry the match).
2. **Rerank fewer candidates when the fused ranking is already decisive**: e.g. 5 instead of
   10 by default, or skip the reranker when the fused top-1 has a large margin and full
   key-term coverage. Rerank cost is linear in the pair count. Expected: -40-50% rerank time
   (p95 ~200 ms at 500k), and a big cut on easy queries. Needs the dev-split hit@1/abstention
   re-check (the abstention signals use the reranker margin).
3. **Run the 10 pairs as one padded batch with a static-quantized or fp32 model** instead of
   10 separate int8 runs (per-run dynamic quantization is why batching is avoided today).
   Removes per-run overhead and uses the 4 threads better. Expected: -20-40% rerank time;
   fp32 costs ~2x model size (38 → ~150 MB in the binary). Lower confidence than 1-2.

Fix 1 + 2 together should put p95 well under 300 ms even with a 1.5-2x laptop penalty. Separate,
for cold CLI use: persist the BM25 index (or build it lazily) so a one-shot `sage search` at
500k does not spend ~4 s rebuilding it on every start (and ~45 s to open a ~1.9M store).

## Proposed docs diff (RAM requirements; not applied)

```diff
--- a/docs/GETTING_STARTED.md
+++ b/docs/GETTING_STARTED.md
@@ ## Where your data lives
+## How much memory and disk it needs
+
+Measured with the v0.9.0 release binary on 4 CPU threads (eval/perf/gate7-RESULTS.md):
+
+| what SAGE knows | on disk | RAM while searching (`sage mcp`, warm) | load at start |
+|---|---|---|---|
+| ~3,000 memories (1,000 pages) | ~8 MB | ~0.7 GB | <1 s |
+| 500,000 memories | ~1.3 GB | ~3.8 GB | ~6 s |
+| ~1.9 million memories | ~5 GB | ~12.5 GB | ~45 s |
+
+Learning uses ~0.5 GB on top of the store and runs at ~17 memories a second on 4 threads
+(1,000 pages of ~500 words in ~3 minutes). A one-shot `sage search` loads the store each
+time, so for big stores prefer `sage mcp` (it loads once); `--lexical-only` needs no models
+and ~50 MB on a small store. Rule of thumb: RAM ~ 2.5x the store's size on disk, plus ~0.6 GB
+for the embedder and reranker.
```
