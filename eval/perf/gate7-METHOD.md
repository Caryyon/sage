# Gate 7 (speed): pre-registered method

Gate 7 of SAGE 1.0: **learn 1,000 pages in < 5 min on a laptop; search p95 < 300 ms at 500k
memories; RAM documented.** This file is committed and pushed before any measurement is taken.
Results go to `gate7-RESULTS.md`; nothing here is changed after the runs (deviations, if any,
are listed in the results file).

## Build under test

- Branch `release/v0.9.0` at 0410495 (the v0.9.0 release candidate), on branch `perf/gate7`.
- Built as the release workflow builds the `sage` CLI:
  `cargo build --release --locked --features bundled-models --bin sage-cli`
  (BGE-small embedder and jina-reranker-v1-turbo-en compiled in; model files verified by
  `scripts/fetch-models.sh`). `sage version` must report `build features: bundled-models`.
- The only code added on this branch is a measurement helper, the ignored test
  `knowledge::perf::subset_store` (builds the 500k store, below). It is not in the binary.

## Machine and the "laptop" proxy

- Host: Intel Core i7-13700KF desktop (8 P-cores with HT + 8 E-cores, 24 threads, P-cores up to
  5.4 GHz), 46 GiB RAM, NVMe SSD, Linux 6.14.
- Laptop proxy: **every SAGE process runs under `taskset -c 0-3`**, i.e. logical CPUs 0-3 =
  2 P-cores with their hyperthreads (4 threads). This caps parallelism like a 4-thread laptop,
  but is **optimistic vs a real laptop**: desktop clocks and power budget (no thermal or
  battery throttling), DDR5 bandwidth, fast NVMe. A real mid-range laptop may be 1.5-2x slower
  on the compute-bound parts. Results state this next to each verdict.
- No other heavy jobs are started during the runs (the host's own background services keep
  running; noted, not controlled).

## Sandbox

`HOME=SAGE_HOME=<fresh dir under /tmp>` with a `.sage -> .` symlink (as in
`scripts/check-hermetic.sh`), all other `SAGE_*` variables unset. The real data dir and the
sealed eval set are never touched.

## Corpus: 1,000 pages

- Source: English Wikipedia (CC BY-SA 4.0), the 999 articles linked from
  "Wikipedia:Vital articles/Level 3" (list revision recorded by the fetcher), fetched once, one
  request per article at ~2 requests/s with a descriptive User-Agent, by
  `eval/perf/fetch_corpus.py`, into `/tmp` only.
- **Page** = ~500 words of running text: consecutive sentences of an article's plain-text
  extract (section headings removed), ending at the first sentence end at or after 450 words
  (hard cap 600 words). Corpus = page 1 of every article in title order, then page 2 of
  articles in title order, until 1,000 pages. One `.txt` file per page (`# <title>` line +
  text).
- The repository keeps only the manifest `eval/perf/gate7-corpus.tsv` (file, title, revision
  id, page number, word count, sha256 of each file), never the text.

## Query set

`eval/perf/gate7-queries.txt`: 200 fixed queries (general-knowledge questions and short
"what is X" queries on Level-3 topics), written before any run. The same 200 queries are used
at every store size. Query relevance is not scored here (gate 7 is speed only).

## Stores

1. **1k store**: the store `sage learn` builds from the 1,000 pages (learn run 1's store).
2. **500k store (primary for the search bar)**: real data, not synthetic. A read-only copy of
   the newest Observatory backup (format 2, embedder `fastembed:bge-small-en-v1.5`, ~1.9M
   memories of public-domain/open material) is extracted to `/tmp`; the helper
   `subset_store` takes its first sources in the store's source order until **>= 500,000
   memories**, copying their chunks, metadata and embeddings unchanged, and saves a new store
   (compacted base, no log). The backup itself is never modified.
3. **Full ~1.9M store (extra, informational)**: the extracted Observatory snapshot itself,
   searched read-only (files made read-only). Shows headroom beyond the bar.
- Fallback, used only if the CLI cannot open the Observatory format: a synthetic store from
  the 1k store via the existing `knowledge::perf::synthetic_scale_store` (perturbed copies) up
  to >= 500k memories; the results would say so.

## Commands and metrics

All via `eval/perf/gate7.py`; every process is
`/usr/bin/time -v taskset -c 0-3 sage …`.

- **Learn** (`gate7.py learn`): `sage learn <corpus_dir> --json` into a fresh empty store,
  **3 runs** (fresh store each). Before each run the corpus files are read once (page cache
  warm, so disk reads don't count). Metrics: wall time (harness clock), peak RSS (`time -v`),
  store size on disk (all files in the data dir), SAGE's own report (chunks added, elapsed).
- **Search, warm** (`gate7.py warm`), the gate metric: one long-lived `sage mcp` server (stdio
  MCP, how assistants use SAGE; store loaded once), the `search` tool with default arguments
  (hybrid BM25 + embedding retrieval, cross-encoder reranking of the top 10 candidates: the
  release default). Warm-up: the first 20 queries of the set once, not recorded. Then **3
  repetitions** of all 200 queries in file order; latency = client-side time from writing the
  request to reading the response. Metrics: p50/p95/p99 over the 600 timed calls (and per
  repetition), time from server start to the first search result (store load), peak RSS of the
  server process.
- **Search, cold CLI** (`gate7.py cold`): one `sage search "<q>" --json` process per query, so
  each includes process start, store load and (hybrid) model load. Two modes: default hybrid +
  reranker, and `--lexical-only` (BM25, no models). At the 1k store all 200 queries once per
  mode; at the 500k store the first 5 queries per mode (load-dominated, minutes would be
  wasted otherwise). Metrics: p50/p95/p99 wall time, max peak RSS. Informational.
- **Full ~1.9M store**: warm search, 20 warm-up + 1 repetition of the 200 queries, plus
  start-to-first-result and peak RSS. Informational.

## Bars (verdicts)

- **Learn**: PASS if **all 3** learn runs finish in < 300 s wall (under `taskset -c 0-3`).
- **Search**: PASS if the warm default-mode search **p95 over the 600 timed calls at the 500k
  store is < 300 ms** (under `taskset -c 0-3`). The 1k-store and cold-CLI numbers, and the
  lexical-only mode, are reported but don't decide the verdict.
- **RAM documented**: PASS when the results give peak RSS for learn and for search at 1k,
  500k (and ~1.9M), and propose the RAM-requirements text for the docs (as a diff in the
  results file; docs are not edited in this job).

If a bar fails: profile the biggest bottleneck (perf/flamegraph if available, otherwise
`SAGE_TIMING=1` per-stage search timings and a learn timing breakdown) and list 2-3 concrete
fixes with expected gains. No fixes are implemented in this job.

## Clean-up

After the runs the corpus, stores, Observatory copy and build dir under `/tmp` are deleted; only
the manifest, queries, harness, method and results stay in the repository.
