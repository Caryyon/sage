# CORR8 with v0.8's two search fixes: the combined build on dev

The product branch `v0.8/corrections` now holds both:

- **the two search fixes** (R5 "P", `1c6e451` and `6f83a01`): of near duplicates from different
  sources, the newer edition is returned; a note's date is not embedded or indexed;
- **CORR8** (A8, `research/corrections-v3` up to `41b4fb7`): detector v4, the query-aware
  application, corrections on by default.

They were merged at `1b41dea`. CORR8 passed sealed2 **without** the fixes. This note checks the
combination **on the dev splits only**: every sealed split is spent for corrections, and none was
opened. It is not a pre-registered stage: nothing was decided on it except the stop rule below,
and nothing was tuned.

**Stop rule (set before the runs):** if the combined build loses any question against its own A0,
or adds any false supersession on DEV2, the merge doesn't ship. **Neither happened.**

## The interaction in the code

Detector v3/v4 (`src/corrections/v3.rs`, new on the research branch) read a source's title in three
places. The merge makes all three read the index title (`SourceRecord::index_title`), which never
holds a note's date. The note fix had already done this for detector v2, the concept index, the
lexical index and the reranker. The three places:

| where | what the title fed | effect for a note |
|---|---|---|
| `analyse_chunk` | keyed header numbers, the title cue, header texts, the chunk's terms | "Note from 2026-12-01" matched v3's **"from \<date\>" cue**, so every note had change evidence in its title. Now a note needs a cue of its own, in its sentence or heading, as a file does. A file's title keeps its cue. |
| `passage` | the sentence passages embedded for (j) and kept as the statement vectors that Q2 compares with the query | note passages are embedded without the date, so (j)'s cosines and Q2's vectors change |
| `source_max_year` | the past veto's years ("in 2025 …") | an old note's date is no longer a year |

Test: `corrections::tests_v4::a_notes_date_is_no_from_date_cue_no_past_year_and_not_in_its_passages`.
It fails on both assertions with the stored title.

## What was run

- **Binary:** `CARGO_TARGET_DIR=/tmp/sage-build-r5i cargo build --release --locked --features bundled-models --bin sage-cli`
  at `1b41dea`. `sage 0.8.0-dev`, 230,978,640 bytes, sha256
  `d08b7ed81f2111814183e184e0313c6232b34c52348b6c97bc46662f6e327840`, copied to
  `/tmp/sage-r5i-eval/bin/sage-cli`.
  - The follow-up commits add one `#[allow]` attribute in `v3.rs` and docs. The binary built
    after them is a different file (sha256 `9ffac788…`, 230,979,136 bytes). Its DEV2 and
    research-dev default runs (`head-*.json`) equal the merge binary's: 0 of 198 and 0 of 182
    lists differ, every hit field.
- **Harnesses:** the worktree's own, unchanged: `eval/research2/run_eval2.py` (DEV2),
  `eval/research/run_research_eval.py` (research dev) and `eval/run_eval.py` (v0.7 dev).
  - All ran with `--no-model-cache`.
  - Sandboxes were `/tmp/sage-r5i-*`. The research-dev and v0.7-dev harnesses hard-code their
    sandbox prefix, so `scripts/harness.py` replaces only that prefix, as R5's did.
  - The runs went one at a time, on 2026-12-01 from 17:18 CST, with the real local date and no
    `TZ` pinning. Since the note fix, the date no longer reaches anything search or corrections
    read.
- **Arms:**
  - A0 = `eval/research/corrections-off.toml`;
  - **CORR8 = the default** (no config file);
  - CORR5 = `eval/research/corrections-on.toml` (detector v2);
  - CORR8-v4cfg = `eval/research2/corrections-v4.toml`.

  The DEV2 arms use `--reference` = the combined A0.
- **Afterwards:**
  - read-only listings (`sage dream --list --json`) of every kept store; the store's sha256 was
    the same before and after;
  - one `sage dream --json` on a copy of the DEV2 and the research-dev CORR8 stores
    (`lists/dream-*.json`, `.txt`).
- **Machine:** shared. `cargo test` ran alongside the first DEV2 runs, and the 1-minute load was
  3–33. Latency numbers are reported, not compared.
- **Analysis:** `scripts/analyze.py` writes `accounting.txt`, list by list. `scripts/dev2_metrics.py`
  and `scripts/rd_metrics.py` use A8's helpers. `eval/research2/corrections_v4_dev.py` wrote
  `report.json`; its "frozen" block compares against the pre-fix references, so it differs by
  design.

### The frozen references for the combined build

| run of the combined build | reference | lists that differ (every hit field) |
|---|---|---|
| DEV2 A0 | R5's post-fix A0 (`/tmp/sage-r5p-results/dev2-A0-after.json`, binary `6f83a01`) | **0 of 198** |
| DEV2 CORR5 | R5's post-fix CORR5 (`dev2-CORR5-after.json`) | **0 of 198** |
| DEV2 default | DEV2 `corrections-v4.toml` | **0 of 198**; records identical |
| research dev A0 | R5's `rd-off-after.json` | **0 of 182** |
| research dev CORR5 | R5's `rd-on-after.json` | **0 of 182** (8 `Confirmed`, as R5) |
| v0.7 dev A0 / CORR5 / default | A8's `v7-A0`, `v7-CORR5`, `v7-CORR8` | **0 of 77** each |

So with corrections off or on detector v2, the merge changes nothing that the fixes hadn't. The
default is exactly `corrections-v4.toml`, with detector 4, the query-aware application and
`params_hash` **`c66b924fc88f790d`**.

**I3 and I4** hold against the combined A0, with 0 violations on all three splits: every CORR8 list
is a reorder of A0's, with A0's confidence, and a list with confidence `none` is A0's exactly.

## (a) Against the frozen CORR8 runs (`results/corrections-v4/`, binary `c988e13f…`)

Every differing list is explained the same way. Either the two builds' A0 lists differ (the fixes
acting on plain retrieval), or a record changed.

### DEV2: 132 of 198 lists differ

| class | lists | explanation |
|---|---:|---|
| corrections leave the list as A0's in both builds; the A0 lists differ | 114 | the fixes in plain retrieval. Fix 1 alone: 2 (c12@5, s11@5). Fix 2 alone: 108. Both: 4 (a04@10, ts1@10, x09@10, x14@10). Attributed through R5's fix-1-only run (`dev2-A0-nd`). |
| corrections act in both builds, with the same transformation of A0 (same moves, same marks) | 12 | c01, c07, c13 and u01 at both K: note scores or order (fix 2). c12@10, c15@5, c15@10 and s11@10: 2027 market-guide passages in place of 2026 ones (fix 1). |
| corrections act only in the frozen build | 6 | c05@5, c05@10, u03@5, u03@10, c10@5, c10@10. Explained below. |

- **c05 and u03 (fix 1).** The 2027 price list's record (30 ← 109, £4.20 → £4.60, the "from
  \<date\>" cue in the **file's** title) is still `Confirmed`. But the 2026 passage it marks is no
  longer returned: fix 1 returns the 2027 passage in its place. c05 is now **won by plain search**
  (1/-), in A0 and CORR8 alike. In the frozen build it was -/1 with the stale passage marked: not
  a win.
- **c10 (fix 2, through the detector).** The true record 23 ← 130 ("the choir now has 44
  singers", number 38 → 44, a note) is gone. It was found at cosine 0.772 with "Note from
  2026-12-01" in the note's sentence passage. Without the date it is below the 0.75 threshold,
  and it is not even a `Suspect` record in a dream. R5 saw the same pair leave CORR5 for the same
  reason. **No metric of c10 moves except its mark**: the note is at rank 1 above the stale
  passage in A0 already (1/2, a win either way).

Per question against the frozen CORR8: `win@5` 8 → **10** (+c05, +c12, both fix 1). The other
changes are fix 2's own, the same as in A0 (R5):

- a24's anchor leaves the top 5;
- u06 is no longer abstained on;
- o05 loses rank 1 (reported, not a loss metric).

The stale passage is marked for c05 and c10 no longer. No trap or still-true metric moves.

### Research dev: 76 of 182 lists differ

- **72 lists:** corrections leave the list as A0's in both builds, and the A0 lists differ. That is
  the note fix: the frozen runs carry the date 2026-11-30, and fix 1 changes no research-dev list
  (R5's `rd-off-before` = `rd-off-nd`, 182 of 182).
- **4 lists** (rd-c03 and rd-c07 at both K): corrections act in both builds, with the same
  transformation of A0; the notes' scores changed.
- Every one of the 76 has a note hit.

The question-level changes against the frozen CORR8 are exactly the fix's A0 changes. These are
all gains:

- rd-a24, all hops in the top 5;
- rd-p09, salience, against the 2026-11-30 references;
- rd-u13, now abstained on;
- rd-o06, rank 2 → 1 (reported).

### v0.7 dev: 0 of 77 lists differ

There are no notes and no records, and the lists are the same in A0, CORR5 and CORR8.

## (b) Against A0 of the combined build

| | DEV2 | research dev | v0.7 dev |
|---|---|---|---|
| correction `win@5` A0 → CORR8 | **7 → 10 of 16**: +3/−0 (c01, c13, c15), p 0.25 | **5 → 9 of 10**: +4/−0 (rd-c01, rd-c03, rd-c05, rd-c07), p 0.125 | – |
| `win@10` | 7 → 10, the same three | 5 → 9, the same four | – |
| false supersessions (traps), K = 5 / 10 | **0 / 0** | – | – |
| trap `orig_above_trap` flips | **0** | – | – |
| still-true `hit@1` | **11 → 11 of 12**; retention **11/11**; 0 marked | – | – |
| lost questions (§21.8's 15 metrics at K = 5 and 10; research dev and v0.7 dev §18.8's) | **0** | **0** | **0** |
| lists CORR8 changes | 12: 7 reordered, 5 marked only | 15: 9 reordered, 6 marked only | 0 |

These are the same wins as without the fixes, against each build's own A0. The frozen build had
DEV2 5 → 8 and research dev 5 → 9. The two extra DEV2 wins over the frozen CORR8 (c05, c12) are
plain retrieval's, from fix 1, so they don't count against A0.

The **DEV2 lists CORR8 changes**:

- c01, c13 and c15 at both K: wins. The newer passage moves directly above the stale one, which is
  marked.
- c07 at both K: the stale passage at rank 2 is marked; the order is kept, because the note is
  already first.
- u01 at both K: the runbook passage at rank 3 carries c13's true mark; the order is kept (A8 saw
  the same).
- c12@10: the bins page at rank 8 carries c15's mark, and the garden-waste notice moves above it.
- s11@10: the same mark at rank 8, with the order kept.

The **research-dev lists** are the frozen build's 15, with the same marks: rd-c01, rd-c03, rd-c05,
rd-c07, rd-c08 and rd-c10 at both K, rd-a14 at both K and rd-s08@10.

**Latency** (CLI `elapsed_ms`, p50/p95, one run each, under load):

- DEV2 `search -n 5`: A0 113/141 ms, CORR8 108/163 ms, CORR8-v4cfg 107/133 ms;
- research dev: A0 114/144 ms, CORR8 118/159 ms.

## Records

| split | frozen CORR8 | combined CORR8 | difference |
|---|---|---|---|
| DEV2 | 7 `Confirmed`, all true | **6**, all true | the c10 note record (23 ← 130) is gone (cosine) |
| research dev | 7 `Confirmed`, 6 true, 1 false | **6**, all true | **the false birthday record (145 ← 146) is gone** |
| v0.7 dev | 0 | 0 | – |

Cosines of the records that remain:

- **Notes** move by −0.025 to +0.004. On DEV2:
  - c07 (34 ← 102): 0.776 → **0.757**, now 0.007 above the threshold;
  - c13 (47 ← 120): 0.844 → 0.819;
  - c01 (42 ← 115): 0.849 → 0.853.
- On research dev:
  - rd-c03 (124 ← 147): 0.828 → 0.815;
  - rd-c07 (72 ← 165): 0.800 → 0.803.
- **Files** are unchanged.

Cosines of the two records that are gone (measured afterwards with the merged build's own
`v3::passage` and the bundled embedder, which reproduce every recorded cosine above to four
decimals; see "Verification" below):

- c10 (23 ← 130): 0.772 → **0.730**, under the 0.75 threshold;
- the false birthday pair (145 ← 146): 0.795 → **0.729**. The date in both notes' passages lifted
  it over 0.75 as well as giving it its cue, so it would fail (j) even with a cue of its own.

A dream adds the same two `Suspect` records as A8's (72 → 119 and 94 → 133, which never act) and no
`Confirmed` one.

**The note title's "from \<date\>" cue, on dev.** It was the evidence of exactly one record, the
false research-dev birthday pair. Every true note record has a cue in its own sentence. In DEV2's
plan, all 8 note corrections carry a sentence cue; the 4 corrections without a cue are files (a
status page, two editions, a poster).

So the note fix:

- removes A8's one false record (FS1, "no salience pair has a record", now holds);
- costs one true record that acted on no question.

## Could the interaction weaken what sealed2 showed?

Sealed2 ran CORR8 with notes titled "Note from 2026-12-01" in everything the detector read. It is
spent, so none of this can be checked.

- **`win@5` net ≥ +3 (sealed: +4, one question of slack): plausibly, yes.** Two routes:
  - *Cosine.* Without the date, the cosines of pairs with a note move by −0.066 to +0.004 on dev:
    −0.025 to +0.004 for the records that remain, −0.042 for c10 (0.772 → 0.730, below 0.75) and
    −0.066 for the false birthday pair (two notes). A sealed win carried by a note–file record at
    a cosine below about 0.79 could be lost the same way (higher for two notes).
  - *The net against A0.* Fix 1 lets A0 win newer-edition corrections too (DEV2 c05 and c12). If
    one of sealed2's 4 wins was an edition, the net would shrink, though CORR8's own wins wouldn't.
  - *The title cue* is unlikely to matter for true corrections: by the shared plan, note
    corrections carry a sentence cue, as all 8 on DEV2 do.
  - *Q2's statement vectors* changed with the passages; on dev every targeting decision is the
    same.
- **False supersessions ≤ 1 (sealed: 0): not plausibly weakened by the cue.** Removing the title
  cue only removes evidence; on dev it removed the one false record. The cosine shift could in
  principle lift a cued trap pair over 0.75. None did on dev: the combined records are a subset of
  the frozen ones.
- **No lost question (sealed: 0).** The interaction acts only through records, and on dev it
  changed no question against A0. The fixes' own effects on plain retrieval hit both arms alike.
  They were accepted in R5: −a24, −u06 and −o05 (rank 1) on DEV2, +rd-a24, +rd-u13 and +rd-o06 on
  research dev.
- **Still-true and traps.** The application is unchanged. Dev is unchanged: still-true 11/11
  retained and none marked; no trap flips.

**Bottom line.** On dev, the combination keeps every CORR8 win against its own A0, adds no false
supersession, loses no question, and drops A8's one false record. It costs one true record whose
question plain search already wins. Its sealed evidence is CORR8's alone. The one property the
interaction could plausibly weaken, the size of the `win@5` gain, can't be measured again.

## Verification (afterwards, independent)

A second pass over the merged branch, on the dev splits only (`verify/`; nothing sealed was read).

- **Build.** A fresh `CARGO_TARGET_DIR` at `61b9181` gives the final-commit binary byte for byte
  (sha256 `9ffac788…`).
- **Selectors.** `sage status --json`: the default and `corrections-v4.toml` are detector 4,
  query-aware, `c66b924fc88f790d`; `corrections-on.toml` is detector 2, `f19d411e95325ef6`;
  `corrections-v3.toml` (and its static variant) detector 3, `087aed84bd9cfaed`. Detector v2 on
  DEV2 and research dev reproduces R5's post-fix CORR5 runs, 198 of 198 and 182 of 182 (8
  `Confirmed` on research dev). Detector v3 runs (7 records on DEV2), with A6's known x01 trap
  supersession.
- **Runs.** The same three harnesses, unchanged, with kept sandboxes; then an own search pass over
  each kept store (`verify/scripts/fullsearch.py`: every question at each K, the CLI's full JSON
  with full chunk texts; store files hashed before and after: unchanged). The harness lists equal
  the merge's runs on every stored field (198, 182, 77 of each), and A0 equals R5's post-fix A0.
- **Own scoring** (`verify/scripts/compare.py`, its own span matching on full texts; it agrees with
  the harness's flags on every DEV2 question):
  - DEV2: `win@5` and `win@10` 7 → 10 of 16 (+c01, +c13, +c15; −0); 0 false supersessions at
    K = 5 and 10 (no trap original marked, no rank flip, no hit marked by a trap passage);
    still-true `hit@1` 11 → 11 of 12, retention 11 of 11, none marked; no lost question on the 15
    rows; 12 lists changed (7 reordered, 5 marked only).
  - Research dev: 5 → 9 of 10 (+rd-c01, +rd-c03, +rd-c05, +rd-c07); no lost question on the 16
    rows; 15 lists changed.
  - v0.7 dev: CORR8 = A0, 77 of 77; no record.
  - I3 and I4: no violation on any split.
- **Frozen CORR8 with full texts.** The frozen binary (`c988e13f…`) re-run on DEV2 on 2026-12-01,
  the frozen runs' date, reproduces both committed frozen runs on every stored field (198 of 198).
  With full texts the accounting above holds as stated: 114 lists differ only through A0, 12 have
  the same transformation (same moves, same marked passage and sentences), 6 lose their mark (c05,
  u03, c10).
- **Date independence.** CORR8 run with local date 2026-12-02 (`TZ=Pacific/Kiritimati`) gives the
  same lists as on 2026-12-01 (198 and 182 of each; full texts, scores, marks), and the same
  records; only the shown note date differs.
- **The fixes, directly.** Two edition files learned one after the other: search returns only the
  newer one's passage (with corrections off too); relearning the older file makes it the newer
  memory. A remembered note's stored title is "Note"; no store file holds the date; a search for
  the date matches no note; the shown title follows the local date.
- **Cosines.** A probe calling the merged build's `v3::passage` with the bundled embedder
  (`verify/scripts/cosprobe.rs`) reproduces every recorded cosine above to four decimals, before
  and after the fix, and gives those of the two lost records (see "Records").
- **The birthday pair with a cue of its own.** "Mum's birthday is now on 23 March" (and four other
  cued wordings) is not recorded against "Aunt Hester's birthday is on 9 March.", in a copy of the
  research-dev store or on its own: cosine 0.71–0.73. "Hester's birthday is now on 23 March" is
  (0.829).
- **Dreams.** The same digests as above on copies of both CORR8 stores.
- **Tests.** `scripts/check-hermetic.sh`: 864 passed, 0 failed, loopback-only, nothing written.
  `cargo test --no-fail-fast --features cube`: 907 passed, 0 failed.

## Files

`results/corrections-v4-combined/`:

- the 10 runs (`dev2-*.json`, `rd-*.json`, `v7-*.json`), and the two runs of the final binary
  (`head-*.json`);
- the listings and dreams (`lists/`);
- `accounting.txt` and `report.json`;
- the scripts (`scripts/`);
- the logs (`logs/`): the runs (`runs.txt`, `all.txt`, `head.txt`), the build, the tests
  (`tests.txt`) and the hermetic suite.
- the verification's scripts and text outputs (`verify/`; its full-text JSON stayed in `/tmp`).

Meta fields keep their `/tmp` paths.
