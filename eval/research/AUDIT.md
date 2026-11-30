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
