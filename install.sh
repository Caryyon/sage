#!/bin/sh
# SAGE installer: downloads a release binary from GitHub, checks its SHA-256 against the
# release's SHA256SUMS and installs `sage` to ~/.local/bin (no sudo).
#
#   curl -fsSL https://raw.githubusercontent.com/Caryyon/sage/v0.9.0/install.sh | sh
#   curl -fsSL .../install.sh | sh -s -- --prefix /opt/sage
#
# Options (or the environment variables in brackets):
#   --prefix DIR     install to DIR/bin/sage                [SAGE_PREFIX, default ~/.local]
#   --version TAG    release tag to install                 [SAGE_VERSION, default v0.9.0]
#   --base-url URL   where the release files are (testing)  [SAGE_DOWNLOAD_BASE,
#                    default https://github.com/Caryyon/sage/releases/download/TAG]
#   --help
#
# Release binaries: Linux x86_64 and arm64 (glibc 2.34 or newer, OpenSSL 3), macOS Apple
# Silicon and Intel. Elsewhere the script says how to build from source; on Windows, run it
# inside WSL 2 (Ubuntu 22.04 or newer).
#
# macOS: the binary is ad-hoc signed, not notarized by Apple. Files downloaded with curl or
# wget carry no quarantine flag, so Gatekeeper does not block them. If the installed copy
# does carry com.apple.quarantine (for example, the release files came from a browser
# download via --base-url), the script removes that flag from that one file, only after its
# SHA-256 matched SHA256SUMS, and says so. It never changes Gatekeeper's settings.
#
# POSIX sh; needs curl or wget, tar, gzip, and sha256sum, shasum or openssl.

set -eu

REPO="Caryyon/sage"
VERSION="${SAGE_VERSION:-v0.9.0}"
PREFIX="${SAGE_PREFIX:-${HOME:?HOME is not set}/.local}"
BASE_URL="${SAGE_DOWNLOAD_BASE:-}"
# The oldest glibc the gnu build runs on (from its versioned symbols).
MIN_GLIBC="2.34"

die() {
    printf 'sage install: error: %s\n' "$1" >&2
    shift
    for line in "$@"; do printf '  %s\n' "$line" >&2; done
    exit 1
}
say() { printf '%s\n' "$*"; }

usage() {
    cat <<'EOF_USAGE'
Install SAGE from a GitHub release: download, check SHA-256, install to PREFIX/bin/sage.

  install.sh [--prefix DIR] [--version TAG] [--base-url URL]

  --prefix DIR     install to DIR/bin/sage (default ~/.local; env SAGE_PREFIX)
  --version TAG    release tag (default v0.9.0; env SAGE_VERSION)
  --base-url URL   where the release files are, for mirrors and testing
                   (default https://github.com/Caryyon/sage/releases/download/TAG;
                   env SAGE_DOWNLOAD_BASE)

No sudo is used. Release binaries: Linux x86_64/arm64 (glibc 2.34+), macOS
(Apple Silicon and Intel). On Windows, run it inside WSL 2.
EOF_USAGE
}

from_source() {
    die "$1" "Build from source instead (Rust 1.89 or newer):" \
        "git clone https://github.com/$REPO.git && cd sage && cargo build --release" \
        "cp target/release/sage-cli ~/.local/bin/sage"
}

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) [ $# -ge 2 ] || die "--prefix needs a directory"; PREFIX="$2"; shift 2 ;;
        --prefix=*) PREFIX="${1#--prefix=}"; shift ;;
        --version) [ $# -ge 2 ] || die "--version needs a tag, e.g. v0.9.0"; VERSION="$2"; shift 2 ;;
        --version=*) VERSION="${1#--version=}"; shift ;;
        --base-url) [ $# -ge 2 ] || die "--base-url needs a URL"; BASE_URL="$2"; shift 2 ;;
        --base-url=*) BASE_URL="${1#--base-url=}"; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown option: $1" "Run with --help for the options." ;;
    esac
done

case "$VERSION" in
    v*) ;;
    *) VERSION="v$VERSION" ;;
esac
[ -n "$BASE_URL" ] || BASE_URL="https://github.com/$REPO/releases/download/$VERSION"
BASE_URL="${BASE_URL%/}"
[ -n "$PREFIX" ] || die "--prefix is empty"

# ── platform ─────────────────────────────────────────────────────────────────────────────
os=$(uname -s 2>/dev/null || echo unknown)
arch=$(uname -m 2>/dev/null || echo unknown)
case "$os" in
    Linux) platform="linux" ;;
    Darwin) platform="macos" ;;
    *) from_source "there is no $os binary for SAGE $VERSION (Linux and macOS only; on Windows use WSL 2)." ;;
esac
case "$arch" in
    x86_64|amd64) cpu="x86_64" ;;
    aarch64|arm64) cpu="aarch64" ;;
    *) from_source "there is no $os $arch binary for SAGE $VERSION (only x86_64 and arm64)." ;;
esac
# A shell running under Rosetta on Apple Silicon reports x86_64: install the native build.
if [ "$platform" = macos ] && [ "$cpu" = x86_64 ] \
    && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
    cpu="aarch64"
fi
case "$platform-$cpu" in
    linux-x86_64) label="Linux x86_64" ;;
    linux-aarch64) label="Linux arm64" ;;
    macos-x86_64) label="macOS Intel" ;;
    macos-aarch64) label="macOS Apple Silicon" ;;
esac

# Linux: glibc or musl, and the glibc version.
libc="gnu"
glibc=""
if [ "$platform" = linux ]; then
    if command -v getconf >/dev/null 2>&1 && getconf GNU_LIBC_VERSION >/dev/null 2>&1; then
        glibc=$(getconf GNU_LIBC_VERSION | awk '{print $2}')
    elif ldd --version 2>&1 | grep -qi musl; then
        libc="musl"
    elif [ -n "$(ls /lib/ld-musl-* 2>/dev/null || true)" ]; then
        libc="musl"
    fi
fi
version_lt() { # $1 < $2 for dotted numbers
    [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | head -n1)" = "$1" ]
}
if [ "$libc" = "gnu" ] && [ -n "$glibc" ] && version_lt "$glibc" "$MIN_GLIBC"; then
    libc="old-gnu"
fi

# ── tools ────────────────────────────────────────────────────────────────────────────────
if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL --retry 2 -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -q -O "$2" "$1"; }
else
    die "neither curl nor wget is installed; install one of them and run this again."
fi
if command -v sha256sum >/dev/null 2>&1; then
    sha256() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then
    sha256() { shasum -a 256 "$1" | awk '{print $1}'; }
elif command -v openssl >/dev/null 2>&1; then
    sha256() { openssl dgst -sha256 "$1" | awk '{print $NF}'; }
else
    die "no SHA-256 tool found (sha256sum, shasum or openssl); the download can't be checked."
fi
command -v tar >/dev/null 2>&1 || die "tar is not installed."

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t sage-install)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 130' INT TERM

say "Installing SAGE $VERSION ($label) to $PREFIX/bin"

# ── checksums, then the archive ─────────────────────────────────────────────────────────
fetch "$BASE_URL/SHA256SUMS" "$tmp/SHA256SUMS" \
    || die "could not download $BASE_URL/SHA256SUMS" "Check the version ($VERSION) and your connection."

listed() { awk -v n="$1" '$2 == n || $2 == "*" n { print $1; exit }' "$tmp/SHA256SUMS"; }
if [ "$platform" = macos ]; then
    asset="sage-$VERSION-$cpu-apple-darwin.tar.gz"
else
    gnu_asset="sage-$VERSION-$cpu-unknown-linux-gnu.tar.gz"
    musl_asset="sage-$VERSION-$cpu-unknown-linux-musl.tar.gz"
    case "$libc" in
        gnu) asset="$gnu_asset" ;;
        musl|old-gnu)
            if [ -n "$(listed "$musl_asset")" ]; then
                asset="$musl_asset"
            elif [ "$libc" = musl ]; then
                from_source "this system uses musl libc and SAGE $VERSION has only a glibc binary."
            else
                from_source "this system has glibc $glibc; the SAGE $VERSION binary needs glibc $MIN_GLIBC or newer."
            fi
            ;;
    esac
fi
want=$(listed "$asset")
[ -n "$want" ] || from_source "SAGE $VERSION has no $label binary ($asset is not in its SHA256SUMS)."

say "  downloading $asset"
fetch "$BASE_URL/$asset" "$tmp/$asset" || die "could not download $BASE_URL/$asset"
got=$(sha256 "$tmp/$asset")
[ "$got" = "$want" ] || die "checksum mismatch for $asset; nothing was installed." \
    "expected $want" "got      $got"
say "  SHA-256 verified"

mkdir "$tmp/x"
tar -xzf "$tmp/$asset" -C "$tmp/x" || die "could not unpack $asset"
stem="${asset%.tar.gz}"
bin="$tmp/x/$stem/sage"
[ -f "$bin" ] || die "the archive has no $stem/sage"

# ── install ──────────────────────────────────────────────────────────────────────────────
mkdir -p "$PREFIX/bin" 2>/dev/null || die "could not create $PREFIX/bin" \
    "Choose a directory you can write to with --prefix DIR (installs to DIR/bin)."
[ -w "$PREFIX/bin" ] || die "$PREFIX/bin is not writable." \
    "Choose a directory you can write to with --prefix DIR (installs to DIR/bin)."
dest="$PREFIX/bin/sage"
if ! { cp "$bin" "$dest.tmp.$$" && chmod 755 "$dest.tmp.$$" && mv -f "$dest.tmp.$$" "$dest"; }; then
    rm -f "$dest.tmp.$$"
    die "could not write $dest"
fi
if [ "$platform" = macos ] && command -v xattr >/dev/null 2>&1 \
    && xattr "$dest" 2>/dev/null | grep -qx 'com.apple.quarantine'; then
    # Only this file, and only because its SHA-256 matched SHA256SUMS (see the header).
    xattr -d com.apple.quarantine "$dest" 2>/dev/null \
        && say "  removed the macOS quarantine flag from $dest (checksum verified)"
fi
if ! installed=$("$dest" --version 2>/dev/null); then
    missing=""
    if [ "$platform" = linux ] && command -v ldd >/dev/null 2>&1; then
        missing=$(ldd "$dest" 2>/dev/null | awk '/not found/ {printf "%s ", $1}')
    fi
    if [ -n "$missing" ]; then
        die "installed $dest, but it does not run on this system." \
            "missing shared libraries: $missing" \
            "OpenSSL 3 is libssl3 on Debian/Ubuntu and openssl-libs on Fedora/RHEL."
    fi
    die "installed $dest, but it does not run on this system."
fi
say "  installed $dest ($installed)"

# ── next steps ───────────────────────────────────────────────────────────────────────────
say ""
case ":$PATH:" in
    *":$PREFIX/bin:"*)
        found=$(command -v sage 2>/dev/null || true)
        if [ -n "$found" ] && [ "$found" != "$dest" ]; then
            say "Note: $found comes first on your PATH and is not this install"
            say "(an older SAGE?). Remove it, or put $PREFIX/bin earlier in PATH."
            say ""
        fi
        ;;
    *)
        say "$PREFIX/bin is not on your PATH. Add it, e.g. in ~/.profile:"
        say "  export PATH=\"$PREFIX/bin:\$PATH\""
        say ""
        ;;
esac
data="${SAGE_HOME:-$HOME/.sage}"
if [ -f "$data/hdc_store.bin" ] && [ ! -f "$data/knowledge.bin" ]; then
    say "A v0.6 store is in $data. It is read in place and kept as a backup;"
    say "run 'sage reindex' once to upgrade it (see the README, 'Upgrading from v0.6')."
    say ""
fi
say "Next steps:"
say "  sage learn ~/notes -r                    # learn a folder"
say "  sage ask \"What did I write about X?\"     # an answer with citations, or \"I don't know\""
say "  sage status                              # what SAGE knows and how it answers"
say "Docs: https://github.com/$REPO#readme"
