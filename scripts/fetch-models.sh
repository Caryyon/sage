#!/usr/bin/env bash
# fetch-models.sh — download the model files that `--features bundled-models` compiles into
# the SAGE binary, and verify their SHA-256 checksums.
#
# Two models, each pinned to one HuggingFace commit so a bundled build and a downloading
# build behave identically:
#
# - models/bge-small-en-v1.5/: SAGE's default embedder, `fastembed:bge-small-en-v1.5`, the
#   exact files fastembed 4.9.1 loads for `EmbeddingModel::BGESmallENV15` (repo
#   Xenova/bge-small-en-v1.5, fp32 `onnx/model.onnx` plus the four tokenizer files).
#   Must match `src/embed/bundled.rs` and the revision in `src/embed/fast.rs`.
# - models/jina-reranker-v1-turbo-en/: the search reranker,
#   `fastembed:jina-reranker-v1-turbo-en` (repo jinaai/jina-reranker-v1-turbo-en, int8
#   `onnx/model_quantized.onnx` plus the four tokenizer files). Must match the spec and the
#   `bundled` module in `src/embed/rerank.rs`.
#
# With `--observatory`, also the Observatory's crisis encoder (the Observatory image only; the
# core product doesn't need it, and it is read at run time, not compiled in):
#
# - models/paraphrase-multilingual-minilm-l12-v2/: the multilingual sentence encoder behind the
#   semantic crisis check (`src/observatory/curate/crisis/semantic.rs`), repo
#   Xenova/paraphrase-multilingual-MiniLM-L12-v2 (the ONNX export of
#   sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2, Apache-2.0), int8
#   `onnx/model_quantized.onnx` (118 MB) plus the tokenizer files. Must match the `encoder` in
#   `data/observatory/crisis-semantic.json`.
#
# Usage: scripts/fetch-models.sh            # into ./models (the repo's models/ dir)
#        scripts/fetch-models.sh --observatory
#        HF_ENDPOINT=https://mirror.example scripts/fetch-models.sh
# Then:  cargo build --release --features bundled-models
#
# Idempotent: files already present with the right checksum are not downloaded again.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
endpoint="${HF_ENDPOINT:-https://huggingface.co}"
endpoint="${endpoint%/}"

# Entries: remote path | local name | sha256

embedder_repo="Xenova/bge-small-en-v1.5"
embedder_revision="ea104dacec62c0de699686887e3f920caeb4f3e3"
embedder_dest="$repo_root/models/bge-small-en-v1.5"
embedder_files=(
    "onnx/model.onnx|model.onnx|828e1496d7fabb79cfa4dcd84fa38625c0d3d21da474a00f08db0f559940cf35"
    "tokenizer.json|tokenizer.json|d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66"
    "config.json|config.json|fa73f90bf92c8cace1fbcb709626306f2bdbc9ea3e5b5f94b440df9b6aa56350"
    "special_tokens_map.json|special_tokens_map.json|b6d346be366a7d1d48332dbc9fdf3bf8960b5d879522b7799ddba59e76237ee3"
    "tokenizer_config.json|tokenizer_config.json|9261e7d79b44c8195c1cada2b453e55b00aeb81e907a6664974b4d7776172ab3"
)

reranker_repo="jinaai/jina-reranker-v1-turbo-en"
reranker_revision="b8c14f4e723d9e0aab4732a7b7b93741eeeb77c2"
reranker_dest="$repo_root/models/jina-reranker-v1-turbo-en"
reranker_files=(
    "onnx/model_quantized.onnx|model_quantized.onnx|3defdef1ae34e119bd704216087743e79665934c96aebabcb6077c239dc3ae66"
    "tokenizer.json|tokenizer.json|0046da43cc8c424b317f56b092b0512aaaa65c4f925d2f16af9d9eeb4d0ef902"
    "config.json|config.json|e050ff6a15ae9295e84882fa0e98051bd8754856cd5201395ebf00ce9f2d609b"
    "special_tokens_map.json|special_tokens_map.json|06e405a36dfe4b9604f484f6a1e619af1a7f7d09e34a8555eb0b77b66318067f"
    "tokenizer_config.json|tokenizer_config.json|d291c6652d96d56ffdbcf1ea19d9bae5ed79003f7648c627e725a619227ce8fa"
)

crisis_repo="Xenova/paraphrase-multilingual-MiniLM-L12-v2"
crisis_revision="2c4055b12046f11709e9df2c122e59ffbdc2f900"
crisis_dest="$repo_root/models/paraphrase-multilingual-minilm-l12-v2"
crisis_files=(
    "onnx/model_quantized.onnx|model_quantized.onnx|66fc00f5f29afcaff34092e1bdd20008ca3918265a82fb9695a551e510cc4ebc"
    "tokenizer.json|tokenizer.json|b60b6b43406a48bf3638526314f3d232d97058bc93472ff2de930d43686fa441"
    "config.json|config.json|05b570bff786faa5c4604152aa16f19f77ed6dfc31e47dd0f3dd987078693ac7"
    "special_tokens_map.json|special_tokens_map.json|06e405a36dfe4b9604f484f6a1e619af1a7f7d09e34a8555eb0b77b66318067f"
    "tokenizer_config.json|tokenizer_config.json|3f5961b9ac86288cccdb97f32fb848d6187c78e1603958c53f3ea1f296b7d8a2"
)

observatory=0
for arg in "$@"; do
    case "$arg" in
        --observatory) observatory=1 ;;
        *) echo "error: unknown argument $arg (usage: scripts/fetch-models.sh [--observatory])" >&2; exit 2 ;;
    esac
done

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

# fetch <hf repo> <revision> <dest dir> <entry>...
fetch() {
    local hf_repo="$1" revision="$2" dest="$3"
    shift 3
    mkdir -p "$dest"
    local entry remote name want target url tmp got
    for entry in "$@"; do
        IFS='|' read -r remote name want <<<"$entry"
        target="$dest/$name"
        if [[ -f "$target" ]] && [[ "$(sha256 "$target")" == "$want" ]]; then
            echo "ok        $name (already present)"
            continue
        fi
        url="$endpoint/$hf_repo/resolve/$revision/$remote"
        echo "fetching  $name  <-  $url"
        tmp="$target.part"
        curl --fail --location --retry 3 --silent --show-error --output "$tmp" "$url"
        got="$(sha256 "$tmp")"
        if [[ "$got" != "$want" ]]; then
            rm -f "$tmp"
            echo "error: checksum mismatch for $hf_repo $name" >&2
            echo "  expected $want" >&2
            echo "  got      $got" >&2
            exit 1
        fi
        mv -f "$tmp" "$target"
        echo "ok        $name"
    done
    echo "ready     $dest"
}

command -v curl >/dev/null 2>&1 || { echo "error: curl is required" >&2; exit 1; }

echo "embedder  $embedder_repo @ $embedder_revision"
fetch "$embedder_repo" "$embedder_revision" "$embedder_dest" "${embedder_files[@]}"
echo "reranker  $reranker_repo @ $reranker_revision"
fetch "$reranker_repo" "$reranker_revision" "$reranker_dest" "${reranker_files[@]}"

if [[ "$observatory" == 1 ]]; then
    echo "crisis    $crisis_repo @ $crisis_revision"
    fetch "$crisis_repo" "$crisis_revision" "$crisis_dest" "${crisis_files[@]}"
fi
echo "models ready in $repo_root/models"
