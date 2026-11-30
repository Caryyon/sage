# Memory Cube S0: oracle and headroom

Stage S0 of `docs/research/memory-cube-design.md` (§12.5), run 2026-11-30 on branch
`research/memory-cube`. Dev splits only; the sealed splits were not opened.

**Decision: K0. The association recall track stops.** 2 of the 11 registered actionable
questions are oracle-positive with the frozen prefilter (rd-a11, rd-a26). The rule needs 6.
The result doesn't depend on which prefilter was frozen: F-dense gives 1 and F-residual 0,
and with a perfect prefilter (the target always in the top 2) at most 4 of the 11 would clear
the judge and slot gates. The main bottleneck is the hop-2 judge, not the concept index or
the prefilter. Prediction P1 ("5 to 8 of 11") did not hold.

The S0 freeze is committed as amendment A2 (design §17): prefilter **F-idf-residual**,
cheap-judge thresholds **z_min = 2.0, c_min = 0.6** (they accept nothing on dev), cue list
**unchanged**. Map gate G0 at 17k chunks **fails** on both parts for the 3D SOM (kNN@10 kept
0.249 < 0.25; entity-bridge proximity 1.16× < 1.3×), so the map stays off the recall path (K8).

## What was run

- **Code.** `src/bin/sage_cube_oracle.rs` (`sage-cube-oracle`, `required-features = ["cube"]`;
  the new `cube` cargo feature is off by default and `research` doesn't imply it) holds the
  prototype extractor (§5.1) and the bridged judge (§6.5) over the existing
  `embed::rerank` API. `eval/research/cube_s0.py` scores its output with the harness's own
  normalisation and `score_retrieval`. No product code changed.
- **Amendments.** A1 (commit `a4014c6`): how the oracle reads the points §5.1, §6 and §12.5
  leave open, committed with the code before its first run. A2 (commit `d2e7013`): the S0
  freeze and K0, committed after S0 and before any S1 code. One count in A2 was corrected
  afterwards ("at least 23" non-targets read "at least 24"), in the commit that adds this note.
- **Binary.** `CARGO_TARGET_DIR=/tmp/sage-build-r2 cargo build --release --locked --features
  cube,bundled-models --bin sage-cube-oracle` (bge-small and the jina reranker compiled in, as
  in the v0.7 baseline binary). The stores and items 1–5 used the build of commit `a4014c6`;
  items 6 and 7 used the build of commit `d2e7013`, whose only change to the binary is the
  latency probe's `--rank-key` (the frozen prefilter's top 2).
- **Sandboxes.** `/tmp/sage-r2-oracle` (research dev), `/tmp/sage-r2-v07` (v0.7 dev),
  `/tmp/sage-r2-scaled` (research dev + the 20 books, copied from `~/.sage/corpus` into the
  sandbox). Each run had `HOME = SAGE_HOME =` the sandbox, a `.sage -> .` symlink, `XDG_*` and
  `HF_HOME` inside it, and a clean environment (`env -i`); the binary refuses anything else.
  The live `~/.sage` was never opened.
- **The stores are the baseline's stores.** The oracle's plain retrieval reproduces the v0.7
  baseline exactly: on research dev, all 91 questions at K = 5 and K = 10 return the same hits
  in the same order with the same confidence as `dev-answers-20261130-091823.json` (182 lists,
  0 differences); on v0.7 dev, all 77 unscaled questions match `eval/results/dev-v07-20261129-204505.json`
  (0 differences).
- **Machine.** Intel Core i7-13700KF (24 threads), 46 GB RAM, shared and heavily loaded:
  1-minute load average 30–116 during the store builds, the traces and the latency runs
  (another project's jobs), 1–11 during the map run. `uptime` was recorded with every latency
  number (item 6).
- **Statistics.** S0 compares no variant with the baseline, so there are no win/loss lists,
  McNemar tests or bootstrap intervals (§12.6–§12.7 apply from S1). Its numbers are counts over
  named questions, given in full below.

### Commands

From `~/Code/sage`. `S=/tmp/sage-r2-work/sbx.sh` runs the oracle in `/tmp/sage-r2-<name>`:

```sh
#!/bin/sh
set -e
name=$1; shift
d=/tmp/sage-r2-$name
mkdir -p "$d"
[ -L "$d/.sage" ] || ln -s "$d" "$d/.sage"
exec env -i PATH=/usr/local/bin:/usr/bin:/bin HOME="$d" SAGE_HOME="$d" XDG_CACHE_HOME="$d/.cache" \
  XDG_CONFIG_HOME="$d/.config" XDG_DATA_HOME="$d/.local/share" HF_HOME="$d/.cache/huggingface" \
  /tmp/sage-build-r2/release/sage-cube-oracle "$@"
```

```bash
W=/tmp/sage-r2-work
# stores (learning order as run_research_eval.py / run_eval.py)
$S oracle build-research --split-dir eval/research/dev
$S v07 build-v07 --split-dir eval/dev
$S scaled build-research --split-dir eval/research/dev --distractors ~/.sage/corpus
for x in oracle v07 scaled; do $S $x dump-chunks --out $W/chunks-$x.jsonl; done
python3 eval/research/cube_s0.py gold --chunks $W/chunks-oracle.jsonl --questions eval/research/dev/questions.jsonl --out $W/gold-oracle.json
python3 eval/research/cube_s0.py gold --chunks $W/chunks-v07.jsonl --questions eval/dev/questions.jsonl --out $W/gold-v07.json
python3 eval/research/cube_s0.py gold --chunks $W/chunks-scaled.jsonl --questions eval/research/dev/questions.jsonl --out $W/gold-scaled.json
# items 1-5 (research dev), checked against the baseline
$S oracle run --questions eval/research/dev/questions.jsonl --gold $W/gold-oracle.json --out $W/trace-oracle.json
python3 eval/research/cube_s0.py verify --trace $W/trace-oracle.json --chunks $W/chunks-oracle.jsonl \
    --baseline eval/research/results/dev-answers-20261130-091823.json
python3 eval/research/cube_s0.py report --trace $W/trace-oracle.json --chunks $W/chunks-oracle.jsonl \
    --gold $W/gold-oracle.json --questions eval/research/dev/questions.jsonl --out-md $W/report-oracle.md --out-json $W/report-oracle.json
python3 eval/research/cube_s0.py cues --split-dir eval/research/dev --out-md $W/cues.md
# item 5 (v0.7 dev; book-detail questions dropped, as the harness does without --scaled)
$S v07 run --questions $W/questions-v07-unscaled.jsonl --gold $W/gold-v07.json --out $W/trace-v07.json --judge none
python3 eval/research/cube_s0.py verify --trace $W/trace-v07.json --chunks $W/chunks-v07.jsonl \
    --baseline eval/results/dev-v07-20261129-204505.json
python3 eval/research/cube_s0.py exposure --trace $W/trace-v07.json --chunks $W/chunks-v07.jsonl \
    --gold $W/gold-v07.json --questions $W/questions-v07-unscaled.jsonl --out-md $W/exposure-v07.md
# item 6
$S oracle latency --trace $W/trace-oracle.json --reps 10 --out $W/latency-free.json --label free
taskset -c 0-7 $S oracle latency --trace $W/trace-oracle.json --reps 10 --out $W/latency-pinned.json --label pinned-0-7
# item 7
$S scaled map --out $W/map-g0.json --gold $W/gold-scaled.json
```

The JSON outputs are copied to `eval/research/results/cube-S0-*.json` (git-ignored).

## The decision

Oracle-positive (§12.5, read as A1.18): plain confidence ≠ `none`, no topic intent, `slot()`
finds a hit, a target chunk is in the scorer's top 2, and its bridged logit r_b is
≥ max(−1.6, ℓ_d) and above the other top-2 candidate's.

| scorer | target in top 2 (registered 11) | oracle-positive (registered 11) | target in top 2 (all 26) | oracle-positive (recomputed actionable, 12) |
|---|---|---|---|---|
| F-dense | 3 (a14, a20, a23) | 1 (a20) | 4 | 1 |
| F-residual | 1 (a23) | 0 | 1 | 0 |
| **F-idf-residual (frozen)** | **5** (a11, a12, a14, a23, a26) | **2** (a11, a26) | 5 | 2 |

**2 < 6: K0.** With a perfect prefilter, the questions whose target would pass the judge and
slot gates are a11, a19, a20 and a26: 4. The union over the three real scorers is 3 (a11,
a20, a26). Both oracle-positive questions would pass all hops @5 after the insertion (anchor
at rank 1, target appended at rank 5).

## Item 1: seeds and reach, from logits

The anchor logits recomputed from the reranker's raw scores match the §1.4 table for all 12
questions it lists (a07 +1.30, a11 +0.61, a16 +0.31, a20 −0.27, a26 −0.58, a12 −0.80, a23
−0.86, a14 −0.90, a13 −1.07, a01 −1.26 at rank 2, a19 −1.40, a18 −1.73 below `low`).

Funnel on the audited split: 26 questions; confidence `none` 8 (a02, a03, a05, a06, a08, a09,
a10, a21); already passing at K = 5: 2 (a15, a17); anchor not in the top 3: 3 (a04 at 6, a22
absent, a25 at 4); **actionable 13, of which 12 have the anchor as a seed**. That is §1.4's 11
plus **rd-a24**, which passed in the first baseline run and became actionable after the
audit reworded it (anchor at rank 1, logit −1.51; target at rank 6). a18's anchor is again
below `low`. The go/kill rule counts the registered 11 (A1.18); on the recomputed 12 the count
is the same (2).

## Items 2–4: extractability, prefilter rank, judge

The 11 registered questions, plus a24. "O1": anchor and target share a concept under §5.1's
rules 1–3; "bridge": that concept is among the seed's 12 bridge concepts (A1.11). Target rank
= rank among the question's candidates under F-dense / F-residual / F-idf-residual. r_b(t) =
the target's bridged logit (`*`: not a candidate, judged through the anchor for information).
"other" = r_b of the other candidate in the F-idf-residual top 2. ℓ(q,t) = the plain query's
logit for the target.

| id | bridge type | conf | O1 (concept) | bridge | #cand | target rank D / R / IR | r_b(t) | ℓ(q,t) | slot rank (ℓ_d) | other | blocked at |
|---|---|---|---|---|---|---|---|---|---|---|---|
| a07 | same-name | medium | yes (Pemberton Cells) | **no** | 9 | – | −1.75* | −4.51 | 2 (−1.89) | −3.49 | concept not in the seed's 12; r_b < −1.6 anyway |
| a11 | same-name, reverse | medium | yes (Oona → Oona Haverkamp) | yes | 14 | 12 / 3 / 2 | −1.11 | −3.59 | 5 (−2.90) | −3.07 | **positive** |
| a16 | partial | medium | no | – | 2 | – | −1.72* | −2.91 | 5 (−2.11) | −3.67 | no shared concept (description) |
| a20 | same-name | low | yes (Teodor Malik) | yes | 11 | 1 / 3 / 7 | −0.54 | −1.89 | 5 (−1.33) | −0.50 | prefilter (positive under F-dense) |
| a26 | same-name | low | yes (Tallinn) | yes | 16 | 3 / 5 / 2 | −0.85 | −3.21 | 4 (−2.31) | −1.95 | **positive** |
| a12 | partial | low | yes (Hallgarth Farms Cooperative → Hallgarth) | yes | 19 | 9 / 8 / 1 | −2.48 | −4.60 | 4 (−1.59) | −1.16 | judge: below ℓ_d and the other |
| a23 | same-name | low | yes (Hugo Brannigan → Hugo) | yes | 8 | 2 / 2 / 2 | −4.16 | −4.63 | 5 (−3.09) | −0.74 | judge |
| a14 | same-name | low | yes (Galena) | yes | 14 | 1 / 5 / 2 | −2.98 | −4.24 | **none** | −2.91 | no slot; judge |
| a13 | role | low | no | – | 1 | – | −3.71* | −4.33 | 5 (−2.46) | −1.93 | no shared concept (role) |
| a01 | alias | low | no | – | 13 | – | −4.22* | −4.53 | 5 (−2.14) | −1.15 | no shared concept (alias; a dream's job) |
| a19 | same-name | low | yes (Northmere Schools Trust) | yes | 7 | 3 / 6 / 4 | −0.88 | −4.69 | 5 (−1.88) | −2.76 | prefilter (r_b would pass) |
| a24 | partial | low | no | – | 5 | – | −1.79* | −2.74 | none | −1.87 | no shared concept (see below) |

What the failures are made of:

- **The judge is the main bottleneck.** Over *all* of a question's candidates, the bridged
  cross-encoder ranks the target first in 1 of the 7 registered questions where the target is
  a candidate (a19); its ranks are 1, 2, 3, 4, 8, 10 and 13, among 7 to 19 candidates.
  Adding the bridge sentence lifts every candidate alike: over all association questions,
  r_b − ℓ(q,b) averages +1.69 for target chunks and +1.88 for the other candidates (9 and
  172 pairs). In a23 the target says "Hugo has been tooting the euphonium in the Calder Wick
  Silver Band…", and the query carries "Hugo Brannigan (finance director)", yet the target scores −4.16 and a chunk that names "Hugo Brannigan" in full
  scores −0.74. The jina turbo cross-encoder doesn't resolve a first name against a full name
  across the query and the passage.
- **Extraction noise crowds out real bridges.** In a07 the seed is the Galena review, whose
  first line is "GALENA: BATTERY REDESIGN, DESIGN REVIEW NOTES". By §5.1's rules its
  all-capital words are Acronyms (df 1), and line-initial words that never occur in lower
  case ("Background", "Decisions", "Present", "Switching") are Names by the "Teo" rule. With
  df 1 they have the highest IDF, fill the 12 bridge-concept places, and push out "Pemberton
  Cells" (df 4). The same title line becomes a14's bridge sentence ("galena" occurs there
  first), and a14's best non-target candidate arrives through the Acronym "REVIEW".
- **Three of the 11 have no shared concept** (a01 alias, a13 role, a16 description), as §1.4
  expected. **a24** misses one through reading A1.4: in "Passenger: R. Achterberg⏎Finnair AY
  0073", the hard line break counts as whitespace, so "Achterberg Finnair" becomes a Phrase
  and "Achterberg" is the component of two phrases (AMBIGUOUS). a24 is not one of the
  registered 11.
- **The slot.** a14 has no displaceable hit. Ranks 2, 3 and 4 are each the first hit of their
  source (protected), and rank 5, the second Feldspar hit, is a chain partner of the seed
  through "Oona Haverkamp" (protected).

## Item 5: what `slot()` would remove

- **Research dev:** `slot()` finds a hit on 56 of 91 questions (rank 5: 35, rank 4: 12,
  rank 3: 6, rank 2: 3). On the 62 questions the cube could act on (confidence ≠ `none`, no
  topic intent, a seed), it finds one on 34. Removing that hit would lose nothing on any of
  them except **rd-a25's anchor hop** (rank 4; a25's target isn't in the top 10, so its all-hops
  outcome can't change). On three topic questions removing the slot hit would cost key facts
  (s01 4 → 3, s07 2 → 1, s12 7 → 5), but topic questions never receive an association (G5),
  and topic mode keeps the hit's text. rd-a15, which passes today, has its slot at rank 2;
  removing it moves its anchor and target up one rank each, so a15 still passes.
- **v0.7 dev (77 questions without book-detail):** a slot on 66 (rank 5: 52, rank 4: 9,
  rank 3: 4, rank 2: 1). Removing it loses no evidence span from the top 5 on any question.
  dev-031 (paraphrase gold at rank 4 on a redundant hit) has no slot: its hits are protected.

So the P2 slot policy costs nothing on either dev split, apart from a25's anchor hop.

## Item 6: latency of the judge (2 short pairs in parallel)

The judge's real call: per question, the F-idf-residual top 2 (1 or 2 pairs; query = question
+ bridge sentence ≤ 48 tokens, passage ≤ 160 tokens), one reranker run per pair, in
parallel. 51 research-dev questions with confidence ≠ `none`, no topic intent and a
candidate, 10 repeats, alternating the order of judge and plain search; in process, models
loaded and warmed.

| run | load avg (1/5/15 min) before → after | judge p50 / p95 | plain search (embed + retrieve, K = 5) p50 / p95 |
|---|---|---|---|
| all 24 CPUs (10:33–10:35) | 35.5 / 56.1 / 51.8 → 68.2 / 62.0 / 54.7 | **56 / 119 ms** | 206 / 372 ms |
| `taskset -c 0-7` (10:36–10:37) | 57.9 / 60.0 / 54.2 → 46.6 / 55.6 / 53.2 | **33 / 66 ms** | 149 / 220 ms |

When the gates call it, the judge adds about a quarter of a plain search's time at p50. It
would be called only after G0–G5 hold, so its contribution to the p50 search delta is smaller
still. These numbers are for the judge alone; no S1 cube path exists to measure end to end.

## Item 7: map gate G0 (17k chunks)

Store: research dev plus the 20 books, learned in the sandbox like the harness's `--scaled`
run (docs, books, timeline): 17,455 chunks from 83 sources (178 research-dev chunks),
`knowledge.bin` 45.8 MB, the same counts as the baseline's D3. Learning the books took
1,124 s (load 32–116). The map run took 34 s, from 10:55:11 to 10:55:45, at load 1.2 → 11.4
(the machine was briefly quiet). 3D lattice 14³ = 2,744 units (median 5–6 chunks per
occupied unit), 2D lattice 52² = 2,704 units, 12 epochs, PCA initialisation. Entity-bridge
pairs from the extractor: 342 among the research-dev chunks (the registered population,
A1.22), 35,244 across all sources, and the 26 gold anchor–target pairs.

| placement | γ | kNN@10 kept | × random | exact 10-NN within map 50-NN | within BMU + lattice neighbours | same-source share of map 10-NN | dev entity pairs within 50: bridge / control / **ratio** | all pairs: ratio | gold association pairs within 50 | topographic error |
|---|---|---|---|---|---|---|---|---|---|---|
| exact embedding (reference) | – | 1 | – | 1 | – | 0.988 | 0.618 / 0.401 / 1.54 | 1.87 | 0.54 | – |
| random | – | 0.0005 | 1 | 0.003 | – | 0.077 | 0.000 / 0.013 / 0.00 | 1.06 | 0.00 | – |
| hash (v0.6-style) | – | 0.0005 | 1 | 0.003 | – | 0.078 | 0.003 / 0.003 / 1.00 | 1.01 | 0.00 | – |
| PCA-3 | 0 | 0.027 | 51 | 0.111 | – | 0.603 | 0.072 / 0.042 / 1.69 | 1.59 | 0.04 | – |
| PCA-3 | 0.5 | 0.012 | 22 | 0.049 | – | 0.212 | 0.016 / 0.004 / 3.67 | 1.52 | 0.06 | – |
| **3D SOM 14³** | 0 | **0.249** | 467 | 0.571 | 0.741 | 0.986 | 0.488 / 0.421 / **1.16** | 1.11 | 0.29 | 0.040 |
| **3D SOM 14³** | 0.5 | **0.228** | 428 | 0.506 | 0.594 | 0.805 | 0.344 / 0.370 / **0.93** | 1.57 | 0.27 | 0.083 |
| 2D SOM 52² | 0 | 0.272 | 511 | 0.584 | 0.625 | 0.986 | 0.501 / 0.423 / 1.19 | 1.22 | 0.35 | 0.066 |
| 2D SOM 52² | 0.5 | 0.258 | 484 | 0.525 | 0.539 | 0.828 | 0.376 / 0.308 / 1.22 | 1.69 | 0.44 | 0.098 |

- **G0(a) fails for the 3D SOM.** It keeps far more than 10× random placement's kNN@10
  (428–467×), but not 0.25 absolute: 0.249 at γ = 0 (short by 0.001) and 0.228 at γ = 0.5.
  The 2D SOM with the same unit count would pass (0.272 and 0.258).
- **G0(b) fails for every γ.** On the research-dev entity-bridge pairs, the 3D SOM puts a
  bridge partner within the 50 nearest positions 1.16× (γ = 0) and 0.93× (γ = 0.5) as often
  as a random pair from the same two documents; the bar is 1.3×. The 2D SOM gives 1.19× and
  1.22×. The embedding space itself gives 1.54×, so the map loses part of the bridge signal.
  The dev world forms one tight region among the book chunks, which is why even random
  same-document pairs are within 50 about 40% of the time. Over all cross-source pairs the
  γ = 0.5 maps reach 1.57× (3D) and 1.69× (2D), but at absolute rates below 1%, and A1.22
  registered the dev pairs as the test population.
- **So G0 fails.** Per §8.6 and K8, the LATTICE and WAVE arms are not run and the map stays off
  the recall path; it keeps its substrate jobs (kNN codebook, replay strata, region units,
  halo) and the visualisation. After K0 this changes no plan.
- Other readings: 2D is ahead of 3D on kNN@10 kept at both γ (by 0.024 and 0.030); 3D is
  ahead only on the cell neighbourhood (27 lattice cells in 3D against 9 in 2D). Centring
  (γ = 0.5) cuts the same-source share of map neighbours from 0.986 to 0.805, as in the
  pilot, at a cost of 0.02 in kNN@10. Hash placement is indistinguishable from random, as in
  the pilot. The pilot's 3D SOM kept
  0.50 at about 4 chunks per unit on 492 chunks; at 17k and about 6 per unit it keeps 0.25.

## The freeze (amendment A2)

- **Prefilter: F-idf-residual**, by the registered criterion (targets in the top 2 on the 11:
  5 vs 3 vs 1).
- **Cheap judge: z_min = 2.0, c_min = 0.6.** It would be asked on 30 research-dev questions;
  its b* (the higher-F-residual candidate of the F-idf-residual top 2) is the target on 1
  (a12, z = 0.60, F-residual −0.52). Every grid setting that accepts that one accepts at least
  24 non-targets (z_min 0.5, no c_min: 1 target, 24 others; no thresholds: 1, 29); any c_min
  ≥ 0.3 accepts nothing (the highest F-residual of any b* is 0.23). The registered rule picks
  the conservative corner, which accepts nothing in sample: on dev the CHEAP arm equals P0.
- **Cue list: unchanged.** Every correcting source carries a listed cue: c01 "no longer",
  "change notice" (the Obsidian notice); c02, c03, c04 "is now"; c05 "will now"; c06 "is
  moving to"; c07 "changed to", "has changed"; c08 "now", "instead of"; c09 "now"; c10
  "revised". None of the 28 later memories that aren't corrections carries one. 4 of the 25
  corpus documents carry a cue, which doesn't matter for direction (only the newer chunk's
  cue counts).

## Predictions (§12.8)

| # | prediction | stage | held? |
|---|---|---|---|
| P1 | S0: 5–8 of the 11 actionable questions are oracle-positive | S0 | **Didn't hold: 2.** The registered prediction named target choice as the uncertain step; the bigger loss is the judge, which scores most targets below other candidates. |
| P4 | S1: zero lost questions with the P2 slot on research dev and v0.7 dev; 2SLOT loses at least 1 | S1 | Not tested (no S1). Early read from item 5: removing the slot hit would lose no question on either dev split; on research dev it would cost rd-a25's anchor hop. |
| P5 | S1: +1–8 ms without the judge, +20–120 ms with it; p50 delta < 100 ms | S1 | Not tested end to end. Early read: the judge alone costs p50 33–56 ms, p95 66–119 ms at load 35–68, inside the predicted range. |
| P10 | S4: 3D ≈ 2D (kNN@10 within 0.03); SOM much better than random or hash; LATTICE and WAVE add 0 ± 1 question over LINKS | S4 | Not the registered test (S4: 16³/24³/32³). Early read at 17k: the first two clauses held (2D − 3D = 0.024 at γ = 0 and 0.030 at γ = 0.5; SOM about 450× random and hash). The third can't be tested: G0 failed, so LATTICE and WAVE are not run. |
| P2, P3, P6–P9, P11–P13 | S1–S5 | – | Not tested. P2 and P3 (association gain, PRF vs A1) are moot after K0. |

## What K0 means

Per §12.5 and §13: the recall track stops. S1's association arms are not built, the §12.3
grid is not run, and the sealed test is not opened for association. The cube has no claim on
the association bar and must not be described as making SAGE better at connecting ideas.
What may continue, each on its own evidence (§13, "When to stop the whole track"):

- **Online supersession** ("corrections win"), with the frozen cue list. It can graduate on
  its own (S3, decided at S5).
- **Topic sheets**, gated by K7 (sheet vs the equal-budget control).
- **The digest, and the map** as a visualisation and substrate (G0 above).

Reviving association recall would need a new, committed pre-registration. The data point to
the judge, not the concept index: with this cross-encoder, a second hop isn't recognised
even when the bridge sentence names the entity and the target states the answer.

## Files

Git-ignored, in this directory: `cube-S0-trace-research-dev.json` (the oracle trace: hits,
logits, seeds, concepts, candidates, prefilter scores, r_b, ℓ(q,b), slot, O1),
`cube-S0-trace-v07-dev.json`, `cube-S0-report.json`, `cube-S0-latency-free.json`,
`cube-S0-latency-pinned.json`, `cube-S0-map-g0.json`, `cube-S0-gold-*.json`. Chunk dumps
and the per-question markdown tables stay in `/tmp/sage-r2-work` (regenerable with the
commands above).
