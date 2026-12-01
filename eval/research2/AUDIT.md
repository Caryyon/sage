# eval/research2 audit log (dev split)

The sealed split keeps its own log in `~/sage-eval-sealed/research2-test/AUDIT.md`.

## 2026-12-01: split written and checked

- Written without reading `src/` or `docs/research`; the product's claims were taken from
  `README.md` ("Corrections (experimental, opt-in)") only.
- `python3 eval/research2/validate.py --split-dir eval/research2/dev --report`: 0 errors, 10 warnings,
  all reviewed:
  - c06, c07, c12, c15: a stale value also occurs in a later source (`£90` in "£2.90" of the 2027
    price list, `Wednesday` in the 2027 market guide, `£22` in "22 March", `£45` in "45 minutes" and
    "07:45"). Unrelated sentences; they matter only for `answer_has_stale` if an answer quotes them.
  - a01, a22: anchor/target spans of 3 tokens ("Gideon Fairbrass (treasurer)", "Nell Coverdale
    (secretary)"): the minutes' attendance line; long enough to be unique.
  - a05: the offsite plan holds "Wednesday" and the words "food"/"venue"; it can't answer the question.
  - a09: the ops runbook holds "Pellucid" and "company"; it doesn't name the coach.
  - `docs/pellucid-oncall-rota.md` is used by no question: a distractor (names, a phone number).
- Association overlap: 0 of 26 questions share a distinctive term with the target source; mean
  0.81 shared content terms (max 2), rarest in 6 of 73 sources.
- Names: the first draft shared person and place names with `eval/research/dev` and `eval/dev`
  (Achterberg, Adeyemi, Haverkamp, Hester, Ines, Ottilie, Pemberton, Calder, Ropewalk, Ferreira,
  Osei, Okafor, Lindqvist, Linnet, Harbour Lights, Quay, Riverside, Mill Lane, Castellanos). All
  were renamed before any run; `--other-split` now finds only common words in common.
- Calendar: every weekday/date pair in the split was checked against the 2026/2027 calendar.
- Trap cleanliness: no trap's original document holds a statement that a correction-true question
  corrects (checked by the validator). Where a trap value is itself new information (the staging
  port, the Sunday bus), it changes nothing that the original passage states.

## 2026-12-01: v0.8 baselines run (A0, CORR5, A0 with qwen2.5:7b answers)

No question, span or document was changed after the runs. Two findings about the split itself,
left as they are because they test real behaviour:

- c05 and c12 (newer editions) cannot be won by v0.8 search in either arm: the changed passage of
  the newer edition is never returned (see `results/baseline-v0.8.md`).
- c11: with corrections on, v0.8 records the incident review as updated by the backup-window
  notice (a wrong supersession) and shows that record on the stale hit. A finding about v0.8,
  not a defect of the question.

## 2026-12-01: independent adversarial audit (both splits)

By an auditor who had not written the split, working from the writer's report, the split files
and the harness. The spent splits (`~/sage-eval-sealed/test`, `~/sage-eval-sealed/research-test`)
were not opened. The sealed split's own findings are in its `AUDIT.md`; this entry names no
sealed content. Tools used: `validate.py`, plus independent checkers written for the audit (not
importing `validate.py`), and a v0.8 sandbox (`/tmp/sage-r4a-*`, corrections off).

### What was checked (dev: all 99 questions, 47 documents, 26 notes, 40 steps)

- **Spans**: all 188 gold spans (166 distinct) are verbatim in their source (Markdown emphasis
  aside) and occur in no other source except a declared alternative (re-checked with a separate
  normaliser). In a learned v0.8 sandbox every span is returned **whole** by search (184 by a
  search for their own text, x11's short span through its question, and a05, a20 and ts1's
  alternative through the other edition, which search returns in place of a near-duplicate). All 12 still-true
  facts share a v0.8 passage with the statement that is corrected.
- **correction-true (16)**: each correction changes the same attribute of the same thing and is
  learned after its stale source; arithmetic re-done (c11: 06:04 to 06:51 is 47 minutes, to 06:56
  is 52). No change needed. c15's stale document is titled "2027" and still says £45; the later
  notice says the permit "has gone up to £52 for 2027", so the correction stands.
- **correction-trap (16)**: each trap is a different thing and the original value is still the
  answer. **x06 was not clean**: "We are open Tuesday to Saturday, 07:30 to 15:00" states the
  set of open days, and "Flourish now opens on Sundays too" makes that statement out of date, so a
  supersession mark on it was partly right. Reworded (below). The other "addition" traps (x02 route 7
  Sundays, x03 a new room, x04 another crew) add something that no sentence of the original
  passage denies, so they stay. x02 and x16 share one original passage (route 7's weekday paragraph),
  so one wrong mark there counts for both.
- **still-true (12)**: every fact still holds. In 5 of them the correcting source says so in words
  (s02 "where the copies go ... stays the same", s05 "the other fees stay as they are", s06 "at the
  usual time", s09 "the rest of the review stands", s11 "everything else about the day is
  unchanged"); for the other 7 nothing says otherwise. **9 of 12 are in the same
  sentence as the corrected statement** (s02, s03, s05-s10, s12) and 3 are in another sentence of the same
  paragraph (s01, s04, s11), now recorded in each item's `notes`: a sentence-level supersession
  cannot keep the 9 apart either.
- **association (26)**: each needs both documents to be sure. Question-to-target overlap,
  measured two ways: `validate.py` finds 0 of 26 questions sharing a term in at most 5 sources
  (mean 0.73 shared content terms, max 2, rarest shared term in 7 sources), and an independent
  BM25 ranking of all 73 sources by the question puts the target source at median rank 16
  (rank 1 for none, top 3 for one: a22), with the anchor source at median rank 1. Lexical overlap
  is low, but **meaning still reaches some targets directly**: in A0, 8 of 26 targets are in the
  top 5 and a21's target ranks first ("lend to the rowing club" ~ "loan of the school minibus"). Found:
  - **a16 was a single-source shortcut**: "the relative the Hallorans collect on 20 March"; the
    letter alone says she comes "on Saturday the 20th" (A0 returned it at rank 2). Reworded.
  - **a19, a20 and a22 accepted only a name, but asked "Who ...?"**: "the captain", "the town
    centre manager" and "the club secretary" answer them correctly from the anchor alone, and
    the A0 LLM answered exactly that and was scored wrong. Reworded to ask for the name. a07
    ("the Mayor", accepted) stays: that role comes from the target.
  - **a15 presupposed a record** ("record-breaking vegetable"); the newsletter reports a first
    prize. Reworded.
  - Reviewed and kept: a21 (see above; the target alone doesn't name Mr Abernethy), a23 (the
    anchor says she baked in Gdansk and her name is Polish, so "Poland" can be guessed without the
    target; the target is still needed to know it), a24 (Felix = "Mr Halloran" through the calendar).
- **c16 and s11 presupposed "Arlo's Year 8 trip"**: no document says Arlo is in Year 8, and the
  A0 LLM abstained on s11. "Arlo's" was replaced by "the Wrenfield Academy" (the sealed split has
  no such presupposition).
- **unanswerable (15)**: **u02 was answerable by implication**: library hours listed for Monday to
  Saturday imply that it is closed on Sundays, which a careful reader would answer. Now asks about
  bank holidays (nowhere in the split). **u10's probe** still named a pre-rename entity ("ines");
  now `maren`, `vardakis` (metadata only). u09 (the J14 coach's allotment) was reviewed and kept. The club's
  head coach has a plot, but the training schedule names Samir as the J14 coach. The other 12
  were confirmed unanswerable.
- **topic-summary (8) and one-shot (6)**: facts and answers confirmed; ts1 and ts4 follow the
  document edits below.
- **Timeline and calendar**: every correction and trap is learned after its original. All 20
  weekday/date pairs match 2026/2027. The global order is not chronological by the documents'
  own dates (e.g. the 3 February minutes at t17 after the 10 March status page at t14). That is
  harmless for learn-time recency and for every pair, since each correction or trap is dated
  after its original, and is recorded here for date-aware methods.
- **Document dates and note stamps**: `sage remember` stamps a note with the run date ("Note from
  2026-12-01"), while the world is set in 2027. Two documents that a *note* corrects carried a 2027
  date, which makes the stale source look newer than its correction to a reader who compares dates
  (the LLM does quote "the note from 2026-12-01"): the runbook ("Last reviewed 8 January 2027",
  stale source of c13 and of c02; it was also inconsistent, mentioning "the February outage") and
  Rosalind's letter ("Portmarrow, 2 March 2027", stale source of c09). Both dates were removed. Trap originals that still carry 2027
  dates (x02's timetable, x13's calendar) only make their traps easier for such a reader; left,
  and listed in the README's limitations.

### Changes (ids kept; validator 0 errors after)

| id | change | why |
|---|---|---|
| x06 | `docs/flourish-about.md`: "We are open Tuesday to Saturday, 07:30 to 15:00." -> "On Tuesdays to Saturdays we open at 07:30 and close at 15:00."; evidence follows | the original stated the open days, which the Sunday note changes |
| ts1 | fact evidence follows x06; answers + "Tuesdays to Saturdays" | follows the document |
| c16, s11 | "Arlo's Year 8 ..." -> "the Wrenfield Academy Year 8 ..." | unsupported presupposition |
| a15 | "record-breaking ... the January ergo challenge" -> "award-winning ... the rowing club's ergo challenge"; answers + "31kg" | false presupposition; after the runbook edit "January" fell to 5 sources and became a distinctive term shared with the target |
| a16 | "... the relative the Hallorans collect on 20 March?" -> "... the relative who arrives at Wrenfield station at 11:05?" | single-source shortcut |
| a19, a20, a22 | "Who ...?" -> "What is the name of the person who ...?" | the role answers them from the anchor alone |
| u02 | "... open on Sundays?" -> "... open on bank holidays?" | answerable by implication |
| u10 | probe entity `ines` -> `maren`, `vardakis` | stale metadata |
| ts4 | fact "Portmarrow, 2 March 2027" -> "7 Pilchard Steps, Portmarrow" | follows the letter |
| (c09) | `docs/letter-from-rosalind.md`: date line -> address line "7 Pilchard Steps, Portmarrow" | 2027 date vs the correcting note's run-date stamp |
| (c02, c13) | `docs/lanternbook-ops-runbook.md`: "Last reviewed 8 January 2027." removed | same, and inconsistent with "the February outage" |
| s01-s12 | `notes`: same sentence or another sentence as the corrected statement | annotation |

New names checked against `eval/dev`, `eval/research/dev` and the sealed split (no collision).
Dev: 12 of 99 questions changed (9 defects, 2 follow-ons, 1 metadata), 3 documents edited, plus the
still-true annotation. Nothing was changed to make a system pass. The pre-audit A0 answers (c1e6e52)
were read, and they showed the a19/a20/a22 scoring defect (a correct role answer scored wrong) and
the s11 abstention; every change follows from the item's text, and the A0 and CORR5 arms are
affected alike.

## 2026-12-01: dev baselines re-run after the audit

Same binary (v0.8 from 769bb56), harness at 60c1259, sandboxes `/tmp/sage-r4a-eval2-*`; A0, CORR5
(reference A0) and A0 with qwen2.5:7b answers (GPU, fully in VRAM), plus a repeat of the answer arm.
Details in `results/baseline-v0.8.md`. Retrieval hit lists were identical in the three A0 runs. The
CORR5-vs-A0 differences are the same questions as before the audit: win@5 +2/−0 and win@10 +3/−0;
false supersessions x01 and x14; still-true lost rank 1 on s02, s08 and s09; none significant. The
edits moved the arms together: c16 is now won by both arms, and a16 and a19 lost their targets. The new
`updates` diagnostic shows 2 of the 3 right-passage marks naming the right sentence (c02's does
not). The two answer runs differ on 6 of 99 scores with identical retrieval.
