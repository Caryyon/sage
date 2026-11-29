# models/

Model files that a `--features bundled-models` build compiles into the SAGE binary, so a
release works fully offline on first run. Everything in this directory except this README is
git-ignored.

Fetch the files (pinned HuggingFace commit, SHA-256 verified) before building:

```bash
scripts/fetch-models.sh
cargo build --release --features bundled-models
```

Without the files, a `bundled-models` build fails with "couldn't read .../models/...".
Default builds don't need this directory: they download the model on first use into
`$SAGE_HOME/models/fastembed/` (`sage::paths::fastembed_cache_dir()`).

## Contents

`bge-small-en-v1.5/`: SAGE's default embedder, `fastembed:bge-small-en-v1.5`
(BAAI bge-small-en-v1.5, fp32 ONNX export from
[Xenova/bge-small-en-v1.5](https://huggingface.co/Xenova/bge-small-en-v1.5) at commit
`ea104dacec62c0de699686887e3f920caeb4f3e3`, MIT licence). These are exactly the files
fastembed 4.9.1 loads for `EmbeddingModel::BGESmallENV15`; bundled and downloaded builds
produce bit-identical embeddings.

| file | bytes | sha256 |
|---|---|---|
| `model.onnx` (remote `onnx/model.onnx`) | 133,093,490 | `828e1496d7fabb79cfa4dcd84fa38625c0d3d21da474a00f08db0f559940cf35` |
| `tokenizer.json` | 711,396 | `d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66` |
| `config.json` | 683 | `fa73f90bf92c8cace1fbcb709626306f2bdbc9ea3e5b5f94b440df9b6aa56350` |
| `special_tokens_map.json` | 125 | `b6d346be366a7d1d48332dbc9fdf3bf8960b5d879522b7799ddba59e76237ee3` |
| `tokenizer_config.json` | 366 | `9261e7d79b44c8195c1cada2b453e55b00aeb81e907a6664974b4d7776172ab3` |

To change the bundled model, update `scripts/fetch-models.sh`, `src/embed/bundled.rs`
(`BUNDLED_ID` and the file names) and the model's pinned `revision` in `src/embed/fast.rs`
together.
