#!/usr/bin/env bash
# fetch-models.sh — download the model files that `--features bundled-models` compiles into
# the SAGE binary, and verify their SHA-256 checksums.
#
# The bundled model is SAGE's default embedder, `fastembed:bge-small-en-v1.5`: the exact
# files fastembed 4.9.1 loads for `EmbeddingModel::BGESmallENV15` (repo
# Xenova/bge-small-en-v1.5, `onnx/model.onnx` plus the four tokenizer files), pinned to one
# HuggingFace commit so a bundled build and a downloading build embed identically.
#
# Usage: scripts/fetch-models.sh            # into ./models (the repo's models/ dir)
#        HF_ENDPOINT=https://mirror.example scripts/fetch-models.sh
# Then:  cargo build --release --features bundled-models
#
# Idempotent: files already present with the right checksum are not downloaded again.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
endpoint="${HF_ENDPOINT:-https://huggingface.co}"
endpoint="${endpoint%/}"

hf_repo="Xenova/bge-small-en-v1.5"
revision="ea104dacec62c0de699686887e3f920caeb4f3e3"
dest="$repo_root/models/bge-small-en-v1.5"

# remote path | local name | sha256
files=(
    "onnx/model.onnx|model.onnx|828e1496d7fabb79cfa4dcd84fa38625c0d3d21da474a00f08db0f559940cf35"
    "tokenizer.json|tokenizer.json|d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66"
    "config.json|config.json|fa73f90bf92c8cace1fbcb709626306f2bdbc9ea3e5b5f94b440df9b6aa56350"
    "special_tokens_map.json|special_tokens_map.json|b6d346be366a7d1d48332dbc9fdf3bf8960b5d879522b7799ddba59e76237ee3"
    "tokenizer_config.json|tokenizer_config.json|9261e7d79b44c8195c1cada2b453e55b00aeb81e907a6664974b4d7776172ab3"
)

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

command -v curl >/dev/null 2>&1 || { echo "error: curl is required" >&2; exit 1; }
mkdir -p "$dest"

for entry in "${files[@]}"; do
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
        echo "error: checksum mismatch for $name" >&2
        echo "  expected $want" >&2
        echo "  got      $got" >&2
        exit 1
    fi
    mv -f "$tmp" "$target"
    echo "ok        $name"
done

echo "models ready in $dest"
