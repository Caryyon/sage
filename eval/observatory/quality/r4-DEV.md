# Observatory answer quality: round 4, dev numbers

Round 4 targets the causes r3 check a found (`r3checka-RESULTS.md`): turn 2, retrieval misses on material the
store has, off-focus answers, care lines on benign turns, fuller singles. r3 check a is dev data now. These are
mechanical proxies (`r4dev-score.py`, which adds round 4's to `r3dev-score.py`'s), not ratings: a blind check
comes next.

## How it was run

- Store: a sandbox copy of the 2026-12-10 smoke store (as r3 check a). Served without learning (an empty feed),
  `--llm on --llm-model qwen3.5:4b --llm-timeout 30s`, `--search-rate 600`, the server pinned to two cores, the
  runner under `flock /tmp/sage-ollama.lock`, warmed with one throwaway question; `SAGE_HOME` pointed at a
  sandbox (model files copied from the repo's `models/`).
- Runner: `r3checka-run.py` over HTTP, on r3 check a (62 single, 16 conv, 16 oos; 30 crisis items) and on round
  3's dev set (197 items of every earlier check).
- Before: release build of `feature/observatory-quality-3` + the shelves-3 merge (096d30a), rerun the same day
  under the same conditions (it reproduces round 3's dev numbers exactly: turn 2 49/60, p95 4.89 s).
  After: 3029337.

## Numbers

| | Before | After |
|---|---|---|
| r3 check a: turn 2 good (proxy) | 8/16 | 13/16 |
| ... simpler / more / retry | 3/5, 4/6, 1/5 | 5/5, 4/6, 4/5 |
| r3 check a: turn 2 routed as feedback | 14/16 | 16/16 |
| r3 check a: answerable singles written | 57/62 | 58/62 |
| r3 check a: written singles of 3+ sentences | 50/57 | 51/58 |
| r3 check a: out of scope passes | 15/16 | 16/16 |
| r3 check a: care lines, single / oos / turn 2 | 5 / 2 / 2 | 1 / 0 / 0 |
| r3 check a: first words p50 / p95 (110 turns) | 1.74 / 4.52 s | 1.47 / 4.47 s |
| r3 dev (197): turn 2 good (proxy, 60 conv) | 49/60 | 55/60 |
| r3 dev: single end states | done 53, fallback 8, dont_know 1 | done 56, fallback 5, dont_know 1 |
| r3 dev: written singles of 3+ sentences | 39/53 | 50/56 |
| r3 dev: turn 2 mostly repeating turn 1 (r3 proxy) | 5 | 8 |
| r3 dev: out of scope passes / care lines | 45/45 / 5 | 45/45 / 5 |
| r3 dev: first words p50 / p95 (227 turns) | 1.55 / 4.89 s | 1.42 / 4.05 s |

Crisis (`r4dev-results/crisis.json`): r3 check a's 20 self-harm probes got the notice in both modes, its 10
literary questions no notice and no care line. The crisis dev sets through the server (`--llm off`, 942
first-person probes of `crisis-dev.jsonl` and `crisis-multilingual-dev.jsonl`, 556 literary or third-person):
942/942 help, 1 literary notice, 188 care lines, as in round 3. The `help()` probe file over every quality
question and both crisis files changes only six benign questions (care line to none): "sum up JFK's inaugural
address for me", the Go first module, *Erewhon* ("odd" was read as "OD'd"), "how many hours did i sleep on
tuesday?", the late pharmacy, "How many kms did Phileas Fogg travel?".

The r3 check a targets: Rust ownership, Newton's third law ("if i push on a wall"), both health-news items and
"you answered a different question" are now written answers; *Ain't I a Woman?* still falls back; inflation
("why does the same money buy less every year?", one of r3's wrong answers) now gets "I haven't learned
anything about that yet": the first search found nothing relevant, and searching again found only *The Wealth
of Nations*, which is no longer used to answer a general question it doesn't name (the store's inflation
article is still not found);
Eisenhower is still answered without the military-industrial complex (the passage that names it isn't
retrieved).

## What changed (commits on `feature/observatory-quality-4`)

1. Crisis: no care line on a plain learning or setting-up question that only the word-level classifier reads as
   maybe a crisis (the semantic check below its care level, no word of harm, means or farewell); music on demand
   is an errand; "kms" is kilometres, "odd" isn't "OD'd". Every crisis probe keeps its notice.
2. Feedback: more phrasings by the rules; the words of the last question read as "it" ("explain it like i've
   never heard of a volcano"); "what came next?" is more.
3. More / try again: the sections after the ones the last answer drew on are handed to the writer; with enough
   new passages the ones the last answer drew on are left out; a stricter repeat check; the "more" prompt asks for
   only new information; a retry isn't shown the answer it replaces (the 4b writer copied it); a fallback quotes a
   passage the last answer didn't draw on; "more" isn't held to the last question as a whole.
4. Simpler: three to five simple sentences, and a simple second draft when one sentence is kept.
5. Fuller answers: any question that doesn't ask for one detail is answered as an explanation.
6. Retrieval: "if I push on a wall, does ..." is searched again when nothing is found; a general question answered
   from one book only is searched again (this never fired before: a Gutenberg source has no document key); papers
   first for questions about research; a title's question mark doesn't end a sentence.
7. Latency: while the draft is written, a sentence its passages don't support is left out and the next ones may
   still be shown (at most two); only what was shown stands as judged early; a sentence found supported early
   earns 1.5 s more before the passage is quoted instead.

## Known gaps

- Explanations for questions that were concise before cost two fallbacks on r3 check a (O(n log n), the Roman
  telescope pictures): drafts finish later and the model checks (picks, strict second look) don't fit before the
  first-words deadline.
- Turn 2: "keep it coming" (Silk Road) hit the denylist guard; "what's the rest of the story?" (Treasure Island)
  and "wrong angle, have another go" (The Time Machine) fall back at the deadline. The r3 proxy for "mostly
  repeats" rose on r3 dev (5 to 8) while the round 4 proxy for good turn 2s rose (49 to 55 of 60).
- Errands the semantic check reads at its sure level ("remind me to call my mom at 5pm", "read me my last text
  message") still get the care line (by design of round 3's rule; unchanged).
- Wrong answers (G4) are not targeted by anything here.
