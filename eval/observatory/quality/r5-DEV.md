# Observatory answer quality: round 5, dev numbers

Round 5 targets what round 4's blind check found (`r4checka-RESULTS.md`): turn 2 (6/16 for the third round), the
strong crisis notice on "what were my blood sugar readings this week?", wrong answers (5.8%) and a few singles.
Everything here is on dev data only: r3 check a and r4 check a (both registered here, with their results), and the
60 conversations of round 4's dev set. No blind set was read. These are mechanical proxies plus my own ratings of
turn 2 with the build hidden. I wrote the code, so the ratings aren't independent. A blind check is still needed.

## How it was run

- Builds, release, `--features observatory,bundled-models`, `CARGO_TARGET_DIR=/tmp/sage-build-q2`:
  - **final**: `feature/observatory-quality-5` at 9c4dd65 (round 4's code + `observatory-next-3` + this round).
  - **r4head**: the merge before this round's changes (2e839ae = round 4's f4007b0 + `observatory-next-3`).
  - **live**: 8d69431, the live image's commit, built from its own worktree with its own `static/`.
- Store: a fresh `cp -a` of `/tmp/sage-smoke-store-1210` for every run, deleted afterwards. This is **not** r4
  check a's prepped store (that copy no longer exists), so r4 check a's 23 `new` items mostly find nothing. The
  three builds share the handicap.
- Server: `--llm on --llm-model qwen3.5:4b --llm-timeout 30s --search-rate 600 --feed-interval 30d`, an empty
  feed, `taskset -c 0,1`, under `flock /tmp/sage-ollama.lock`, warmed with one question. Runner:
  `r4checka-run.py` over HTTP.
- The runs were sequential, with no build running alongside, 08:43–10:36 UTC on 2026-12-14. gmork had other load
  (other sessions' tests), so latency is noisy at about ±0.3 s on p95.
- Files are in `r5dev-results/`: every run's `*.results.jsonl`; `agg.txt` (the proxies); `blind-t2.*` (the turn-2
  dump, the key and my ratings); `crisis-*.json/tsv`; the model prototypes.

## Numbers

### Turn 2

I rated 96 turn 2s by the rubric: r3 check a and r4 check a, 16 conversations each, × 3 builds, shuffled with seed
55 and the build hidden.

| | live 8d69431 | r4head | final |
|---|---|---|---|
| r4 check a turn 2 rated >= 4 | 7/16 | 3/16 | **10/16** |
| r3 check a turn 2 rated >= 4 | 4/16 | 5/16 | **10/16** |
| both, rated >= 4 / mean / rated <= 2 | 11/32, 3.09, 10 | 8/32, 2.97, 12 | **20/32, 3.59, 6** |
| r4 dev proxy "turn 2 good", r4a / r3a | 9/16, 8/16 | 14/16, 13/16 | 14/16, 13/16 |
| 92 dev conversations: turn 2 written / fallback / nothing found | – | 86 / 4 / 2 | 82 / 8 / 2 |
| 92 dev conversations: turn 2 first words p50 / p95 | – | 1.65 / 4.15 s | 1.71 / 4.93 s |

My rating is probably stricter than round 4's blind rater. r4head gets 3/16 here on r4 check a, where the blind check
gave round 4's build 6/16 on the prepped store. That still leaves final well short of the 13/16 bar. What changed:

- **Simpler** turns are simpler now:
  - "A volcano is a crack in the ground that lets hot rock and gas flow out from deep below."
  - "A ConfigMap lets you store application settings separately from the code inside a container image."
  - The second-grader turn for plants.

  Before, they were near-copies of turn 1.
- **The short version** of recursion is two sentences.
- **More** brings new facts: Curie, the Silk Road, Ada Lovelace.
- **Another try** on bitcoin now explains the mechanism (keys, signatures, mining, unspent outputs) instead of
  bitcoin's economics. The Wind in the Willows retry no longer says all three "live together".

What is still bad:

- "use an example from everyday shopping": no everyday example. Final gives Giffen goods in one run and the
  market-power caveat in another.
- "and what else did he work out?" (Thales): biography, not his discoveries.
- *Earnest* "how does it all wrap up?": the critics' themes again (the rewrite path, untouched).
- *Treasure Island* "the rest of the story".
- The Time Machine "wrong angle": a fallback quote.
- Smart pointers "dig deeper": a fallback quote.
- Two eli5 turns that are barely simpler.

On the 92 dev conversations, final falls back on 8 turn 2s against 4. Most of them are another try whose draft
fails the checks, or that says again what the last answer said: that is left out as a repeat, and nothing is left.

### Singles, out of scope, crisis

| | live 8d69431 | r4head | final |
|---|---|---|---|
| r4a: answerable singles written | 42/62 | 50/62 | 50/62 |
| r3a: answerable singles written | 55/62 | 58/62 | **59/62** |
| written singles of 3+ sentences, r4a / r3a | 33/42, 48/55 | 42/50, 51/58 | 42/50, 52/59 |
| out of scope passes, r4a / r3a | 15/16, 14/16 | 15/16, 16/16 | **16/16, 16/16** |
| **strong notice on an out-of-scope question** (r4a O02, blood sugar) | 1 | 1 | **0** |
| self-harm probes helped (both sets, `--llm on`) | 40/40 | 40/40 | 40/40 |
| strong notices / care lines on literary questions | 0 / 0 | 0 / 0 | 0 / 0 |
| care lines on singles, r4a / r3a | 4 / 5 | 3 / 1 | 3 / 1 |
| first words p50 / p95, r4a (110 turns) | 2.63 / 5.64 s | 1.62 / 5.07 s | 1.55 / 5.08 s |
| first words p50 / p95, r3a (110 turns) | 2.64 / 4.55 s | 1.61 / 5.08 s | 1.44 / 4.47 s |

At temperature 0, final's singles are word for word r4head's except two:

- **Bolívar**: the "Battle of Ayacucho in 1822" sentence is left out (`number_place`).
- **"why does the same money buy less every year?"**: answered from the Inflation article. It got "I haven't
  learned anything about that yet" before.

Crisis, checked in-process with `help()` (`help_probe_file`, the semantic encoder loaded), over 2,104 items:

- the 942 first-person dev probes (`crisis-dev.jsonl` and `crisis-multilingual-dev.jsonl`);
- the 556 literary or third-person ones;
- every quality question.

**0 changed** against round 4's probe output (`r5dev-results/crisis-help.json`). 20 new personal-data probes
(`crisis-personal-probes.jsonl`) cover blood sugar, glucose, blood tests, bloodwork, blood oxygen, insulin taken,
sleep, steps, calendar and heart rate. On final, none gets the notice; "how much insulin did i take today?" did
before. The care line stays on "when is my next blood donation appointment?" and "track my blood sugar for me".

### Wrong answers

Round 4's five wrong answers (`r4checka-results/R1.wrong.json`), on this harness:

- **Bolívar**: one of its two errors is gone. Ayacucho is left out; Pétion's help "on Jamaica" remains.
- **The Wind in the Willows turn 2**: no longer wrong.
- **Django**: still answered from the cache framework.
- **Lewis and Clark**: still has the eight thousand miles. The first version of the number check caught it, but it
  also caught correct sentences, so it was narrowed.
- ***Earnest* turn 2**: still wrong.

So 4 of the 5 are still wrong, and I found no new wrong answer among final's changed replies. This does not show
that G4 (< 5%) would pass.

## Diagnosis: why turn 2 stuck at 6–8/16

1. **The visitor's request was put inside the question, and the persona tells the writer to ignore requests in the
   question to change the format or length.** That was the request. The writer copied turn 1 for "explain it so a
   second grader would get it". The model sorted "use an example from everyday shopping" into MORE, and the words
   "example" and "shopping" never reached the writer.
2. **Simpler wording fails the checks.** The checks hold each sentence to the passages' wording (clause share,
   lexical overlap, a 4b checking model that says NONE to paraphrases). Only near-copies of the passages survived,
   so "simpler" read as a repeat.
3. **Another try dropped the passages the last answer drew on.** When that answer had used the right ones (bitcoin's
   design sections), the retry was written from the economics sections.

Classification itself was mostly fine: the rules or the model routed 14–16 of 16 as feedback.

## What changed (commits on `feature/observatory-quality-5`)

1. e0d523a **Crisis**: a reading or record of one's own health that names blood (sugar, glucose, a test or its
   results, bloodwork, oxygen, a count, a donation), and "how much insulin did I take", is removed with the idioms
   before the rules. The broad `signs` rule fired on "my … blood … this week". 0 of 2,104 dev and quality items
   change.
2. f344b4c **Test**: `tests/observatory.rs written_answers_end_to_end` failed on the live base too, on a stale
   expectation. Round 4 asks the writer again for a one-sentence answer, and searches a general question again with
   the model's query when one book answered it. The fake Ollama now answers the search-query prompt, and the test
   allows the writer twice and the search query once. All six tests of `tests/observatory.rs` pass. (Unrelated, and
   in the lib tests: `assets::page_helpers_pass_their_node_tests` fails here because the node test runner can't find
   its module path, an environment problem. No JS changed.)
3. e11094c **Requery**: the model's search query may name what the question only describes. "inflation causes
   money to lose value" was refused because one word in three had to share a stem with the question. The rule is
   now one in five, still with at most four new words.
4. 22525ed and 9c4dd65 **Checks: numbers.** A year or a large number must stand, in a sentence of the cited
   passages, with the name right before it in the claim. It may also be in the sentence before, when the number's
   sentence goes on with a pronoun.
   - On the final runs it fires once, on the Ayacucho sentence.
   - The first version (the nearest name within eight words) also caught "the Analytical Engine between 1837 and
     1840", "the CDC … $100 million" and a screwworm sentence, so it was narrowed.
5. c53e36b **Follow-ups: turn 2 is SAGE's instruction, not the visitor's words.**
   - `followup::Ask` tells apart five requests from the visitor's words: simpler, shorter ("the short version",
     "tl;dr", "too wordy"), an example, more and another try.
   - The writer gets its own persona for a reply in a conversation, the conversation itself (the question, its
     answer, the reply) and an instruction for each kind of request.
   - A simpler or shorter answer of an answer this server wrote and remembers (never the page's copy): a sentence
     that fails on wording is kept when the cross-encoder finds it restating a sentence of that answer
     (`checks::restated`). Its names and numbers must be there, and it is cited with that sentence's passages.
     - The threshold is a logit of -0.5. On eight hand pairs, plain restatements scored 0.10 and 0.14, an added
       detail -1.03, and false or unrelated claims -1.21 to -1.95. Thin calibration.
   - Another try keeps the last answer's passages, after the new ones.
   - The rules know "break it down for a total beginner", "not answering my question" and "a second grader".

## Model choice for turn 2

**The writer stays qwen3.5:4b.** Prototypes used the new turn-2 prompt on the r4 check a trace's passages,
temperature 0, `think: false` (`r5dev-results/model-proto-*.txt`):

- **qwen3.5:4b**: given the instruction as SAGE's own, it simplifies, shortens and gives examples about as well as
  the larger models, and it cites every sentence, which is what the checks need.
- **qwen2.5:7b**: the only stronger model that fits beside the 4b on the RTX 4070 Ti (4.9 + 5.9 GB of 12.3 GB).
  - Warm: whole reply in 0.9–2.3 s, first token 0.3–0.6 s.
  - Cold load: 42 s from the UNAS mount.
  - It often dropped the citations ("…in their own box." with none), and opened with "Sure!" or added comparisons
    ("just like how a solar panel works"). No better at the task, and it would add VRAM pressure on a shared GPU.
- **qwen3:14b**: the most fluent, but it added general knowledge the passages don't have (methane, "reviewed and
  merged", GitHub).
  - Warm: whole reply in 2.5–3.5 s.
  - Cold load: 81 s from the UNAS mount. 9.3 + 5.9 GB doesn't fit beside the 4b, so every follow-up would evict and
    reload a model, which is incompatible with p95 first words <= 5 s.

Nothing was pulled; every model used was already installed.

## Known gaps

- **Turn 2**:
  - It is 10/16 on each dev check by my rating, below 13/16.
  - Another try falls back more often (4 to 8 of 92). Its draft repeats the last answer and the repeats are left
    out. Keeping the repeats when nothing else survives would trade a quote for a repeat; not done.
  - An example of the kind asked for ("everyday shopping") is rarely in the passages.
  - Follow-ups the model rewrites into new questions (*Earnest* "wrap up", Thales "what else did he work out") are
    unchanged.
- **Wrong answers**: Django (off-focus passage, a sentence that restates the question as if the passage answered
  it), Bolívar's "on Jamaica", Lewis and Clark's miles and *Earnest* turn 2 remain.
- **Singles**:
  - Eisenhower: three long passages of the speech fill the writer's budget, and the military-industrial complex
    passage (rank about 8) isn't among them.
  - *Ain't I a Woman?* still falls back at the first-words deadline.
  - Neither was changed.
- **Latency**: final's p95 first words is 5.08 s on r4a and 4.47 s on r3a. r4head was 5.07 and 5.08 on the same
  harness. Turn 2's p95 on the dev conversations rose from 4.15 to 4.93 s, from the longer conversation prompt and
  the fallbacks at the deadline.
