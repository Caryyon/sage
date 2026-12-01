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
