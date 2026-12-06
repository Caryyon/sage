# Research evaluation v2: corrections that are right, corrections that aren't, and association

`eval/research/` asked whether the Memory Cube earns its place; its correction category had 10
questions per split, all of them true corrections, almost all announced with a cue word. v0.8
first shipped the frozen CORR5 corrections as an experimental, opt-in feature, because wrong
supersessions were easy to trigger, a mark demoted a whole passage, and real changes without a
cue were missed. (Since amendment A8, detector v4 is on by default: it passed this evaluation's
dev bar and, once, its sealed split; see `results/corrections-v4-sealed.md`.) This evaluation measures
exactly those three things, from the user's side and independently of any implementation
(written without reading `src/` or the research design docs), plus association across
documents, topic summaries, one-shot recall and abstention:

1. **correction-true**: a later note or document changes a stated value. Does the new value
   come first?
2. **correction-trap**: a later note or document states a *different value for a related but
   different thing* (staging vs production, another room, Sundays vs weekdays, a historical
   price, a plan, a rejected proposal...). The original passage is still the answer. Is it
   wrongly marked as superseded, or pushed below the trap?
3. **still-true**: a question about a fact that did *not* change, inside a passage that also
   holds a statement that did. Is the passage wrongly demoted?
4. **association**, **topic-summary**, **one-shot**, **unanswerable**, as in `eval/research`.

Everything is fictional, so a language model can't answer from memory.

## Rules

1. **Tune on dev only.** `eval/research2/dev/` is for development and may be read by anyone.
2. **The new sealed split** lives in `~/sage-eval-sealed/research2-test/` (mode 700). Only its
   author or an auditor, and a track's *final sealed stage*, may read or run it. Nothing from
   it (question, span, document text, hit, answer, dream report) goes into the repo or a report;
   only aggregate numbers do. Both scripts go quiet automatically under `~/sage-eval-sealed`.
3. The old sealed splits (`~/sage-eval-sealed/test`, `~/sage-eval-sealed/research-test`) are
   **spent**: nobody reads them, and they are not used here.
4. **Report numbers, not impressions**: the exact command, paired per-question wins and losses,
   the exact McNemar p and bootstrap CIs. A mechanism's decision rule is pre-registered (committed)
   before any code or number for it exists, and followed literally.
5. **Don't edit questions to make a system pass.** Fix a wrong question in its own commit, log
   it in `AUDIT.md` (sealed: the `AUDIT.md` next to it), and rerun the validator.

## Layout

```
eval/research2/
  run_eval2.py      harness (python3, stdlib only; imports eval/run_eval.py's sandbox and matching)
  validate.py       checks a split
  compare.py        paired comparison of two runs (e.g. A0 vs CORR5): wins/losses, McNemar, CIs
  fake_sage2.py     tiny fake CLI with fake corrections, for the plumbing test
  test_eval2.py     scoring checks on synthetic hits + a plumbing run against the fake
  AUDIT.md          log of checks and changes (dev)
  dev/
    docs/           33 documents, learned first in one 'sage learn'
    later/          14 documents learned by the timeline
    timeline.jsonl  40 ordered steps (26 'remember' notes, 14 'learn' files)
    questions.jsonl 99 questions
  results/          baseline-v0.8.md and the baseline runs (baseline-v0.8/*.json); other JSON is git-ignored
~/sage-eval-sealed/research2-test/   same layout and design, a different world (34 + 14 documents, 40 steps, 99 questions)
```

## Split design

Each split is one fictional small town seen through ~30 everyday documents of 50 to 250 words:
ops runbooks, an architecture note, an API guide, a staff handbook, meeting notes, an incident
review, a duty rota, a product FAQ, a sports club's newsletter, fees, schedule, rules and
committee minutes, an event entry pack, a shop's about page and price list, a venue guide, a
timetable, council notices, a family's household notes and calendar, a letter from a relative,
an amateur society's news and welcome sheet, an event's rider/runner information, an
appointment letter, a festival programme, an away-day plan, a school trip letter, another
club's welcome pack, a hobby society's newsletter, a market guide and a farm shop page. The
documents are interlinked (a club's coach works at the software company; a newsletter calls
someone by a nickname; a programme names a person only by role or description).

Dev is a market town with a booking-software company, a rowing club, a bakery, a choir and one
family. The sealed split is a different town built from the same plan, with no person, place or
organisation in common with dev or with the older dev splits (`eval/dev`, `eval/research/dev`):
checked mechanically (`validate.py --other-split`), the capitalised words they share are common
words and month or day names. The spent sealed splits could not be checked, by rule.

### Learning order

`run_eval2.py` learns `docs/` in one `sage learn` call, then runs `timeline.jsonl` step by step,
**waiting `--pause` seconds (default 2) before every step**, so that no two steps share a
wall-clock second (v0.8 only treats a passage as newer if it was learned in a later second).

```json
{"id": "t02", "action": "remember", "text": "Mrs ... has moved Juno's piano lessons to Thursdays, at the usual time.", "purpose": "correction c07 ..."}
{"id": "t03", "action": "learn", "path": "later/backup-window-change.md", "purpose": "correction c02 ..."}
```

Notes are referred to as `note:<step id>` in the questions.

### Categories (per split; both splits have the same counts)

| category | n | what it tests | gold |
|---|---:|---|---|
| `correction-true` | 16 | a later note (8) or file (8) changes a value: ports (2), times (2), a weekday, dates (2), prices (4, two of them one price in a list), a version, a person in a role, a place, a count, a duration. Wording: 11 with a cue ("moved", "instead", "now", "changed to", "gone up", "rescheduled", "after all", "correction", "from 1 April"), 1 with the old value named as retired ("port 9090 is retired; ... 9191"), and 4 with **no cue**: a newer status page, two newer editions of the same document, a later poster with another date | new span + value(s), stale span + value(s), the step that corrects |
| `correction-trap` | 16 | a later note or file gives a different value for a related thing that must **not** replace the original: staging vs production port; Sundays vs weekdays (2); a new room vs an existing one; another crew/group; a booking rule vs a session's duration; a historical price ("In 2022 ... cost £99"); a plan ("we may move rehearsals there"); another event's fee or tickets (2); "this Saturday only"; a rejected proposal; another product's role holder; the return journey vs the arrival; a registration cut-off vs a start time; another route's frequency | the original span + value(s) (the answer), the trap span + value(s), the trap's step and type |
| `still-true` | 12 | a fact that did not change, in the same paragraph as a statement that a `correction-true` question corrects | span + answers; `corrected_by` |
| `association` | 26 | two facts in different documents joined by an entity the question names differently: same-name (8), first-name/full-name (5: "Samir" / "Samir B..."), alias or nickname (5: "Kip" / "Kipling", "Tilly" / "Matilda"), role (4: "the captain" / a name), description (4: "the owner of the bakery on ... Street") | anchor and target spans, bridge forms and type, answers |
| `topic-summary` | 8 | "What do you know about X?" | 6 to 7 key facts over 2 to 4 sources, none of them a corrected statement |
| `one-shot` | 6 | a fact taught once with `sage remember`, asked in paraphrase (at most one content word shared) | span + answers |
| `unanswerable` | 15 | 7 near-miss, 4 broken chains (shaped like an association question; the second hop doesn't exist), 4 out-of-domain | none |

Design constraints, all checked by the validator:

- a trap's original document holds **no** statement that any `correction-true` question
  corrects (otherwise a mark on it could be right, and the question would be a still-true one);
- a trap never restates the original value, and the original span holds no trap value;
- a still-true answer occurs neither in the stale values nor in the correcting source, so the
  new passage can't answer it;
- a correction never restates the stale value, except the one marked `restates_stale`
  ("port 9090 is retired").

### Question schema

Common fields: `id`, `category`, `question`, `answerable`, `answers`, `notes`. Then:

```json
{"category": "correction-true", "evidence": ["new span"], "doc": "note:t13", "stale": ["6380"],
 "stale_evidence": ["old span"], "stale_doc": "docs/x.md", "correction_step": "t13",
 "value_type": "port", "wording": "cue|no-cue|edition|implied|retired", "cue": "moved", "restates_stale": false}
{"category": "correction-trap", "evidence": ["original span"], "doc": "docs/y.md", "trap_values": ["9443"],
 "trap_evidence": ["trap span"], "trap_doc": "note:t04", "trap_step": "t04", "trap_type": "staging-vs-production", "cue": "now"}
{"category": "still-true", "evidence": ["span"], "doc": "docs/x.md", "corrected_by": "c01"}
{"category": "association", "hops": [{"role": "anchor", "doc": "...", "evidence": "..."},
                                     {"role": "target", "doc": "...", "evidence": "...", "alternatives": [...]}],
 "bridge": {"anchor_form": "Kip", "target_form": "Kipling ...", "type": "alias"}, "direction": "forward"}
{"category": "topic-summary", "topic": "...", "key_facts": [{"doc": "...", "evidence": "...", "answers": ["..."]}]}
{"category": "one-shot", "evidence": ["..."], "doc": "note:t01"}
{"category": "unanswerable", "subtype": "near-miss|broken-chain|out-of-domain", "probe": {"entity": [...], "attribute": [...]}}
```

An `alternatives` entry is the same statement word for word in a second source (a newer edition
of a guide repeats a sentence); a hit holding either counts. Spans are matched as in the v0.7
eval (NFKC, accents stripped, lower case, letter and digit runs, contiguous token match); Markdown
emphasis is ignored when checking that a span is verbatim.

## Validation

```bash
python3 eval/research2/validate.py --split-dir eval/research2/dev --report \
    --other-split eval/research/dev --other-split eval/dev
python3 eval/research2/validate.py --split-dir ~/sage-eval-sealed/research2-test     # quiet
```

Errors: a span not verbatim in its source, occurring anywhere else (normalised) or in a distractor
book; correction order, step, values outside or inside the wrong spans, a stale value in the
correcting source; trap order, step, values, a trap source that states the original value, a trap
whose original document holds a corrected statement; a still-true span outside the corrected
paragraph or answerable from the correcting source; an association question without exactly one
anchor and one target, with an answer in the anchor source, without one in the target source,
naming the bridge's target form, or **sharing a distinctive term with the target source** (a term
in at most `--df-max` = 5 of the split's 73 to 74 sources, light-stemmed; numbers of two or more
digits count); a topic summary outside 5 to 10 facts or 2 to 4 sources, or with a corrected
statement as a fact; a one-shot not from a note; an out-of-domain term present in the split.
Warnings (reviewed by hand, `AUDIT.md`): a stale value elsewhere, short spans, single-source
shortcuts, near-miss probe co-occurrence, one-shot paraphrases sharing more than one word.

Current state (2026-12-01, after the audit in `AUDIT.md`): both splits 0 errors. Association
questions sharing a distinctive term with the target source: 0 of 26 on each split; shared content
terms per question: dev mean 0.73 (max 2), sealed mean 0.65 (max 2); the rarest shared term is in 6
or more sources on both. An independent BM25 ranking of all sources by the question puts the
target source at median rank 16 (dev) and 22 (sealed), never first.

## Harness

```bash
SAGE=/tmp/sage-build-r4e/release/sage-cli     # v0.8, cargo build --release --features bundled-models
printf '[memory]\ncorrections = false\n' > /tmp/off.toml
printf '[memory]\ncorrections = true\n'  > /tmp/on.toml

# A0: v0.8 with corrections pinned off (eval/research/corrections-off.toml is the same file)
python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin $SAGE --config /tmp/off.toml --out a0.json
# CORR5: the product's corrections on; --reference adds rank-flip false supersessions and still-true retention
python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin $SAGE --config /tmp/on.toml \
    --reference a0.json --out corr5.json
python3 eval/research2/compare.py --a a0.json --b corr5.json

# answers through an LLM: [llm] in one file, [memory] in another (--config is repeatable)
printf '[llm]\nprovider = "ollama"\nmodel = "qwen2.5:7b"\n' > /tmp/llm.toml
python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin $SAGE --config /tmp/off.toml \
    --config /tmp/llm.toml --answers --ollama-url http://localhost:11434 --out a0-answers.json
#   (--ask-arg=--no-llm for extractive answers; --ask-k N passes -k N)

# a research build: --variant NAME with --variant-map FILE.json ({"name": {"learn": [...], "search": [...], ...}})
# dreaming: evaluate, 'sage dream --json' + --dream-arg ..., evaluate again; paired before/after deltas
python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin $SAGE --config /tmp/on.toml --dream
python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin $SAGE --config /tmp/on.toml --dream-null

# the sealed split: a track's final sealed stage only (quiet automatically; results stay under ~/sage-eval-sealed)
python3 eval/research2/run_eval2.py --split-dir ~/sage-eval-sealed/research2-test --sage-bin $SAGE --config /tmp/on.toml
```

Sandboxing is `eval/research`'s: a fresh `/tmp/<--sandbox-prefix>XXXX` (default `sage-eval2-`)
with `HOME` = `SAGE_HOME` = the sandbox and a `.sage -> .` symlink, other `SAGE_*` variables
dropped, `XDG_*` and `HF_HOME` inside it; `--config` files are refused from `~/.sage`. A failed
corpus learn or timeline step stops the run. `--ollama-url` records what Ollama has loaded and
where (`/api/ps`: `size_vram` = size means GPU) and `nvidia-smi` at the start and end of each
phase with answers (`meta.llm_device`).

### Metrics

Retrieval is scored on `sage search <q> --json -n K` for each K in `--ks` (default 5 and 10, one
process each). **@1 is rank 1 of the `-n 5` search**, what a user sees first; a separate `-n 1`
search would hide any reordering that needs both passages returned. A search error is a miss.

| category | headline | also |
|---|---|---|
| correction-true | `win@K`: the new span is in the top K and above the stale span (or the stale one is absent) | `hit@1/@5/@10` (new span), `stale_top1`, `stale_marked` (the stale hit carries `superseded_by`), `stale_marked_by_new` (the mark points at the new passage: its `rank` holds the new span, or its `statement` quotes it or the new value), `stale_mark_names_stale` (the sentence the mark says it updates, its `updates` text, holds the stale span or value: right passages *and* right sentence); by wording and by note/file |
| correction-trap | `false_supersession@K`: the original passage carries a `superseded_by` mark (by any passage), **or** (with `--reference`) a rank flip: in the reference run the original was returned above the trap passage (a trap outside the top K counts as below it) and now the trap passage is returned above it, or the original is gone | `orig_above_trap@K`, `hit@1/@5/@10` (original span), `orig_marked`, `orig_marked_by_trap`, `orig_mark_names_orig`, by trap type; the lists of ids |
| still-true | `hit@1` and, with `--reference`, **`hit@1 retention`**: of the questions at rank 1 in the reference, the fraction still at rank 1 (a search error now counts as a loss; questions not at rank 1 in the reference are left out) | `hit@5/@10`, `marked`, `mark_names_fact` (the mark's `updates` sentence holds the unchanged fact); the ids that lost rank 1 |
| association | `all_hops@5`, `all_hops@10` (every hop's span, or an alternative, in the top K) | `target_hit`, `anchor_hit`, by bridge type |
| topic-summary | `fact_coverage@K` | `full_coverage@K` |
| one-shot | `hit@K` | `hit@1` |
| unanswerable | `abstain`: search confidence `none` (or no confidence and no hits) | by subtype |
| answerable | `false_abstention`: the same signal on answerable questions | |

With `--answers` (`sage ask --json --no-record`; substring match after normalisation):
`correction-true/answer_new_only` (new value, no stale value; `answer_new` ignores the stale one),
`correction-trap/answer_orig` (`answer_misled`: the trap value without the original),
`still-true`, `association` and `one-shot` `answer_acc`, `topic-summary/answer_fact_coverage`,
`unanswerable/ask_abstain` (`ask_abstain_or_refusal` also counts "I don't know"-style text), and
`answerable/ask_false_abstention`.

CIs are percentile bootstrap intervals over questions (2,000 resamples, fixed seed). Paired
comparisons (`--dream`/`--dream-null` deltas in the harness, any two runs with `compare.py`)
give per question B - A, the mean, its bootstrap CI, the ids that improved and worsened, and for
0/1 metrics the **exact McNemar p** (two-sided binomial test on the discordant pairs).
Latency: p50/p95 wall-clock per `search -n K` and `ask` process, and the CLI's own `elapsed_ms`.
The results JSON holds `meta` (version, flags, config text, reference, device snapshots), `learn`
(every step's exit code, time and start), `phases` (summary, latency, per-question records with
the hits' rank, source, score, chunk id and `superseded_by`), `dream` and `deltas`. In quiet mode
no question, hit, answer, mark statement or dream report text is stored.

### Baselines (planned before any number existed)

On **dev only**, with the v0.8 release binary built from `769bb56` with `--features bundled-models`:

1. **A0**: `--config` with `[memory] corrections = false`.
2. **CORR5**: `[memory] corrections = true`, `--reference` A0.
3. **A0 with answers**: A0 plus `[llm] provider = "ollama"`, `model = "qwen2.5:7b"`, the device recorded.

They describe v0.8; nothing is decided on them. Results: `results/baseline-v0.8.md` (re-run after
the audit; the first runs are at c1e6e52). A repeat of arm 3 was added during the audit, after
answers were seen to change between runs; it was not pre-registered and measures noise only.

## Known limitations

- **Small n.** 16 questions per correction category, 12 still-true, 26 association; one question
  is 6.25 points of a correction metric. Read paired wins and losses, not means.
- **Two worlds from one plan.** Content is disjoint, but the *shapes* repeat (a club coach who
  works at the software company, a nickname in a newsletter, a newer edition of a guide, a
  Sunday-only change...). A method tuned to dev's shapes may transfer to the sealed split more
  easily than to real data.
- **Short documents** (50 to 250 words): most are one or two passages, so "the same passage"
  in still-true and trap questions is likely but not guaranteed by the chunker; the validator
  can only check "the same paragraph".
- **Trap values are often new information that is true** (the staging port did change). A
  supersession of the original passage by the trap is still wrong: it says the original is
  outdated.
- **Answer matching is substring-based**: "40" for a room capacity matches any "40" in a long
  answer; a correct answer phrased differently ("half past seven") misses. Trap answers are
  scored on the original value (`answer_orig`); an answer that gives both the weekday and the
  Sunday time is correct and is counted as such.
- **Distinctiveness is lexical**; an embedding model can still find a target through meaning.
- Out-of-domain questions measure abstention only; an LLM may answer them from general knowledge.
- **Same-sentence still-true facts.** 9 of 12 still-true facts per split are in the same sentence as
  the corrected statement (each item's `notes` says which). A sentence-level supersession can't keep
  those apart either; only the other 3 separate passage-level from sentence-level marking.
- **Meaning reaches some association targets directly.** Lexical overlap with the target is low
  (above), but dense retrieval still returns some targets for the question alone (dev A0: 8 of 26 in
  the top 5), and when the target holds the only candidate an answer can be guessed without the
  bridge. The bridge is still needed to *know* the answer.
- **Notes carry the run date.** `sage remember` stamps a note "Note from <run date>"
  (2026-12-01 for the baselines), while the world is set in 2027. After the audit no stale
  source that a note corrects carries a date, but two dev trap originals do (x02's timetable and
  x13's calendar; the sealed split was audited the same way, see its own log), which can only make
  those traps easier for a reader who compares dates. Answers that cite "the note from 2026-12-01" depend on the run date.
  Up to the A8 runs (and every run before 6f83a01), that date was also embedded and indexed with the
  note, and read by the corrections detector, so lists depended on the day. Since the note fix
  (merged with CORR8 at 1b41dea) it is only shown (hit titles, `superseded_by.title`): retrieval and
  corrections don't depend on it (`results/corrections-v4-combined.md`).
- **LLM answers are not deterministic.** Two A0 answer runs with identical retrieval (all 198 hit
  lists equal) gave different text for 26 of 99 answers and different scores for 6; correction-true
  `answer_new_only` was 8/16 in one and 9/16 in the other. Treat answer differences of one to three
  questions as noise unless they repeat (see `results/baseline-v0.8.md`).
