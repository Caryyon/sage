# SAGE evaluation set and harness

This is the yardstick for v0.7 and later (see `docs/v0.7-learning-design.md`). It measures
the product promise:

> Feed SAGE your documents, ask questions, and it answers correctly from them with
> citations. When the documents don't contain the answer, it says it doesn't know.

Everything here is fictional: people, companies, projects, ports, IDs and dates were made up
so that a language model cannot answer from memory and must use the documents.

## Rules

1. **Tune on dev only.** `eval/dev/` is for development. Read it, debug against it, and set
   thresholds on it.
2. **The test split is sealed.** It lives outside the repo in `~/sage-eval-sealed/test/`
   (mode 700). Don't open its documents or questions, don't copy anything from it into the
   repo, and don't change code because of a single test question. Run it only to report
   milestone numbers. The harness hides test question text automatically (see `--quiet-test`).
3. **Report numbers, not impressions.** A commit that claims an improvement cites the dev
   numbers, and test numbers at milestones, with the exact command used.
4. **Don't edit questions to make a system pass.** If a question really is wrong (for
   example its evidence is ambiguous), fix it in its own commit, say why, log it in
   `AUDIT.md` (for test, in `~/sage-eval-sealed/test/AUDIT.md`), and rerun
   `validate_split.py`.

## Layout

```
eval/
  run_eval.py          harness (python3, stdlib only)
  validate_split.py    checks a split's questions against its documents
  AUDIT.md             log of every change to the dev questions, docs and harness
  dev/
    docs/              16 documents: what gets learned
    versions/          <stem>.v2<ext>: second version of one doc, for the re-learn test
    pdf-src/           Markdown sources of the two PDFs (not learned)
    questions.jsonl    82 questions
  results/             default output dir for dev runs (git-ignored)
  mcp/                 `sage mcp` against real MCP clients (1.0 gate 9): mcp/README.md
~/sage-eval-sealed/
  test/                same layout and design, different documents and questions
  results/             default output dir for test runs
```

## Split design

Both splits share one design and have no documents or entities in common.

Each split has **16 documents**, about 500 to 1,300 words each:

| format | count | dev | test |
|---|---|---|---|
| Markdown with nested headings | 7 | ops runbook, project charter, recipe collection, travel itinerary, staff handbook, hobby electronics project, board game rules | ops runbook, migration plan, bakery recipe binder, travel itinerary, lab safety manual, apiary guide, RPG campaign guide |
| Markdown, two versions | 1 | community garden policies | cycling club handbook |
| Plain `.txt` | 4 | memo, incident retro notes, personal letter, long operations log | memo, sprint planning notes, personal letter, long brewing log |
| HTML (wiki export with nav, sidebar, script, style and footer noise) | 2 | radio club wiki, API error reference | chess club wiki, migration tool error catalogue |
| PDF (pandoc to ODT to LibreOffice PDF) | 2 | charity annual report, espresso machine manual | library annual report, 3D printer manual |

The documents overlap on purpose, so retrieval has to tell them apart:

- two services in each split have "Staging" and "Production" deployment sections with
  different port numbers;
- two people share a first name (dev: Maria Okafor and Maria Lindqvist, Tomas Brennan and
  Tomas Ferreira; test: Samuel Achebe and Samuel Whitlock);
- membership fees, error codes, whale-watching departures, honey yields and similar facts
  show up in several documents;
- one long log per split has dozens of near-identical entries (backfill jobs, batches).

## Question categories

Each split has 82 questions (one JSON object per line):

| category | n | what it tests |
|---|---|---|
| `lookup` | 20 | a fact in the body of a document, not in the opening paragraph |
| `heading` | 10 | the answer paragraph doesn't name its subject; only its heading does (for example "Rollback" > "Expect the whole procedure to take about seven minutes"). The question also avoids words that would pick out the paragraph without its heading |
| `paraphrase` | 10 | the question shares few words with the evidence ("vacation" for "paid holiday", "nut tree" for "walnut tree"); at most one distinctive word in common |
| `exact-term` | 10 | IDs, codes, ports, versions and rare names (`KES-1418`, `PTG-E409`, `HCR-58210`) |
| `disambiguation` | 8 | the same kind of fact appears in several documents, and the question names which one |
| `relearn` | 4 | answerable correctly only from the v2 version of the two-version document; `stale` holds the v1 value |
| `near-miss` | 10 | **unanswerable**: asks for an attribute of a real entity that the documents never state (a phone number, a price, a founding year) |
| `out-of-domain` | 5 | **unanswerable**: general knowledge unrelated to the documents |
| `book-detail` | 5 | an obscure detail from one of the Gutenberg books in `~/.sage/corpus`; used only in the scaled run |

### Question schema

```json
{"id": "dev-061", "question": "...", "category": "relearn", "answerable": true,
 "answers": ["60 dollars", "$60", "60"],
 "evidence": ["The annual fee for a full plot is 60 dollars"],
 "doc": "docs/elm-hollow-garden-policies.md",
 "notes": "v1 value: 45 dollars.", "stale": ["45 dollars"]}
```

- `answers`: accepted answers and aliases. An answer is correct if any of them appears in it.
- `evidence`: short spans (5 to 25 words) copied word for word from the text a reader sees:
  raw text for `.md` and `.txt`, visible text for `.html`, `pdftotext` output for `.pdf`.
  Each span occurs in exactly one document of its split, and in none of the distractor
  books, which `validate_split.py` enforces (the book check needs `--distractors`).
- `doc`: the gold document (`distractors/pgNNNN.txt` for `book-detail`; empty for
  out-of-domain questions).
- `stale` (relearn only): v1 values that must no longer be returned.
- Unanswerable questions have `answerable: false` and empty `answers` and `evidence`.

## Matching and metrics

**Normalisation.** Text goes through NFKC, accents are stripped, text is lower-cased,
thousands separators are dropped (`4,800` becomes `4800`), and only letter and digit runs
are kept. A span "appears" in a text if its token sequence occurs contiguously in the text's
token sequence. Quotes, markdown markup, bullets and line breaks therefore make no
difference, but every word must be present and in order.

**Retrieval** (`sage search <q> --json`, top `k`, default 5), for answerable questions:

- `hit@1`, `hit@3`, `hit@k`, `mrr`: the rank of the first hit whose `text` contains a gold
  evidence span. Rank means 1-based position in the returned list. The CLI's own `rank`
  field is used only to order the hits (when every hit has an integer one). The run warns
  if those ranks aren't 1..n, so a 0-based rank can't shift hit@1 or MRR.
- `focused_hit@k`: the same, but only hits of at most `--focus-words` (600) words count.
  This stops a system from scoring by returning whole documents: v0.6 stores one entry per
  document, so its plain `hit@k` mostly measures document retrieval.
- `words_per_hit`: the mean size of returned hits. Read it next to `hit@k`.
- `lenient_hit@k` (diagnostic only): at least 60% of a span appears as one contiguous run.
  A gap between this and `hit@k` points to chunk boundaries cutting through evidence.
- `doc_hit@1` and `doc_hit@k` (v0.7 only): the hit's `source` is the gold document.
  v0.6 reports `source: "learned"`, so it can't be scored on this.

**Abstention.**

- `abstain_acc`, for unanswerable questions: v0.7 search abstains if `confidence == "none"`
  (or, if the output has no `confidence` at all, if it has zero hits); `ask` abstains if
  `mode == "abstained"`. `ask_abstain_or_refusal` also counts a generated answer that says
  it doesn't know (regex in `run_eval.py`). v0.6 has no confidence, so for v0.6 this is the
  fraction of questions that returned zero hits. v0.6 exits with code 1 when a search finds
  nothing, but still prints valid JSON with an empty `results` list. The harness counts
  that as zero hits, not as an error.
- `false_abstention`, for answerable questions: the same signals, firing when they
  shouldn't.

**Re-learning.** All documents are learned, then `versions/<stem>.v2<ext>` is copied over
`docs/<stem><ext>` in the sandbox copy (same path) and that file is learned again.
`relearn_correct` means v2 evidence is in the top k and no `stale` value is in the top hit.
For v0.7, the harness also learns the unchanged docs a second time before the v2 step and
records the time (`learn_noop_seconds`). It should be close to zero.

**Answers** (`--answers`, v0.7 only):

- `answer_acc`: any accepted answer appears in the answer text. For relearn questions the
  answer must also contain no stale value.
- `answer_acc_cited`: the answer is correct and a citation points at the gold document, or
  at a source whose retrieved passage contains the evidence.

**Latency.** Wall-clock time for learning (docs, no-op re-learn, v2, distractors), and p50
and p95 per query for `search` and `ask`, including process start-up. The `elapsed_ms`
values the CLI reports for search are also aggregated.

**Errors.** A non-zero exit code (apart from the v0.6 empty-result case above) or output
that contains no JSON object counts as a miss. It is never counted as an abstention. Log
lines around the JSON object are tolerated. The count of such failures is reported as
`errors` (and `askErr` for `ask`), both in the table and in the results JSON.

Book-detail questions are only loaded with `--scaled`, so non-scaled numbers exclude them.

## CLI contracts used by the harness

v0.6 (the installed `~/.sage/bin/sage`, 0.6.3):

- `sage learn <file> --fastembed`, one file at a time. It can't read PDFs; those failures
  are recorded.
- `sage search <q> --json -n k` returns
  `{"query", "results": [{"relevance", "source": "learned", "text"}], "total"}`.

v0.7 (the contract for this work):

- `sage learn <paths...>`
- `sage search <q> --json --limit k` returns
  `{"query", "confidence": "high|medium|low|none", "hits": [{"rank", "source", "title", "heading_path", "text", "score", "relevance"}], "elapsed_ms"}`.
  `text` must contain the passage itself. The harness matches evidence against `text` only.
  Since v0.8 every hit also has `chunk_id`, and with corrections on (the default since
  amendment A8, detector v4; `--config eval/research/corrections-on.toml` pins v0.8's detector
  v2) a hit that a newer passage corrects has `superseded_by` (`chunk_id`, `source`, `title`,
  `learned_at`, `rank`, `statement`, `updates`). The harness records both. Plain v0.7 output
  needs `--config eval/research/corrections-off.toml`.
- `sage ask <q> --json` returns
  `{"question", "answer", "mode": "generated|extractive|abstained", "citations": [{"n", "source", "title"}], "retrieval": {...search json...}, "engine"}`.

## Running

```bash
cd ~/Code/sage

# 0. Check a split after editing it (also checks book spans against the corpus)
python3 eval/validate_split.py --split-dir eval/dev --distractors ~/.sage/corpus

# 1. Dev, retrieval only (v0.7 build)
export CARGO_TARGET_DIR=/tmp/sage-build-main
cargo build --release --bin sage-cli   # the product CLI target; installed as `sage`
python3 eval/run_eval.py --split-dir eval/dev --sage-bin $CARGO_TARGET_DIR/release/sage-cli

# 2. Dev with answers (uses whatever engine 'sage ask' picks; --ask-arg=--no-llm for extractive)
python3 eval/run_eval.py --split-dir eval/dev --sage-bin $CARGO_TARGET_DIR/release/sage-cli --answers

# 2b. Dev with answers from a chosen LLM: --config copies a TOML file into the sandbox as
#     config.toml, e.g. /tmp/llm.toml containing
#       [llm]
#       provider = "ollama"
#       model = "qwen3.5:4b"
python3 eval/run_eval.py --split-dir eval/dev --sage-bin $CARGO_TARGET_DIR/release/sage-cli --answers \
    --config /tmp/llm.toml

# 3. Scaled: add the ~20 Gutenberg books as distractors and score book-detail questions
python3 eval/run_eval.py --split-dir eval/dev --sage-bin $CARGO_TARGET_DIR/release/sage-cli \
    --scaled --distractors ~/.sage/corpus --answers

# 4. v0.6 baseline (installed binary)
python3 eval/run_eval.py --split-dir eval/dev --sage-bin ~/.sage/bin/sage --cli v06

# 5. Sealed test split, milestone runs only (question text is never printed or stored)
python3 eval/run_eval.py --split-dir ~/sage-eval-sealed/test \
    --sage-bin $CARGO_TARGET_DIR/release/sage-cli --answers
```

Useful flags: `--out results.json`, `--k 5`, `-v` (per-question lines, dev only),
`--only heading,paraphrase`, `--limit N`, `--keep-sandbox`, `--learn-arg`, `--search-arg`
and `--ask-arg` (pass extra CLI flags through), `--no-model-cache`.

`--config FILE` copies `FILE` into the sandbox as `config.toml` before anything runs, so the
binary under test reads it as its own config (for example an `[llm]` section choosing the
answer engine; see `config.example.toml`). Without it the sandbox has no config file, and
`sage ask` uses a local Ollama if one has a chat model, else extractive answers. The file
must not be under `~/.sage` (the harness refuses), and its full text is recorded in the
results JSON as `meta.config_toml`, so don't put secrets in it (API keys belong in the
environment variable named by `api_key_env`).

Whether search reranks depends on the binary and the model cache: a `bundled-models` build
always does; a default build does only if the reranker's files are in the shared
`--model-cache`. `sage status --json` in the sandbox (`reranker.active`) tells which.

The results JSON has `meta`, `learn` (per-command timings and failures), `latency`,
`summary` (overall, answerable, unanswerable, per category) and `questions` (per-question
ranks, flags and hits; with `--quiet-test` the question, hit and answer text are left out).

### Research builds: `--dream`

For the Memory Cube research track (`docs/research/memory-cube-design.md`, amendment A3),
`--dream` runs `sage dream --json` once, after learning and before the questions, with any
`--dream-arg` flags; its exit code, time, report (withheld in quiet mode) and `status --json`
afterwards are stored in `meta.dream`. A failed dream stops the run. Hits also record the
reranker's `rerank_score` (null in plain v0.7 output) and, with `--search-arg=--cube`, the
`chunk_id`, `via` and `superseded_by` fields and the search's `cube` object (not in quiet mode).

## Sandbox and safety

Each run creates a fresh `/tmp/sage-v07-eval-XXXX`, sets both `HOME` and `SAGE_HOME` to it,
and creates a `.sage -> .` symlink inside it, so every legacy path variant lands in the
sandbox. It also points `XDG_*` and `HF_HOME` inside the sandbox and drops other `SAGE_*`
variables. The documents are copied into the sandbox before learning, and the sandbox is
deleted at the end unless `--keep-sandbox` is passed. Downloaded models (not knowledge) go
to a shared `--model-cache` (default `/tmp/sage-v07-model-cache`), which is symlinked in as
`models/`, `.cache/` and `.fastembed_cache/` to avoid a download on every run.
The harness refuses to run if the sandbox or the cache resolves inside `~/.sage`.

## Baseline: v0.6.3 on dev

Command 4 above, re-run 2026-11-29 after the audit (`AUDIT.md`) on the audited questions
with the fixed harness. "-" means not applicable.

Retrieval only, k=5. The two PDFs fail to load (v0.6 reads only UTF-8 text). v0.6 stores one
entry per document, so each hit is a whole document: look at `foc@5` and `wds/hit`, not just
`hit@5`. Re-learning the v2 document is skipped as a duplicate, so every relearn question is
answered with stale content. v0.6's only abstention is returning zero hits (its 0.5 cosine
cutoff). That happens for all 5 out-of-domain questions, none of the near-misses, and one
short answerable question (dev-057). The pre-audit table showed abstAcc 0.000 because the
harness counted v0.6's zero-result exit code as an error.

Non-scaled: documents learned in 9.6 s (2.5 s in an earlier run on a quieter machine);
search p50 245 ms, p95 590 ms.

```
category                 n     hit@1     hit@5       mrr     foc@5     len@5   wds/hit falseAbst   abstAcc   relearn    errors
------------------------------------------------------------------------------------------------------------------------------
ANSWERABLE              62     0.468     0.726     0.575     0.145     0.758       703     0.016       -       0.000         0
UNANSWERABLE            15       -         -         -         -         -         -         -       0.333       -           0
lookup                  20     0.400     0.800     0.575     0.150     0.800       688     0.000       -         -           0
heading                 10     0.600     0.800     0.683     0.000     0.800       726     0.000       -         -           0
paraphrase              10     0.800     0.800     0.800     0.400     0.800       678     0.000       -         -           0
exact-term              10     0.500     0.700     0.583     0.100     0.700       740     0.000       -         -           0
disambiguation           8     0.250     0.750     0.438     0.125     0.750       751     0.125       -         -           0
relearn                  4     0.000     0.000     0.000     0.000     0.500       619     0.000       -       0.000         0
near-miss               10       -         -         -         -         -         -         -       0.000       -           0
out-of-domain            5       -         -         -         -         -         -         -       1.000       -           0
OVERALL                 77     0.468     0.726     0.575     0.145     0.758       703     0.016     0.333     0.000         0
```

Scaled (`--scaled --distractors ~/.sage/corpus`, 20 books): books learned in 184 s (599 s
in the pre-audit run), store 18.7 MB; search p50 242 ms, p95 261 ms (the pre-audit run
measured 2193 / 4327 ms, so latency varies a lot with machine load). With the books loaded,
some passage always passes v0.6's cutoff, so it abstains on nothing.

```
category                 n     hit@1     hit@5       mrr     foc@5     len@5   wds/hit falseAbst   abstAcc   relearn    errors
------------------------------------------------------------------------------------------------------------------------------
ANSWERABLE              67     0.358     0.567     0.440     0.104     0.597      1052     0.000       -       0.000         0
UNANSWERABLE            15       -         -         -         -         -         -         -       0.000       -           0
lookup                  20     0.350     0.650     0.483     0.150     0.650      1064     0.000       -         -           0
heading                 10     0.500     0.700     0.583     0.000     0.700      1044     0.000       -         -           0
paraphrase              10     0.700     0.800     0.725     0.400     0.800      1089     0.000       -         -           0
exact-term              10     0.300     0.600     0.387     0.000     0.600       918     0.000       -         -           0
disambiguation           8     0.250     0.500     0.354     0.000     0.500      1088     0.000       -         -           0
relearn                  4     0.000     0.000     0.000     0.000     0.500      1056     0.000       -       0.000         0
near-miss               10       -         -         -         -         -         -         -       0.000       -           0
out-of-domain            5       -         -         -         -         -         -         -       0.000       -           0
book-detail              5     0.000     0.000     0.000     0.000     0.000      1137     0.000       -         -           0
OVERALL                 82     0.358     0.567     0.440     0.104     0.597      1052     0.000     0.000     0.000         0
```

## Known limitations

- Answer matching is substring-based. A verbose answer can contain an accepted alias by
  accident, and a correct answer phrased in an unexpected way can miss. Treat `answer_acc` as
  a trend, and read `answer` in the dev results when it moves.
- Normalisation keeps only letters and digits, so symbols vanish: `6%` matches like `6`,
  `£35` like `35`, and `-2` like `2`. An alias written with a symbol therefore accepts any
  answer that contains the bare number.
- Near-miss questions are judged only by the abstention signal. A system that abstains but
  gives a wrong reason still scores as correct.
- 62 answerable questions per split means one question is about 1.6 points. Differences of
  a few points between runs are noise.
- The out-of-domain set is small (5 questions). Most of the abstention signal comes from the
  near-miss questions.
