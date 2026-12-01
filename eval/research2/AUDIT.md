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
