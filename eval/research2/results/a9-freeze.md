# Amendment A9: the freeze (2026-12-01, before any A9 run on DEV2)

**Post hoc, as every A9 result is.** A9 was registered after A7 failed on DEV2 (`0c1b937`), and what this commit
freezes was chosen in development on research dev and v0.7 dev only. DEV2's later result belongs to a configuration
chosen after A7's DEV2 outcome was public; only SEALED2 is free of that. No A9 configuration has been run on DEV2:
its only use so far is the name check's quiet grep (hit or no hit). Nothing under `~/sage-eval-sealed` has been
opened.

The registration is [`docs/research/amendment-A9-llm-dream-v2.md`](../../../docs/research/amendment-A9-llm-dream-v2.md);
the complete development log is [`a9-dev-log.md`](a9-dev-log.md) (D0-1, D0-2, I1–I3, P1–P4, P1r, P4r, the audits
`a9-dev-audit-I{1,2,3}-rd.jsonl`); the selection is [`a9-selection.txt`](a9-selection.txt).

## The selection (§A9.2), computed by `a9_dev.py select` over the full iterations run

| iteration | configuration | DREAM2: gate | LLMQ2: gate |
|---|---|---|---|
| I1 | `a9-p1` × qwen2.5:14b × `a5` | fails: research-dev net +1, precision 0.875 | fails: net +2, false inserts 3/15 and 10/77 |
| I2 | `a9-p1` × qwen3:14b × `a5` | fails: net +1, false inserts 2/15 and 5/77 | fails: net +3, false inserts 2/15 and 8/77 |
| I3 | `a9-p2` × qwen3:14b × `a5-tight` | fails: net 0 | **meets**: net +4 (a18, a19, a20, a26), no lost question, false inserts 0/15 and 1/77 |

- **LLMQ2: I3 is selected** (the only full iteration that meets the gate).
- **DREAM2: no full iteration meets the gate, so DREAM2 stops in development.** It is not run on DEV2 or on
  SEALED2, and nothing is frozen for it. With it go NULL2, the NULL2 control, the dream determinism test and the
  DREAM2-7b control, which are all defined by DREAM2's frozen set and model. The two DREAM2 probes after I3 (P3, P4r:
  `a9-p4`, research-dev net +2 but 3 of 15 false inserts each) are not full iterations and couldn't be frozen; the
  log's "End of development" gives the reading.

## LLMQ2, frozen

| item | frozen value |
|---|---|
| selected iteration | I3 (2026-12-01 14:44–15:22) |
| prompt set | `eval/research2/a9-prompts/frozen-llmq2.json`, a byte copy of `a9-p2.json` (committed in `f1003fc`): sha256 **`c96605c0a6314c46ae938a83080dc0aafb1de497b808f6e75fe6753c64417b58`**, id `a9-p2` |
| model | **qwen3:14b**, Ollama digest **`bdbd181c33f2ed1b31c972991882db3cf4d192569092138a7d29e973cd9debe8`** (Q4_K_M, 14.8B); capabilities `completion, tools, thinking`, so every request carries `"think": false` |
| Ollama | 0.21.0, `http://localhost:11434` |
| options | temperature 0.0, `seed` 20261201, `num_ctx` 8192, timeout 120 s, one call at a time; `format` = the set's LLMQ schema |
| `num_predict` | LLMQ 64 (the set's generation 200 and verification 16 are not used by LLMQ2) |
| `[llm]` file | `/tmp/sage-r5d-llm-qwen3-14b.toml`: provider `ollama`, the URL, model `qwen3:14b`, temperature 0.0, seed 20261201, `timeout_secs` 120; `[memory] corrections = false`. The control LLMQ2-7b uses `/tmp/sage-r5d-llm-qwen2.5-7b.toml`, identical but for the model |
| gate | **`a5-tight`** (floor 0.0, δ 1.5 for GQ4/GQ5) |
| variant | `a9-llmq2` in `eval/research2/a9-variants.json` (search and ask: `--cube --cube-arm llmq --cube-gate a5-tight --cube-prompts <frozen file>`); LLMQ2-7b is the same variant with the 7B `[llm]` file |
| binary | `sage-cli` 0.8.0-dev, built from `9062517`'s Rust sources (no Rust, `Cargo.toml` or `Cargo.lock` change since) with `CARGO_TARGET_DIR=/tmp/sage-build-r4d cargo build --release --locked --features cube,bundled-models --bin sage-cli`; sha256 **`ffed9dbcdead86eacbcea77694507bedfae9ec5cd0126b35b20e505d3e9f05e4`**, kept at `/tmp/sage-r5d-eval/bin/sage-cli` |
| `params_hash` (search) | **`890d96b4b1ddfa02`**, in every LLMQ2 record of I3 (research dev K = 5 and 10, v0.7 dev) |
| `params_hash` (dream) | none: LLMQ2 runs no dream |

If the model's digest, Ollama's model or the binary changes (a re-pull, a build from other sources), the frozen
configuration no longer exists and A9 stops. A rebuild from the same sources with the same sha256 is the same
binary.

I3's LLMQ2 results, for the frozen runs to reproduce (P9.5): research dev, insertions at K = 5 on a18 ("Vale of
Tarrow Water Board agreement renewal date"), a19 ("Northmere Schools Trust salesperson"), a20 ("Teodor Malik test
equipment") and a26 ("Tallinn office entrance code"), and the research-dev association `all_hops@5` wins a18, a19,
a20, a26; v0.7 dev, one insertion, on dev-035 (a false insert). Follow-ups on 26 of 62 research-dev and 24 of 72
v0.7 dev searches past the gates.

## What runs after the freeze (§A9.6, §A9.13 step 5)

Each run once, one at a time, through `eval/research2/a9_harness.py` (the date pin, the device records, A9's
sandbox prefixes), with the frozen file and gate. The wrapper refuses a DEV2 run of an arm without a frozen file, a
file other than the frozen one, or another gate.

1. **Research dev and v0.7 dev:** A0, LLMQ2, LLMQ2-7b.
2. **DEV2:** A0; LLMQ2 (`--reference` the DEV2 A0); LLMQ2-7b. No dream arm, no answers.

```sh
H="python3 eval/research2/a9_harness.py"; B="--sage-bin /tmp/sage-r5d-eval/bin/sage-cli --out-dir /tmp/sage-r5d-eval/res"
F="--prompts eval/research2/a9-prompts/frozen-llmq2.json --gate a5-tight"
Q3=/tmp/sage-r5d-llm-qwen3-14b.toml; Q7=/tmp/sage-r5d-llm-qwen2.5-7b.toml
$H rd A0 --name F-rd-A0 --config $Q3 $B;        $H rd LLMQ2 --name F-rd-LLMQ2 $F --config $Q3 $B
$H rd LLMQ2 --name F-rd-LLMQ2-7b $F --config $Q7 $B
$H v7 A0 --name F-v7-A0 --config $Q3 $B;        $H v7 LLMQ2 --name F-v7-LLMQ2 $F --config $Q3 $B
$H v7 LLMQ2 --name F-v7-LLMQ2-7b $F --config $Q7 $B
$H dev2 A0 --name F-dev2-A0 --config $Q3 $B
$H dev2 LLMQ2 --name F-dev2-LLMQ2 $F --config $Q3 $B --reference /tmp/sage-r5d-eval/res/F-dev2-A0.json
$H dev2 LLMQ2 --name F-dev2-LLMQ2-7b $F --config $Q7 $B --reference /tmp/sage-r5d-eval/res/F-dev2-A0.json
```

Operational reading from development (P4): a run's first LLM call can exceed the 120 s timeout while Ollama swaps
one 14B model for another; for LLMQ2 that is an `llm_error`, which makes a decisive run invalid (§A9.3). Loading the
run's model first with a prompt-free `/api/generate` request (`{"model": …, "keep_alive": "60m"}`) avoids it and
changes nothing in the run's requests; every such load is logged.

## The DEV2 analysis script

`eval/research2/a9_dev2.py` computes §A9.8's rules 1–5 from the result files, per decision arm, and the controls the
same way (reported, no rule). `eval/research2/test_a9_dev2.py` checks it on synthetic result files (no split data).
Its manifest for the frozen runs:

```json
{"dev2": {"A0": "/tmp/sage-r5d-eval/res/F-dev2-A0.json", "LLMQ2": "/tmp/sage-r5d-eval/res/F-dev2-LLMQ2.json",
          "LLMQ2-7b": "/tmp/sage-r5d-eval/res/F-dev2-LLMQ2-7b.json"},
 "rd": {"A0": "/tmp/sage-r5d-eval/res/F-rd-A0.json", "LLMQ2": "/tmp/sage-r5d-eval/res/F-rd-LLMQ2.json",
        "LLMQ2-7b": "/tmp/sage-r5d-eval/res/F-rd-LLMQ2-7b.json"},
 "v7": {"A0": "/tmp/sage-r5d-eval/res/F-v7-A0.json", "LLMQ2": "/tmp/sage-r5d-eval/res/F-v7-LLMQ2.json",
        "LLMQ2-7b": "/tmp/sage-r5d-eval/res/F-v7-LLMQ2-7b.json"},
 "refs": {"dev2": "eval/research2/results/baseline-v0.8/dev-A0.json", "rd": "/tmp/sage-r5d-eval/refs/rd-A0.json",
          "v7": "/tmp/sage-r5d-eval/refs/dev-v07-20261129-204505.json"},
 "gold": {"dev2": "<a7_chunks.py gold over the DEV2 A0 sandbox's chunk dump>",
          "rd": "/tmp/sage-r5d-eval/refs/cube-R3-gold-rd.json", "v7": "/tmp/sage-r5d-eval/refs/cube-R3-gold-v7.json"},
 "frozen": {"LLMQ2": {"prompts_sha256": "c96605c0a6314c46ae938a83080dc0aafb1de497b808f6e75fe6753c64417b58",
                      "model": "qwen3:14b", "search_params_hash": "890d96b4b1ddfa02"}}}
```

DEV2's rules for LLMQ2 (§A9.8): rule 1 (the plain path against the references; every LLMQ record carrying the
frozen set, model and `params_hash`; no `llm_error`, no thinking content, `think: false` in the requests); rule 3
(false inserts at most 1 of 15 DEV2 unanswerables, 1 of 15 research-dev unanswerables, 3 of 77 v0.7 dev questions,
at `a5-tight`, no further tightening); rule 4 (DEV2 association `all_hops@5` net at least +4 of 26 and no lost
question in any category on DEV2, research dev and v0.7 dev, K = 5 and 10); rule 5 (pass goes to SEALED2 once, after
the sealed analysis script is committed; fail stops). Rule 2 (precision) is DREAM2's and doesn't apply.
