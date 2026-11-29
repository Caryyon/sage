#!/usr/bin/env bash
# release.sh — build a SAGE release for this machine, the way .github/workflows/release.yml
# does for every platform:
#   1. fetch the bundled model files (scripts/fetch-models.sh: pinned, SHA-256 checked),
#   2. build the product binaries with the committed Cargo.lock: `sage` (sage-cli) with
#      --features bundled-models, the others without it (only the CLI uses the bundled
#      embedder; sage-api would otherwise carry an unused ~134 MB copy of the model),
#   3. check the CLI bundles the model (works offline on first run),
#   4. package them as releases/v<version>/sage-v<version>-<host>.tar.gz with SHA256SUMS.txt.
#
# Usage: scripts/release.sh          (honours CARGO_TARGET_DIR)
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

version="$(grep '^version' Cargo.toml | head -1 | cut -d'"' -f2)"
host="$(rustc -vV | sed -n 's/^host: //p')"
target_dir="${CARGO_TARGET_DIR:-target}"
release_dir="releases/v${version}"
name="sage-v${version}-${host}"

echo "==> SAGE v${version} for ${host}"

echo "==> fetching bundled model files"
scripts/fetch-models.sh

others=(sage-node sage-api sage_chat sage-template sage-curriculum sage-network-server)
bin_args=()
for b in "${others[@]}"; do
    bin_args+=(--bin "$b")
done

echo "==> building (release)"
cargo build --release --locked "${bin_args[@]}"
echo "==> building sage-cli (release, --features bundled-models)"
cargo build --release --locked --features bundled-models --bin sage-cli

bin_dir="${target_dir}/release"
if ! "${bin_dir}/sage-cli" version | grep 'bundled-models' >/dev/null; then
    echo "error: ${bin_dir}/sage-cli was not built with bundled-models" >&2
    exit 1
fi

echo "==> packaging"
rm -rf "${release_dir:?}/${name}"
mkdir -p "${release_dir}/${name}"
cp "${bin_dir}/sage-cli" "${release_dir}/${name}/sage"
for b in "${others[@]}"; do
    cp "${bin_dir}/${b}" "${release_dir}/${name}/"
done
cp install.sh "${release_dir}/${name}/"
tar -C "${release_dir}" -czf "${release_dir}/${name}.tar.gz" "${name}"
rm -rf "${release_dir:?}/${name}"

(
    cd "${release_dir}"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum ./*.tar.gz >SHA256SUMS.txt
    else
        shasum -a 256 ./*.tar.gz >SHA256SUMS.txt
    fi
)

echo
echo "Release v${version} artifacts in ${release_dir}/:"
ls -lh "${release_dir}/"
echo
echo "Other platforms: push a v* tag; .github/workflows/release.yml builds and uploads them."
