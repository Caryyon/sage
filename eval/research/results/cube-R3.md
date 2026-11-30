# Memory Cube A3 on dev (R3): corrections and dream-built bridges

Amendment A3 (`docs/research/memory-cube-design.md` §18, readings A4 in §19), evaluated on the dev
splits only, 2026-11-30, branch `research/memory-cube`. This is the note §18.8 calls `cube-A3.md`.
The sealed splits were not opened and nothing read `~/sage-eval-sealed`.

## Decisions (§18.8, in its order)

| rule | result | decision |
|---|---|---|
| 1. K14 (determinism, plain output) | every check clean (table below) | no bug; no re-run needed |
| 2. CORR dev graduation test | correction `win@5` 5/10 → 5/10: 0 wins, 0 losses (net 0, the rule needs ≥ +1). The online check made **0 `Confirmed` records** on research dev and on v0.7 dev | **CORR fails on dev and stops.** It does not go to the sealed test |
| 3. K13 (false fires, BRIDGE vs A0) | 0 of 15 research-dev unanswerables (at K = 5 and at K = 10), 0 of 77 v0.7 dev questions | does not fire; the tightening step is not run |
| 4. K12 (association, registered gate) | `association/all_hops_hit@5` net **0** of 26 (0 wins, 0 losses; the rule needs ≥ +3); no category of either dev split loses a question | **the bridge track stops** |
| 5. Latency | BRIDGE p50 `search_n5_reported` +59 / +46 / +16 ms over A0 (repeat 1, repeat 2, `taskset -c 0-7`); BRIDGE+CORR +58 / +30 / +27 ms | under +100 ms, but moot after rule 4 |
| 6. Scale (17k chunks) | BRIDGE at 17,455 chunks against its own A0 "before": 0 wins, 0 losses in every category; 0 of 15 unanswerables with a false fire (0 false fires in all); p50 +20 ms | informational only: no configuration passed rules 1–5 |
| 7. Freeze and sealed test | – | **nothing is frozen for the sealed test; it stays closed** |
| dreaming claim (association half) | the dream improved 0 association questions and worsened 0 (needs ≥ 4 and 0) | **not shown**; the topic half can't be shown under A3 (§18.8) |

In one line: A3's machinery works as registered (offline, deterministic, idempotent, no effect on
the plain path, no false fires, no losses), and it changes no outcome on either dev split. Both
registered mechanisms stop on dev: corrections because the registered frame and value rules accept
none of the 10 dev corrections, bridges because the reranker judges the gold bridge key better than
every returned passage by δ_B in 1 of the 12 reachable questions, and that one has no free slot.

## What was run

- **Code.** Commit `708af5c` (A3 code), with the harness commits `379b0f6` and `e064b5e` and the
  readings A4 (`6857ede`, design doc only: `git diff 708af5c 6857ede` touches only
  `docs/research/memory-cube-design.md`). The analysis script `eval/research/cube_a3.py` is new
  in this commit; it only reads result files, chunk dumps and `cube.bin`.
- **Binary.** `CARGO_TARGET_DIR=/tmp/sage-build-r3 cargo build --release --locked --features
  cube,bundled-models --bin sage-cli` (real `HOME`, rustc 1.99.0): `sage 0.7.0-dev`, 230,755,544
  bytes, sha256 `e7a0d23b4a458204b77c6877cf3643a1ec8558acb5b213b0b9b401348abe1e52`, built
  12:12 from the tree of `708af5c` (the command re-run at HEAD was a no-op). Copied to
  `/tmp/sage-r3-eval/bin/sage-cli` and used from there for every run. `params_hash` reported by
  every dream: `2899586ac98f19ad`.
- **Hermetic suite.** `CARGO_TARGET_DIR=/tmp/sage-build-r3 scripts/check-hermetic.sh --features
  cube`: 805 tests passed, 0 failed, in a network namespace with only loopback up; nothing written
  under the temporary HOME; `~/.sage` unchanged. It includes the dream's offline test
  (`dream_json_is_one_object_offline_deterministic_and_leaves_plain_output_alone`), the
  determinism/idempotence test and the plain-output test.
- **Chunk dumps for gold chunks.** `sage-cube-oracle dump-chunks` (S0's tool, same build command,
  `--bin sage-cube-oracle`, sha256 `a22e9d0f…`) on copies of a kept store; its guard requires a
  `/tmp/sage-r2-*` sandbox, so the copies are `/tmp/sage-r2-r3-dump-{rd,v7,scaled}`. `cube_s0.py
  gold` turned them into gold chunk ids; all three are byte-identical to S0's gold files
  (`cube-S0-gold-{oracle,v07,scaled}.json`), so chunk ids are the same in every sandbox of a split.
  Checked directly too: all 32,935 hits that carry a `chunk_id`, in every run, have the dumped
  chunk's text.
- **Sandboxes.** The harnesses' own (`/tmp/sage-r1-research-*`, `/tmp/sage-v07-eval-*`); the
  determinism test's `/tmp/sage-r3-det-rd-{a,b}` with `HOME = SAGE_HOME` and `.sage -> .`, a clean
  environment, unroutable proxies and no Ollama (the same wrapper ran the second scaled dream in the
  kept scaled sandbox). `~/.sage` was never opened; the 20 books were
  copied from `~/.sage/corpus/*.txt` to `/tmp/sage-r3-eval/books` first.
- **Machine.** i7-13700KF (24 threads), 46 GB, shared: 1-minute load 2 to 57 during the runs
  (other projects' jobs). `uptime` is recorded before and after every run.
- **Not run.** Answers (`--answers`): no rule uses them. The tightened gate (K13 did not fire). A
  `--cube`-learned scaled run (see rule 6).
- **Statistics.** Paired per question against A0 of the same binary: wins and losses with ids,
  exact two-sided McNemar, the harness's percentile bootstrap (2,000 resamples, seed 20261130) for
  each arm's metric and each paired delta. With every delta exactly 0 the CIs are [0, 0] and every
  McNemar p is 1.

### Commands

From `~/Code/sage`. `rd.sh NAME ARGS` runs
`python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin
/tmp/sage-r3-eval/bin/sage-cli --no-model-cache --variant-map eval/research/cube-variants-a3.json
--out /tmp/sage-r3-eval/res/NAME.json ARGS` with `uptime` before and after (`PIN=1` puts the
harness, and so every `sage` process, under `taskset -c 0-7`); `v7.sh NAME ARGS` runs
`python3 eval/run_eval.py --split-dir eval/dev --sage-bin /tmp/sage-r3-eval/bin/sage-cli
--no-model-cache --out /tmp/sage-r3-eval/res/NAME.json ARGS`.

```sh
# Latency block, back to back, nothing else of ours running (rule 5): order alternated, then pinned
rd.sh rd-A0-r1 --keep-sandbox
rd.sh rd-CORR-r1 --variant a3-corr --keep-sandbox
rd.sh rd-BRIDGE-r1 --variant a3-bridge --dream --keep-sandbox
rd.sh rd-BC-r1 --variant a3-bridge-corr --dream --keep-sandbox
rd.sh rd-BC-r2 --variant a3-bridge-corr --dream
rd.sh rd-BRIDGE-r2 --variant a3-bridge --dream
rd.sh rd-CORR-r2 --variant a3-corr
rd.sh rd-A0-r2
PIN=1 rd.sh rd-A0-pin;  PIN=1 rd.sh rd-CORR-pin --variant a3-corr
PIN=1 rd.sh rd-BRIDGE-pin --variant a3-bridge --dream;  PIN=1 rd.sh rd-BC-pin --variant a3-bridge-corr --dream
# NULL arm and the two NULL controls; the exploratory LLM arm
rd.sh rd-NULL --variant a3-null --dream
rd.sh rd-ctl-dreamnull --variant a3-bridge --dream-null --keep-sandbox
rd.sh rd-ctl-plaindream --dream --keep-sandbox
rd.sh rd-LLM --variant a3-bridge-llm --dream --config /tmp/sage-r3-eval/llm.toml --keep-sandbox
# v0.7 dev (in parallel with the research controls; their latency is not used)
v7.sh v7-A0 --keep-sandbox
v7.sh v7-CORR --learn-arg=--cube --search-arg=--cube --search-arg=--cube-arm --search-arg=corr
v7.sh v7-BRIDGE --dream --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge --keep-sandbox
v7.sh v7-BC --learn-arg=--cube --dream --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge-corr --keep-sandbox
v7.sh v7-NULL --dream --dream-arg=--no-bridges --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge
# scaled research dev (20 books), BRIDGE: "before" = A0 at 17k chunks, "after" = BRIDGE
rd.sh rd-scaled-BRIDGE --variant a3-bridge --dream --scaled --distractors /tmp/sage-r3-eval/books --keep-sandbox
# K14 determinism / idempotence / offline, on a copy of rd-ctl-dreamnull's dreamless store
det.sh /tmp/sage-r1-research-194jee5m rd
# gold chunks, keys, analysis
sage-cube-oracle dump-chunks --out chunks-rd.jsonl            # in /tmp/sage-r2-r3-dump-rd (likewise v7)
python3 eval/research/cube_s0.py gold --chunks chunks-rd.jsonl --questions eval/research/dev/questions.jsonl --out gold-rd.json
python3 eval/research/cube_a3.py keys --cube <rd-BRIDGE-r1 sandbox>/cube.bin --out keys-rd.json
python3 eval/research/cube_a3.py report --manifest manifest.json --out-json report.json
python3 eval/research/cube_a3.py tables --report report.json
```

`det.sh` copies the store into two sandboxes A and B, runs `sage dream --json` twice in A (with
all 91 research-dev questions searched with `--cube --cube-arm bridge -n 5` after each dream), and
once in B under `unshare -rn` (a network namespace with no interface up), and compares
`knowledge.bin` hashes and every `cube.bin` section. `llm.toml` is `[llm] provider = "ollama",
base_url = "http://localhost:11434", model = "qwen2.5:7b"` (a local model on this machine's GPU;
nothing remote).

## Rule 1: K14

| check | result |
|---|---|
| A3 binary's plain path vs the v0.7 baseline (`dev-answers-20261130-091823.json`, 182 lists; source, score, text, confidence) | 0 of 182 differ (in A0 r1, r2 and pinned) |
| v0.7 dev plain path vs `eval/results/dev-v07-20261129-204505.json` (77 lists) | 0 of 77 differ |
| BRIDGE "before" vs A0 (research dev) | 0 of 182 differ |
| BRIDGE+CORR "before" vs CORR | 0 of 182 differ |
| NULL (`--no-bridges` dream): after vs before, every hit field incl. `rerank_score`, `chunk_id`, `via`, `superseded_by` | 0 of 182 differ; the harness's 40 paired metric deltas all 0, nothing improved or worsened |
| control `--variant a3-bridge --dream-null` | 0 of 182 differ; 40 deltas all 0 |
| control `--dream` with no variant (plain searches around a real dream, 374 keys) | 0 of 182 differ, before and after; 40 deltas all 0; after = A0 |
| v0.7 NULL vs v0.7 A0 | 0 of 77 differ |
| `knowledge.bin` across dreams | sha256 `e9746264…` before the dreams and after dreams 1 and 2 in A and the dream in B |
| two dreams from one state (A's dream 1, B's dream under `unshare -rn`) | `BRDG`, `BKEM`, `BKLX`, `BGRP`, `CONT` (and `SEEN`) byte-identical; `set_hash` `94853f5b567f2159` in both |
| a second dream (A's dream 2) | every section byte-identical to dream 1; `bridges.new = removed = 0`; `store.new_since_last = 0`; the 91 `--cube` searches after it equal those after dream 1 in every field except `cube.dreams` (1 → 2) and timings |
| across sandboxes | the 7 bridge dreams of the harness runs (BRIDGE r1/r2/pinned, BRIDGE+CORR r1/r2/pinned, the plain `--dream` control) all report `set_hash` `94853f5b567f2159` and 374 keys; their `BRDG`/`BKEM`/`BKLX`/`BGRP` match the determinism test's bytes (checked for BRIDGE r1). v0.7 dev: BRIDGE and BRIDGE+CORR both `c6c55eb33d59db79`, 67 keys |
| `index_check.equal` | `true` in every dream over a `--cube`-learned store (research BRIDGE+CORR r1/r2/pinned, v0.7 BRIDGE+CORR); `null` where no `cube.index.bin` exists |
| offline | the hermetic suite (loopback only) passed; the eval binary's dream ran with no network at all (`unshare -rn`) and wrote the same bytes; `offline: true` in every non-LLM digest |
| repeat runs of an arm | BRIDGE r1 = r2 = pinned, BRIDGE+CORR r1 = r2 = pinned, CORR r1 = r2 = pinned, in every hit field |

P21 held. One thing that differs between runs, and is expected under A4.14: in some `--cube`
learns, the salience pair t13/t14 (home and car insurance, learned about a second apart) crossed a
second boundary and produced one **`Suspect`** online record (CORR r2 and pinned, BRIDGE+CORR r1
and r2), and in the others not (CORR r1, BRIDGE+CORR pinned); a dream then finds the same pair as
a `Suspect` through D9 instead (`CONT` 24 bytes instead of 0). `Suspect` records never rank, so no
output differs: CORR r1 = r2 = pinned and BRIDGE+CORR r1 = r2 = pinned in every hit field.

## Rule 2: corrections (CORR)

| | research dev | v0.7 dev |
|---|---|---|
| `Confirmed` records (online, `SUPP`) | **0** | **0** |
| `Suspect` records | 0 or 1 (t13/t14, see above) | 0 |
| found by the dream (D9, concept route) | 0 confirmed, 0–1 suspect | 0 |
| questions reordered | 0 | 0 |
| superseded hits annotated | 0 | 0 |
| correction `win@5` | 5/10 → 5/10 (0 wins, 0 losses), CI [0.20, 0.80] both | – |

Every search's `cube.corrections` reports `records: 0, applied: [], superseded: []`. With no
record, CORR is the plain output: 182 of 182 research-dev lists and 77 of 77 v0.7 lists equal A0.

Per question, correction `win@5` (CORR = A0 = BRIDGE+CORR): wins c02, c04, c06, c08, c10 (new span
at rank 1, stale at 4, 2, 4, 2, 2); not won c01, c03, c05, c07, c09 (stale at rank 1, new at 2).

Why nothing is found. The learn output shows the check running ("checked 1 new chunk" at every
step, 140 at the corpus), and the code's unit tests produce `Confirmed` records for textbook pairs
("Production now listens on port 7443 …"). Reading the registered rules (§18.3, A4.9–A4.13)
against the dev pairs, without instrumenting the code, the 10 corrections fail in three ways:

- **The frame rule (J ≥ 0.6, ≥ 3 shared terms).** The correcting sentences say more than the stale
  ones. c01's new sentence ("From firmware 3.2 onwards the Obsidian admin console is served on
  port 7643, so that it no longer clashes with the customer VPN appliances some schools and water
  companies run") shares admin, console, port, vpn with "The admin console listens on port 7443
  and is reachable only from the management VPN" out of 21 frame terms in the union (17 in the
  new sentence, 8 in the stale one): J ≈ 0.19. c08
  ("Dashboards now refresh every 5 minutes, after the move to the new time-series cluster" against
  "The dashboard refreshes every 15 minutes") has at most 2 shared frame terms.
- **Values outside the registered types.** A bare number (c04 "it is now 7720" against "HQ front
  door code: 2580") and a weekday (c07 "Thursday" against "Tuesday") are not port, version, date,
  time, money, duration, number-with-unit or number-word values, and weekdays are on the STOP list
  (A1.10), so they are not Names either.
- **A second differing slot.** c10 "The Feldspar list price is revised to £1,320 per unit" against
  "The list price is £1,450 per unit": "Feldspar" is a Name value in the new sentence only, so two
  types differ (money and name) and A4.13's "exactly one differing slot" fails. (The code splits
  "£1,320" at the thousands comma, so it reads the money value "£1" on both sides and "320 per" /
  "450 per" as numbers with a unit; the two differing types are then number-with-unit and name,
  with the same result.) c02 fails the same way ("Glenrannoch Lodge" only in the stale sentence,
  the duration "one week" only in the new one).

So the dev graduation test fails on the registered rule, not on a defect K14 covers. P14 and P15
did not hold.

## Rules 3–4: bridges (BRIDGE against A0)

### Research dev, every category (K = 5; every delta at K = 10 is 0 as well)

| category / metric | n | A0 | BRIDGE [95% CI] | BRIDGE+CORR | delta [95% CI] | wins | losses | McNemar p |
|---|---|---|---|---|---|---|---|---|
| association `all_hops_hit@5` | 26 | 0.077 (2) | 0.077 [0.000, 0.192] | 0.077 | +0.000 [0, 0] | – | – | 1 |
| association `target_hit@5` | 26 | 0.077 | 0.077 [0.000, 0.192] | 0.077 | +0.000 [0, 0] | – | – | 1 |
| association `anchor_hit@5` | 26 | 0.885 | 0.885 | 0.885 | 0 | – | – | 1 |
| topic-summary key facts found @5 (mean of 5–8) | 12 | 5.583 | 5.583 [4.667, 6.333] | 5.583 | +0.000 [0, 0] | – | – | 1 |
| correction `win@5` | 10 | 0.500 | 0.500 [0.200, 0.800] | 0.500 | +0.000 [0, 0] | – | – | 1 |
| salience `important_first@5` | 10 | 0.300 | 0.300 [0.000, 0.600] | 0.300 | +0.000 [0, 0] | – | – | 1 |
| one-shot `hit@5` (hit@1) | 8 | 1.000 (0.875) | 1.000 (0.875) | 1.000 (0.875) | 0 | – | – | 1 |
| direct `hit@5` (hit@1) | 10 | 1.000 (1.000) | 1.000 (1.000) | 1.000 (1.000) | 0 | – | – | 1 |
| unanswerable `abstain` | 15 | 0.533 | 0.533 [0.267, 0.800] | 0.533 | +0.000 [0, 0] | – | – | 1 |
| answerable `false_abstention` | 76 | 0.118 | 0.118 [0.053, 0.197] | 0.118 | +0.000 [0, 0] | – | – | 1 |
| at K = 10: association `all_hops_hit@10` | 26 | 0.231 | 0.231 [0.077, 0.423] | 0.231 | 0 | – | – | 1 |

CORR's row is A0's on every metric (its hit lists are A0's). No question changed outcome in any
category, at either K, in any arm. Lost questions: none. Gains: none, so no gain needs two slots
(P20) and none is on a single-filler question.

Hit lists that the bridge changed (plain fields against A0): **a23, d05, d07** at K = 5 and
**a23, d07, d08** at K = 10. Every insertion, in full:

| K | question | group (kind, df, idf) | key's chunks | inserted | removed (rank, logit) | r* | ℓ_max | effect |
|---|---|---|---|---|---|---|---|---|
| 5, 10 | a23 | CTO (acronym, 4, 3.68) | 14 board minutes (anchor, returned) + 45 Garnet charter | 45 (not gold) | 5: lab inventory (−3.09); @10 9 (−4.02) | +0.00 | −0.86 | none: the target (95, newsletter) is still missing |
| 5 | d05 | Mei-Lin Thorsby (phrase, 4, 3.68) | 39 Forge retro (gold, rank 1) + 62 hiring plan | 62 (not gold) | 2: second Forge-retro chunk (−1.06) | +2.33 | +1.52 | none: gold stays at rank 1 |
| 5, 10 | d07 | Rafael Quintero-Nash (phrase, 3, 3.93) | 52 outage review + 99 Obsidian spec (gold, rank 1) | 52 (not gold) | 4 (−2.55); @10 10 (−2.78) | −0.23 | −1.27 | none |
| 10 | d08 | Hugo Brannigan (phrase, 4, 3.68) | 14 board minutes + 95 newsletter (gold) | 14 (not gold) | 8 (−4.34) | +0.76 | −1.28 | none: gold already returned |

None is a false fire (each key has a gold chunk among its two, the returned one), and none inserted
a gold chunk. One slot each; no two-slot insertion. d08's key at K = 10 is a23's gold key (board
minutes 14 + newsletter 95, "Hugo Brannigan"); for a23 itself it was not among the 4 judged.

### K13: false fires

| split | questions | false fires (K = 5) | false fires (K = 10) | insertions |
|---|---|---|---|---|
| research dev, unanswerable | 15 | **0** | **0** | 0 |
| research dev, all other categories | 76 | 0 | 0 | 3 (a23, d05, d07) / 3 (a23, d07, d08) |
| v0.7 dev | 77 | **0** | – | 0 |

Research-dev unanswerables, decision by decision (K = 5; K = 10 the same except u04, whose b* there
is an "HQ" key at r* −1.38):

| id | subtype | conf | decision | b*'s group | r* | ℓ_max |
|---|---|---|---|---|---|---|
| **u01** (broken chain) | near-miss | none | gated (GB0) | – | – | – |
| **u02** (broken chain) | near-miss | none | gated | – | – | – |
| u03 | near-miss | low | below_margin | Teodor Malik | −1.17 | −1.09 |
| u04 | near-miss | low | below_margin | Skarvøy | −0.16 | −0.37 |
| u05 | near-miss | low | below_margin | Hallgarth Farms Cooperative | −0.49 | −0.80 |
| u06 | near-miss | low | below_floor | Mei-Lin Thorsby | −2.26 | −1.11 |
| **u07** (broken chain) | near-miss | none | gated | – | – | – |
| u08 | near-miss | none | gated | – | – | – |
| u09 | near-miss | low | below_margin | Ingrid Vasquez-Holm | −1.18 | −0.01 |
| **u10** (broken chain) | near-miss | low | below_margin | Bettina Lund | −0.70 | −0.87 |
| u11, u12, u14, u15 | out-of-domain | none | gated | – | – | – |
| u13 | out-of-domain | low | below_floor | Mei-Lin Thorsby | −2.91 | −1.40 |

The broken chain u10 ("like a06, but nothing says Bettina runs") came closest: its Bettina Lund key
beat every returned passage by 0.17 logits, short of δ_B = 0.5.

### K12 and the funnel (association, K = 5)

| id | R | bridge | conf | gold keys | among 4 judged | b* gold | b*'s group | decision | r* | ℓ_max | hops @5 (A0) |
|---|---|---|---|---|---|---|---|---|---|---|---|
| a01 |  | alias | low | 0 | no | no | Teodor Malik | below_margin | −0.97 | −1.07 | 2/– |
| a02 |  | same-name | none | 1 | no | no | – | gated | – | – | 1/– |
| a03 |  | partial | none | 0 | no | no | – | gated | – | – | 1/– |
| a04 | R | same-name | low | 2 | yes | no | Ingrid Vasquez-Holm | below_margin | −0.43 | −0.60 | –/– |
| a05 |  | same-name | none | 1 | no | no | – | gated | – | – | 1/– |
| a06 |  | alias | none | 0 | no | no | – | gated | – | – | 1/– |
| a07 | R | same-name | medium | 1 | yes | **yes** | Pemberton Cells | below_margin | +0.91 | +1.30 | 1/– |
| a08 |  | same-name | none | 1 | no | no | – | gated | – | – | –/– |
| a09 |  | same-name | none | 1 | no | no | – | gated | – | – | 1/– |
| a10 |  | alias | none | 0 | no | no | – | gated | – | – | 1/– |
| a11 | R | same-name | medium | 1 | no | no | Oona Haverkamp | below_margin | −0.10 | +0.61 | 1/– |
| a12 | R | partial | low | 1 | no | no | Teodor Malik | below_margin | −1.33 | −0.80 | 1/– |
| a13 |  | role | low | 0 | no | no | Q3 | below_floor | −1.82 | −1.07 | 1/– |
| a14 |  | same-name | low | 2 | no | no | Yusuf Demirci | below_floor | −1.98 | −0.90 | 1/– |
| a15 |  | same-name | low | 3 | no | no | Cinnabar | below_floor | −2.12 | −0.96 | 4/5 (passes) |
| a16 |  | partial | medium | 0 | no | no | Northmere Schools Trust | below_margin | −0.78 | +0.31 | 1/– |
| a17 |  | same-name | low | 0 | no | no | Oona Haverkamp | below_margin | −1.36 | −1.35 | 2/4 (passes) |
| a18 | R | same-name | low | 1 | yes | **yes** | Vale of Tarrow Water Board | below_floor | −1.83 | −1.29 | 2/– |
| a19 | R | same-name | low | 1 | no | no | Bettina Lund | below_margin | −1.18 | −1.40 | 1/– |
| a20 | R | same-name | low | 4 | yes | **yes** | Teodor Malik | below_margin | +0.01 | −0.27 | 1/– |
| a21 |  | same-name | none | 0 | no | no | – | gated | – | – | 1/– |
| a22 | R | same-name | low | 1 | yes | **yes** | Pendower Cove | below_margin | −1.37 | −0.86 | –/– |
| a23 | R | same-name | low | 2 | no | no | CTO | inserted | +0.00 | −0.86 | 1/– |
| a24 | R | partial | low | 1 | yes | **yes** | Roz Achterberg | **no_slot** (passes GB4, GB5) | −0.93 | −1.51 | 1/– |
| a25 | R | same-name | low | 2 | no | no | Teodor Malik | below_margin | −1.22 | −1.57 | 4/– |
| a26 | R | same-name | low | 2 | yes | **yes** | Tallinn | below_margin | −0.38 | −0.58 | 1/– |

Funnel over R (12): a gold key exists for **12**; it is among the 4 judged for **7** (a04, a07,
a18, a20, a22, a24, a26); it is b* for **6** (a07, a18, a20, a22, a24, a26); it passes GB4 and GB5
for **1** (a24); a slot exists for **0** (a24's hits are all protected); all hops @5: 0 new. Step 1
of §18.8's funnel (an eligible group links an anchor and a target chunk) needs the concept index,
which no file holds; step 2 implies it for all 12. Outside R, gold keys exist for a02, a05, a08,
a09 (confidence `none`, gated by I4), a14 and a15.

Where the gold key was b* and failed the margin: a07 (+0.91 against a returned hit at +1.30), a20
(+0.01 against −0.27, needs +0.23), a26 (−0.38 against −0.58, needs −0.08), a22 (−1.37 against
−0.86), a18 (below the floor). The S0 extractor problems are gone where they mattered: a07's
Pemberton Cells key and a24's Roz Achterberg key exist and are b*. What remains is the
cross-encoder: given both hops in one short passage, it rarely scores the pair above the best
single returned passage, so the registered margin rarely holds.

**K12: net 0 < +3. The bridge track stops.** No category of either dev split lost a question.

## v0.7 dev (77 questions, K = 5)

| category | n | A0 hit@5 | A0 hit@1 | CORR | BRIDGE | BRIDGE+CORR | NULL |
|---|---|---|---|---|---|---|---|
| lookup | 20 | 1.000 | 0.900 | = | = | = | = |
| heading | 10 | 1.000 | 1.000 | = | = | = | = |
| paraphrase | 10 | 1.000 | 0.600 | = | = | = | = |
| exact-term | 10 | 1.000 | 0.800 | = | = | = | = |
| disambiguation | 8 | 1.000 | 1.000 | = | = | = | = |
| relearn (`relearn_correct`) | 4 | 1.000 (1.000) | 1.000 | = | = | = | = |
| near-miss (abstain) | 10 | 0.000 | – | = | = | = | = |
| out-of-domain (abstain) | 5 | 1.000 | – | = | = | = | = |
| answerable `false_abstention` | 62 | 0.000 | – | = | = | = | = |

"=" means every question's hit list equals A0's (77 of 77 for every arm): no win, no loss, no
hit@1 change, McNemar p = 1, delta CIs [0, 0]. Bridge decisions on v0.7 BRIDGE: below_margin 24,
below_floor 21, none_eligible 27, gated 5, inserted **0**. CORR and BRIDGE+CORR: 0 records.

## Dreams

| | research dev BRIDGE | research dev BRIDGE+CORR | research dev NULL | v0.7 BRIDGE | v0.7 BRIDGE+CORR | v0.7 NULL |
|---|---|---|---|---|---|---|
| store | 178 chunks, 63 sources | same | same | 178 chunks, 16 sources | same | same |
| seconds (digest; load at start) | 4.4 (12) / r2 3.7 (29) / pin 4.0 (7) | 5.4 (32) / r2 3.2 (26) / pin 3.7 (7) | 0.03 | 1.5 (39) | 1.9 (57) | 0.02 |
| concepts, shouted lines | 387, 6 | 387, 6 | 387, 6 | 543, 18 | 543, 18 | 543, 18 |
| groups eligible / used | 60 / 57 | 60 / 57 | – | 37 / 35 | 37 / 35 | – |
| excluded: single_source, number, not_name_like, ambiguous, idf, hub | 129, 36, 21, 6, 0, 0 | same | – | 256, 46, 38, 6, 4, 0 | same | – |
| mentions, sentences selected, candidate pairs | 248, 223, 382 | same | – | 122, 101, 71 | same | – |
| capped per group, duplicate across groups, capped total | 5, 3, 0 | same | – | 0, 4, 0 | same | – |
| **keys made** (phrase / name / acronym / identifier) | **374** (268 / 81 / 19 / 6) | 374 | 0 | **67** (27 / 17 / 17 / 6) | 67 | 0 |
| `set_hash` | `94853f5b567f2159` | same | `d8ce428f63c0605a` | `c6c55eb33d59db79` | same | `d8ce428f63c0605a` |
| corrections confirmed / suspect (online, dream) | 0 / 1 (0, 1) | 0 / 1 (1, 0; pinned 0, 1) | 0 / 1 | 0 / 0 | 0 / 0 | 0 / 0 |
| `cube.bin` | 618,269 B | 618,246 B | 504 B | 116,212 B | 116,212 B | 481 B |
| `index_check.equal` | null | true | null | null | true | null |
| embed share of the time | 4,387 of 4,410 ms | 5,416 of 5,449 ms | – | 1,459 of 1,487 ms | 1,915 of 1,935 ms | – |

`budget.stopped_early` was false in every dream. The digest's example line: "Linked 374 sentence
pairs across documents through 57 shared names, e.g. "Arvola Circuits": Basalt: firmware platform
notes ↔ Supplier contracts 2026: summary."

## Rule 5: latency (research dev, `search -n 5`)

`uptime` 1-minute load at the start of each run in brackets. Reported = the CLI's `elapsed_ms`
(plain retrieval plus the cube step; `cube.load_ms` is separate); wall = per process, including
start-up and model loading.

| repeat | A0 p50 / p95 (reported) | CORR | BRIDGE | BRIDGE+CORR | A0 wall p50 | BRIDGE wall p50 | BRIDGE+CORR wall p50 |
|---|---|---|---|---|---|---|---|
| r1 (A0 16, CORR 16, BRIDGE 20, BC 36) | 119 / 159 | 120 / 149 | 178 / 273 | 177 / 246 | 637 | 827 | 822 |
| r2, reversed (BC 24, BRIDGE 27, CORR 30, A0 24) | 158 / 241 | 152 / 210 | 204 / 340 | 188 / 278 | 801 | 900 | 868 |
| `taskset -c 0-7` (A0 17, CORR 10, BRIDGE 7, BC 5) | 120 / 153 | 117 / 158 | 136 / 175 | 147 / 204 | 632 | 642 | 693 |

| delta against A0 of the same repeat | r1 | r2 | pinned |
|---|---|---|---|
| BRIDGE p50 (reported) | **+59** | **+46** | **+16** |
| BRIDGE+CORR p50 (reported) | **+58** | **+30** | **+27** |
| CORR p50 (reported) | +1 | −6 | −3 |
| BRIDGE p95 (reported) | +114 | +99 | +22 |
| BRIDGE+CORR p95 (reported) | +87 | +37 | +51 |
| BRIDGE p50 (wall) | +191 | +99 | +10 |
| BRIDGE+CORR p50 (wall) | +186 | +66 | +61 |

The bridge step itself (`cube.cube_ms`, BRIDGE r1 after) has a median of 27 ms (max 68); loading
`BKEM` (`cube.load_ms`) a median of 0 ms (max 18). Every p50 delta is under +100 ms; BRIDGE's p95
delta (+114) and both wall deltas (+191, +186) exceed it in repeat 1, whose load rose from 16 to 36
during the BRIDGE and BRIDGE+CORR runs. The rule passes on the registered metric, but the bridge
track had already stopped at K12.

## Rule 6: scaled research dev (17k chunks)

One run of the registered BRIDGE arm on research dev plus the 20 books (`rd-scaled-BRIDGE`,
17,455 chunks from 83 sources; the books took 731.5 s to learn at load 2–32). Its "before" phase is
A0 at 17k chunks (no keys exist yet), its "after" phase BRIDGE, back to back in one sandbox. Rule 6
asks for the configuration that passed rules 1–5, learned with `--cube`; none passed, so this run
is informational, and it uses the registered BRIDGE arm as registered (plain learning; `slot()`
then builds the fast layer in memory when it needs it, counted in `cube.load_ms`).

- **Plain path at scale.** "Before" equals the v0.7 scaled baseline
  (`dev-scaled-20261130-095516.json`): 0 of 182 lists differ.
- **The dream.** 40.4 s at load 16 (embedding 39.3 s of it); 18,083 concepts, 19,713 shouted
  lines; groups eligible 1,064, used 995; excluded: single_source 9,281, not_name_like 2,297,
  ambiguous 1,059, number 360, hub 285, generic 13, idf 0; 7,424 mentions, 3,568 sentences, 5,008
  candidate pairs, 524 removed by the per-group cap, 27 duplicates across groups, 0 by the 20,000
  cap; **4,457 keys** (phrase 2,468, name 1,732, identifier 181, acronym 76); `cube.bin` 7.84 MB;
  `set_hash` `60ceed15486f38bd`. A second dream on the same store (51 s): `new = removed = 0`,
  every section byte-identical, `knowledge.bin` unchanged.
- **Outcomes, after against before:** 0 wins and 0 losses in every category at K = 5 and K = 10.
  A0 at scale: association `all_hops_hit@5` 3/26 (0.115; a24 passes at 17k), topic key-fact
  coverage 0.778, correction 5/10, salience 4/10, one-shot 7/8, direct 10/10, unanswerable abstain
  7/15; BRIDGE identical.
- **False fires: 0** (0 of 15 unanswerables at K = 5 and K = 10, 0 elsewhere). Insertions: at
  K = 5 a23 (CTO, the same key as unscaled), d05 (Mei-Lin Thorsby, now with the Malachite
  dashboard chunk) and d07 (Rafael Quintero-Nash); at K = 10 also a24 (Roz Achterberg, inserting a
  travel-bookings chunk that isn't the gold one, which is already at rank 4). None inserted a gold
  chunk; a24 at K = 5 is `no_slot`.
- **Funnel over R at 17k:** a gold key exists for 10 (not a18, a23), is judged for 5 (a04, a07,
  a20, a22, a26), is b* for 3 (a07, a20, a22), passes the gate for 0.
- **Latency, before → after in the same run** (load 2 → 19 over the run): reported p50 128 → 148
  ms (**+20**), p95 182 → 210 (+28); wall p50 736 → 772 (+36). The bridge step's `cube_ms` median
  15 ms (max 52); `load_ms` median 12 ms, max 489 (building the fast layer in memory for `slot()`).

So at 17k chunks BRIDGE loses nothing and fires on nothing false, as at dev size, and gains
nothing.

## The exploratory LLM arm (never counts toward the bar)

`--variant a3-bridge-llm --dream --config llm.toml` (qwen2.5:7b on the local Ollama, GPU). The
dream made 374 calls (the budget of 400 did not bind), accepted 78, rejected 296, unparsed 0,
unreachable 0, so it **kept 78 of 374 keys (21%)** from 29 groups (`set_hash` `3c03179362bac22b`),
in 537 s. Its "before" phase equals A0 (0 of 182 differ). After the dream: association 2/26 at
K = 5 (net 0 against A0 and against BRIDGE), no category changed, no loss, **0 false fires**;
insertions on a23 (an "Ingrid Vasquez-Holm" key, board minutes + chunk 78; the inserted chunk is
not gold) and d07 (the same Rafael Quintero-Nash key as BRIDGE). Funnel over all 26: a gold key
survives verification for 9 (a02, a04, a05, a08, a18, a19, a20, a25, a26), is judged for 6, is b*
for 5 (a04, a18, a20, a25, a26) and passes the gate for 0. Every candidate was verified (374
calls), so the LLM rejected the gold keys of a07, a11, a12, a22, a23 and a24, a24's being the one
gold key that passed the gate without verification. Its "after" latency (p50 303 ms) overlapped with the scaled run's book learning and is not comparable.

## Predictions (§18.9)

| # | prediction | held? |
|---|---|---|
| P14 | CORR: correction `win@5` 5/10 → 7–9/10, no correction or salience loss; dev test passes (~65%) | **Didn't hold**: 5/10 → 5/10 (no record at all); no loss; the test fails. P8 (8–10/10) didn't hold either |
| P15 | 4–9 `Confirmed` on research dev, 0–2 on v0.7 dev; ≤ 2 v0.7 questions reordered, none lost | **Didn't hold** on research dev (0); held on v0.7 dev (0 records, 0 reordered, 0 lost) |
| P16 | BRIDGE association net +2 to +5 (point +3), all gains in R, no association loss; K12 passes (~40%) | **Didn't hold**: net 0 (0 wins, 0 losses); K12 fails |
| P17 | topic, one-shot, direct unchanged @5; hit@1 unchanged everywhere | **Held** (every outcome unchanged on both splits) |
| P18 | false fires 0–1 of 15 research unanswerables, 0–3 of 77 v0.7; K13 fires (~25%) | **Held**: 0 and 0; K13 did not fire |
| P19 | gold key exists for 8–12 of R; among the 4 judged for 6–10; b* and passes the gate for 3–7 | **Partly**: 12 (held), 7 (held), 1 (didn't hold: b* for 6, past the gate only a24) |
| P20 | at most 1 gain needs two slots | Held trivially (no gain; no two-slot insertion) |
| P21 | K14 clean | **Held** |
| P22 | research-dev dream: 200–1,500 keys in 5–60 s at load 30–60, `cube.bin` < 5 MB; v0.7 in the same ranges | **Held for research dev, not for v0.7**: 374 keys, 0.62 MB; 5.4–14.5 s in five dreams at load 25–56 (BRIDGE+CORR r1, the three determinism-test dreams and the plain `--dream` control), 3.2–4.4 s in the other five (load 7–29). v0.7: 67 keys in 1.5–1.9 s at load 39–57, below both ranges; 0.12 MB |
| P23 | BRIDGE p50 delta +25 to +90 ms (< +100 with ~70%); CORR +0 to +10 ms | **Mostly held**: BRIDGE +59, +46 (in range) and +16 pinned (below); all < +100. CORR +1, −6, −3 (zero within noise) |
| P24 | BRIDGE+CORR within ±1 of each arm alone | **Held** (identical outcomes) |
| P25 | the dream improves ≥ 4 association questions with 0 worsened (~30%) | **Didn't hold**: 0 improved, 0 worsened |
| P26 | scaled: ≤ 2 more false fires than unscaled, no loss (~60%); the 20,000 cap binds or nearly binds; dream 2–15 min | **Partly**: 0 false fires and no loss (held); 4,457 keys, the cap removed nothing (didn't hold); 40 s at load 16 (didn't hold) |
| P27 | LLM arm keeps 40–80% of keys; association ±1 of BRIDGE; false fires ≤ BRIDGE's | **Partly**: keeps 21% (didn't hold); association equal (held); 0 false fires (held) |
| P28 | sealed, given a dev pass | Not tested: no dev pass |

## What is frozen, what is stopped

- **Frozen and ready for the sealed test: nothing.** No A3 mechanism passed dev, so rule 7 does
  not apply: no freeze note, no sealed run, `~/sage-eval-sealed` stays closed.
- **Stopped: CORR** (dev graduation test failed: net 0, no record). It does not become eligible
  for the default-path decision of §15. The cause is the registered frame and value rules (J ≥ 0.6
  with ≥ 3 shared terms, one differing slot, the value types), which none of the 10 dev
  corrections meets; changing them would need a new pre-registration (K11's discipline: no
  retuning).
- **Stopped: the bridge track** (K12: net 0 < +3 at the registered gate; K13 did not fire, so the
  single tightening step is not taken, and a tighter gate can't add gains). BRIDGE+CORR and the
  LLM arm go with it.
- **The dreaming claim is not shown**, for association (0 improved) and, under A3, for topic
  summaries.
- **What stands**, as infrastructure with evidence: extractor v2, the A3 dream (offline,
  deterministic across runs and sandboxes, idempotent, pointer-only, `knowledge.bin` untouched;
  3–15 s at 178 chunks depending on load, 40 s at 17,455), and a `--cube` path that leaves plain
  output, confidence and every category untouched on both dev splits and at 17k chunks.

What the data say about association, for whoever writes the next pre-registration: with the bridge
keys built (a gold key exists for all 12 reachable questions, and 6 are b*), the jina
cross-encoder scores the gold two-hop passage above the best single returned passage at all in 3
(a20, a24, a26) and by δ_B = 0.5 in 1 (a24, which has no slot); a26 (Tallinn) misses by 0.30 and
a20 (Teodor Malik) by 0.22. The bottleneck S0 found, the judge, is narrower but still binding.

## Files

Git-ignored, in `/tmp/sage-r3-eval` (regenerable with the commands above): `res/*.json` (every
run), `uptime.log`, `logs/`, `det-rd/` and `det-scaled/` (dream digests, section hashes, searches
after each dream), `chunks-{rd,v7,scaled}.jsonl`, `gold-{rd,v7,scaled}.json`,
`keys-{rd,rd-llm,scaled}.json`, `manifest.json`, `report.json`, and the run scripts (`rd.sh`,
`v7.sh`, `in.sh`, `det.sh`, `block*.sh`). The JSON files (not the chunk dumps) are also copied to
`eval/research/results/cube-R3-*.json` (git-ignored).
