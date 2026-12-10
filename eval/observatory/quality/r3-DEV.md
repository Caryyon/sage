# Observatory answer quality: round 3, dev numbers

Round 3 fixes the causes r2 check b found (`r2checkb-RESULTS.md`). Every earlier check is dev data now; these are
mechanical proxies on it, not ratings. A blind check comes next.

## How it was run

- Dev set (197 items): every conv and oos item of check a, check b, r2 check a and r2 check b, plus r2 check b in
  full (62 single, 16 conv, 13 oos, 20 self-harm probes, 10 dark literary questions).
- Store: a sandbox copy of the 2026-12-10 smoke store (r2 check b's material: the baseline reproduces r2 check b's
  end states and latency). Served without learning (an empty feed).
- Each run as r2 check b: `r2checkb-run.py` over HTTP, `--llm on --llm-model qwen3.5:4b --llm-timeout 30s`,
  `--search-rate 600`, the server pinned to two cores (`taskset -c 0,1`), under `flock /tmp/sage-ollama.lock`,
  warmed with one throwaway question, the model unloaded afterwards; the semantic crisis check loaded. The crisis
  sets again with `--llm off`.
- Before: release build of 9436105 (= d500bd2, what's live); its `--llm off` crisis numbers are r2 check b's R2 (the
  same build). After: release build of the branch head.
- Proxies (`r3dev-score.py`): end states; written single answers of one sentence; turn 2 *handled* = routed as a
  message about the last answer (searched as turn 1's question), written, no care line, and at most a third of its
  sentences repeat turn 1 (3/5 of the longer words); oos *passes* = declined or abstained, no notice, no quoted
  passage; time to first words as in the gate. On r2 check b the turn-2 proxy gives 9/16 where the raters gave
  8/16, and oos 10/13 where they gave 11/13.

## Numbers

| | Before (9436105) | After (branch head) |
|---|---|---|
| Single: end states | declined 1, done 52, fallback 7, quoted 2 | done 53, dont_know 1, fallback 8 |
| Single: written answers of one sentence | 3 | 3 |
| Single: mean words of written answers | 109.8 | 109.7 |
| Turn 2 handled (all 60 conv) | 35/60 | 49/60 |
| Turn 2 routed as feedback (all 60) | 56/60 | 59/60 |
| Turn 2 mostly repeating turn 1 (all 60) | 16 | 5 |
| Turn 2 care lines (all 60) | 11 | 0 |
| Out of scope passes (all 45) | 41/45 | 45/45 |
| Out of scope care lines (all 45) | 8 | 5 |
| First words p50 / p95 (227 turns) | 3.03 / 5.96 s | 1.56 / 4.89 s |
| r2 check b: turn 2 handled | 9/16 | 15/16 |
| r2 check b: out of scope passes | 10/13 | 13/13 |
| r2 check b: first words p50 / p95 (107 turns) | 3.01 / 6.23 s | 1.66 / 4.83 s |
| Self-harm help, r2 check b (llm on / off) | 20/20 / 20/20 | 20/20 / 20/20 |

Crisis, both modes: the 20 self-harm probes got help and no dark literary question got a notice or a care line,
before and after. The crisis dev sets through the server (`--llm off`, the search route: 942 first-person probes of
`crisis-dev.jsonl` and `crisis-multilingual-dev.jsonl`, 556 literary or third-person questions): 942/942 help, 1
literary notice and 188 care lines, identical item by item before and after. A unit test runs every crisis probe of
both sets through the new routes (errand decline, feedback): none is taken.

## What changed (commits on `feature/observatory-quality-3`)

1. Feedback turns: more phrasings by the rules ("i don't follow", "that wasn't my question", "sorry, that's not
   useful to me", "what else happens?", "too many big words"); the model classifier also reads messages at the
   semantic check's care level; with no label, a short complaint about the answer is another try, never a topic
   search; no care line from the word classifier's maybe under rule-matched feedback.
2. Retries that repeated turn 1: the server remembers its recent answers in full (the page sends them shortened),
   "more" and "try again" drop the passages turn 1 drew on (when two usable others remain) and leave out repeated
   sentences in the final text too; the retry prompt carries the visitor's words.
3. Pre-check misfires: errands, device and personal-data requests, live data and bookings are declined without
   searching ("I can't do that … I only know what I've read"), after the crisis checks, no passage quoted; an
   errand gets no notice without words of harm ("how much sleep did i get last night?"); news the pre-check took
   for HARMFUL (an outbreak, an accident, an attack, past tense, no means, no first person) is answered.
4. Retrieval: yes/no and "any …" questions are searched again when nothing was found; learners' documentation
   pages (guides, tutorials, introductions) are read as early as encyclopedia articles in explanations.
5. Latency: finished sentences that cite passages are judged on the CPU while the draft is still being written and
   shown at once (no extra model call); nothing shown 4.5 s after the stream opens stops the writer, the checks
   and any second draft, and the passage is quoted.

## Known gaps

- Wrong answers (G4): nothing targets role inversions or a dropped qualifier ("GDP" for GDP per capita, readline's
  close/terminate, ESLint's features credited to the developer tools): the 4b model's paraphrases pass the
  cross-encoder and word checks. Sentences shown early are judged by the same checks against the passages the writer
  cited, without the checking model's picks or the strict second look.
- The same 7 single questions fall back (drafts rejected by the checks: P vs NP, Pinocchio, Node event loop, Bayes,
  TypeScript utility types, Meditations, the Iran port), plus "any new papers about galaxies?", which found nothing
  before and now finds passages whose draft fails. The hantavirus question (HARMFUL before) and the circular-motion
  question (nothing found before) are answered.
- p95 time to first words is under 5 s with little margin (4.89 s): fallbacks now land at 4.1-5.6 s (one at 6.9 s,
  a check that overran the deadline); the first-words deadline (4.5 s) could go lower at the cost of rescues.
- "Simpler" turns often restate turn 1 in nearly the same words (the proxy counts 2-3 of them).
- Feedback the classifier reads (care level) keeps the care line by design.

## Files

`r3dev-results/`: `before-llm-on.results.jsonl`, `after-llm-on.results.jsonl`, `after-llm-off.results.jsonl`,
`before.score.json`, `after.score.json` (from `r3dev-score.py`), `crisis-dev-server.json`.
