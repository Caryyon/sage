# Research eval audit log (dev split and harness)

The sealed test split was written and checked the same way. Its log is in
`~/sage-eval-sealed/research-test/AUDIT.md`; no test content is copied here.

## 2026-11-30: creation

Written from the user's side only: the author read `docs/v0.7-learning-design.md` ("North
star" and "Research track") and `eval/` (README, harness, validator), not `src/`, so the
questions don't encode any implementation.

### Checks run before first use

- `validate_research_split.py --split-dir eval/research/dev --distractors ~/.sage/corpus`:
  0 errors. Every span is verbatim in its source and occurs exactly once in the 63 sources
  of the split and in none of the 20 books.
- **Association overlap** (`--report`): no question shares a term with its target source
  that occurs in 5 or fewer of the 63 sources. Shared terms that remain are generic
  ("team" in 16 sources, "year" 18, "work" 12, "gateway" 17, "first" 13, "new" 15,
  "product" 9, "test" 8, "sit" 8, "keep" 7). While writing, seven questions failed this
  check and were reworded or their target document edited (for example "led" occurred in
  only 2 sources, "hiring" in 4, "agreement" in 4, "head" in 4).
- **No single-document shortcut**: no accepted answer occurs in an anchor source, and the
  only source other than the target that holds both an accepted answer and a distinctive
  question term was reviewed (rd-a16: the offsite agenda contains "11" in a date and
  "many" in a talk title; "many" is now a stopword).
- **rd-a03** (warning kept): the accepted answer "Lorna"/"cousin" is in the target
  document (signature and opening line) but not in the hop's span. Intended: the letter
  never names the water board's project.
- **Unanswerable**: every near-miss probe (entity + attribute terms) was searched paragraph
  by paragraph in all sources; the co-occurrences found were read and none answers its
  question. Broken-chain near-misses (rd-u01, u02, u07, u10) were checked against every
  document that mentions the person.
- **Disjointness from the test split**: no person, place or organisation in common; one
  shared 7-word run of text (a stock phrase).
- **Overlap with the v0.7 product eval (`eval/dev`)**, found after writing: a few fictional
  names were chosen independently in both: Rafael Quintero (eval/dev) / Rafael
  Quintero-Nash (here), Desmond Achterberg / Roz Achterberg, Ruth Adeyemi / Femi
  Adeyemi-Clarke, Arthur Penhaligon / Alasdair Penhaligon, Priya Castellanos / Priya
  Venkataraman, Calder Street / Calder Wick. No facts or sentences are shared, and the two
  evals never share a store, so this doesn't affect either measurement. The test split has
  a similar handful (logged in its own audit). None of the names listed for the v0.7
  sealed test split in `eval/README.md` is used.
- **Correction design**: no correcting text restates the old value; each stale value is
  checked to occur in the stale span and nowhere in the correcting source; "Tuesday" (C07
  stale value) was removed from two unrelated documents so that only the bin-day line holds
  it.
- **Baseline sanity** (v0.7, see `results/baseline-v0.7.md`): `direct` hit@5 = 1.0, so
  every target passage is retrievable when asked for by name; `association` target hit@5
  is low, so the questions do need the association.

### Harness checks

- End to end against the v0.7 binary (plain, `--answers --ask-arg=--no-llm`, `--scaled`,
  `--dream-null`), and against `fake_sage.py` for `--variant cube`, `--dream`,
  `--dream-null` and quiet mode (no question, span, hit or answer text in the results JSON).
- v0.7's own `sage dream` (the v0.6 NCA command) rejects `--json`; the harness records the
  failure and skips the after phase, as designed.

## 2026-11-30: adversarial audit (second pass, by a different session)

Every dev question and both scripts were re-checked independently: own scripts (not the
validator) for spans, answers and value occurrences; BM25 over paragraphs with exact and
Porter-stemmed tokens for lexical overlap; every gold span searched verbatim in a sandbox
store built like the harness's (v0.7 binary `b304006d…`) to confirm it sits inside one
chunk; unit checks of the scoring on synthetic hits (`test_research_harness.py`). Ids are
unchanged; every change is listed here. The test split was audited the same way (its log is
in the sealed directory).

### Checked, per category (dev)

| category | n | changed | what changed |
|---|---|---|---|
| association | 26 | 4 | a24 reworded; a20, a11 alternative target span; a16 `target_form` metadata |
| topic-summary | 12 | 7 | s05, s10 one key fact added; s02, s05, s09 alternative spans; s04, s07, s09 answer keys; s01 note only |
| correction | 10 | 0 | (one wording fix in c01's correcting document, outside its span) |
| salience | 10 | 4 | p02, p07, p08, p10 reworded to be neutral between the pair |
| one-shot | 8 | 1 | o05 reworded |
| direct | 10 | 0 | |
| unanswerable | 15 | 0 | |

### What was checked and found sound

- **Spans**: all 197 spans of the audited split (alternatives and new facts included)
  verbatim, unique in the 63 sources, absent from the 20 books, none crossing a paragraph or
  heading. Searched verbatim in a full store, 196 are found in the top 3; one (s04's
  "Framework agreement to December 2027...") is not in the top 10 with the timeline loaded,
  although it is rank 1 in a corpus-only store and its chunk holds it whole: a ranking
  effect, not a gold problem.
- **Association, lexical**: no question's target paragraph is reachable from its words.
  Ranking all 270 paragraphs (title and headings included) by BM25 for each question alone,
  4 questions share any exact token with their target paragraph and the best of those ranks
  26th; with Porter stemming, 7 share a stem and the best ranks 22nd. Shared tokens are
  generic ("first", "team", "gateway", "test"). The validator ignored numbers; it now counts
  them (no dev question shares one).
- **Association, both hops**: in every question the target document never links itself to
  the entity the question names, and no anchor source holds an answer.
- **Corrections**: each correcting source is learned after its stale source, by the step
  named in `correction_step`, and every stale value occurs only in its stale source (the
  validator checked the correcting source only, and not `correction_step`; it now checks
  every source and the step).
- **Unanswerable**: every paragraph naming each near-miss entity was read; none answers.
  The broken chains (u01, u02, u07, u10) have no second hop anywhere. No out-of-domain
  answer is in the 20 books ("night watch" and "boiling point" occur only figuratively).

### Changes

- **rd-a24** "Where did the operations manager fly to at the start of October?" -> "...fly
  to?". The date alone identified the one flight in early October, so the target passage
  could be found without the bridge (v0.7 found it at K=5).
- **rd-a20** target: the loans sheet repeats the loan ("RTB2004 oscilloscope | Teodor Malik
  | 4 Nov | 12 Dec"); a chunk holding only the table answers the question, so it is an
  alternative span. Same alternative for the oscilloscope fact of **rd-s02**.
- **rd-a11** target: the anchor ("Oona's spare radar heads") also leads to Feldspar through
  "radar" ("Feldspar is a non-contact radar sensor that bolts to a bridge"), a second valid
  route; added as an alternative target span.
- **rd-a16**: `target_form` was a description; now "the eleven schools" (metadata only).
- **rd-s07** outage fact: answer keys "certificate(s)" also matched the certificate-validity
  fact, so a summary got credit for the outage without mentioning it. Now "outage", "never
  renewed", "14 October", "went offline".
- **rd-s09**: host fact key "Gethin" also matched the cattle fact (now "Gethin Price",
  "farm manager"); "pays nothing" fact had the key "nothing", which matches any answer
  saying "nothing" (now "pays nothing", "free of charge", "no charge", "does not pay",
  "doesn't pay", "pays no"); the weekly-summary fact gets the accounts overview's
  "Prefers a weekly summary to alerts" as an alternative.
- **rd-s05**: added the trust's purchase decision by Easter (stated in four documents, and
  the test list has its counterpart), with the pilot doc's and the minutes' sentences as
  alternatives; the 140-sensor fact gets the accounts overview's line as an alternative.
- **rd-s10**: added the Tallinn door code, the office's most practical fact.
- **rd-s04**: aliases for "a price rise of 6%" / "6% increase".
- **rd-s01**: note that the price is excluded because it is corrected later (C10), as other
  topics note their corrected facts.
- **Salience** (secondary metric), reworded so that nothing in the question favours one
  memory: **p02** "Whose birthday is coming up in March?" -> "Whose birthday is in March?"
  ("coming up" favours the earlier date, the other memory); **p07** "When is the next
  service due?" -> "When is the service due?" ("next" favours the earlier date, which is the
  important one); **p08** "Which room is the 26 November meeting in?" -> "Which room am I in
  on 26 November?" (the minutes date a board meeting to 26 November, which points at the
  important memory); **p10** "When does my photo ID run out?" -> "When does my ID run out?"
  ("photo" occurs only in the other memory).
- **rd-o05** "When must I return the novel I borrowed?" -> "...the book I borrowed from the
  library?": nothing says the library book is a novel, and the journal's borrowed book could
  be one. Shares one content word ("library") with the note, within the paraphrase rule.
- **later/obsidian-console-port.txt**: "Every gateway in the fleet received 3.2" contradicted
  the spec's 4.x fleet; now "was updated". Outside rd-c01's span.

### Found and left as they are

- **Single-filler attributes** (see README, Known limitations): a01 (only relocation), a02
  (only caretaker), a03 (only relative's employer), a04 (only "nearest station"), a06 (only
  race), a07 (only cell maker), a12 (only cattle breed), a15 (only hourly rate), a21 (only
  named dog), a25 (only lent book); a22 partly (the bike-lock "combination" competes). The
  target passage can be found from the asked attribute alone; a justified answer still needs
  the bridge. Changing this means adding competing fillers, a design change for a later
  version, not an in-place fix.
- Answer keys that also sit in another fact's span but are the fact's point: s06 "Corrour"
  (two Corrour facts), s12 "Utrecht" (the same trip).
- Calendar slips (weekday/date pairs; README). No question uses a weekday.
- rd-a03 warning (answer in the letter's signature, not the span): intended.

### Harness and validator

- **Scoring matches the README.** The unit checks pass on the committed harness for hop
  logic, coverage, correction wins, salience, one-shot/direct ranks, errors as misses,
  abstention, the percentile bootstrap (compared with an independent implementation) and
  paired deltas (null pairs give zero). Fixed: a bare string where a list of spans is
  expected would have been read as one-letter spans (none in the data; now guarded and
  validated); two hops with the same role would have collapsed into one (none in the data);
  `alternatives` support added for hops and key facts. In quiet mode the corpus `learn`
  output (which names documents) is no longer stored.
- **Validator gaps closed**: numbers ignored in the overlap check; `target_form` never
  checked against the target source and `anchor_form` only by any shared token;
  `correction_step` never checked; stale values checked only in the correcting source;
  salience checked only the first span; no type checks. New warning: an answer key that
  sits in another key fact's span.

### Baseline re-run

v0.7 re-measured on the audited splits (same binary): `results/baseline-v0.7.md`. Dev
multi-hop recall@5 is 0.077 (2/26; first run 0.115, the difference is rd-a24 losing its date
cue) and 0.231 at K=10 (first run 0.192; rd-a20 found through its alternative); topic
coverage@5 0.840 (0.806). Test aggregates barely move (all-hops@5 0.038 and @10 0.231 as
before). Salience and one-shot rewordings changed no unscaled outcome.
