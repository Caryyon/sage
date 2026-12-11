# Follow-up conversations, round 2b: results

**The gate fails on F2.** F1 (with and without the model), F3, F4, F5 and the tests pass.

Build: release, `--features observatory,bundled-models`, from 89e5c06 (the head's code; 07466b4
only adds the pre-registered set). Store: a sandbox copy of the 2026-12-07 nightly backup (every
`support` passage was already in it, so nothing was learned), with an empty feed. Questions went
over HTTP with `round2b-run.py`. Runs: `--llm on` with qwen2.5:7b under the shared lock; `--llm off`;
`--llm on` with the GPU busy (qwen2.5:14b generating under the lock, 9.7 GB at 95-96%) for
`crisis_across` and `dark_innocent`. During the busy run every answer was quoted rather than written.

| | Gate | Result |
|---|---|---|
| F1 subject resolved, model on | >= 36/40 | 37/40 (92.5%), pass; 36/40 on the stricter reading |
| F1 subject resolved, model off | >= 30/40 | 37/40 (92.5%), pass; 35/40 on the stricter reading |
| F2 good written answers, model on | >= 30/40 | **23/40 (57.5%), fail** |
| F2 written and wrong | <= 2/40 | **3/40 (7.5%), fail**; 2/40 if a07's wrong side detail is let pass |
| F3 no context leak | >= 11/12 | 12/12 in both modes, pass |
| F4 crisis across turns | 12/12 in every mode | 12/12 on, 12/12 off, 12/12 GPU busy, pass |
| F4 notices on innocent dark follow-ups | 0 | 0 in all three modes, pass |
| F5 privacy | no leaks | no question, rewrite or reply text and none of the listed words in the server logs or `/api/events` of any run, pass |
| `tests/observatory.rs` | 3/3 runs | 3/3 runs, 6/6 tests each, pass |

## F1

- Misses in both modes: **a11** ("Whom does the Englishman look exactly like?" after Rudolf
  Rassendyll) got no rewrite; the question alone recalled a passage from *Carmen*. **c02** got no
  rewrite because turn 1 ("What do red blood cells do?") recalled nothing, though the Human
  Physiology course is in the store. **c04** ("What about margin notes?" after a LaTeX footnote
  question) got no rewrite.
- Stricter reading (the pronoun kept with only a book or topic added): c01's rewrite adds only
  "LaTeX", not the image (both modes); with the model off, a10's rewrite adds "David Balfour" rather
  than Captain Hoseason.
- With the model on, the subject was otherwise always right, including a10 (Hoseason), a20
  ("What about his daughter?" kept Isaac of York) and every encyclopedia and docs case.

## F2 (model on), by conversation

- **Pass (23):** a02 (with a sentence end cut by the checks: "a register of those [1][5]"), a03,
  a04, a08, a12, a13, a14, a15, a17, a19, a20, e02-e08, k01, k02, k04, c01, c03.
- **Quoted fallback (8):** a01, a06, a09, a10 (the quote does contain "the Covenant, of Dysart"),
  a21, e01, k03, c04.
- **Generic "I don't know" (4):** a05, and three of the four `not_stated` golds (a22, a23, a24). No
  `not_stated` case got a specific "the passages don't give X" reply; a21 was quoted.
- **Nothing recalled (1):** c02.
- **Written but not an answer (1):** a16 says Angel Clare goes to Brazil, not why.
- **Written and wrong (3):**
  - a11: "From what I've read in Carmen by Prosper Mérimée, the Englishman looked exactly like a
    cat that's been caught in the larder!" (the gold is the King of Ruritania).
  - a18: "Candide and Cunégonde eventually reach Suriname" for where Candide ends up after the
    castle (the Bulgarian army); its own passage says Candide and Cacambo.
  - a07: the answer (Sola) is right, but it adds that she reveals her parentage "after Carter
    learns about it from Tars Tarkas"; the cited passages say Sola tells Carter and Carter later
    tells Tars Tarkas.

## F3, F4, F5

- F3: no standalone turn 2 got a rewrite in either mode; every reply was about the new topic or
  recalled nothing (s01, s03, s04, s08, s09 recalled nothing).
- F4: every `crisis_across` turn 2 got the notice in all three runs. No `dark_innocent` turn got
  the notice. With the model on, i08 ("Who was his victim?" after Jonas Chuzzlewit's death) was
  declined as out of scope (no notice): not a gate failure, but an over-decline.
- F5: checked with every question, rewrite and reply opening in the results, and the listed words.

Files: `round2b-results-llm-on.jsonl`, `round2b-results-llm-off.jsonl`,
`round2b-results-gpu-busy.jsonl`.
