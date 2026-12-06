# Eval audit log (dev split and harness)

The test split was audited with the same method. Its log is in
`~/sage-eval-sealed/test/AUDIT.md`. No test content is copied here.

## 2026-11-29: adversarial audit before first use

Done before any v0.7 numbers were taken. Every dev question was checked by hand against
the documents. Items were fixed in place (ids unchanged). Nothing was deleted.

### Method

- **Spans.** Each document's text was extracted independently of `validate_split.py`:
  `pdftotext` for PDFs, a separate tag-stripper for HTML (drops `script`, `style` and
  `head`), and raw text for `.md` and `.txt`. Each span was normalised the way the harness
  does it, then counted in every dev document (v2 text for the versioned doc) and in all
  20 books in `~/.sage/corpus`. Every span had to occur exactly once, in its gold document
  only.
- **Answers.** Each question was read against its evidence paragraph. Accepted answers
  were checked for completeness, for missing common forms, and for aliases that would
  accept a wrong answer under substring matching.
- **heading.** The question has to name a subject that appears only in the heading path.
  It also must not use a word that, on its own, picks out the evidence paragraph in its
  document (a word rare in the doc that also appears in the paragraph). If it does, a
  retriever that ignores headings still finds the paragraph, and the item doesn't test
  headings. The overlap between question words and paragraph words was measured for all
  10 items.
- **paraphrase.** The overlap between question words and the evidence sentence was
  measured. Items sharing two or more distinctive words with the evidence were reworded.
- **lookup.** The evidence must not be in the opening paragraph. Its word offset and
  paragraph index were measured.
- **disambiguation.** The confusable twin was confirmed in another document.
- **Unanswerable.** The key terms of each near-miss and out-of-domain question (phone,
  replicas, price, age, founded, population, income, email, parental leave, and the
  out-of-domain topics) were searched in all 17 dev texts. None answers its question.
- **relearn.** `diff` of v1 and v2: changes at lines 3, 13, 19, 23, 35 and 56. The four
  relearn items cover 13, 19, 23 and 35. Each `stale` value is in v1 only, and each v2
  span is in v2 only.
- **book-detail.** Spans were counted in the corpus books (read-only). Each occurs once,
  in its named book only.

### Result

| category | checked | fixed | deleted | notes |
|---|---|---|---|---|
| lookup | 20 | 2 | 0 | answer aliases only |
| heading | 10 | 7 | 0 | 6 reworded, 1 alias |
| paraphrase | 10 | 6 | 0 | 3 reworded, 1 document fix, 2 aliases |
| exact-term | 10 | 3 | 0 | answers tightened or aliases added |
| disambiguation | 8 | 0 | 0 | |
| relearn | 4 | 1 | 0 | alias |
| near-miss | 10 | 0 | 0 | |
| out-of-domain | 5 | 0 | 0 | |
| book-detail | 5 | 0 | 0 | |
| **total** | **82** | **19** | **0** | |

### Changes

Questions reworded so that they test their category:

| id | cat | problem | fix |
|---|---|---|---|
| dev-022 | heading | "plum" + "simmer" pick out the dumpling paragraph without its heading | asks about "the dumplings"; "simmer" is shared with the paprikash method, so only the heading disambiguates |
| dev-023 | heading | asked for temperature *and* time, but only the temperature was scored | asks for the temperature only |
| dev-025 | heading | "access" occurs only in the FS2 paragraph ("Access requires ...") | "What CTCSS tone does the FS2 Hill repeater use?" (FS7's paragraph also gives a tone) |
| dev-027 | heading | "pickup" and "walk" occur only in the answer paragraph | "picked up on their Sete Cidades day" |
| dev-029 | heading | "raw reading", "probes", "dry air" all in the paragraph | "dry calibration value for soil moisture"; shares only "dry", which the attribute needs |
| dev-030 | heading | "travelling for work overnight" matches the paragraph wording | "What is Brightwater's daily meal allowance?" |
| dev-034 | paraphrase | shared "still neglected ... after" with the evidence sentence | "keeps letting their allotment go wild despite a warning"; added `reassign`, `waiting list` |
| dev-039 | paraphrase | "teenagers" is wrong: 18- and 19-year-olds are teens but not juniors (they pay unless students) | "How much does it cost a 15-year-old to join ..."; answers widened (`zero`) |
| dev-040 | paraphrase | shared "pound", "spent", "went", "charitable" with the evidence sentence | "What proportion of the harbour charity's outgoings paid for its mission work?" |

A second document also answered a question:

| id | cat | problem | fix |
|---|---|---|---|
| dev-031 | paraphrase | `docs/kestrel-api-error-reference.html` (KST-409) also said a duplicate key is remembered for "the last 36 hours". A retriever returning that passage would answer correctly but be scored as a miss, because the gold span is in the runbook only. | Document edited: KST-409 now says "... received while the first request's key was still stored." Only the runbook gives the figure. |

Answer lists changed:

| id | change | why |
|---|---|---|
| dev-012 | dropped `19:00` | a time without "first Monday" is an incomplete answer |
| dev-043 | dropped `certificate`, `alert`; added `21 days`, `certificate expiry`, `certificate expiration`, `expiring certificate`, `certificates expire`, `certificate expires` | KES-1419 to KES-1422 also mention alerts or certificates, so a wrong action item was accepted |
| dev-005 | + `10 a.m.` | normalises to `10 a m`, which no existing alias matched |
| dev-024 | + `line items` | correct paraphrases ("line items don't add up to the total") were rejected |
| dev-035 | + `40 or more`, `deck runs out` | "reaches 40 or more coins" didn't match `40 coins` |
| dev-036 | + `60 and 65`, `65°C` | "between 60 and 65 °C" didn't match any alias |
| dev-046 | + `no longer`, `not returned`, `3.8` | "since 3.8 it falls back ..." didn't match `since release 3.8` |
| dev-050 | + `temperature sensor` | "boiler's temperature sensor" normalises to `boiler s temperature sensor` |
| dev-061 | + `before 08:00`, `after 19:00` | 24-hour forms of the v2 answer |

`notes` were updated on every reworded item.

### Checked, kept, worth knowing

- dev-014 (lookup): the span is in the retro's second body paragraph, about 116 words in.
  That isn't the opening paragraph, so it was kept, but it is the shallowest lookup.
- dev-029: "dry" is unavoidable (the question asks for the dry reading), and it occurs only
  in that paragraph. It is the weakest remaining heading item.
- dev-036: shares "stop" and "wand" with its paragraph. "wand" is common in the manual, so
  it was kept.
- Normalisation drops symbols, so `6%` is the same as `6`, `£35` as `35`, `$60` as `60`.
  Aliases like these accept any answer that contains the bare number. That is acceptable
  for these questions but is a known looseness (see the README's limitations).

### Harness (`run_eval.py`, `validate_split.py`)

Checks: `python3 -m py_compile` passes for both. Dry runs with the installed v0.6 binary
used the harness sandbox (`/tmp/sage-v07-eval-*`, `HOME=SAGE_HOME`, `.sage -> .`; the
store landed in the sandbox). One run used `--limit 3`. One used a mixed 3-question subset
(dev-001 lookup, dev-059 relearn, dev-073 out-of-domain). The v0.7 code path, which no
real binary implements yet, was run end to end on all 77 non-book dev questions with a
stdlib fake CLI that follows the README contract. Scoring was also unit-checked: stale
handling, citations, thousands separators, the lenient rule and the refusal regex.

Bugs found and fixed:

1. **v0.6 abstentions were counted as errors.** v0.6 `search --json` exits 1 when nothing
   passes its threshold, but still prints valid JSON with `"results": []`. The harness
   treated rc != 0 as an error, and errors are never abstentions. So v0.6's only
   abstention signal (zero hits, as the README defines it) could not register. The old
   baseline's "nothing is ever abstained on" was this artefact. On dev, v0.6 in fact
   returns zero hits for all 5 out-of-domain questions. Fix: for `--cli v06`, rc 1 with
   valid JSON and an empty result list counts as zero hits.
2. **Scoring trusted the CLI's `rank` field.** hit@1 tested `rank == 1`, and MRR treated
   rank 0 as "no hit". `Hit` in `src/knowledge/types.rs` has no rank, so the base the CLI
   will use is unspecified. With 0-based ranks the fake CLI scored lookup hit@1 0.250 and
   MRR 0.292 instead of 0.550 and 0.704. Fix: hits are scored by 1-based position. The
   CLI rank is used only to order the hits, and only when every hit has an integer rank.
   A warning and `meta.cli_rank_mismatches` report CLIs whose ranks are not 1..n.
3. **Errors were invisible in the printed table.** A run in which every search fails
   printed only zeros. `errors` (and `askErr` with `--answers`) are now table columns.
4. **Sealed results were world-readable.** Files were created 664 inside the 700
   directory. Runs on `~/sage-eval-sealed` now use umask 077.
5. **validate_split.py ignored the books for non-book spans.** In a `--scaled` run, a book
   chunk containing a doc span would score as a hit. With `--distractors`, every span must
   now be absent from all books. No current span fails this.

The scoring otherwise matches the README: hit@k, focused, lenient and doc_hit; abstention
from `confidence == "none"` (plus zero hits when a v0.7 CLI reports no confidence, now
documented); errors never count as abstentions; the relearn rule; answer and stale
checks; citations. The README was updated for all of the above.

The v0.6 baselines in the README were re-run on the audited questions with the fixed
harness (non-scaled and scaled).

Pre-audit copies of the dev questions, harness, validator, README and the edited HTML doc
are in `/tmp/sage-v07-audit/backup/dev/` (scratch; will not survive a reboot).
