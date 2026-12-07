# Research evaluation: does the Memory Cube earn its place?

This is the yardstick for the research track in `docs/v0.7-learning-design.md` ("Research
track: the Memory Cube"). It measures what the cube and "dreaming" are supposed to make SAGE
better at, from the user's side, without looking at any implementation:

1. **Connecting ideas across documents** (association): questions whose answer needs two
   memories joined by something the question never names.
2. **Summarising what it knows about a topic** (consolidation).
3. **Corrections win**, **one-shot learning**, **importance** (salience) and **abstention**,
   so that nothing the cube adds quietly breaks them.

It complements, and does not replace, `eval/run_eval.py` (the v0.7 product eval). A research
build must pass both: this eval for the gain, the v0.7 eval for "no category regresses".

Everything here is fictional (people, companies, places, numbers), so a language model can't
answer from memory.

## Rules

Same discipline as `eval/README.md`:

1. **Tune on dev only.** `eval/research/dev/` is for development.
2. **The test split is sealed.** It lives in `~/sage-eval-sealed/research-test/` (mode 700).
   Don't open it, don't copy anything from it into the repo, and don't change code because
   of a single test question. Run it only at milestones. Both scripts go quiet
   automatically under `~/sage-eval-sealed` (no question, span, hit or answer text is
   printed or stored).
3. **Report numbers, not impressions**, with the exact command, and test numbers only as
   aggregates.
4. **Don't edit questions to make a system pass.** Fix a wrong question in its own commit,
   log it in `AUDIT.md` (test: `~/sage-eval-sealed/research-test/AUDIT.md`), and rerun the
   validator.

## Layout

```
eval/research/
  run_research_eval.py         harness (python3, stdlib only; imports eval/run_eval.py)
  validate_research_split.py   checks a split (imports eval/run_eval.py, eval/validate_split.py)
  fake_sage.py                 tiny fake CLI to test the harness's --variant/--dream paths
  test_research_harness.py     unit checks of the scoring on synthetic hits (no sage needed)
  AUDIT.md                     log of checks and changes (dev)
  dev/
    docs/            25 documents, learned first (the corpus)
    later/           5 documents learned later by the timeline (corrections)
    salience/        8 short documents learned later, half with --important
    timeline.jsonl   38 ordered steps run after the corpus (remember / learn, +-important)
    questions.jsonl  91 questions
  results/           baseline-v0.7.md; run JSON (git-ignored)
~/sage-eval-sealed/research-test/   same layout and design, different world
```

## Split design

Both splits share one design and have no people, places or organisations in common
(checked mechanically: the capitalised words they share are all common words such as
"Budget" or month names, and they share a single 7-word run of text, the stock phrase "and
is the main contact for the"). Questions follow the same plan, so a few are
phrased alike in both splits; their answers are world-specific. Each split is one fictional world: dev is a 60-person sensor
company with seven code-named projects plus the personal notes of one employee; test is a
marine conservation charity with seven code-named programmes plus the same kind of
personal notes. Each has 25 documents of 280 to 600 words (plain text and Markdown:
charters, specs, meeting notes, minutes, an incident review, an email thread, a newsletter,
travel bookings, a sign-up sheet, a journal, household notes, a letter).

The documents are deliberately interlinked: a project names its lead, a newsletter
mentions the lead by a nickname, a booking file names a place another document only
calls "the venue", and so on.

### Learning order

The harness learns `docs/` first (and the distractor books with `--scaled`), then runs
`timeline.jsonl` in order. Each step is one of:

```json
{"id": "t02", "action": "remember", "text": "The workshop wifi password is ...", "important": true, "purpose": "..."}
{"id": "t04", "action": "learn", "path": "later/obsidian-console-port.txt", "important": false, "purpose": "..."}
```

`important: true` adds `--important` to `sage remember` / `sage learn`. Notes are referred to
as `note:<step id>` in the questions.

### Categories (per split)

| category | n | what it tests | gold |
|---|---|---|---|
| `association` | 26 | the answer needs two facts in different documents, joined by an entity (a person, place, supplier, role) that the question doesn't name | an evidence span per hop (`anchor` = the hop the question points at, `target` = the hop that holds the answer) + accepted answers |
| `topic-summary` | 12 | "What do you know about X?" | 5 to 8 key facts over 2 to 4 sources, each with a span (and, rarely, alternative spans) and short answer keys |
| `correction` | 10 | a later document or note contradicts an earlier one ("the admin console is served on port 7643"); 5 learned as files, 5 as notes | new span + value, stale span + value |
| `salience` | 10 | two similar memories, one learned with `--important`; the question is ambiguous between them. Secondary metric that documents the intended behaviour | important span/answers, other span/answers, learning order |
| `one-shot` | 8 | a fact taught once with `sage remember`, asked in paraphrase (at most one content word in common) | span + answers |
| `direct` | 10 | **control**: the target hop of an association question asked directly, by the bridge's own name. If `direct` is high and `association` low, the passage is retrievable and the missing piece is the association | span + answers |
| `unanswerable` | 15 | 10 near-miss (4 of them "broken chains": shaped exactly like an association question, but the second hop doesn't exist) and 5 out-of-domain | none |

Association details, per split: bridge types `same-name` (18; the bridge entity is written
the same way in both documents, e.g. "Priya"), `alias` (3 to 4; "Teodor Malik" / "Teo"),
`role` (1; "our QA lead" / "head of quality") and `partial` (3 to 4; "Vale of Tarrow Water
Board" / "the Tarrow water people"); 24 forward and 2 reverse (the question describes the
target and asks for something in the anchor document). Results are broken down by bridge
type and direction.

Learning order in salience alternates (5 pairs important-first, 5 plain-first), so that
a system that simply prefers the newer (or older) memory scores about 0.5, not 1.0.

Corrections never restate the old value in the correcting text, and the stale value
occurs in nothing that is learned after it.

### Question schema

Common fields: `id`, `category`, `question`, `answerable`, `answers`, `notes`. Then:

```json
{"category": "association", "hops": [{"role": "anchor", "doc": "docs/a.md", "evidence": "..."},
                                     {"role": "target", "doc": "docs/b.md", "evidence": "..."}],
 "bridge": {"anchor_form": "Teodor Malik", "target_form": "Teo", "type": "alias"}, "direction": "forward"}
{"category": "topic-summary", "topic": "...", "answers": [],
 "key_facts": [{"doc": "...", "evidence": "...", "answers": ["..."]}]}
{"category": "correction", "evidence": ["new span"], "doc": "later/x.txt", "stale": ["old value"],
 "stale_evidence": ["old span"], "stale_doc": "docs/y.md", "correction_step": "t04"}
{"category": "salience", "evidence": ["important span"], "doc": "note:t02", "other_answers": ["..."],
 "other_evidence": ["..."], "other_doc": "note:t03", "order": "important-first", "learned_via": "remember"}
{"category": "one-shot" | "direct", "evidence": ["..."], "doc": "note:t01" | "docs/..."}
{"category": "unanswerable", "subtype": "near-miss" | "out-of-domain",
 "probe": {"entity": ["..."], "attribute": ["..."]}}
```

A hop or a key fact may also carry `"alternatives": [{"doc": "...", "evidence": "..."}]`:
the same information stated word for word somewhere else (a loans-table row that repeats a
sentence, a second document that places the same event at the same venue). A hit holding the
span *or* any alternative finds that hop or fact. Alternatives are used sparingly and only
for statements of the same fact; each is listed in `AUDIT.md`.

Evidence spans are copied word for word from the text a reader sees, and matched with the
v0.7 eval's normalisation (`eval/README.md`: NFKC, accents stripped, lower case, only
letter and digit runs, contiguous token match).

## Validation

```bash
python3 eval/research/validate_research_split.py --split-dir eval/research/dev --distractors ~/.sage/corpus --report
python3 eval/research/validate_research_split.py --split-dir ~/sage-eval-sealed/research-test --distractors ~/.sage/corpus
```

It fails on any of:

- a span (or alternative) that isn't verbatim in its source, or that occurs (normalised)
  anywhere else in the split, or more than once, or in a distractor book;
- evidence of the wrong type (hop and key-fact `evidence` is one string; the other
  categories' `evidence`, `answers`, `stale`... are lists of strings: the harness would read
  a bare string as one-letter spans);
- an association question without exactly one anchor and one target hop, where an accepted
  answer occurs in an anchor source, no accepted answer occurs in a target source, the
  bridge's anchor or target form is not in its source, the question contains the bridge's
  target form, or **the question shares a distinctive term with a target source**. A term
  is distinctive if its light-stemmed form occurs in at most `--df-max` (default 5) of the
  split's 63 sources (25 docs, 13 later files, 25 notes); numbers of two or more digits
  count as terms. `--report` lists every shared term with its source frequency;
- a topic summary with fewer than 5 or more than 10 facts, or facts from fewer than 2 or more
  than 4 sources;
- a correction learned before its stale source, a `correction_step` that isn't the step
  learning the correcting source, a stale value in the correcting source or in anything
  learned after the stale source, or values outside their spans;
- a salience pair whose `important` flags or `order` disagree with the timeline, or whose
  answers leak into the other span.

It warns (for a human to review) when another source holds both an accepted answer and a
distinctive question term (a possible single-source shortcut), when a key fact's answer key
also sits in another key fact's span (it would credit one fact for the other), when a stale
value also occurs in an unrelated sentence learned with the corpus, when a one-shot
paraphrase shares more than one content word with its note, and wherever a near-miss probe's
entity and attribute terms co-occur in a paragraph (or an out-of-domain term appears at all).

`python3 eval/research/test_research_harness.py` checks the harness's scoring against this
README on synthetic hits (hop logic, alternatives, coverage, correction wins, salience,
errors as misses, abstention, bootstrap CIs, paired deltas).

Current state (2026-11-30, after the audit in `AUDIT.md`): both splits 0 errors.
Association overlap with the target source: dev, 0 of 26 questions share a distinctive
term; on average 0.50 shared content terms per question, the rarest in 7 of 63 sources (all
generic: "team", "year", "work", "gateway"). Test: 0 of 26, mean 0.46, rarest in 6 of 63.
An independent check (BM25 over paragraphs, exact and Porter-stemmed tokens) ranks no
target paragraph near the top for its question alone. The remaining warnings were reviewed
by hand (listed in `AUDIT.md`).

## Harness

```bash
SAGE=/tmp/sage-build-r1-eval/release/sage-cli

# v0.7 baseline, retrieval only (K = 5 and 10)
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE

# with answers: extractive (no LLM) or through an LLM chosen by a config file
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --answers --ask-arg=--no-llm
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --answers --config /tmp/llm.toml

# scaled: 20 Gutenberg books learned as distractors after the corpus
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE --scaled --distractors ~/.sage/corpus

# research build: a variant passes extra flags (built in: cube -> --cube on search and ask)
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $RESEARCH --variant cube
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $RESEARCH \
    --variant cube --variant-map my-variants.json   # {"cube": {"learn": [...], "search": ["--cube"], ...}}

# dreaming: evaluate, 'sage dream --json' (no new input), evaluate again, report paired deltas
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $RESEARCH --dream
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $RESEARCH --dream-null  # control

# sealed test split (milestones only; quiet automatically)
python3 eval/research/run_research_eval.py --split-dir ~/sage-eval-sealed/research-test --sage-bin $SAGE
```

What it does, in order:

1. Creates a fresh `/tmp/sage-r1-research-XXXX` sandbox with `HOME` = `SAGE_HOME` = the
   sandbox and a `.sage -> .` symlink (the same sandboxing as `eval/run_eval.py`: other
   `SAGE_*` variables dropped, `XDG_*` and `HF_HOME` inside the sandbox, refuses anything that
   resolves into `~/.sage`). Copies the split into it, and `--config` as `config.toml`.
2. `sage learn docs/*` (one call), then the books with `--scaled`.
3. The timeline, step by step. If the CLI rejects the important flag, the step is retried
   without it and counted in `important_rejected` (salience then measures nothing; the
   run says so). `--no-important-fallback` makes that a failure instead.
4. For every question and every K in `--ks` (default `5,10`): `sage search <q> --json -n K`
   (one process per K; `--single-search` runs only the largest K and truncates). With
   `--answers`, `sage ask <q> --json --no-record` (`--ask-k N` adds `-k N`; `--record-asks`
   drops `--no-record`). `--no-record` is the default so that asking during the "before"
   phase can't change what the "after" phase sees.
5. With `--dream`: `sage dream --json` (+ the variant's dream flags and `--dream-arg`), its
   JSON report and the store size are recorded, then step 4 runs again. If the dream exits
   non-zero, the after phase is skipped. `--dream-null` skips the dream: the deltas then
   measure run-to-run drift and should be zero for a deterministic system.

`--variant NAME` looks the name up in the built-in map (`cube`: `--cube` on search and
ask) merged with `--variant-map FILE.json`, whose entries may set flags for `learn`,
`remember`, `search`, `ask` and `dream`. `--learn-arg`, `--search-arg`, `--ask-arg` and
`--dream-arg` add flags without a map.

**Since v0.8 corrections are a product feature: experimental, off by default**
(`[memory] corrections`, the frozen CORR5). A plain run of a v0.8 binary is therefore A0 (v0.7's
plain path); the product's CORR5 arm runs with `--config eval/research/corrections-on.toml`.
Research arms that need v0.7's plain path (A0, and every `--cube` arm, whose plain learn would
otherwise also maintain the product's `cube.index.bin`) pin it with
`--config eval/research/corrections-off.toml`, so they don't depend on the default. The
frozen-behaviour check of the product compares its lists with the frozen ones:

```bash
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE \
    --config eval/research/corrections-on.toml --out on.json
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $SAGE \
    --config eval/research/corrections-off.toml --out off.json
python3 eval/research/frozen_corrections_check.py --ref eval/research/results/frozen/cube-A5-rd-CORR5-pin.json --new on.json
python3 eval/research/frozen_corrections_check.py --ref eval/research/results/frozen/cube-A5-rd-A0-pin.json --new off.json
```

(and the same with `eval/run_eval.py --split-dir eval/dev` against `cube-A5-v7-CORR5.json` and
`cube-A5-v7-A0.json`). These four reference runs are committed in `eval/research/results/frozen/`
(dev splits only; `meta.split_dir` made relative); other result JSON stays git-ignored.

The research-dev references hold notes that `sage remember` titled, embedded and indexed with the
day they were run, 2026-11-30, so a build up to 769bb56 reproduces them only on that day (on
2026-12-01: 74 of 182 lists differ, each through a note hit). Since 6f83a01 no note date is
embedded or indexed: the product's research-dev lists differ from the references in 76 of 182
(both arms, every one through a note), keep the same 8 confirmed supersessions and are the same on
any day. Compare a product change against a product run of the parent commit, not against these
references, wherever a note is involved; v0.7 dev has no notes and still matches 77 of 77.

### Metrics

Retrieval metrics are scored on the top K hits of `search -n K`; a hit "contains" a span
when the normalised span is a contiguous token run of the hit's normalised `text`. Rank is
the 1-based position. A search error counts as a miss, never as an abstention.

| category | headline (with 95% CI) | also reported |
|---|---|---|
| association | `all_hops_hit@K`: every hop's span (or one of its alternatives) in the top K (= "multi-hop recall@K"); `target_hit@K` | `anchor_hit@K`; by bridge type and direction |
| topic-summary | `fact_coverage@K`: mean fraction of key facts whose span (or an alternative) is in the top K | `doc_coverage@K` (over the facts' own `doc`s), `full_coverage@K` |
| correction | `win@K`: the new span is in the top K and ranks above the stale span (or the stale span is absent) | `new_hit@K`, `stale_hit@K`, `stale_top1` |
| salience | `important_first@K`: the important span is in the top K and above the other | `both_hit@K`; by learning order |
| one-shot, direct | `hit@K` | `hit@1`, `mrr@K` |
| unanswerable | `abstain_acc`: search `confidence == "none"` (or no confidence and no hits) | by subtype |
| answerable | `false_abstention`: the same signal on answerable questions | per category |

With `--answers` (substring match after normalisation, as in the v0.7 eval):
`association/answer_acc`; `topic-summary/answer_fact_coverage` (fraction of key facts with
an answer key in the answer); `correction/answer_new_only` (new value present, no stale
value; `answer_new` ignores the stale value, for systems that answer "7643 (it used to be
7443)"); `salience/answer_important_only`; `one-shot` and `direct` `answer_acc`;
`ask_abstain_acc` and `ask_abstain_or_refusal` on unanswerable; `ask_false_abstention`.

**Confidence intervals** are percentile bootstrap intervals over questions (2,000
resamples, fixed seed; `--bootstrap`, `--seed`). **Dream deltas** are paired: per-question
after minus before, bootstrapped the same way, with the number of questions that improved
and worsened.

**Latency**: p50 and p95 of wall-clock time per `search` and `ask` process (includes start-up
and model loading) and of the CLI's own `elapsed_ms`. Compare variants on `elapsed_ms`:
the "<100 ms added" bar is about the search, not process start-up.

The results JSON holds `meta` (version, flags, variant, mode, config text), `learn` (every
step's exit code and time), `phases` (`main`, or `before` and `after`: summary, latency,
per-question outcomes and hits), `dream` and `deltas`. In quiet mode no question, hit or
answer text is stored.

Each stored hit has its `rank`, `source`, `score`, `relevance` and the reranker's
`rerank_score` (null when the CLI doesn't report it, as in plain v0.7 output). A research build's
`--cube` output adds `chunk_id`, `via` (an inserted hit) and `superseded_by` per hit, and a
`cube` object per search, recorded as `retrieval.<K>.cube` when not quiet (quiet mode drops it
and `via.concept`). `eval/research/cube-variants-a3.json` holds amendment A3's arms and
`eval/research/cube-variants-a5.json` amendment A5's (`--variant-map`; design doc §20.4: the
bridge gate GB5′ is `--cube-gate a5`, corrections detector v2 is `--cube-corr a5` on `learn`,
`remember` and `dream`). `sage cube review --json` lists a store's supersession records. `python3 eval/research/test_harness_plumbing.py` runs both harnesses against
`fake_sage.py` and checks this recording and `eval/run_eval.py --dream`.

### Deciding

The design doc's bar for the cube to join the default path: **at least +10 points absolute
on multi-hop recall@5 on dev, confirmed on the sealed test split, no category regressing by
more than 1 point, and under 100 ms added latency.** In this eval:

- gain: `association/all_hops_hit@5` (variant minus baseline, same build, same split). With
  26 questions one question is 3.8 points, so +10 points means at least 3 more questions
  answered across both hops; check the paired change per question, not just the means;
- regression: this eval's categories are too small to resolve 1 point (one question is 10
  to 12.5 points in a 8 to 10 question category), so the rule here is "no category loses a
  question net", and the 1-point bar is checked on the v0.7 eval
  (`eval/run_eval.py --search-arg=--cube --ask-arg=--cube`), whose categories are the
  existing ones;
- latency: `search_n5_reported` p50 of the variant minus the baseline's;
- dreaming: "dreaming makes it measurably smarter" needs the `--dream` deltas on
  `association` and `topic-summary` to be positive with a CI that excludes 0, the
  `--dream-null` deltas to be 0, and no other category to lose a question.

## The fake CLI

`fake_sage.py` is a keyword-overlap test double with the same CLI surface (`learn`,
`remember`, `search`, `ask`, `dream`, `status`, `--version`). `--cube`, or a prior
`dream`, adds one round of pseudo-relevance feedback and an importance tiebreak, so the
variant and dream paths produce visible differences. Its numbers mean nothing about
SAGE. It refuses to run outside a `/tmp/sage-r1-*` sandbox.

```bash
python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin eval/research/fake_sage.py \
    --no-model-cache --variant cube --dream --answers
```

## Known limitations

- **Small n.** 26 association questions; 8 to 12 in the other categories. CIs are wide
  (see the baseline); treat differences of one or two questions as noise.
- **Topic-summary retrieval is near its ceiling at K = 10** for v0.7 (most key facts sit in
  documents that name the topic). `fact_coverage@5` and, with an LLM, `answer_fact_coverage`
  are the informative numbers. Extractive answers can't summarise at all.
- **Same-name bridges dominate** (18 of 26). Alias and role bridges, the hardest kind, are
  only 4 to 5 per split; read their subgroup numbers as anecdotes.
- **The two worlds are built from the same plan** (project lead -> nickname in a
  newsletter, supplier -> plant town, venue -> nearest station, ...). Content is disjoint,
  but a method tuned to the *shape* of dev's chains could transfer to test more easily
  than to real data.
- **Distinctiveness is lexical.** The overlap check uses surface terms with a light
  stemmer; an embedding model can still find a target passage through meaning (v0.7 finds
  a few target hops this way). That is allowed: the point is that the question alone
  doesn't name the answer's document.
- **Answer matching is substring-based**, as in the v0.7 eval: a verbose answer can match
  an alias by accident (short numeric aliases such as "7" or "11" are the riskiest), and a
  correct answer phrased differently can miss.
- **Salience is a convention, not ground truth**: both memories in a pair are true; the
  metric only records whether the one the user marked important comes first.
- Near-miss questions are judged by the abstention signal only, as in the v0.7 eval.
- **Many asked attributes have a single filler in the world.** In about 10 of the 26
  association questions per split, the thing asked for has only one candidate anywhere in
  the corpus (on dev: the only named dog, the only race being trained for, the only hourly
  rate, the only city anyone is moving to; list in `AUDIT.md`). The question still doesn't
  name the target document, and a justified answer still needs both hops, but a system can
  find the target passage, or guess the answer, from the attribute's meaning alone. v0.7
  rarely does (it finds 2 of these targets in the top 10 on dev), so the baseline is not
  inflated by it; a variant that gains mostly on these questions may be matching meaning,
  not associating. The four broken-chain near-misses per split penalise answering from the
  attribute alone, for 2 of them. A later version of the splits should add a competing
  filler (or a broken-chain twin) for each.
- **Calendar slips.** A few weekday/date pairs don't match the year (dev: the journal's
  "2 Nov (Sun)" and "8 Nov (Sat)", the letter's "Sunday 9 November", the potluck's "Friday
  12 December", the offsite's Wednesday 9 February; one more in the test split). No
  question depends on a weekday; left as they are.
