# Memory Cube A5 on dev: the bridge gate GB5′ and corrections detector v2 (CORR5)

Amendment A5 (`docs/research/memory-cube-design.md` §20, readings §20.9), evaluated on the dev
splits only, 2026-11-30, branch `research/memory-cube`. This is the note §20.5 calls `cube-A5.md`.
The sealed splits were not opened and nothing read `~/sage-eval-sealed`. No file in `~/.sage` was
opened: only the hermetic script walked it, checking file times to confirm that nothing in it
changed.

**A5 is post hoc, and dev can't confirm it.** Both mechanisms were chosen after reading R3's dev
results, so they were shaped by the failures of the same dev data they are run on here. The CORR5
pass below shows only that detector v2 does what it was built to do on the data that motivated it.
**Only the research sealed test, run once with frozen parameters, can confirm A5.**

## Decisions (§20.5, in its order)

| rule | result | decision |
|---|---|---|
| 1. K14 (§18.8 rule 1 plus 1(a)–(d)) | every check clean (table below), the first time | no bug; nothing repeated |
| 2. CORR5 dev test | correction `win@5` 5/10 → **9/10**: wins c01, c03, c05, c07, **0 losses** (net **+4**, the rule needs ≥ +2; McNemar p = 0.125; delta +0.40 [+0.10, +0.70]). No question lost in any category of research dev (K = 5 and 10) or v0.7 dev. **FS1 holds**: no `Confirmed` record on a salience pair. **FS2 holds**: one false `Confirmed` record (chunk 106 → 143) touches 3 of 91 research-dev questions (c01, s07, d07; limit 4), and v0.7 dev has 0 `Confirmed` records (0 of 77; limit 3) | **CORR5 passes dev** and goes to the freeze (rule 7) |
| 3. K13 at the A5 gate (BRIDGE5 vs A0) | false fires on **2 of 15** research-dev unanswerables at K = 5 (u05, u10; 4 at K = 10: u03, u05, u09, u10) and on **5 of 77** v0.7 dev questions (dev-001, 010, 051, 063, 071) | **K13 fires** on both splits. The single registered tightening (`a5-tight`: δ_B 1.5, floor 0.0) was taken and every bridge arm re-run on both splits |
| 3′. K13 at `a5-tight` | 0 of 15 research-dev unanswerables (K = 5 and K = 10); 1 of 77 v0.7 dev (dev-010) | does not fire again |
| 4. K12 at the gate in force (`a5-tight`) | `association/all_hops_hit@5` net **+1** of 26 (a07; 1 win, 0 losses; the rule needs ≥ +3); no category of either dev split loses a question | **the bridge track stops** |
| 5. Latency | BRIDGE5 p50 `search_n5_reported` +49 / +27 / +12 ms over A0 (repeat 1, repeat 2, `taskset -c 0-7`); BRIDGE5+CORR5 +8 / +34 / +9; CORR5 +2 / −3 / +8 | under +100 ms; moot for bridges after rules 3–4 (no rule applies it to corrections) |
| 6. Scale | not run | rule 6 applies only before a sealed run of a bridge arm; no bridge configuration passed rules 1–5 |
| 7. Freeze | the sealed configuration is **CORR5 alone** (`--variant a5-corr`), since the bridges failed; `params_hash` **`f19d411e95325ef6`**, binary sha256 **`2e4bc476ca71ae05ca2f764a776fe917b8482a3a9fcac065e81fe9a24875224a`** (freeze record below) | recorded; the sealed run is the next stage and was not run here |
| 8. Stop | the bridge track failed rule 4 at the gate in force after rule 3's tightening | **the bridge track stops; no further amendment follows in this round** |
| dreaming claim (association half) | BRIDGE5's dream improved 3 association questions and worsened 0 at the A5 gate (needs ≥ 4 and 0); 1 and 0 at the gate in force | **not shown** |

In one line: detector v2 found true supersessions for 7 of the 10 dev corrections and won 4 more
correction questions with no loss anywhere, so CORR5 goes to the sealed test; GB5′ gained exactly the
3 association questions predicted (a07, a20, a26), but it also fired falsely (a bridge with no
gold chunk) on 2 of the 15 research-dev unanswerables and on 5 of the 77 v0.7 questions (of its 11
insertions there), and at the registered tightening it keeps 1 gain, so the bridge track stops.

## What was run

- **Code.** Amendment A5 `6b465bf`, the A5 code `6246e22`, the readings note §20.9 `5775796`
  (design doc only). The binary was built from the tree of `5775796` (HEAD when built; its source
  equals `6246e22`'s). The analysis script `eval/research/cube_a5.py` is new in this commit; it only
  reads result files, R3's gold chunk ids, decoded keys and `sage cube review` output, and imports
  `cube_a3.py`.
- **Binary.** `CARGO_TARGET_DIR=/tmp/sage-build-a5 cargo build --release --locked --features
  cube,bundled-models --bin sage-cli` (real `HOME`, rustc 1.99.0, one cargo command at a time;
  another project's cargo build was waited out first): `sage 0.7.0-dev`, 230,953,696 bytes, sha256
  `2e4bc476ca71ae05ca2f764a776fe917b8482a3a9fcac065e81fe9a24875224a`, built 15:34–15:36 (load 13 →
  25). Copied to `/tmp/sage-a5-eval/bin/sage-cli` and used from there for every run.
- **params_hash** as reported: A3's flags `2899586ac98f19ad` (every dream without `--cube-corr a5`,
  and every A3-reproduction search); detector v2 (dreams, `cube.index.bin` and CORR5's searches)
  `f19d411e95325ef6`; BRIDGE5 `d2b8a8ebcc8489df`; BRIDGE5+CORR5 `739d49308e7c8264`; `a5-tight`
  `65270e6574afae0b` (bridge) and `93fc73baa35ec7b0` (bridge-corr).
- **Hermetic suite.** `CARGO_TARGET_DIR=/tmp/sage-build-a5 scripts/check-hermetic.sh --features
  cube` at the same tree: **831 passed, 0 failed** (17 ignored: 16 need the network, 1 is a
  release-mode perf test), in a network namespace with only loopback up; nothing written under the
  temporary HOME. It includes the offline dream tests
  (`dream_json_is_one_object_offline_deterministic_and_leaves_plain_output_alone`,
  `the_v2_dream_keeps_a3s_bridge_sections_and_is_deterministic_and_idempotent`) and the A5 tests
  added in `6246e22`.
- **Gold chunks and keys.** R3's gold chunk ids (`cube-R3-gold-{rd,v7}.json`, byte-identical to S0's)
  are reused: chunk ids are the same in every sandbox of a split. Checked: all 41,685 hits that carry
  a `chunk_id`, in every A5 run, have text equal to, or a prefix of (the harnesses truncate stored
  text), the dumped chunk's text. The keys decoded from the A5 BRIDGE5 dream (`cube_a3.py keys`) are
  identical to R3's `cube-R3-keys-rd.json`.
- **Supersession records.** `sage cube review --json --text` (read-only) in every kept
  `--cube --cube-corr a5` sandbox, after its run.
- **Sandboxes.** The harnesses' own (`/tmp/sage-r1-research-*`, `/tmp/sage-v07-eval-*`); the
  determinism test's `/tmp/sage-a5-det-{rd,v7,rdbc}-{a,b}` with `HOME = SAGE_HOME` and `.sage -> .`,
  a clean environment, unroutable proxies and no Ollama.
- **Machine.** i7-13700KF (24 threads), 46 GB, shared: 1-minute load 4 to 42 during the runs (other
  projects' jobs). Harness runs went one at a time; `uptime` is recorded before and after every run.
- **Not run.** Answers (`--answers`) and the LLM arm (§20.4). The scale run (rule 6). The sealed
  test (the next stage).
- **Statistics.** Paired per question against A0 of the same binary (research dev: `rd-A0-r1`; v0.7
  dev: `v7-A0`): wins and losses with ids, exact two-sided McNemar, the harness's percentile
  bootstrap (2,000 resamples, seed 20261130) for each arm's metric and each paired delta.

### Commands

From `~/Code/sage`. `rd.sh NAME ARGS` runs `python3 eval/research/run_research_eval.py --split-dir
eval/research/dev --sage-bin /tmp/sage-a5-eval/bin/sage-cli --no-model-cache --variant-map
eval/research/cube-variants-a5.json --out /tmp/sage-a5-eval/res/NAME.json ARGS` with `uptime`
before and after (`PIN=1` runs the harness under `taskset -c 0-7`; `VMAP=a3` uses
`cube-variants-a3.json`); `v7.sh NAME ARGS` runs `python3 eval/run_eval.py --split-dir eval/dev
--sage-bin /tmp/sage-a5-eval/bin/sage-cli --no-model-cache --out /tmp/sage-a5-eval/res/NAME.json
ARGS`.

```sh
# Latency block, back to back, nothing else of ours running: order alternated, then pinned
rd.sh rd-A0-r1 --keep-sandbox
rd.sh rd-CORR5-r1 --variant a5-corr --keep-sandbox
rd.sh rd-BRIDGE5-r1 --variant a5-bridge --dream --keep-sandbox
rd.sh rd-BC5-r1 --variant a5-bridge-corr --dream --keep-sandbox
rd.sh rd-BC5-r2 --variant a5-bridge-corr --dream --keep-sandbox
rd.sh rd-BRIDGE5-r2 --variant a5-bridge --dream
rd.sh rd-CORR5-r2 --variant a5-corr --keep-sandbox
rd.sh rd-A0-r2
PIN=1 rd.sh rd-A0-pin;  PIN=1 rd.sh rd-CORR5-pin --variant a5-corr --keep-sandbox
PIN=1 rd.sh rd-BRIDGE5-pin --variant a5-bridge --dream;  PIN=1 rd.sh rd-BC5-pin --variant a5-bridge-corr --dream --keep-sandbox
# K14: determinism of a --cube-corr a5 dream on CORR5 r1's store (91 searches after each of A's dreams)
det.sh <rd-CORR5-r1 sandbox> rd eval/research/dev/questions.jsonl
# NULL5 and the two NULL controls; the A3 reproduction (rule 1(a))
rd.sh rd-NULL5 --variant a5-null --dream
rd.sh rd-ctl-dreamnull --variant a5-bridge --dream-null --keep-sandbox
rd.sh rd-ctl-plaindream --dream --keep-sandbox
VMAP=a3 rd.sh rd-A3-CORR --variant a3-corr
VMAP=a3 rd.sh rd-A3-BRIDGE --variant a3-bridge --dream
VMAP=a3 rd.sh rd-A3-BC --variant a3-bridge-corr --dream
# v0.7 dev (§20.9 "Runs")
v7.sh v7-A0 --keep-sandbox
v7.sh v7-CORR5 --learn-arg=--cube --learn-arg=--cube-corr --learn-arg=a5 --search-arg=--cube --search-arg=--cube-arm --search-arg=corr --keep-sandbox
v7.sh v7-BRIDGE5 --dream --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge --search-arg=--cube-gate --search-arg=a5 --keep-sandbox
v7.sh v7-BC5 --learn-arg=--cube --learn-arg=--cube-corr --learn-arg=a5 --dream --dream-arg=--cube-corr --dream-arg=a5 \
    --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge-corr --search-arg=--cube-gate --search-arg=a5 --keep-sandbox
v7.sh v7-NULL5 --dream --dream-arg=--no-bridges --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge --search-arg=--cube-gate --search-arg=a5
v7.sh v7-A3-CORR --learn-arg=--cube --search-arg=--cube --search-arg=--cube-arm --search-arg=corr
v7.sh v7-A3-BRIDGE --dream --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge
v7.sh v7-A3-BC --learn-arg=--cube --dream --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge-corr
det.sh <v7-CORR5 sandbox> v7
# K13 fired (rule 3): the single tightening, every bridge arm on both splits
rd.sh rd-BRIDGE5T --variant a5-bridge-tight --dream --keep-sandbox
rd.sh rd-BC5T --variant a5-bridge-corr-tight --dream --keep-sandbox
v7.sh v7-BRIDGE5T --dream --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge --search-arg=--cube-gate --search-arg=a5-tight
v7.sh v7-BC5T --learn-arg=--cube --learn-arg=--cube-corr --learn-arg=a5 --dream --dream-arg=--cube-corr --dream-arg=a5 \
    --search-arg=--cube --search-arg=--cube-arm --search-arg=bridge-corr --search-arg=--cube-gate --search-arg=a5-tight
# K14 1(d) on a store whose dream finds records: BC5 r1's knowledge.bin + cube.index.bin
det2.sh <rd-BC5-r1 sandbox> rdbc
# records, keys, analysis
in.sh <sandbox> sage-cli cube review --json --text > reviews/<run>.json        # every kept --cube-corr a5 sandbox
python3 eval/research/cube_a3.py keys --cube <rd-BRIDGE5-r1 sandbox>/cube.bin --out keys-rd.json
python3 eval/research/cube_a5.py report --manifest manifest.json --out-json report.json
```

`det.sh` copies `knowledge.bin` and `cube.index.bin` of a dreamless `--cube --cube-corr a5` store
into two sandboxes A and B, runs `sage dream --json --cube-corr a5` twice in A (with every research
dev question searched with `--cube --cube-arm bridge-corr --cube-gate a5 -n 5` after each), and
once in B under `unshare -rn` (a network namespace with no interface up), and compares
`knowledge.bin`, `cube.index.bin` and every `cube.bin` section. `det2.sh` is the same script without
its refusal of a source that has a `cube.bin` (it still copies only those two files).

## Rule 1: K14

| check | result |
|---|---|
| A5 binary's plain path vs the v0.7 baseline (`dev-answers-20261130-091823.json`, 182 lists) | 0 of 182 differ (A0 r1, r2 and pinned) |
| v0.7 dev plain path vs `eval/results/dev-v07-20261129-204505.json` (77 lists) | 0 of 77 differ |
| BRIDGE5 "before" vs A0 (r1, r2, pinned) | 0 of 182 differ, each |
| BRIDGE5+CORR5 "before" vs CORR5 (every hit field) | 0 of 182 differ |
| NULL5 (`--no-bridges` dream): after vs before, every hit field incl. `rerank_score`, `chunk_id`, `via`, `superseded_by` | 0 of 182 differ; the harness's 40 paired metric deltas all 0 |
| control `--variant a5-bridge --dream-null` | 0 of 182 differ; 40 deltas all 0; "before" = A0 |
| control `--dream` with no variant (plain searches around a real dream, 374 keys) | 0 of 182 differ, before and after; 40 deltas all 0; "before" = A0 |
| v0.7 NULL5 vs v0.7 A0 | 0 of 77 differ |
| **1(a)** A5 binary with A3's flags vs R3: `a3-corr` vs `cube-R3-rd-CORR-r1`, `a3-bridge` and `a3-bridge-corr` (before and after) vs `cube-R3-rd-{BRIDGE,BC}-r1`, every hit field | 0 of 182 differ in each of the five comparisons |
| **1(a)** v0.7 dev: A3-flag CORR, BRIDGE, BRIDGE+CORR vs `cube-R3-v7-{CORR,BRIDGE,BC}` | 0 of 77 differ, each |
| **1(b)** bridge sections | every A5 dream with bridges (26: 11 research-dev and 6 v0.7 harness dreams, 9 determinism-test dreams; with and without `--cube-corr a5`) reports `set_hash` `94853f5b567f2159` and 374 keys on research dev, `c6c55eb33d59db79` and 67 keys on v0.7 dev; `BRDG`, `BKEM`, `BKLX`, `BGRP` of the BRIDGE5 r1, BRIDGE5+CORR5 r1/r2/pinned and determinism-test `cube.bin` files are byte-identical to R3's (`/tmp/sage-r3-eval/det-rd/cube-d1.bin`), and on v0.7 dev those of BRIDGE5+CORR5 and the determinism test to R3's v0.7 BRIDGE sandbox's |
| **1(c)** BRIDGE5's judged keys vs R3's BRIDGE (key, r, fused rank, both chunks, b*, r*, ℓ_max, skip counts) | 0 of 182 research-dev lists differ (487 judged keys), in r1, r2 and pinned; 0 of 77 v0.7 lists (131 judged keys) |
| **1(d)** two dreams with `--cube-corr a5` from one state | research dev, CORR5 r1's store: every section byte-identical across A's two dreams and B's (`CONT` empty: D9 finds nothing on that store); research dev, BRIDGE5+CORR5 r1's store (`det2.sh`): `CONT` 54 bytes (2 D9 records) byte-identical across the three dreams and equal to the harness run's `cube.bin`; v0.7 dev, CORR5's store: `CONT` 76 bytes (3 D9 records) byte-identical across the three |
| a second dream (A's dream 2) | every section byte-identical to dream 1; `bridges.new = removed = 0`; `store.new_since_last = 0`; the 91 `--cube` searches after it equal those after dream 1 in every field except `cube.dreams` and timings (19 of them carry an inserted bridge) |
| `knowledge.bin` and `cube.index.bin` across dreams | unchanged in all three determinism tests (sha256 before and after every dream, in A and B) |
| repeat runs of an arm | BRIDGE5 r1 = r2 = pinned, BRIDGE5+CORR5 r1 = r2 = pinned, CORR5 r1 = r2 = pinned, in every hit field |
| `index_check.equal` | `true` in every dream over a `--cube`-learned store; `null` where no `cube.index.bin` exists |
| offline | the hermetic suite (loopback only) passed; B's dreams ran with no network at all and wrote the same bytes; `offline: true` in every digest |
| I5′ | no BRIDGE5, BRIDGE5+CORR5 or tightened-arm list changes rank 1 or confidence against its base (A0, or CORR5 for the combined arms), on either split; CORR5's lists are reorders of A0's (same hits, same confidence) |

P35 held. As in R3, the number of `Suspect` records differs between runs (salience pairs learned
about a second apart do or don't cross a second boundary, A4.14): CORR5 has 18 / 18 / 16 records in
r1 / r2 / pinned and BRIDGE5+CORR5 19 / 15 / 19, always with the same 8 `Confirmed` ones. `Suspect`
records never rank, so no output differs.

## Rule 2: corrections (CORR5)

### Records (research dev, CORR5 r1; r2 and pinned have the same 8 `Confirmed` records)

`sage cube review` after the run. "true" is §20.3's definition (new chunk gold for a correction's
new evidence, old chunk gold for the same question's stale evidence).

| status | origin | old → new (sources) | type | cue (position) | cos | true? | question / salience pair |
|---|---|---|---|---|---|---|---|
| confirmed | online | 102 (obsidian-gateway-spec.md) → 143 (obsidian-console-port.txt) | port | no longer (sentence) | 0.86 | **true** | c01 |
| confirmed | online | 133 (winter-offsite-agenda.md) → 148 (offsite-new-dates.md) | date | is now (sentence) | 0.88 | **true** | c02 |
| confirmed | online | 124 (supplier-contracts-2026.md) → 147 (note t08) | duration | is now (sentence) | 0.83 | **true** | c03 |
| confirmed | online | 47 (garnet-charter.md) → 158 (garnet-pilot-update.md) | date | now (sentence) | 0.91 | **true** | c05 |
| confirmed | online | 72 (household-notes.md) → 165 (note t26) | weekday | changed to (sentence) | 0.80 | **true** | c07 |
| confirmed | online | 87 (malachite-dashboard.md) → 166 (malachite-2-4-release-notes.md) | duration | now (sentence) | 0.89 | **true** | c08 |
| confirmed | online | 37 (feldspar-overview.md) → 174 (feldspar-price-revision.txt) | money | revised (sentence) | 0.90 | **true** | c10 |
| confirmed | online | 106 (obsidian-gateway-spec.md) → 143 (obsidian-console-port.txt) | identifier | change notice (sentence) | 0.7502 | **false** | – |
| suspect | online | 141 → 142 (notes) | identifier | – | 0.80 | – | salience p01 |
| suspect | online | 145 → 146 (notes) | date | – | 0.80 | – | salience p02 |
| suspect | online | 152 (home-insurance.md) → 153 (car-insurance.md) | identifier | – | 0.86 | – | salience p04 |
| suspect | online | 156 → 157 (notes) | number | – | 0.83 | – | salience p05 |
| suspect | online | 163 → 164 (notes) | date | – | 0.79 | – | salience p07 |
| suspect | online | 175 (driving-licence.md) → 176 (passport.md) | date | – | 0.75 | – | salience p10 |
| suspect | online | 154 → 156 (notes: the c04 note against a salience note) | number | – | 0.76 | – | – |
| suspect | online | 88 (malachite-dashboard.md) → 166 | duration | now (`chunk`: not in the sentence, title or heading) | 0.75 | – | – |
| suspect | online | 3 (accounts-overview.md) → 54, 55 (hallgarth-visit-report.md) | name | – | 0.82, 0.79 | – | – |

The false record pairs "- 4.x: certificate renewal rewrite, LTE fallback improvements, lower idle
draw." with "CHANGE NOTICE CN-41: gateway management access Issued 25 November 2026 by the gateway
team." (cosine 0.7502, just over τ). The c01 record that the same new chunk also makes is true.

**Per correction** (win@5 A0 → CORR5; new/stale rank at K = 5 in CORR5):

| id | A0 | CORR5 | record | |
|---|---|---|---|---|
| c01 | – (2/1) | **win** (1/2) | true, port | |
| c02 | win (1/4) | win (1/4) | true, date (one-sided "Glenrannoch Lodge" now ignored) | |
| c03 | – (2/1) | **win** (1/2) | true, duration | |
| c04 | win (1/2) | win (1/2) | none | the HQ door code (2580 → 7720): no record of any kind |
| c05 | – (2/1) | **win** (1/2) | true, date | |
| c06 | win (1/4) | win (1/4) | none | as §20.3 stated: no common value type |
| c07 | – (2/1) | **win** (1/2) | true, weekday | |
| c08 | win (1/2) | win (1/2) | true, duration | |
| c09 | – (2/1) | – (2/1) | none | the Corrour train time (07:15 → 08:02): no record of any kind |
| c10 | win (1/2) | win (1/2) | true, money (£1,450 → £1,320) | |

The code records accepted pairs only, so which of V2(a)–(d) or the candidate route rejected c04 and
c09 was not established. Neither correction's new chunk has a `Suspect` record against its stale
chunk either; c04's note appears only in the 154 → 156 record above, against a salience note.

### The test

| | research dev | v0.7 dev |
|---|---|---|
| `Confirmed` records (online; the dream adds none) | 8 (7 true, 1 false) | **0** |
| `Suspect` records | 7–11 online (by run); BRIDGE5+CORR5's dream adds 0–2 (D9) | CORR5: 4 online; BRIDGE5+CORR5: 1 online, 5 from D9 |
| **FS1**: salience pairs with a `Confirmed` record | **0** of 10 | – |
| salience pairs with a `Suspect` record (reported, not limited) | CORR5 6 / 5 / 3 (r1 / r2 / pinned); BRIDGE5+CORR5 6 / 2 / 6 | – |
| **FS2**: questions a false record reorders or annotates (any K) | **3 of 91** (c01, s07, d07: chunk 106 annotated `superseded_by` 143; no reorder), limit 4 | **0 of 77**, limit 3 |
| questions a true record reorders or annotates | 33 (any K); reorders at K = 5: c01, c03, c05, c07, s06, d03 | – |
| correction `win@5` | 5/10 → **9/10**: wins c01, c03, c05, c07; losses none; delta +0.40 [+0.10, +0.70]; CORR5 0.90 [0.70, 1.00]; McNemar p = 0.125 | – |
| lost questions, any category | none at K = 5 or K = 10 | none (77 of 77 lists equal A0's) |
| hit@1 changes (reported, not losses) | **d03** (direct, "Where is Pemberton Cells' plant?") 1 → 0: the true c03 record moves the lead-time note (147) above the supplier-contract chunk (124) that holds the plant's town | none |

**CORR5 passes rule 2** (net +4 ≥ +2, no correction lost, no question lost elsewhere on either
split, FS1 and FS2 hold), on every repeat (r1 = r2 = pinned in every hit field).

An observation for whoever makes the default-path decision (no rule uses it): a record supersedes a
whole chunk although only one statement in it changed. Chunk 124 also holds Pemberton Cells' plant
town, which is still true; d03's hit@1 drops, and in BRIDGE5+CORR5 GB2 skips a07's gold key because
its chunk 124 is superseded (below).

## Rules 3–4: bridges

### Research dev at the A5 gate (BRIDGE5 against A0, K = 5)

| metric | n | A0 | BRIDGE5 [95% CI] | delta [95% CI] | wins | losses | McNemar p |
|---|---|---|---|---|---|---|---|
| association `all_hops_hit` | 26 | 0.077 | 0.192 [0.077, 0.346] | +0.115 [+0.000, +0.231] | a07, a20, a26 | – | 0.250 |
| association `target_hit` | 26 | 0.077 | 0.192 [0.077, 0.346] | +0.115 [+0.000, +0.231] | a07, a20, a26 | – | 0.250 |
| association `anchor_hit` | 26 | 0.885 | 0.885 | 0 | – | – | 1 |
| topic-summary key facts found (mean) | 12 | 5.583 | 5.583 | 0 | – | – | 1 |
| correction `win` | 10 | 0.500 | 0.500 | 0 | – | – | 1 |
| salience `important_first` | 10 | 0.300 | 0.300 | 0 | – | – | 1 |
| one-shot `hit` (hit@1) | 8 | 1.000 (0.875) | 1.000 (0.875) | 0 | – | – | 1 |
| direct `hit` (hit@1) | 10 | 1.000 (1.000) | 1.000 (1.000) | 0 | – | – | 1 |
| unanswerable `abstain` | 15 | 0.533 | 0.533 | 0 | – | – | 1 |
| answerable `false_abstention` | 76 | 0.118 | 0.118 | 0 | – | – | 1 |
| at K = 10: association `all_hops_hit@10` | 26 | 0.231 | 0.346 | +0.115 [+0.000, +0.231] | a12, a22, a26 | – | 0.250 |

No lost question in any category at K = 5 or K = 10. Gain a07 is on a single-filler question
(`AUDIT.md`); a20 and a26 are not. No gain used two slots; every inserted key was b* (`key_rank` 1):
the fallback to the next judged key never produced an insertion at K = 5 or K = 10.

Every insertion at K = 5 (the key's group with kind, df and idf; ℓ_ref is the removed hit's logit):

| question | inserted key: group | key's chunks | added | gold? | removed (rank, logit) | r | false fire |
|---|---|---|---|---|---|---|---|
| a01 | 219: Teodor Malik (phrase, 7, 3.17) | 45 + 136 | 136 | anchor returned | 5 (−2.14) | −0.97 | no |
| **a07** | 86: Pemberton Cells (phrase, 4, 3.68) | 41 + 124 | 124 (target) | yes | 2 (−1.89) | +0.91 | no |
| a11 | 252: Oona Haverkamp (phrase, 8, 3.05) | 80 + 130 | 130 | anchor returned | 5 (−2.90) | −0.10 | no |
| a16 | 36: Northmere Schools Trust (phrase, 3, 3.93) | 17 + 52 | 17 | anchor returned | 5 (−2.11) | −0.78 | no |
| a19 | 118: Bettina Lund (phrase, 7, 3.17) | 17 + 25 | 25 | anchor returned | 5 (−1.88) | −1.18 | no |
| **a20** | 200: Teodor Malik (phrase, 7, 3.17) | 45 + 81 | 81 (target) | yes | 5 (−1.33) | +0.01 | no |
| a23 | 48: CTO (acronym, 4, 3.68) | 14 + 45 | 45 | anchor returned | 5 (−3.09) | +0.00 | no |
| **a26** | 197: Tallinn (name, 7, 3.17) | 8 + 29 | 29 (target) | yes | 4 (−2.31) | −0.38 | no |
| c01 | 328: Obsidian (name, 10, 2.84) | 105 + 143 | 105 | new chunk returned | 5 (−2.19) | +1.34 | no |
| c03 | 88: Pemberton Cells (phrase, 4, 3.68) | 41 + 147 | 41 | new chunk returned | 5 (−2.00) | −0.84 | no |
| c05 | 336: Garnet (name, 12, 2.66) | 44 + 158 | 44 | new chunk returned | 4 (−0.73) | +1.89 | no |
| c08 | 245: Malachite (name, 8, 3.05) | 86 + 166 | 86 | new chunk returned | 5 (−1.51) | +1.98 | no |
| c10 | 287: Feldspar (name, 9, 2.94) | 108 + 174 | 108 | new chunk returned | 4 (−2.36) | +0.63 | no |
| d04 | 124: Bettina Lund (phrase, 7, 3.17) | 115 + 136 | 136 | gold returned | 5 (−1.44) | +0.96 | no |
| d05 | 77: Mei-Lin Thorsby (phrase, 4, 3.68) | 39 + 62 | 62 | gold returned | 2 (−1.06) | +2.33 | no |
| d07 | 41: Rafael Quintero-Nash (phrase, 3, 3.93) | 52 + 99 | 52 | gold returned | 4 (−2.55) | −0.23 | no |
| d10 | 35: Ines Carvalho (phrase, 3, 3.93) | 2 + 116 | 116 | gold returned | 5 (−1.71) | +1.59 | no |
| **u05** | 293: Hallgarth Farms Cooperative (phrase, 9, 2.94) | 54 + 77 | 77 | no gold | 5 (−2.14) | −0.49 | **yes** |
| **u10** (broken chain) | 127: Bettina Lund (phrase, 7, 3.17) | 17 + 136 | 136 | no gold | 5 (−2.28) | −0.70 | **yes** |

19 insertions at K = 5 against R3's 3; only a07, a20 and a26 changed an outcome. At K = 10 there
are 37 insertions, 12 of them false fires (a25, c02, c06, p02, p10, o02, o05, d02, u03, u05, u09,
u10), 5 of them using two slots (a25, o02, o05, d02, u09).

### K13 at the A5 gate

| split | questions | false fires (K = 5) | false fires (K = 10) |
|---|---|---|---|
| research dev, unanswerable | 15 | **2** (u05, u10) | **4** (u03, u05, u09, u10) |
| research dev, other categories | 76 | 0 | 8 |
| v0.7 dev (K = 5) | 77 | **5**: dev-001, dev-010 (lookup), dev-051 (disambiguation), dev-063, dev-071 (near-miss) | – |

Research-dev unanswerables at the A5 gate, K = 5 (keys tried in decreasing r; ℓ_ref in brackets):

| id | conf | decision | keys tried |
|---|---|---|---|
| u01, u02, u07 (broken chains) | none | gated (GB0) | – |
| u03 | low | no_slot | 206, 220, 212, 201 (all Teodor Malik, −1.17 … −1.56): no slot |
| u04 | low | no_slot | 100, 97, 99 (Skarvøy, −0.16, −0.55, −1.10), 32 (HQ, −1.37): no slot |
| **u05** | low | **inserted** | 293 (Hallgarth Farms Cooperative) −0.49 [−2.14] |
| u06 | low | below_floor | 80 (Mei-Lin Thorsby) −2.26 |
| u08 | none | gated | – |
| u09 | low | no_slot | 146 (Ingrid Vasquez-Holm) −1.18: no slot; 97 (Skarvøy) −2.07 below the floor |
| **u10** (broken chain) | low | **inserted** | 127 (Bettina Lund) −0.70 [−2.28] |
| u11, u12, u14, u15 | none | gated | – |
| u13 | low | below_floor | 79 (Mei-Lin Thorsby) −2.91 |

At K = 10 u03 (206, Teodor Malik, −1.17 [−2.34]) and u09 (146, −1.18 [−1.81], two slots) are
inserted too, and u04 is `below_margin` (31, HQ, −1.38 [−1.83]). The four broken chains: u01, u02,
u07 gated by I4; **u10 inserted**: its Bettina Lund key beat every returned passage by only 0.17 in
R3 (GB5 needed 0.5), and clears GB5′ by 1.08 against the hit it displaces (−2.28).

v0.7 dev at the A5 gate: 11 insertions (dev-001, 009, 010, 043, 047, 051, 053, 054, 056, 063, 071;
R3 had 0), every one with `key_rank` 1 and one slot (dev-063 removed rank 2), none changing any
metric of any question; 5 are false fires. Decisions: inserted 11, below_margin 7, no_slot 6,
below_floor 21, none_eligible 27, gated 5.

**K13 fires** (2 ≥ 2 of 15, and 5 ≥ 4 of 77). The registered tightening was taken once.

### At the tightened gate (`a5-tight`: δ_B 1.5 in GB5′, floor 0.0)

| | research dev (K = 5) | research dev (K = 10) | v0.7 dev |
|---|---|---|---|
| decisions | inserted 9, below_floor 48, no_slot 3, below_margin 1, gated 29, none_eligible 1 | inserted 10, below_floor 51, below_margin 1, gated 29 | inserted 3, below_floor 36, below_margin 5, no_slot 1, none_eligible 27, gated 5 |
| insertions | a07, a23, c01, c05, c08, c10, d04, d05, d10 | a07, a20, a23, c01, c04, c05, c10, d04, d08, d10 | dev-010, dev-053, dev-056 |
| false fires | **0** (0 of 15 unanswerables) | **0** (0 of 15) | **1** (dev-010, lookup) |
| association `all_hops_hit` | **+1** (a07); 0.115 [0.000, 0.231]; delta +0.038 [+0.000, +0.115]; McNemar p = 1 | 0 | – |
| lost questions | none | none | none (no metric changes) |

K13 does not fire again (0 < 2 of 15, 1 < 4 of 77). **K12: +1 < +3, so the bridge track stops.**
At K = 5 every unanswerable that reached the judge is now `below_floor` (u10's key, at −0.70, is
under the 0.0 floor). Of the three A5-gate gains, a07 (+0.91 against a removed −1.89) clears
δ_B = 1.5; a20 (+0.01) passes the floor but misses the margin over its displaced hit (−1.33) by
0.16; a26 (−0.38) is under the floor.

BRIDGE5+CORR5 at the tightened gate gains no association question (a07's gold key is skipped, see
below), keeps CORR5's +4 corrections, and loses nothing.

### Funnel (BRIDGE5 at the A5 gate, research dev, K = 5)

| id | R | gold keys | judged | gold key's place in r order (r) | first key over the floor with a slot | inserted key gold | decision | all hops @5 |
|---|---|---|---|---|---|---|---|---|
| a01 |  | 0 | no | – | not gold, passes | no | inserted | no |
| a02 |  | 1 | no | – | – | no | gated | no |
| a03 |  | 0 | no | – | – | no | gated | no |
| a04 | R | 2 | yes | 3 (−0.86) | not gold, fails GB5′ (ℓ_ref −0.81); the gold keys 30 and 28 fail too | no | below_margin | no |
| a05 |  | 1 | no | – | – | no | gated | no |
| a06 |  | 0 | no | – | – | no | gated | no |
| **a07** | R | 1 | yes | 1 (+0.91) | **gold, passes** | **yes** | inserted | **yes** |
| a08 |  | 1 | no | – | – | no | gated | no |
| a09 |  | 1 | no | – | – | no | gated | no |
| a10 |  | 0 | no | – | – | no | gated | no |
| a11 | R | 1 | no | – | not gold, passes | no | inserted | no |
| a12 | R | 1 | no | – | not gold, fails | no | below_margin | no |
| a13 |  | 0 | no | – | – | no | below_floor | no |
| a14 |  | 2 | no | – | – | no | below_floor | no |
| a15 |  | 3 | no | – | – | no | below_floor | yes (A0 too) |
| a16 |  | 0 | no | – | not gold, passes | no | inserted | no |
| a17 |  | 0 | no | – | – | no | no_slot | yes (A0 too) |
| a18 | R | 1 | yes | 1 (−1.83) | – (below the floor) | no | below_floor | no |
| a19 | R | 1 | no | – | not gold, passes | no | inserted | no |
| **a20** | R | 4 | yes | 1 (+0.01) | **gold, passes** | **yes** | inserted | **yes** |
| a21 |  | 0 | no | – | – | no | gated | no |
| a22 | R | 1 | yes | 1 (−1.37) | – (no slot for any key) | no | no_slot | no |
| a23 | R | 2 | no | – | not gold, passes | no | inserted | no |
| a24 | R | 1 | yes | 1 (−0.93) | – (no slot for any key) | no | no_slot | no |
| a25 | R | 2 | no | – | – | no | no_slot | no |
| **a26** | R | 2 | yes | 1 (−0.38) | **gold, passes** | **yes** | inserted | **yes** |

Over R (12): a gold key exists for **12**; it is judged for **7** (a04, a07, a18, a20, a22, a24,
a26), as in R3 (rule 1(c)); it is first in the r order for 6; the first key over the floor with a
slot is gold for **3** (a07, a20, a26) and passes GB5′ for all 3; a gold key is inserted for **3**;
no gain used two slots. The other gold-judged questions fail on the floor (a18), on the slot (a22,
a24: no judged key has one) and on the margin (a04, whose gold key is third in r order behind a
non-gold key that fails). Bridges still can't act where the gold key isn't among the 4 judged (a11,
a12, a19, a23, a25), and there GB5′ let non-gold keys in (a11, a19, a23; a01 and a16 outside R).

### BRIDGE5+CORR5 (research dev, K = 5)

Association **+2** (a20, a26; 0 losses; McNemar p = 0.5), correction **+4** (c01, c03, c05, c07; 0
losses), the same false fires as BRIDGE5 (u05, u10; 13 at K = 10), no lost question; d03's hit@1
drops as in CORR5. Against BRIDGE5 it loses a07: chunk 124, a07's target, is superseded by the true
c03 record (Pemberton's lead time changed; its plant town did not), so GB2 skips the gold key 86 and
a non-gold key (65, chunks 41 + 79) is inserted instead. On v0.7 dev it equals BRIDGE5 (11
insertions, 5 false fires, no metric change).

## v0.7 dev (77 questions, K = 5)

| category | n | A0 hit@5 | A0 hit@1 | CORR5 | BRIDGE5 | BRIDGE5+CORR5 | NULL5 | BRIDGE5 tight | BRIDGE5+CORR5 tight |
|---|---|---|---|---|---|---|---|---|---|
| lookup | 20 | 1.000 | 0.900 | = | = | = | = | = | = |
| heading | 10 | 1.000 | 1.000 | = | = | = | = | = | = |
| paraphrase | 10 | 1.000 | 0.600 | = | = | = | = | = | = |
| exact-term | 10 | 1.000 | 0.800 | = | = | = | = | = | = |
| disambiguation | 8 | 1.000 | 1.000 | = | = | = | = | = | = |
| relearn (`relearn_correct`) | 4 | 1.000 | 1.000 | = | = | = | = | = | = |
| near-miss (abstain) | 10 | 0.000 | – | = | = | = | = | = | = |
| out-of-domain (abstain) | 5 | 1.000 | – | = | = | = | = | = | = |
| answerable `false_abstention` | 62 | 0.000 | – | = | = | = | = | = | = |

"=" means no question changed outcome in any metric (hit@5, hit@1, `relearn_correct`, abstain,
false abstention): no win, no loss, McNemar p = 1, delta CIs [0, 0]. Hit lists that differ from A0:
CORR5 0 and NULL5 0 of 77; BRIDGE5 and BRIDGE5+CORR5 11 (the insertions above); the tightened arms
3 (dev-010, 053, 056).

## Dreams

| | research dev BRIDGE5 | research dev BRIDGE5+CORR5 | research dev NULL5 | v0.7 BRIDGE5 | v0.7 BRIDGE5+CORR5 | v0.7 NULL5 |
|---|---|---|---|---|---|---|
| store | 178 chunks, 63 sources | same | same | 178 chunks, 16 sources | same | same |
| seconds (digest; 1-min load at start) | 6.5 (33) / r2 6.4 (26) / pin 3.9 (14) | 2.9 (18) / r2 9.5 (22) / pin 3.8 (7) | 0.01 | 0.7 (21) | 2.9 (29) | 0.01 |
| keys, `set_hash` | 374, `94853f5b567f2159` | same | 0, `d8ce428f63c0605a` | 67, `c6c55eb33d59db79` | same | 0, `d8ce428f63c0605a` |
| detector; D9 sentences embedded | v1; – | v2; 15–18 | v1 | v1; – | v2; 121 | v1 |
| corrections confirmed / suspect (online, by D9) | 0 / 1 (0, 1) | 8 / 11, 8 / 7, 8 / 11 (D9: 2, 0, 0, all `Suspect`) | 0 / 1 | 0 / 0 | 0 / 6 (1, 5) | 0 / 0 |
| `timings_ms.corrections` | 1 | 110 / 201 / 76 | 1 | 5 | 1,544 | 4 |
| `cube.bin` | 618,269 B | 618,332 / 618,279 / 618,279 B | 504 B | 116,212 B | 116,370 B | 481 B |
| `index_check.equal` | null | true | null | null | true | null |
| `params_hash` | `2899586ac98f19ad` | `f19d411e95325ef6` | `2899586ac98f19ad` | `2899586ac98f19ad` | `f19d411e95325ef6` | `2899586ac98f19ad` |

`budget.stopped_early` was false in every dream; `offline` true in every one. The tightened arms'
dreams are the same dreams (the gate is a search flag): 374 / 67 keys, the same `set_hash`es.

Learning time (research dev, corpus + timeline, P39): CORR5 79.1 / 73.0 / 67.7 s (r1 / r2 /
pinned) and BRIDGE5+CORR5 86.7 / 64.8 / 68.1 s, against 57.7 s for A3's detector in this session
(`rd-A3-CORR`; R3's CORR r1 took 58.0 s) and about 18 s for plain learning (A0). Detector v2 adds
10 to 21 s in CORR5's runs and 7 to 29 s in BRIDGE5+CORR5's, at loads between 8 and 42.

## Rule 5: latency (research dev, `search -n 5`)

`uptime` 1-minute load at the start of each run in brackets. Reported = the CLI's `elapsed_ms`;
wall = per process, including start-up and model loading.

| repeat | A0 p50 / p95 (reported) | CORR5 | BRIDGE5 | BRIDGE5+CORR5 | A0 wall p50 | CORR5 wall | BRIDGE5 wall | BRIDGE5+CORR5 wall |
|---|---|---|---|---|---|---|---|---|
| r1 (A0 9, CORR5 19, BRIDGE5 29, BC5 42) | 128 / 198 | 130 / 252 | 177 / 417 | 136 / 209 | 695 | 737 | 869 | 670 |
| r2, reversed (BC5 23, BRIDGE5 36, CORR5 27, A0 24) | 138 / 258 | 135 / 204 | 165 / 265 | 172 / 263 | 725 | 688 | 803 | 782 |
| `taskset -c 0-7` (A0 25, CORR5 12, BRIDGE5 20, BC5 8) | 124 / 182 | 132 / 196 | 136 / 171 | 133 / 173 | 646 | 705 | 651 | 626 |

| delta against A0 of the same repeat | r1 | r2 | pinned |
|---|---|---|---|
| BRIDGE5 p50 (reported) | +49 | +27 | +12 |
| BRIDGE5+CORR5 p50 (reported) | +8 | +34 | +9 |
| CORR5 p50 (reported) | +2 | −3 | +8 |
| BRIDGE5 p95 (reported) | +219 | +7 | −11 |
| BRIDGE5 p50 (wall) | +175 | +79 | +5 |

The bridge step (`cube.cube_ms`) has a median of 21–25 ms (max 45–124) in BRIDGE5 and 19–25 ms in
BRIDGE5+CORR5; CORR5's is 0 ms. Every p50 delta is under +100 ms; BRIDGE5's p95 and wall deltas in
repeat 1, whose load rose from 9 to 42 across the block, exceed it. The tightened arms were not
timed: the bridge track had stopped. No rule applies latency to corrections.

## Predictions (§20.6)

| # | prediction | held? |
|---|---|---|
| P29 | BRIDGE5 association net +2 to +5 (point +3), every gain in R, no association loss; likeliest gains a07, a20, a26 | **Held**: +3, exactly a07, a20, a26 (all in R), no loss |
| P30 | K13 at the A5 gate: false fires on 2–5 of 15 research-dev unanswerables and 2–8 of 77 v0.7; K13 fires (~65%) | **Held**: 2 (K = 5) / 4 (K = 10) of 15, 5 of 77; K13 fired |
| P31 | tightened: 0–1 of 15 and 0–3 of 77; association net 0 to +2; K12 passes there (~10%) | **Held**: 0 of 15, 1 of 77, net +1; K12 failed |
| P32 | the bridge track passes dev (~25%) | Did not pass (stopped at K12 after K13's tightening) |
| P33 | BRIDGE5 loses 0–2 questions outside association over both splits (none ~65%); hit@1 unchanged everywhere | **Held**: no loss; rank 1 unchanged in every list (I5′) |
| P34 | funnel over R: gold key 12, judged 7; first key over the floor with a slot gold for 3–6; gold key inserted for 3–6; ≤ 1 gain with two slots | **Held**: 12, 7, 3, 3, 0 |
| P35 | K14 clean the first time | **Held** |
| P36 | BRIDGE5 p50 delta +20 to +90 ms (< +100 ~75%); CORR5 −10 to +10 ms | **Mostly held**: BRIDGE5 +49, +27 (in range), +12 pinned (below); all < +100. CORR5 +2, −3, +8 |
| P37 | CORR5: true records for 5–9 of 10, never c06; `win@5` 5/10 → 7–10/10 (point 9/10), gains only among c01, c03, c05, c07, c09; no loss; dev test passes (~55%) | **Held**: 7 true (c01, c02, c03, c05, c07, c08, c10), not c06; 9/10, gains c01, c03, c05, c07; no loss; passes. The likeliest failure named (τ) is not established for c04 and c09 |
| P38 | 0 `Confirmed` on salience pairs; `Suspect` on 3–7 of 10 pairs; false `Confirmed` 0–2 on research dev and 0–3 on v0.7, touching 0–2 questions per split; FS1 and FS2 hold (~85%) | **Partly**: 0 on salience pairs (held); `Suspect` on 6 / 5 / 3 pairs in CORR5's runs (held), 2 in one BRIDGE5+CORR5 run (outside); 1 false on research dev and 0 on v0.7 (held); it touches **3** research-dev questions (didn't hold) and 0 on v0.7; FS1 and FS2 hold |
| P39 | CORR5 adds 1–60 s to research-dev learning over A3's detector | **Held**: +10 to +21 s (CORR5), +7 to +29 s (BRIDGE5+CORR5) |
| P40 | BRIDGE5+CORR5 within ±1 of each arm alone | **Held**: association +2 vs +3, corrections +4 vs +4 |
| P41 | the association part of the dreaming rule (~15%) | **Not shown**, as the ~15% made likely: 3 improved, 0 worsened at the A5 gate; 1 at the gate in force |
| P42 | sealed, given a dev pass: bridges ~35%, corrections ~70% | Not tested here. Bridges: no dev pass. Corrections: the sealed run is the next stage |

The registered "likeliest single outcome" (CORR5 passes dev; BRIDGE5 stops at K13 or K12) is what
happened: BRIDGE5 tripped K13 and then stopped at K12 at the tightened gate.

## Freeze record (rule 7), 2026-11-30, before `~/sage-eval-sealed` is opened

- **Configuration:** CORR5 alone on its own arm, `--variant a5-corr` of
  `eval/research/cube-variants-a5.json` (`learn`/`remember`: `--cube --cube-corr a5`; `search`/`ask`:
  `--cube --cube-arm corr`), A0 as the reference; on the v0.7 test split the same flags through
  `--learn-arg` and `--search-arg`. BRIDGE5+CORR5 is not the sealed configuration: the bridge
  mechanism failed rules 3–4.
- **params_hash:** `f19d411e95325ef6` (reported by CORR5's searches and by `cube.index.bin` with
  detector v2).
- **Binary:** `/tmp/sage-a5-eval/bin/sage-cli`, sha256
  `2e4bc476ca71ae05ca2f764a776fe917b8482a3a9fcac065e81fe9a24875224a`, built from the tree of commit
  `57757963d8c912036140b4d2748ec4968e199f28` (this commit adds no source change).
- **The claim rule for the sealed run (§20.5 rule 7):** correction `win@5` net ≥ +1 on the research
  test split, and no category of the research test or the v0.7 test split loses a question; otherwise
  K11 (no claim, no retuning). False supersessions on the sealed splits are reported in aggregate and
  decide nothing.

## What is frozen, what is stopped

- **Frozen for the sealed test: CORR5** (record above). Its dev pass is post hoc: the detector was
  written after reading why R3's corrections failed on these very pairs. Only the sealed run can
  confirm it.
- **Stopped: the bridge track** (BRIDGE5 and BRIDGE5+CORR5). At the A5 gate it gained the predicted
  +3 but fired on 2 of 15 research-dev unanswerables (one a broken chain) and 5 of 77 v0.7 questions
  (K13); at the registered tightening it fired on none of 15 and 1 of 77 but kept 1 gain (K12). Per
  §20 no further amendment that changes a mechanism, a parameter or a rule follows in this round.
- **The dreaming claim is not shown.**
- **What the data say** about bridges, for whoever writes the next round: measuring the margin
  against the displaced hit is what let the three gold keys in (each beat its displaced hit by 1.3 to
  2.8 logits), and the same comparison is what let unanswerables in (u05 and u10 beat theirs by about
  1.6). 16 of the 19 hits displaced at K = 5 sit below −1.4 (all between −0.7 and −3.1), so
  ℓ_ref + 0.5 rarely binds (3 `below_margin` decisions at K = 5); in effect the gate became GB4's
  −1.6 floor plus the slot. The fallback to the next judged key never produced an insertion.

## Files

Git-ignored, in `/tmp/sage-a5-eval` (regenerable with the commands above): `res/*.json` (every run),
`uptime.log`, `logs/`, `reviews/*.json` (`sage cube review`), `det-{rd,v7,rdbc}/` (dream digests,
section hashes, searches after each dream), `keys-{rd,v7}.json`, `manifest.json`, `report.json`, and
the run scripts (`rd.sh`, `v7.sh`, `in.sh`, `det.sh`, `det2.sh`, `block{1,2,3}.sh`, `chain.sh`,
`mkmanifest.py`). The JSON files are also copied to `eval/research/results/cube-A5-*.json`
(git-ignored). Gold chunk ids: `cube-R3-gold-{rd,v7}.json`.
