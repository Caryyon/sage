# models/

Model files that a `--features bundled-models` build compiles into the SAGE binary, so a
release learns, searches and reranks fully offline on first run. Everything in this directory
except this README is git-ignored.

Fetch the files (pinned HuggingFace commits, SHA-256 verified, idempotent) before building:

```bash
scripts/fetch-models.sh
cargo build --release --features bundled-models
```

`bundled-models` bundles both models below; it implies `bundled-reranker`, which bundles only
the reranker. Without the files, a bundled build fails with "couldn't read .../models/...".
Default builds don't need this directory: they download the embedder on first use into
`$SAGE_HOME/models/fastembed/` (`sage::paths::fastembed_cache_dir()`), and use the reranker
only if its files are already there (it is never downloaded implicitly; without it search
ranks by fused dense + keyword scores, and `sage status` says so).

The bundled files add about 174 MB to `sage-cli` (the two ONNX files plus their tokenizers):
a Linux x86_64 release build is 229 MB bundled, 55 MB without.

## Contents

### `bge-small-en-v1.5/`

SAGE's default embedder, `fastembed:bge-small-en-v1.5` (BAAI bge-small-en-v1.5, fp32 ONNX
export from [Xenova/bge-small-en-v1.5](https://huggingface.co/Xenova/bge-small-en-v1.5) at
commit `ea104dacec62c0de699686887e3f920caeb4f3e3`, MIT licence). These are exactly the files
fastembed 4.9.1 loads for `EmbeddingModel::BGESmallENV15`; bundled and downloaded builds
produce bit-identical embeddings.

| file | bytes | sha256 |
|---|---|---|
| `model.onnx` (remote `onnx/model.onnx`) | 133,093,490 | `828e1496d7fabb79cfa4dcd84fa38625c0d3d21da474a00f08db0f559940cf35` |
| `tokenizer.json` | 711,396 | `d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66` |
| `config.json` | 683 | `fa73f90bf92c8cace1fbcb709626306f2bdbc9ea3e5b5f94b440df9b6aa56350` |
| `special_tokens_map.json` | 125 | `b6d346be366a7d1d48332dbc9fdf3bf8960b5d879522b7799ddba59e76237ee3` |
| `tokenizer_config.json` | 366 | `9261e7d79b44c8195c1cada2b453e55b00aeb81e907a6664974b4d7776172ab3` |

### `jina-reranker-v1-turbo-en/`

The search reranker, `fastembed:jina-reranker-v1-turbo-en` (a 6-layer English cross-encoder,
37.8M parameters, int8 ONNX export `onnx/model_quantized.onnx` from
[jinaai/jina-reranker-v1-turbo-en](https://huggingface.co/jinaai/jina-reranker-v1-turbo-en)
at commit `b8c14f4e723d9e0aab4732a7b7b93741eeeb77c2`, Apache-2.0 licence). It reorders the 10
best hybrid search candidates; see `src/embed/rerank.rs` and `eval/results/tuning-v0.7.md`.

| file | bytes | sha256 |
|---|---|---|
| `model_quantized.onnx` (remote `onnx/model_quantized.onnx`) | 38,295,104 | `3defdef1ae34e119bd704216087743e79665934c96aebabcb6077c239dc3ae66` |
| `tokenizer.json` | 2,030,772 | `0046da43cc8c424b317f56b092b0512aaaa65c4f925d2f16af9d9eeb4d0ef902` |
| `config.json` | 1,206 | `e050ff6a15ae9295e84882fa0e98051bd8754856cd5201395ebf00ce9f2d609b` |
| `special_tokens_map.json` | 280 | `06e405a36dfe4b9604f484f6a1e619af1a7f7d09e34a8555eb0b77b66318067f` |
| `tokenizer_config.json` | 1,215 | `d291c6652d96d56ffdbcf1ea19d9bae5ed79003f7648c627e725a619227ce8fa` |

### `paraphrase-multilingual-minilm-l12-v2/` (Observatory image only, `--observatory`)

The encoder of the Observatory's semantic crisis check
(`src/observatory/curate/crisis/semantic.rs`), read at run time, not compiled in:
sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2 (Apache-2.0), the int8 ONNX export
from [Xenova/paraphrase-multilingual-MiniLM-L12-v2](https://huggingface.co/Xenova/paraphrase-multilingual-MiniLM-L12-v2)
at `2c4055b12046f11709e9df2c122e59ffbdc2f900`:

| file | SHA-256 |
|---|---|
| `model_quantized.onnx` (118 MB) | `66fc00f5f29afcaff34092e1bdd20008ca3918265a82fb9695a551e510cc4ebc` |
| `tokenizer.json` | `b60b6b43406a48bf3638526314f3d232d97058bc93472ff2de930d43686fa441` |
| `config.json` | `05b570bff786faa5c4604152aa16f19f77ed6dfc31e47dd0f3dd987078693ac7` |
| `special_tokens_map.json` | `06e405a36dfe4b9604f484f6a1e619af1a7f7d09e34a8555eb0b77b66318067f` |
| `tokenizer_config.json` | `3f5961b9ac86288cccdb97f32fb848d6187c78e1603958c53f3ea1f296b7d8a2` |

`scripts/fetch-models.sh --observatory` fetches it; `Dockerfile.observatory` copies it to
`/usr/local/share/sage/models/`. The classifier on it (`data/observatory/crisis-semantic.json`)
was trained on these exact files: retrain it (`eval/observatory/crisis-semantic/train.py`) when
they change.

## Changing a bundled model

- Embedder: update `scripts/fetch-models.sh`, `src/embed/bundled.rs` (`BUNDLED_ID` and the
  file names) and the model's pinned `revision` in `src/embed/fast.rs` together.
- Reranker: update `scripts/fetch-models.sh` and, in `src/embed/rerank.rs`, the spec's
  `revision` and `onnx_file`, the `bundled` module's file names and its table of checksums
  together.
