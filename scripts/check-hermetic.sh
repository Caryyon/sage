#!/usr/bin/env bash
# check-hermetic.sh — prove the default test suite is hermetic.
#
# Runs `cargo test --lib` and the default integration tests (`--tests`: lib, bin
# and tests/ targets whose required features are enabled) with HOME pointed at a
# fresh, empty temp dir and SAGE_HOME unset. Fails if:
#   * any test failed,
#   * anything was written under that temporary HOME, or
#   * anything under the real data dir (~/.sage, or $SAGE_HOME if set when this
#     script starts) is newer than a marker taken just before the tests ran.
#
# CARGO_HOME and RUSTUP_HOME keep pointing at the real toolchain (and cargo's own
# config, e.g. a global target-dir, still applies). Everything is built first, with
# the network, so the test run itself needs none.
#
# On Linux, when `unshare -rn` and `ip` work, the tests also run in a private
# network namespace with only loopback up: a test that calls Ollama or downloads a
# model fails instead of quietly succeeding. Set SAGE_HERMETIC_NETWORK=1 to skip
# the namespace (writes are still checked).
#
# Usage: scripts/check-hermetic.sh [extra cargo args, e.g. --features research]
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
real_home="${HOME:?HOME must be set}"
real_data_dir="${SAGE_HOME:-$real_home/.sage}"
export CARGO_HOME="${CARGO_HOME:-$real_home/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$real_home/.rustup}"

work="$(mktemp -d "${TMPDIR:-/tmp}/sage-hermetic.XXXXXX")"
fake_home="$work/home"
marker="$work/marker"
mkdir "$fake_home"
cleanup() { rm -rf "$work"; }
trap cleanup EXIT

cd "$repo"

echo "==> building tests (network allowed)"
cargo test --lib --tests --no-run "$@"

untracked_before="$work/untracked.before"
git ls-files --others --directory --no-empty-directory 2>/dev/null | sort >"$untracked_before" || true

netns=0
if [[ "${SAGE_HERMETIC_NETWORK:-0}" != 1 ]] && command -v unshare >/dev/null 2>&1 \
    && command -v ip >/dev/null 2>&1 \
    && unshare -rn sh -c 'ip link set lo up' >/dev/null 2>&1; then
    netns=1
fi

test_cmd=(env -u SAGE_HOME HOME="$fake_home" CARGO_HOME="$CARGO_HOME"
    RUSTUP_HOME="$RUSTUP_HOME" CARGO_NET_OFFLINE=true
    cargo test --lib --tests "$@")

touch "$marker"
echo "==> running tests with HOME=$fake_home, SAGE_HOME unset$( ((netns)) && echo ', loopback-only network')"
set +e
if ((netns)); then
    unshare -rn sh -c 'ip link set lo up && exec "$@"' sh "${test_cmd[@]}"
else
    "${test_cmd[@]}"
fi
test_status=$?
set -e

failed=0
if ((test_status != 0)); then
    echo "FAIL: cargo test exited with status $test_status"
    failed=1
fi

leaks="$(cd "$fake_home" && find . -mindepth 1 -print | sort)"
if [[ -n "$leaks" ]]; then
    echo "FAIL: tests wrote under HOME (they must use paths::HomeGuard or a tempdir):"
    printf '%s\n' "$leaks" | sed 's/^/    /'
    failed=1
fi

if [[ -e "$real_data_dir" ]]; then
    # -H: follow the data dir itself if it is a symlink (e.g. ~/.sage -> /data/sage).
    # `|| true`: with pipefail, `head` closing the pipe (SIGPIPE, >50 changes) or an
    # unreadable subdirectory would otherwise abort the script under `set -e` before
    # it reports anything.
    changed="$(find -H "$real_data_dir" -newer "$marker" -print 2>/dev/null | head -50 || true)"
    if [[ -n "$changed" ]]; then
        echo "FAIL: the real data dir changed during the test run ($real_data_dir):"
        printf '%s\n' "$changed" | sed 's/^/    /'
        echo "    (if a SAGE node or another process was writing there, stop it and re-run)"
        failed=1
    fi
fi

# Not a failure (other tools may be editing the checkout), but worth seeing: new
# untracked files in the repo, e.g. a model cache dropped into the CWD.
untracked_after="$work/untracked.after"
git ls-files --others --directory --no-empty-directory 2>/dev/null | sort >"$untracked_after" || true
new_files="$(comm -13 "$untracked_before" "$untracked_after" || true)"
if [[ -n "$new_files" ]]; then
    echo "WARN: new untracked files appeared in the repo during the run:"
    printf '%s\n' "$new_files" | sed 's/^/    /'
fi

if ((failed)); then
    exit 1
fi
echo "OK: tests passed; nothing written under HOME; $real_data_dir unchanged$( ((netns)) || echo ' (network NOT isolated)')"
