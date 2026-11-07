#!/bin/sh
# Installs caster, caster-cockpit and caster-guard from a GitHub release of Casadororo/caster.
#
# The repository is private, so the download goes through an authenticated GitHub CLI (`gh auth login` first).
# The archive is verified against the release's sha256sums.txt before anything is installed.
#
# Usage: sh scripts/install.sh [--version vX.Y.Z] [--dir DIR] [--repo OWNER/NAME]
#   --version  the release tag (default: the latest release)
#   --dir      where the binaries go (default: $HOME/.local/bin)
set -eu

repo="Casadororo/caster"
version=""
dir="${HOME:-}/.local/bin"

while [ $# -gt 0 ]; do
  case "$1" in
    --version) version="${2:?--version needs a value}"; shift 2 ;;
    --dir) dir="${2:?--dir needs a value}"; shift 2 ;;
    --repo) repo="${2:?--repo needs a value}"; shift 2 ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "install: unknown argument $1" >&2; exit 2 ;;
  esac
done

fail() { echo "install: $*" >&2; exit 1; }

command -v gh >/dev/null 2>&1 || fail "the GitHub CLI (gh) is required: https://cli.github.com, then gh auth login"
gh auth status >/dev/null 2>&1 || fail "gh is not authenticated: run gh auth login (the repository is private)"

case "$(uname -s)" in
  Linux) os="unknown-linux-gnu" ;;
  Darwin) os="apple-darwin" ;;
  *) fail "unsupported OS $(uname -s); on Windows use scripts/install.ps1" ;;
esac
case "$(uname -m)" in
  x86_64|amd64) arch="x86_64" ;;
  aarch64|arm64) arch="aarch64" ;;
  *) fail "unsupported architecture $(uname -m)" ;;
esac
target="$arch-$os"

if [ -z "$version" ]; then
  version="$(gh release view -R "$repo" --json tagName -q .tagName)" || fail "cannot find the latest release of $repo"
fi
name="caster-$version-$target"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "install: downloading $name from $repo"
gh release download "$version" -R "$repo" -p "$name.tar.gz" -p sha256sums.txt -D "$tmp" \
  || fail "cannot download $name.tar.gz and sha256sums.txt"

expected="$(grep " $name.tar.gz\$" "$tmp/sha256sums.txt" | cut -d' ' -f1)"
[ -n "$expected" ] || fail "sha256sums.txt has no entry for $name.tar.gz"
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$tmp/$name.tar.gz" | cut -d' ' -f1)"
else
  actual="$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d' ' -f1)"
fi
[ "$expected" = "$actual" ] || fail "checksum mismatch for $name.tar.gz"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dir"
for bin in caster caster-cockpit caster-guard; do
  install -m 0755 "$tmp/$name/$bin" "$dir/$bin"
done
echo "install: caster $version installed in $dir"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "install: add $dir to PATH" ;;
esac
echo "install: next, in a project: caster setup, then caster doctor"
