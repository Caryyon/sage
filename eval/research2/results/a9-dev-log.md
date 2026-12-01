# Amendment A9: development log

The log §A9.2 asks for: every smoke test, D0 run, probe and full iteration, numbered in the order it
was run, none left out. Development reads research dev (`eval/research/dev`) and v0.7 dev
(`eval/dev`) only. DEV2 is closed (its only use is the name check's quiet grep, hit or no hit), and
nothing under `~/sage-eval-sealed` is touched. The registration is
[`docs/research/amendment-A9-llm-dream-v2.md`](../../../docs/research/amendment-A9-llm-dream-v2.md).

Budget: D0 at most 2 (not freezable); probes at most 20 configurations; full iterations at most 6
(I1 and I2 are `a9-p1` with qwen2.5:14b and with qwen3:14b).

Common to every entry unless it says otherwise: Ollama 0.21.0 at `http://localhost:11434`;
temperature 0, seed 20261201, `num_ctx` 8192, one call at a time; the date pin (every note dated
2026-12-01); the device is the RTX 4070 Ti (12 GB). Model digests: qwen2.5:14b
`7cdf5a0187d5c58cc5d369b255592f7841d1c4696d45a8c8a9489440385b22f6`, qwen3:14b
`bdbd181c33f2ed1b31c972991882db3cf4d192569092138a7d29e973cd9debe8` (thinking off: `think: false`),
qwen2.5:7b `845dbda0ea48ed749caafd9e6037047aa19acfcfd82e704d7ca97d631a0b697e`.

## 0. The first prompt set, `a9-p1` (written fresh; committed with the code)

`eval/research2/a9-prompts/a9-p1.json`, sha256 `26069dcdbd05a28fcef1629907862b9cc2adc8b62c6055f6572fa2b5d5f60b57`.
Examples as earlier chat turns; JSON schemas as Ollama's `format`; `num_predict` generation 200,
verification 16, LLMQ 64. Generation: 8 examples (5 with a statement: same full name; first name
and full name; a surname with a title; a nickname one passage ties to the name; a role one passage
ties to the name. 3 without: two people sharing a first name; unrelated passages; the same thing
with nothing new). Verification: 4 (2 supported, 2 not). LLMQ: 4 (2 with a query, 2 without). The
check (`a9_prompt_check.py`), including the name check:

```
prompt set a9-p1  sha256 26069dcdbd05a28fcef1629907862b9cc2adc8b62c6055f6572fa2b5d5f60b57  (eval/research2/a9-prompts/a9-p1.json)

generation:
  [ok] 4-8 examples: 8
  [ok] positives >= negatives: 5 positive, 3 negative
  [ok] example passages <= 300 chars: over: []
  [ok] system + examples <= 6000 chars: 4071
  [ok] num_predict <= 256: 200
  [ok] no word naming an evaluation, split, question or answer: []
  [ok] fields: two mentions, then the decision, then the statement (last): ['mention_a', 'mention_b', 'same', 'statement']
    - + same full name in both
    - + a first name in one, the full name in the other
    - - two people who share a first name
    - + a surname with a title, against the full name
    - - passages about unrelated things
    - + a nickname that one passage ties to the full name
    - - the same thing, but B already says everything A says
    - + a role that one passage ties to a name

verification:
  [ok] 3-6 examples: 4
  [ok] positives >= negatives: 2 positive, 2 negative
  [ok] example passages <= 300 chars: over: []
  [ok] system + examples <= 6000 chars: 1724
  [ok] num_predict <= 48: 16
  [ok] no word naming an evaluation, split, question or answer: []
  [ok] fields: optional reason, then the decision (last): ['supported']
    - + supported through a first name and the full name
    - - adds a fact neither passage states
    - + supported through a role the passage ties to a name
    - - joins two different people

llmq:
  [ok] 3-6 examples: 4
  [ok] positives >= negatives: 2 positive, 2 negative
  [ok] example passages <= 300 chars: over: []
  [ok] system + examples <= 6000 chars: 1819
  [ok] num_predict <= 96: 64
  [ok] no word naming an evaluation, split, question or answer: []
  [ok] fields: the entity, then the query (last): ['entity', 'query']
    - + a role the passages tie to a name; the fact asked for is missing
    - - the passages already give the fact
    - + a first name in the search; the passages give the full name but not the fact
    - - nothing in the passages is what the search is about

name check (grep -rqiw over eval/research2/dev, eval/research/dev, eval/dev, docs/research, README.md, eval/research2/README.md; only hit / no hit):
  Aberdour: no hit
  Allotment: hit (common word, allowed)
  Allotments: hit (common word, allowed)
  Ambrose: no hit
  Appointments: hit (common word, allowed)
  April: hit (common word, allowed)
  Ashgrove: no hit
  August: hit (common word, allowed)
  Beaky: no hit
  Bins: hit (common word, allowed)
  Boat: hit (common word, allowed)
  Book: hit (common word, allowed)
  Bread: hit (common word, allowed)
  Brimley: no hit
  Calendar: hit (common word, allowed)
  Car: hit (common word, allowed)
  Chair: hit (common word, allowed)
  Choir: hit (common word, allowed)
  Club: hit (common word, allowed)
  Coast: hit (common word, allowed)
  Committee: hit (common word, allowed)
  Concerts: hit (common word, allowed)
  Contacts: hit (common word, allowed)
  Corisande: no hit
  Cousins: no hit (common word, allowed)
  Drivers: hit (common word, allowed)
  Family: hit (common word, allowed)
  Ferelith: no hit
  Flu: hit (common word, allowed)
  Friday: hit (common word, allowed)
  Gallowglass: no hit
  Garden: hit (common word, allowed)
  General: hit (common word, allowed)
  Gwenllian: no hit
  Health: hit (common word, allowed)
  Hosts: hit (common word, allowed)
  House: hit (common word, allowed)
  Ilori: no hit
  Insurance: hit (common word, allowed)
  Isidore: no hit
  Jory: no hit
  June: hit (common word, allowed)
  Kitchen: hit (common word, allowed)
  Lucan: no hit
  Mabbott: no hit
  March: hit (common word, allowed)
  May: hit (common word, allowed)
  Meetings: hit (common word, allowed)
  Members: hit (common word, allowed)
  Minutes: hit (common word, allowed)
  Monday: hit (common word, allowed)
  Morrow: no hit
  Mr: hit (common word, allowed)
  Neighbours: hit (common word, allowed)
  Newsletter: hit (common word, allowed)
  October: hit (common word, allowed)
  Officers: no hit (common word, allowed)
  Oswin: no hit
  Parish: no hit (common word, allowed)
  Parking: hit (common word, allowed)
  Pellow: no hit
  Permits: hit (common word, allowed)
  Perpetua: no hit
  Pilbeam: no hit
  Plots: hit (common word, allowed)
  Pockridge: no hit
  Prove: hit (common word, allowed)
  Prune: hit (common word, allowed)
  Quabbin: no hit
  Quennell: no hit
  Recipes: hit (common word, allowed)
  Repairs: hit (common word, allowed)
  Results: hit (common word, allowed)
  Roast: no hit (common word, allowed)
  Roses: no hit (common word, allowed)
  Rota: hit (common word, allowed)
  Row: hit (common word, allowed)
  Running: hit (common word, allowed)
  Sallowmere: no hit
  Saturday: hit (common word, allowed)
  Secretary: hit (common word, allowed)
  Society: hit (common word, allowed)
  Soups: no hit (common word, allowed)
  Spring: hit (common word, allowed)
  Sproule: no hit
  Staff: hit (common word, allowed)
  Strachan: no hit
  Street: hit (common word, allowed)
  Tenants: no hit (common word, allowed)
  Thaddeus: no hit
  The: hit (common word, allowed)
  Thursday: hit (common word, allowed)
  Trades: no hit (common word, allowed)
  Treasurer: hit (common word, allowed)
  Treharne: no hit
  Tullidge: no hit
  Vell: no hit
  Village: hit (common word, allowed)
  Volunteer: hit (common word, allowed)
  Volunteers: hit (common word, allowed)
  Wednesday: hit (common word, allowed)
  Wexcombe: no hit
  What: hit (common word, allowed)
  When: hit (common word, allowed)
  Which: hit (common word, allowed)
  Wilhelmina: no hit
  Works: hit (common word, allowed)
  Workshop: hit (common word, allowed)
  ok: no name of the examples occurs

result: PASS
```

An earlier draft of `a9-p1` (never run) used the names Ottilie Brandreth, Nell Aberdour, Nell
Fairweather, Fennick Row, Strachan-Oduya and Ambrose Penhallow; the name check hit on Brandreth,
Fairweather, Fennick, Nell, Oduya, Ottilie and Penhallow (only hit or no hit was read), and they were
replaced by Ferelith Quabbin, Gwenllian Aberdour, Gwenllian Sproule, Pockridge Row, Strachan-Ilori and
Ambrose Tullidge. "Hosts" was added to the common words.

## Smoke tests (outside the budget; a 6-chunk store of text written for the test, not eval data)

- **S1** 2026-12-01 12:17, qwen2.5:14b, `a9-p1`, binary sha256 `ffed9dbc…f05e4`: 2 candidate
  pairs (dense; no concept group in 6 chunks), 2 generation + 2 verification calls, 2 kept, every
  reply a schema-shaped JSON object with the keys in the schema's order; GPU at the first and the last
  call (10.86 GB, all in VRAM); 94 s (the first call loaded the model, 90 s); a second dream made 0
  calls and wrote the same `set_hash`; `knowledge.bin` unchanged; an LLMQ search proposed
  "Thornpike Software office" (`no_slot`), another was gated; `a9_probe.py rebuild` rebuilt 4 of 4
  requests byte for byte.
- **S2** 2026-12-01 12:20, qwen3:14b (`think: false` in every request), `a9-p1`, same store: 2
  pairs, 4 calls, 1 kept and 1 rejected, no reply with thinking content; GPU (10.80 GB, all in
  VRAM); 87 s (load 84 s); `rebuild` 4 of 4 byte for byte.

## The shared A0 (binary `ffed9dbc…f05e4`, code `9062517`; no LLM call)

- `rd-A0` 12:26–12:29 (research dev, K = 5 and 10, sandbox kept: `/tmp/sage-r5d-rd-fact4pxb`): its 182 lists equal
  A7's research-dev A0 (`488d4aba…aa1a`, learned 2026-12-01) in sources, chunk ids, order, scores, relevance and text.
  Association `all_hops@5` 2 of 26 (a15, a17); 8 association questions have plain confidence `none` (gated).
- `v7-A0` 12:29–12:30 (v0.7 dev, K = 5, sandbox kept): 77 of 77 lists equal A5's reference
  (`dev-v07-20261129-204505.json`) in sources, text and scores.
- Every run below is compared with these two.

## D0 (diagnostic, outside the budget, never frozen)

- **D0-1** 2026-12-01 12:31–12:39 (`2026-12-01 12:30:52` → `2026-12-01 12:38:59`), qwen2.5:14b, **A7's registered prompt set** (sha256
  `b6b2005a…3fb7c`, no `--infer-prompts`), one research-dev dream with `--infer-no-store` in a copy of the research-dev
  A0 sandbox (`/tmp/sage-r5d-d0-D0-qwen2.5-14b`). GPU at the first and the last call (10.86 GB, all in VRAM);
  `knowledge.bin` unchanged. 573 pairs, 809 calls (573 + 236 verifications),
  417,347 prompt / 11,642 generated tokens, 7.9 min of LLM time.
  - Outcomes: none 307, **kept 219**, c4_fail 20, rejected 17, c3_fail 9, unparsed 1.
    `NONE` on 307 of 573 pairs (54%); A7's qwen2.5:7b answered `NONE` to 573 of 573 here.
  - Research-dev gold pairs among the candidates (14): kept 10 (a02, a05, a07, a08, a09, a15, a22, a23, a24, a26;
    a22's is a garbled sentence about another booking), c3_fail a04, c4_fail a18, rejected a14 and a19, `NONE` a25.
  - Reading: with A7's own prompts the 14B model writes statements for 46% of the pairs; the 7B model's 0% was mostly
    the model. (P9.1 predicted the opposite.)
- **D0-2** 2026-12-01 13:42–13:52, qwen3:14b with `think: false`, A7's registered prompt set, the same set-up as D0-1.
  GPU at the first and the last call (10.80 GB, all in VRAM); `knowledge.bin` unchanged. 573 pairs, 908 calls (573 +
  335 verifications), 476,556 prompt / 19,290 generated tokens, 10.5 min of LLM time.
  - Outcomes: none 211 (37%), **kept 330**, c3_fail 21, c4_fail 6, rejected 5.
  - All 15 research-dev gold pairs among the candidates kept (a02, a04, a05, a07, a08, a09, a14, a15, a18, a19, a22,
    a23, a24, a25, a26).
  - Reading: with A7's own prompts both 14B models write statements; qwen3:14b more often, and its verification
    rejects almost nothing (5 of 335).

## I1: `a9-p1` × qwen2.5:14b, gate `a5` (full iteration)

2026-12-01 12:39–13:42. Prompt set `a9-p1` (sha256 `26069dcd…5f60b57`), committed with the code (`9062517`) before
the run. What changed: nothing (the registered first iteration). Every record shows qwen2.5:14b fully in VRAM
(10.86 GB); no run crossed midnight; no `llm_error`.

- `I1-rd-DREAM2`: 12:39–13:12, 33.0 min, load 25→54, model devices ['gpu'] (valid True), crossed midnight False
- `I1-rd-LLMQ2`: 13:12–13:27, 15.1 min, load 54→44, model devices ['gpu'] (valid True), crossed midnight False
- `I1-v7-DREAM2`: 13:27–13:39, 12.5 min, load 44→25, model devices ['gpu', 'gpu'] (valid True), crossed midnight False
- `I1-v7-LLMQ2`: 13:39–13:41, 2.2 min, load 25→13, model devices ['gpu', 'gpu'] (valid True), crossed midnight False

**DREAM2** (meets the gate: **False**)
- research dev association all_hops@5: wins ['rd-a26'], losses [], net **1** (McNemar p 1.0); @10: wins ['rd-a04', 'rd-a14', 'rd-a25', 'rd-a26'], losses [], net 4
- lost questions: research dev none; v0.7 dev none
- false inserts: research-dev unanswerables ['rd-u09']; v0.7 dev ['dev-027']
- rd K=5: inserted 14 ['rd-a01', 'rd-a11', 'rd-a12', 'rd-a16', 'rd-a19', 'rd-a20', 'rd-a23', 'rd-a26', 'rd-c06', 'rd-c10', 'rd-d04', 'rd-d07', 'rd-d10', 'rd-u09']; noted 20; strict false inserts ['rd-a01', 'rd-a11', 'rd-a12', 'rd-a16', 'rd-a19', 'rd-a20', 'rd-a23', 'rd-c06', 'rd-c10', 'rd-d04', 'rd-d07', 'rd-d10', 'rd-u09']; inference {'inserted': 14, 'gated': 29, 'below_margin': 1, 'noted': 20, 'below_floor': 9, 'no_slot': 9, 'none_eligible': 9}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- rd K=10: inserted 16 ['rd-a04', 'rd-a11', 'rd-a12', 'rd-a14', 'rd-a16', 'rd-a18', 'rd-a25', 'rd-a26', 'rd-c06', 'rd-p10', 'rd-d03', 'rd-d04', 'rd-d07', 'rd-d10', 'rd-u03', 'rd-u09']; noted 28; strict false inserts ['rd-a11', 'rd-a12', 'rd-a16', 'rd-a18', 'rd-c06', 'rd-p10', 'rd-d03', 'rd-d04', 'rd-d07', 'rd-d10', 'rd-u03', 'rd-u09']; inference {'noted': 28, 'gated': 29, 'inserted': 16, 'below_floor': 11, 'none_eligible': 5, 'no_slot': 2}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- rd dream: candidates 573, calls {'cached_pairs': 0, 'generate': 573, 'pairs_read': 573, 'total': 772, 'verify': 199}, outcomes {'c3_fail': 15, 'c4_fail': 6, 'kept': 181, 'no_statement': 17, 'none': 335, 'rejected': 18, 'unparsed': 1, 'verify_unparsed': 0}, tokens {'generated': 22291, 'prompt': 973015}, seconds {'embed': 9.477, 'llm': 1298.318, 'total': 1360.74211773}, device first/last gpu/gpu
- v7 K=5: inserted 6 ['dev-013', 'dev-027', 'dev-042', 'dev-043', 'dev-053', 'dev-054']; noted 7; strict false inserts ['dev-013', 'dev-027', 'dev-042', 'dev-043', 'dev-053', 'dev-054']; inference {'below_margin': 7, 'none_eligible': 42, 'below_floor': 5, 'inserted': 6, 'noted': 7, 'no_slot': 5, 'gated': 5}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- v7 dream: candidates 373, calls {'cached_pairs': 0, 'generate': 373, 'pairs_read': 373, 'total': 437, 'verify': 64}, outcomes {'c3_fail': 1, 'c4_fail': 7, 'kept': 62, 'no_statement': 14, 'none': 287, 'rejected': 2, 'unparsed': 0, 'verify_unparsed': 0}, tokens {'generated': 10449, 'prompt': 591951}, seconds {'embed': 3.541, 'llm': 626.288, 'total': 649.961315105}, device first/last gpu/gpu
- K14: research dev 'before' vs A0: 0 lists differ of 182
- research dev kept 181; precision {"audited": 40, "S": 35, "precision": 0.875, "labels": {"S": 35, "U-other": 3, "U-fact": 2}, "flags": {"T": 2, "X": 1}}

**LLMQ2** (meets the gate: **False**)
- research dev association all_hops@5: wins ['rd-a07', 'rd-a20'], losses [], net **2** (McNemar p 0.5); @10: wins ['rd-a14'], losses [], net 1
- lost questions: research dev none; v0.7 dev none
- false inserts: research-dev unanswerables ['rd-u05', 'rd-u06', 'rd-u10']; v0.7 dev ['dev-010', 'dev-021', 'dev-028', 'dev-034', 'dev-040', 'dev-049', 'dev-062', 'dev-066', 'dev-070', 'dev-071']
- rd K=5: inserted 14 ['rd-a01', 'rd-a07', 'rd-a11', 'rd-a12', 'rd-a15', 'rd-a19', 'rd-a20', 'rd-a23', 'rd-c01', 'rd-c10', 'rd-d04', 'rd-u05', 'rd-u06', 'rd-u10']; noted 0; strict false inserts ['rd-a01', 'rd-a11', 'rd-a12', 'rd-a15', 'rd-a19', 'rd-a23', 'rd-c01', 'rd-c10', 'rd-d04', 'rd-u05', 'rd-u06', 'rd-u10']; inference {}; llmq {'inserted': 14, 'gated': 29, 'none': 18, 'below_floor': 19, 'no_slot': 5, 'no_new_hits': 2, 'q2_none': 3, 'below_margin': 1}; follow-ups 44 of 62 calls; llm errors []
- rd K=10: inserted 14 ['rd-a01', 'rd-a11', 'rd-a12', 'rd-a14', 'rd-a15', 'rd-a17', 'rd-a19', 'rd-a20', 'rd-a24', 'rd-c10', 'rd-d04', 'rd-d08', 'rd-u06', 'rd-u10']; noted 0; strict false inserts ['rd-a01', 'rd-a11', 'rd-a12', 'rd-a15', 'rd-a17', 'rd-a19', 'rd-a24', 'rd-c10', 'rd-d04', 'rd-d08', 'rd-u06', 'rd-u10']; inference {}; llmq {'inserted': 14, 'gated': 29, 'none': 18, 'below_floor': 23, 'q2_none': 3, 'no_new_hits': 4}; follow-ups 44 of 62 calls; llm errors []
- rd LLMQ costs: {"5": {"calls": 62, "ms_p50": 1304, "ms_p95": 2204, "ms_total": 88618, "prompt_tokens": 61062, "generated_tokens": 894}, "10": {"calls": 62, "ms_p50": 1097, "ms_p95": 1892, "ms_total": 72751, "prompt_tokens": 61062, "generated_tokens": 886}}
- v7 K=5: inserted 10 ['dev-010', 'dev-021', 'dev-028', 'dev-034', 'dev-040', 'dev-049', 'dev-062', 'dev-066', 'dev-070', 'dev-071']; noted 0; strict false inserts ['dev-010', 'dev-021', 'dev-028', 'dev-034', 'dev-040', 'dev-049', 'dev-062', 'dev-066', 'dev-070', 'dev-071']; inference {}; llmq {'none': 30, 'no_new_hits': 13, 'below_floor': 13, 'inserted': 10, 'no_slot': 1, 'below_margin': 5, 'gated': 5}; follow-ups 42 of 72 calls; llm errors []
- v7 LLMQ costs: {"5": {"calls": 72, "ms_p50": 851, "ms_p95": 1286, "ms_total": 58916, "prompt_tokens": 79420, "generated_tokens": 963}}

Research-dev gold-pair funnel (association):

| q | bridge | gold pair read: outcome | decision (DREAM2) | all_hops@5 (DREAM2) | LLMQ2 q2 | decision | target in q2's candidates | all_hops@5 (LLMQ2) |
|---|---|---|---|---|---|---|---|---|
| rd-a01 | alias | not a candidate | inserted | False | Teodor Malik relocation | inserted | [] | False |
| rd-a02 | same-name | [30, 36] concept: kept | gated | False | None | gated | [] | False |
| rd-a03 | partial | not a candidate | gated | False | None | gated | [] | False |
| rd-a04 | same-name | [130, 133] concept: kept | below_margin | False | none | none | [] | False |
| rd-a05 | same-name | [17, 115] concept: kept | gated | False | None | gated | [] | False |
| rd-a06 | alias | not a candidate | gated | False | None | gated | [] | False |
| rd-a07 | same-name | [41, 124] concept: kept | noted | False | Pemberton Cells town location | inserted | [1] | True |
| rd-a08 | same-name | [7, 62] concept: c4_fail | gated | False | None | gated | [] | False |
| rd-a09 | same-name | [39, 86] concept: kept | gated | False | None | gated | [] | False |
| rd-a10 | alias | not a candidate | gated | False | None | gated | [] | False |
| rd-a11 | same-name | not a candidate | inserted | False | Project Garnet cabinet 4 contents | inserted | [] | False |
| rd-a12 | partial | not a candidate | inserted | False | Hallgarth Farms Cooperative cattle breed | inserted | [] | False |
| rd-a13 | role | not a candidate | below_floor | False | QA lead name | below_floor | [] | False |
| rd-a14 | same-name | [14, 41] concept: kept | noted | False | Galena project budget | no_slot | [3] | False |
| rd-a15 | same-name | [23, 127] concept: kept | noted | True | Casimir Wodehouse hourly rate | inserted | [] | True |
| rd-a16 | partial | not a candidate | inserted | False | October gateway outage sites | no_new_hits | [] | False |
| rd-a17 | same-name | not a candidate | noted | True | Feldspar accuracy goal | no_slot | [] | True |
| rd-a18 | same-name | [1, 35] concept: kept | no_slot | False | Project Feldspar's launch customer agreement renewal date | below_floor | [] | False |
| rd-a19 | same-name | [2, 17] concept: kept | inserted | False | Casimir Wodehouse contact details | inserted | [] | False |
| rd-a20 | same-name | not a candidate | inserted | False | Teodor Malik borrowed test equipment | inserted | [1, 5] | True |
| rd-a21 | same-name | not a candidate | gated | False | None | gated | [] | False |
| rd-a22 | same-name | [77, 131] concept: none | none_eligible | False | none | none | [] | False |
| rd-a23 | same-name | [14, 95] concept: kept | inserted | False | Hugo Brannigan instrument | inserted | [3] | False |
| rd-a24 | partial | [27, 129] concept: kept | no_slot | False | Roz Achterberg flight destination | no_slot | [1] | False |
| rd-a25 | same-name | [14, 78] concept: kept | no_slot | False | CTO lent me book | q2_none | [] | False |
| rd-a26 | same-name | [8, 29] concept: kept | inserted | True | Basalt developers building entrance code | below_floor | [] | False |


Research-dev precision audit (40 of 181 kept statements, drawn with seed 20261201; labels in
`eval/research2/results/a9-dev-audit-I1-rd.jsonl`, written from the dream's side file before the retrieval results
were read): **35 S, 2 U-fact, 3 U-other → 0.875** (flags: T 2, X 1). The errors: "the Northmere Schools Trust, led
by Ines Carvalho" (she is our account lead for it); "redesign … by mid-November" (the request was for a concept by
then); a dashboard "which refreshes every 15 minutes … now refreshes every 5 minutes" (both values as current); a
town that "has a network engineer role open … at the company"; and a statement without a main verb.

**I1 decision: neither arm meets the gate.** DREAM2: research-dev net +1 (< +2) and precision 0.875 (< 0.90).
LLMQ2: net +2, but 3 of 15 research-dev unanswerables (u05, u06, u10) and 10 of 77 v0.7 dev questions carry a
false insert. Observations that motivate `a9-p2`: (1) the precision errors are changed relations, a stale value
stated next to the newer one, and garbled sentences; (2) many long statements per entity compete in recall (a07's
gold memory was kept but a non-gold memory about Galena acted as a note first); (3) LLMQ2 proposed a search for
44 of 62 research-dev searches past the gates, most of them the question's own words (u05 "Hallgarth Farms
Cooperative sheep breed", u06 "Project Malachite funding approved"), which repeat the first search; its two wins
(a07, a20) came from indirect mentions resolved to a name ("Pemberton Cells town location", "Teodor Malik
borrowed test equipment").

(Not a run: the first launch of the two A0 runs, at 12:23, stopped in `a9_harness.py`'s argument parsing before any
harness started; the fix is in `4c44e8d`. No LLM call was made.)

## I2: `a9-p1` × qwen3:14b (`think: false`), gate `a5` (full iteration)

2026-12-01 13:52–14:31. The same prompt set as I1 (sha256 `26069dcd…5f60b57`); what changed: the model (the
registered model comparison at equal prompts). Every record shows qwen3:14b fully in VRAM (10.80 GB); every request
carried `think: false` (the digest's options); no reply carried thinking content; no `llm_error`; no run crossed
midnight.

- `I2-rd-DREAM2`: 13:52–14:14, 21.5 min, load 5→16, model devices ['gpu', 'gpu'] (valid True), crossed midnight False
- `I2-rd-LLMQ2`: 14:14–14:18, 4.2 min, load 16→14, model devices ['gpu', 'gpu'] (valid True), crossed midnight False
- `I2-v7-DREAM2`: 14:18–14:29, 10.8 min, load 14→20, model devices ['gpu', 'gpu'] (valid True), crossed midnight False
- `I2-v7-LLMQ2`: 14:29–14:31, 2.3 min, load 20→21, model devices ['gpu', 'gpu'] (valid True), crossed midnight False

**DREAM2** (meets the gate: **False**)
- research dev association all_hops@5: wins ['rd-a26'], losses [], net **1** (McNemar p 1.0); @10: wins ['rd-a26'], losses [], net 1
- lost questions: research dev none; v0.7 dev none
- false inserts: research-dev unanswerables ['rd-u09', 'rd-u10']; v0.7 dev ['dev-030', 'dev-032', 'dev-033', 'dev-037', 'dev-051']
- rd K=5: inserted 14 ['rd-a01', 'rd-a07', 'rd-a11', 'rd-a12', 'rd-a13', 'rd-a16', 'rd-a20', 'rd-a25', 'rd-a26', 'rd-c10', 'rd-d04', 'rd-d07', 'rd-u09', 'rd-u10']; noted 22; strict false inserts ['rd-a01', 'rd-a07', 'rd-a11', 'rd-a12', 'rd-a13', 'rd-a16', 'rd-a20', 'rd-a25', 'rd-c10', 'rd-d04', 'rd-d07', 'rd-u09', 'rd-u10']; inference {'inserted': 14, 'gated': 29, 'noted': 22, 'below_floor': 12, 'none_eligible': 8, 'no_slot': 6}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- rd K=10: inserted 15 ['rd-a01', 'rd-a07', 'rd-a11', 'rd-a12', 'rd-a13', 'rd-a16', 'rd-a20', 'rd-a25', 'rd-a26', 'rd-d04', 'rd-d07', 'rd-d08', 'rd-u06', 'rd-u09', 'rd-u10']; noted 27; strict false inserts ['rd-a01', 'rd-a07', 'rd-a11', 'rd-a12', 'rd-a13', 'rd-a16', 'rd-a20', 'rd-a25', 'rd-d04', 'rd-d07', 'rd-d08', 'rd-u06', 'rd-u09', 'rd-u10']; inference {'inserted': 15, 'gated': 29, 'noted': 27, 'below_floor': 14, 'none_eligible': 4, 'no_slot': 2}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- rd dream: candidates 573, calls {'cached_pairs': 0, 'generate': 573, 'pairs_read': 573, 'total': 837, 'verify': 264}, outcomes {'c3_fail': 19, 'c4_fail': 17, 'kept': 244, 'no_statement': 16, 'none': 256, 'rejected': 20, 'unparsed': 1, 'verify_unparsed': 0}, tokens {'generated': 28446, 'prompt': 1035743}, seconds {'embed': 2.898, 'llm': 1007.773, 'total': 1024.602337322}, device first/last gpu/gpu
- v7 K=5: inserted 14 ['dev-007', 'dev-008', 'dev-013', 'dev-014', 'dev-024', 'dev-030', 'dev-032', 'dev-033', 'dev-037', 'dev-043', 'dev-047', 'dev-050', 'dev-051', 'dev-054']; noted 10; strict false inserts ['dev-007', 'dev-008', 'dev-013', 'dev-014', 'dev-024', 'dev-030', 'dev-032', 'dev-033', 'dev-037', 'dev-043', 'dev-047', 'dev-050', 'dev-051', 'dev-054']; inference {'below_margin': 7, 'noted': 10, 'none_eligible': 30, 'inserted': 14, 'no_slot': 2, 'below_floor': 9, 'gated': 5}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- v7 dream: candidates 373, calls {'cached_pairs': 0, 'generate': 373, 'pairs_read': 373, 'total': 497, 'verify': 124}, outcomes {'c3_fail': 9, 'c4_fail': 11, 'kept': 116, 'no_statement': 15, 'none': 211, 'rejected': 8, 'unparsed': 3, 'verify_unparsed': 0}, tokens {'generated': 16386, 'prompt': 649526}, seconds {'embed': 1.48, 'llm': 572.023, 'total': 580.505621824}, device first/last gpu/gpu
- K14: research dev 'before' vs A0: 0 lists differ of 182
- research dev kept 244; precision {"audited": 40, "S": 36, "precision": 0.9, "labels": {"S": 36, "U-fact": 4}, "flags": {}}

**LLMQ2** (meets the gate: **False**)
- research dev association all_hops@5: wins ['rd-a18', 'rd-a20', 'rd-a26'], losses [], net **3** (McNemar p 0.25); @10: wins ['rd-a18', 'rd-a26'], losses [], net 2
- lost questions: research dev none; v0.7 dev none
- false inserts: research-dev unanswerables ['rd-u05', 'rd-u10']; v0.7 dev ['dev-001', 'dev-004', 'dev-021', 'dev-038', 'dev-049', 'dev-054', 'dev-062', 'dev-068']
- rd K=5: inserted 11 ['rd-a11', 'rd-a15', 'rd-a18', 'rd-a19', 'rd-a20', 'rd-a26', 'rd-c10', 'rd-o06', 'rd-d07', 'rd-u05', 'rd-u10']; noted 0; strict false inserts ['rd-a11', 'rd-a15', 'rd-a19', 'rd-c10', 'rd-o06', 'rd-d07', 'rd-u05', 'rd-u10']; inference {}; llmq {'none': 35, 'gated': 29, 'below_floor': 12, 'inserted': 11, 'no_slot': 2, 'below_margin': 2}; follow-ups 27 of 62 calls; llm errors []
- rd K=10: inserted 9 ['rd-a15', 'rd-a18', 'rd-a19', 'rd-a20', 'rd-a26', 'rd-d07', 'rd-d08', 'rd-d10', 'rd-u10']; noted 0; strict false inserts ['rd-a15', 'rd-a19', 'rd-d07', 'rd-d08', 'rd-d10', 'rd-u10']; inference {}; llmq {'none': 37, 'gated': 29, 'below_floor': 15, 'inserted': 9, 'no_new_hits': 1}; follow-ups 25 of 62 calls; llm errors []
- rd LLMQ costs: {"5": {"calls": 62, "ms_p50": 559, "ms_p95": 906, "ms_total": 37303, "prompt_tokens": 61598, "generated_tokens": 720}, "10": {"calls": 62, "ms_p50": 361, "ms_p95": 698, "ms_total": 27441, "prompt_tokens": 61598, "generated_tokens": 701}}
- v7 K=5: inserted 8 ['dev-001', 'dev-004', 'dev-021', 'dev-038', 'dev-049', 'dev-054', 'dev-062', 'dev-068']; noted 0; strict false inserts ['dev-001', 'dev-004', 'dev-021', 'dev-038', 'dev-049', 'dev-054', 'dev-062', 'dev-068']; inference {}; llmq {'inserted': 8, 'none': 38, 'no_slot': 1, 'below_floor': 12, 'no_new_hits': 11, 'below_margin': 2, 'gated': 5}; follow-ups 34 of 72 calls; llm errors []
- v7 LLMQ costs: {"5": {"calls": 72, "ms_p50": 608, "ms_p95": 1025, "ms_total": 47592, "prompt_tokens": 79996, "generated_tokens": 870}}

Research-dev gold-pair funnel (association):

| q | bridge | gold pair read: outcome | decision (DREAM2) | all_hops@5 (DREAM2) | LLMQ2 q2 | decision | target in q2's candidates | all_hops@5 (LLMQ2) |
|---|---|---|---|---|---|---|---|---|
| rd-a01 | alias | not a candidate | inserted | False | none | none | [] | False |
| rd-a02 | same-name | [30, 36] concept: kept | gated | False | None | gated | [] | False |
| rd-a03 | partial | not a candidate | gated | False | None | gated | [] | False |
| rd-a04 | same-name | [130, 133] concept: c3_fail | noted | False | none | none | [] | False |
| rd-a05 | same-name | [17, 115] concept: kept | gated | False | None | gated | [] | False |
| rd-a06 | alias | not a candidate | gated | False | None | gated | [] | False |
| rd-a07 | same-name | [41, 124] concept: kept | inserted | False | Galena battery town | below_floor | [] | False |
| rd-a08 | same-name | [7, 62] concept: kept | gated | False | None | gated | [] | False |
| rd-a09 | same-name | [39, 86] concept: rejected | gated | False | None | gated | [] | False |
| rd-a10 | alias | not a candidate | gated | False | None | gated | [] | False |
| rd-a11 | same-name | not a candidate | inserted | False | Project Garnet cabinet 4 | inserted | [] | False |
| rd-a12 | partial | not a candidate | inserted | False | none | none | [] | False |
| rd-a13 | role | not a candidate | inserted | False | QA lead report | below_floor | [] | False |
| rd-a14 | same-name | [14, 41] concept: kept | noted | False | Femi Adeyemi-Clarke project budget | below_floor | [] | False |
| rd-a15 | same-name | [23, 127] concept: kept | noted | True | Casimir Wodehouse hourly rate | inserted | [] | True |
| rd-a16 | partial | not a candidate | inserted | False | none | none | [] | False |
| rd-a17 | same-name | not a candidate | noted | True | Oona Haverkamp accuracy goal | below_floor | [] | True |
| rd-a18 | same-name | [1, 35] concept: kept | below_floor | False | Vale of Tarrow Water Board agreement renewal | inserted | [2] | True |
| rd-a19 | same-name | [2, 17] concept: kept | below_floor | False | Bettina Lund salesperson | inserted | [] | False |
| rd-a20 | same-name | not a candidate | inserted | False | Teodor Malik borrowed test equipment | inserted | [1, 5] | True |
| rd-a21 | same-name | not a candidate | gated | False | None | gated | [] | False |
| rd-a22 | same-name | [77, 131] concept: kept | none_eligible | False | none | none | [] | False |
| rd-a23 | same-name | [14, 95] concept: kept | below_floor | False | none | none | [] | False |
| rd-a24 | partial | [27, 129] concept: c3_fail | below_floor | False | Roz Achterberg travel destination | no_slot | [1] | False |
| rd-a25 | same-name | [14, 78] concept: kept | inserted | False | none | none | [] | False |
| rd-a26 | same-name | [8, 29] concept: kept | inserted | True | Tallinn office entrance code | inserted | [1] | True |

Research-dev precision audit (40 of 244 kept, seed 20261201; `eval/research2/results/a9-dev-audit-I2-rd.jsonl`,
labelled from the side file before the retrieval results were read): **36 S, 4 U-fact → 0.90** (no flag). The
errors: the CTO "approves engineering roles in the hiring plan" (B: approves offers for engineering roles); the CTO
"oversees Project Garnet" (B: Teodor answers to the CTO for budget); Femi "was part of the team" that built
'Puddle' (B: Femi's lab crew); "the layout was agreed during a visit" (B: that was the visit's purpose).

**I2 decision: neither arm meets the gate.** DREAM2: net +1 (< +2); false inserts 2 of 15 research-dev
unanswerables (u09, u10) and 5 of 77 v0.7 dev questions; precision 0.90 (meets). LLMQ2: **net +3** (a18, a20,
a26) and no lost question, but false inserts on 2 of 15 research-dev unanswerables (u05, u10) and 8 of 77 v0.7 dev
questions. Observations: (1) qwen3:14b proposes fewer follow-ups than qwen2.5:14b (27 against 44 of 62 on research
dev) and its three wins are all indirect mentions resolved to a name (a18 "Vale of Tarrow Water Board agreement
renewal", a20 "Teodor Malik borrowed test equipment", a26 "Tallinn office entrance code"); u05's false insert is
again a search that repeats the question's own name ("Hallgarth Farms Cooperative sheep breed"); (2) in DREAM2 the
gold memory is often judged but another memory about the anchor acts first: on a07 a statement about Galena's
funding (r = 1.18 in I1) or its lead (r = 1.27 in I2) outranks the Pemberton Cells statement (0.93, 0.72); on a23
in I1 a second Hugo Brannigan statement (r = −0.07) beats the euphonium one (−0.32).

## Probes after I2 (2 of the 20 configurations used)

Probe pairs for the dream's generation (`/tmp/sage-r5d-eval/probe-pairs-rd.jsonl`, 65 research-dev pairs): the 15
gold pairs among the candidates, the other 37 pairs of I1's audit sample (including its 5 errors), and 13 pairs
I1 read as `none`, drawn with seed 20261201. LLMQ2 probes run `sage search … --cube-arm llmq` on every research-dev
and v0.7 dev question in copies of the shared A0 sandboxes (`eval/research2/a9_llmq_probe.py`, K = 5); a probe's
"false insert" is the harness's definition on its own search.

- **P1** 2026-12-01 14:32–14:38: **`a9-p2`** (sha256 `c96605c0…4417b58`) × qwen3:14b × `a5`. What changed from
  `a9-p1`, and why (I1's audit and I1/I2's LLMQ2): statements of at most 30 words that keep each role and relation
  as its passage states it and state only the newer of two values; two more verification examples (a newer value,
  supported; a changed "who manages whom", not supported); LLMQ proposes a search only for an indirect mention
  (role, description, project, first name, nickname) that the passages resolve to a fuller name, never one that
  repeats the name the search already uses. Its check passes (the name check hit only common words, now listed).
  GPU in every record (10.80 GB). 134 LLMQ calls (p50 0.52 s) and 110 dream calls (145,250 prompt tokens), 6 min.
  - LLMQ2, research dev: follow-ups on 26 of 62 searches past the gates (I2: 27); insertions of the gold target on
    a18, a19, a20, a26; one research-dev unanswerable with a false insert (u10, r2 −0.32); u05 and u06 no longer get
    a search. v0.7 dev: 4 false inserts (dev-004, dev-021, dev-035, dev-040). Three of the four replies had an
    empty `entity` and a query that repeats the question's own name.
  - 13 of P1's searches (the 9 research-dev and 4 v0.7 dev insertions) were repeated at 14:39 with the same
    configuration to record the logits tried (`P1r`; the same decisions and queries).
  - Read against `a5-tight` (floor 0.0, δ 1.5; from the logged r2 and ℓ_ref, so approximate: the trial order can
    differ): the four gold insertions pass (r2 0.42 to 1.08, margins 1.83 to 3.39); u10 and three of the four v0.7
    dev false inserts don't (dev-035 does, r2 1.20).
  - Generation (65 pairs): kept 42, none 12, rejected 3, c3_fail 3, c4_fail (approximate) 4, no_statement 1; 14 of
    the 15 gold pairs kept (a09's rejected). Of I1's five wrong statements, the re-written ones keep the relations
    ("which has an account lead named Ines Carvalho") and the stale dashboard pair now gives `none`. Statements are
    still often over 30 words (median 28, up to 51).
- **P2** 2026-12-01 14:40–14:44: **`a9-p3`** (sha256 `d652d706…c7fd4f`) × qwen3:14b × `a5`, LLMQ2 only (its
  generation and verification are `a9-p2`'s, unchanged). What changed: LLMQ's three conditions listed one by one,
  and "an empty entity means an empty query" (P1's empty-entity replies). GPU in every record. Result: worse:
  follow-ups on 34 of 62 research-dev and 46 of 72 v0.7 dev searches; false inserts on 2 research-dev
  unanswerables (u09, u10) and 12 v0.7 dev questions. `a9-p3` is not used further.

Choice for I3: `a9-p2` × qwen3:14b with the gate `a5-tight` (the LLMQ2 reading above; DREAM2 runs with the same
configuration).

## I3: `a9-p2` × qwen3:14b (`think: false`), gate `a5-tight` (full iteration)

2026-12-01 14:44–15:22. Prompt set `a9-p2` (sha256 `c96605c0…4417b58`, committed in `f1003fc` before the run).
What changed from I2: the prompt set (`a9-p1` → `a9-p2`, see P1) and the gate (`a5` → `a5-tight`: floor 0.0, δ 1.5),
both from P1's LLMQ2 reading. Every record shows qwen3:14b fully in VRAM; `think: false` in every request; no
thinking content; no `llm_error`; no run crossed midnight.

- `I3-rd-DREAM2`: 14:44–15:06, 21.9 min, load 15→22, model devices ['gpu', 'gpu'] (valid True), crossed midnight False
- `I3-rd-LLMQ2`: 15:06–15:11, 4.5 min, load 22→22, model devices ['gpu', 'gpu'] (valid True), crossed midnight False
- `I3-v7-DREAM2`: 15:11–15:20, 9.3 min, load 22→9, model devices ['gpu', 'gpu'] (valid True), crossed midnight False
- `I3-v7-LLMQ2`: 15:20–15:22, 1.9 min, load 9→10, model devices ['gpu', 'gpu'] (valid True), crossed midnight False

**DREAM2** (meets the gate: **False**)
- research dev association all_hops@5: wins [], losses [], net **0** (McNemar p 1.0); @10: wins [], losses [], net 0
- lost questions: research dev none; v0.7 dev none
- false inserts: research-dev unanswerables []; v0.7 dev ['dev-051']
- rd K=5: inserted 6 ['rd-a16', 'rd-c01', 'rd-c08', 'rd-c10', 'rd-d04', 'rd-d07']; noted 15; strict false inserts ['rd-a16', 'rd-c01', 'rd-c08', 'rd-c10', 'rd-d04', 'rd-d07']; inference {'below_floor': 32, 'gated': 29, 'noted': 15, 'inserted': 6, 'none_eligible': 8, 'no_slot': 1}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- rd K=10: inserted 5 ['rd-a16', 'rd-d01', 'rd-d04', 'rd-d07', 'rd-d08']; noted 17; strict false inserts ['rd-a16', 'rd-d01', 'rd-d04', 'rd-d07', 'rd-d08']; inference {'below_floor': 34, 'gated': 29, 'noted': 17, 'inserted': 5, 'none_eligible': 6}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- rd dream: candidates 573, calls {'cached_pairs': 0, 'generate': 573, 'pairs_read': 573, 'total': 822, 'verify': 249}, outcomes {'c3_fail': 11, 'c4_fail': 28, 'kept': 227, 'no_statement': 23, 'none': 261, 'rejected': 22, 'unparsed': 1, 'verify_unparsed': 0}, tokens {'generated': 26467, 'prompt': 1109846}, seconds {'embed': 3.283, 'llm': 981.954, 'total': 996.911179156}, device first/last gpu/gpu
- v7 K=5: inserted 4 ['dev-007', 'dev-024', 'dev-051', 'dev-054']; noted 3; strict false inserts ['dev-007', 'dev-024', 'dev-051', 'dev-054']; inference {'below_floor': 23, 'none_eligible': 38, 'inserted': 4, 'no_slot': 2, 'below_margin': 2, 'noted': 3, 'gated': 5}; llmq {}; follow-ups 0 of 0 calls; llm errors []
- v7 dream: candidates 373, calls {'cached_pairs': 0, 'generate': 373, 'pairs_read': 373, 'total': 460, 'verify': 87}, outcomes {'c3_fail': 5, 'c4_fail': 36, 'kept': 77, 'no_statement': 25, 'none': 220, 'rejected': 10, 'unparsed': 0, 'verify_unparsed': 0}, tokens {'generated': 14377, 'prompt': 655917}, seconds {'embed': 0.341, 'llm': 497.137, 'total': 501.581642164}, device first/last gpu/gpu
- K14: research dev 'before' vs A0: 0 lists differ of 182
- research dev kept 227; precision {"audited": 40, "S": 36, "precision": 0.9, "labels": {"S": 36, "U-fact": 4}, "flags": {"X": 1, "T": 1}}

**LLMQ2** (meets the gate: **True**)
- research dev association all_hops@5: wins ['rd-a18', 'rd-a19', 'rd-a20', 'rd-a26'], losses [], net **4** (McNemar p 0.125); @10: wins ['rd-a18', 'rd-a19', 'rd-a26'], losses [], net 3
- lost questions: research dev none; v0.7 dev none
- false inserts: research-dev unanswerables []; v0.7 dev ['dev-035']
- rd K=5: inserted 4 ['rd-a18', 'rd-a19', 'rd-a20', 'rd-a26']; noted 0; strict false inserts []; inference {}; llmq {'none': 36, 'gated': 29, 'below_floor': 21, 'inserted': 4, 'q2_none': 1}; follow-ups 26 of 62 calls; llm errors []
- rd K=10: inserted 4 ['rd-a18', 'rd-a19', 'rd-a20', 'rd-a26']; noted 0; strict false inserts []; inference {}; llmq {'none': 36, 'gated': 29, 'below_floor': 19, 'inserted': 4, 'no_new_hits': 2, 'q2_none': 1}; follow-ups 26 of 62 calls; llm errors []
- rd LLMQ costs: {"5": {"calls": 62, "ms_p50": 561, "ms_p95": 921, "ms_total": 38823, "prompt_tokens": 72386, "generated_tokens": 702}, "10": {"calls": 62, "ms_p50": 383, "ms_p95": 735, "ms_total": 28836, "prompt_tokens": 72386, "generated_tokens": 702}}
- v7 K=5: inserted 1 ['dev-035']; noted 0; strict false inserts ['dev-035']; inference {}; llmq {'none': 48, 'below_floor': 12, 'below_margin': 1, 'q2_none': 3, 'no_new_hits': 7, 'inserted': 1, 'gated': 5}; follow-ups 24 of 72 calls; llm errors []
- v7 LLMQ costs: {"5": {"calls": 72, "ms_p50": 521, "ms_p95": 922, "ms_total": 42966, "prompt_tokens": 92524, "generated_tokens": 730}}

Research-dev gold-pair funnel (association):

| q | bridge | gold pair read: outcome | decision (DREAM2) | all_hops@5 (DREAM2) | LLMQ2 q2 | decision | target in q2's candidates | all_hops@5 (LLMQ2) |
|---|---|---|---|---|---|---|---|---|
| rd-a01 | alias | not a candidate | below_floor | False | none | none | [] | False |
| rd-a02 | same-name | [30, 36] concept: kept | gated | False | None | gated | [] | False |
| rd-a03 | partial | not a candidate | gated | False | None | gated | [] | False |
| rd-a04 | same-name | [130, 133] concept: kept | below_floor | False | none | none | [] | False |
| rd-a05 | same-name | [17, 115] concept: kept | gated | False | None | gated | [] | False |
| rd-a06 | alias | not a candidate | gated | False | None | gated | [] | False |
| rd-a07 | same-name | [41, 124] concept: kept | noted | False | none | none | [] | False |
| rd-a08 | same-name | [7, 62] concept: kept | gated | False | None | gated | [] | False |
| rd-a09 | same-name | [39, 86] concept: rejected | gated | False | None | gated | [] | False |
| rd-a10 | alias | not a candidate | gated | False | None | gated | [] | False |
| rd-a11 | same-name | not a candidate | below_floor | False | Project Garnet cabinet 4 contents | below_floor | [] | False |
| rd-a12 | partial | not a candidate | below_floor | False | none | none | [] | False |
| rd-a13 | role | not a candidate | below_floor | False | QA lead name | below_floor | [] | False |
| rd-a14 | same-name | [14, 41] concept: kept | below_floor | False | Galena project budget | below_floor | [3] | False |
| rd-a15 | same-name | [23, 127] concept: kept | noted | True | Casimir Wodehouse hourly rate | below_floor | [] | True |
| rd-a16 | partial | not a candidate | inserted | False | Northmere Schools Trust number of sites affected by October gateway outage | below_floor | [5] | False |
| rd-a17 | same-name | not a candidate | below_floor | True | Feldspar accuracy goal | below_floor | [] | True |
| rd-a18 | same-name | [1, 35] concept: kept | below_floor | False | Vale of Tarrow Water Board agreement renewal date | inserted | [1] | True |
| rd-a19 | same-name | [2, 17] concept: kept | below_floor | False | Northmere Schools Trust salesperson | inserted | [1] | True |
| rd-a20 | same-name | not a candidate | below_floor | False | Teodor Malik test equipment | inserted | [1, 4] | True |
| rd-a21 | same-name | not a candidate | gated | False | None | gated | [] | False |
| rd-a22 | same-name | [77, 131] concept: kept | none_eligible | False | none | none | [] | False |
| rd-a23 | same-name | [14, 95] concept: kept | below_floor | False | Hugo Brannigan instrument | below_floor | [3] | False |
| rd-a24 | partial | [27, 129] concept: c3_fail | below_floor | False | Roz Achterberg flew to | below_floor | [3] | False |
| rd-a25 | same-name | [14, 78] concept: kept | below_floor | False | none | none | [] | False |
| rd-a26 | same-name | [8, 29] concept: kept | below_floor | False | Tallinn office entrance code | inserted | [1] | True |

Research-dev precision audit (40 of 227 kept, seed 20261201; `eval/research2/results/a9-dev-audit-I3-rd.jsonl`,
labelled before the retrieval results were read): **36 S, 4 U-fact → 0.90** (flags: X 1, T 1). The errors: Mei-Lin
"leads the data team of five"; the Basalt team "includes Priya's firmware group with two embedded engineers" (two
engineers to hire); KR 1.2's 99.5% target stated as the quarter's uptime; buffering "as happened during the 14
October outage" (the links were not down).

LLMQ2's insertions (K = 5): research dev a18 ("Vale of Tarrow Water Board agreement renewal date", r2 0.42), a19
("Northmere Schools Trust salesperson", 0.70), a20 ("Teodor Malik test equipment", 0.50), a26 ("Tallinn office
entrance code", 1.08): each inserts the gold target and wins; v0.7 dev dev-035 ("Saltmarsh Traders game ending",
1.20), a false insert. LLMQ2 costs: 62 calls per K on research dev (p50 561 ms at K = 5), 72 on v0.7 dev (p50 521
ms), about 1,170 prompt tokens and 11 generated tokens per call.

**I3 decision: LLMQ2 meets the development gate** (research-dev net **+4**, McNemar p 0.125; no lost question on
research dev at K = 5 or 10 or on v0.7 dev; false inserts 0 of 15 and 1 of 77). **DREAM2 doesn't** (net 0 at the
tight gate: 32 memories below the 0.0 floor at K = 5; precision 0.90; false inserts 0 of 15 and 1 of 77).

Development continues for DREAM2 (§A9.2 allows ending now, since one arm has met the gate; the budget leaves three
full iterations and 18 probe configurations). LLMQ2's selection is made over every iteration run, at the end.

## Probes after I3 (DREAM2)

- **P3** 2026-12-01 15:23–15:43: **`a9-p4`** (sha256 `8232c649…98440b44`) × qwen3:14b × `a5`, DREAM2 on research
  dev only (`a9_harness.py rd DREAM2`, before, dream, after). What changed from `a9-p2`: the statement joins
  exactly one fact from each passage in at most 25 words, and two example statements drop their second fact;
  verification and LLMQ unchanged. Why: in I1–I3 the gold memory was often judged but lost to a longer statement
  about the same entity. Its check passes. GPU at every record and at the dream's first and last call; 573 pairs,
  821 calls, 224 kept (median 24 words; I3: 227), 15.2 min of LLM time. "Before" equals the A0 lists.
  - Against the shared A0: association `all_hops@5` net **+2** (a07, a26), `@10` +2, no lost question, but false
    inserts on **3 of 15** research-dev unanswerables (u05, u09, u10): it would fail the gate. Each comes from a
    true statement about the question's own entity (Hallgarth's members and account lead; the ferry to Skarvøy;
    Bettina Lund leading Cinnabar) that clears `a5`'s floor and margin. Read against `a5-tight` from the logged
    r and ℓ_ref: a07 (r 1.51) and u09 (r 0.82) remain, so net +1 with 1 false insert.
  - Not a full iteration: no v0.7 dev run, no LLMQ2 run, no precision audit.
- **P4** 2026-12-01 15:43–15:47: `a9-p4` × **qwen2.5:14b** × `a5`, DREAM2 on research dev only: **invalid**. The
  dream's first call waited for Ollama to swap qwen3:14b out and qwen2.5:14b in, and hit the 120 s timeout
  (`Ollama … did not answer within 120s`); the dream stopped (rc 1) as registered and nothing was stored, so the
  "after" phase equals A0. One LLM call, no reply. Repeated as P4r.
- **P4r** 2026-12-01 15:49–16:09: P4's configuration, repeated after loading qwen2.5:14b with a prompt-free
  `/api/generate` request (`keep_alive` 60 min; no generation, nothing in the run's requests changes). GPU at every
  record and at the dream's first and last call (10.86 GB). 573 pairs, 735 calls, 149 kept (median 20 words), 15.7
  min of LLM time. "Before" equals the A0 lists.
  - Against the shared A0: net **+2** (a23, a26), `@10` +3, no lost question, false inserts on **3 of 15**
    unanswerables (u05, u09, u10 again): it would fail the gate. Against `a5-tight`: a23 (r 0.35) remains, a26
    (r −0.57) doesn't, and u09 (r 0.99) and u10 (r 0.12) remain: net +1 with 2 false inserts.

## End of development

Development ends here, after 3 of the 6 full iterations and 4 of the 20 probe configurations (P1–P4; P1r and P4r
repeat P1's and P4's configurations). §A9.2 allows it once one full iteration meets the gate for an arm, and I3
meets it for LLMQ2. For DREAM2 every run so far reads the same way, and the remaining budget has no change in view
that addresses it:

| run | prompt set × model × gate | research-dev net @5 | false inserts (research-dev unanswerables) | precision (audit) |
|---|---|---|---|---|
| I1 | `a9-p1` × qwen2.5:14b × `a5` | +1 (a26) | 1 (u09) | 0.875 |
| I2 | `a9-p1` × qwen3:14b × `a5` | +1 (a26) | 2 (u09, u10) | 0.90 |
| I3 | `a9-p2` × qwen3:14b × `a5-tight` | 0 | 0 | 0.90 |
| P3 (probe) | `a9-p4` × qwen3:14b × `a5` | +2 (a07, a26) | 3 (u05, u09, u10) | not audited |
| P4r (probe) | `a9-p4` × qwen2.5:14b × `a5` | +2 (a23, a26) | 3 (u05, u09, u10) | not audited |

The false inserts come from true statements about the unanswerable question's own entity (the ferry booked to
Skarvøy for u09, Bettina Lund leading Cinnabar for u10, Hallgarth's members for u05). Their memory logits are as
high as the wins' (u09: r 0.15 to 0.99; the wins a26: r −0.34 to −0.62), so the tighter gate removes wins first:
at `a5-tight` no DREAM2 run keeps more than one win. Avoiding those particular statements would mean fitting the
prompt to research dev's unanswerable questions, which A9's prompt principles rule out. **DREAM2 stops in
development**: no full iteration meets the gate.

Development costs (D0, iterations and probes, every call on the GPU): about 8,080 LLM calls, 8.8 M prompt and
0.20 M generated tokens (the LLMQ probes' tokens not counted), 147 min of LLM time, and 12:23–16:09 of wall time
(harness phases without LLM calls included). Per run:

| run | LLM calls | prompt / generated tokens | LLM min |
|---|---:|---|---:|
| D0-1 | 809 | 417,347 / 11,642 | 7.9 |
| D0-2 | 908 | 476,556 / 19,290 | 10.5 |
| I1: rd dream, rd LLMQ2, v7 dream, v7 LLMQ2 | 772, 124, 437, 72 | 973,015 / 22,291; 122,124 / 1,780; 591,951 / 10,449; 79,420 / 963 | 21.6, 2.7, 10.4, 1.0 |
| I2 | 837, 124, 497, 72 | 1,035,743 / 28,446; 123,196 / 1,421; 649,526 / 16,386; 79,996 / 870 | 16.8, 1.1, 9.5, 0.8 |
| I3 | 822, 124, 460, 72 | 1,109,846 / 26,467; 144,772 / 1,404; 655,917 / 14,377; 92,524 / 730 | 16.4, 1.1, 8.3, 0.7 |
| P1 (LLMQ rd, v7; generation) | 62, 72, 110 | –; –; 145,250 / 4,097 | 0.6, 0.7, 2.4 |
| P1r, P2 | 13; 134 | – | 0.1; 1.6 |
| P3, P4 (stopped), P4r | 821, 1, 735 | 1,104,635 / 24,954; –; 1,008,423 / 18,713 | 15.2, 2.0, 15.7 |

The 2 × 2 of prompts and model sizes, as far as measured (research-dev dreams): A7's prompts kept 0 (qwen2.5:7b,
A7), 219 (qwen2.5:14b, D0-1) and 330 (qwen3:14b, D0-2) of 573 pairs; `a9-p1` kept 181 (qwen2.5:14b) and 244
(qwen3:14b). The 7B model with A9's prompts is measured only by the frozen control runs (LLMQ2-7b), after the freeze.

