#!/bin/sh
# Installs the `whiphand` CLI and terminal UI from a GitHub release:
#
#   curl -fsSL https://raw.githubusercontent.com/PlainBytes/whip-hand/main/scripts/install/install.sh | sh
#
# It downloads this machine's binary (whiphand-<os>-<arch>: Linux x86_64 or
# aarch64, macOS on Apple silicon) and the release's SHA256SUMS, refuses a
# binary whose checksum does not match, and puts it in ~/.local/bin.
#
#   WHIPHAND_VERSION       a release such as 0.5.1 (default: the latest)
#   WHIPHAND_INSTALL_DIR   where to put `whiphand` (default: ~/.local/bin)
#   WHIPHAND_RELEASES_URL  the releases' download base (default: the GitHub
#                          releases; the tests and scripts/package/install-check.mjs
#                          point it at a local server)
set -eu

say() { printf '%s\n' "$*"; }
fail() { printf 'whiphand install: %s\n' "$*" >&2; exit 1; }

from_source="build it from source instead (see CONTRIBUTING.md)"

system=$(uname -s)
machine=$(uname -m)
case "$system" in
  Linux) os=linux ;;
  Darwin) os=macos ;;
  MINGW* | MSYS* | CYGWIN*) fail "this is Windows ($system); install with install.ps1 instead" ;;
  *) fail "there is no Whiphand build for $system; $from_source" ;;
esac
case "$machine" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) fail "there is no Whiphand build for $system on $machine; $from_source" ;;
esac
if [ "$os" = macos ] && [ "$arch" = x86_64 ]; then
  # A shell under Rosetta on Apple silicon says x86_64 too: it gets the native build.
  if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
    arch=aarch64
  else
    fail "Whiphand's macOS build needs Apple silicon; on an Intel Mac, $from_source"
  fi
fi
ASSET="whiphand-$os-$arch"

base=${WHIPHAND_RELEASES_URL:-https://github.com/PlainBytes/whip-hand/releases}
if [ -n "${WHIPHAND_VERSION:-}" ]; then
  release="v${WHIPHAND_VERSION#v}"
  url="$base/download/$release"
else
  release="the latest release"
  url="$base/latest/download"
fi
dir=${WHIPHAND_INSTALL_DIR:-$HOME/.local/bin}

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q -O "$2" "$1"; }
else
  fail "needs curl or wget"
fi
# sha256sum where there is one (Linux), shasum where there is not (macOS).
if sha256sum </dev/null >/dev/null 2>&1; then
  sha256() { sha256sum "$1"; }
elif shasum -a 256 </dev/null >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1"; }
else
  fail "needs sha256sum or shasum"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

say "downloading $url/$ASSET"
fetch "$url/$ASSET" "$tmp/$ASSET" \
  || fail "could not download $url/$ASSET: $release has no build for $os/$arch, or it is unreachable"
fetch "$url/SHA256SUMS" "$tmp/SHA256SUMS" || fail "could not download $url/SHA256SUMS"

expected=$(grep " $ASSET\$" "$tmp/SHA256SUMS" | cut -d ' ' -f 1)
[ -n "$expected" ] || fail "SHA256SUMS lists no $ASSET"
actual=$(sha256 "$tmp/$ASSET" | cut -d ' ' -f 1)
[ "$actual" = "$expected" ] || fail "checksum mismatch for $ASSET; nothing installed"

# Copied in beside the target, then renamed over it: a rename replaces a
# `whiphand` that is running, where writing into it would fail as busy, and
# keeps the macOS build's signature intact.
mkdir -p "$dir"
cp "$tmp/$ASSET" "$dir/.whiphand.new"
chmod 755 "$dir/.whiphand.new"
mv -f "$dir/.whiphand.new" "$dir/whiphand"
say "installed $dir/whiphand ($("$dir/whiphand" --version))"

case ":$PATH:" in
  *":$dir:"*) say "run 'whiphand' for the terminal UI, 'whiphand --help' for the commands" ;;
  *) say "$dir is not on your PATH; add it (e.g. in ~/.profile) to run 'whiphand'" ;;
esac
