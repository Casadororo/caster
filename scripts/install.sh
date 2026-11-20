#!/bin/sh
# Installs caster, caster-cockpit, caster-engine and caster-guard. caster is private and distributed from source only:
# this script installs from this clone, from the binaries that `cargo xtask dist` wrote, or from the private remote
# with the git credentials you already use. It downloads no release, and nothing comes from crates.io or a site.
#
# Usage: sh scripts/install.sh [--dist DIR | --git URL [--branch B | --tag T | --rev R]] [--root DIR] [--plan]
#   (default)    cargo install --path for each package of this clone (Rust 1.95 or newer)
#   --dist DIR   the binaries of `cargo run -p xtask --locked -- dist` (build/dist), checked against
#                DIR/sha256sums.txt before they are copied
#   --git URL    cargo install --git URL, for example https://github.com/Casadororo/caster.git or
#                git@github.com:Casadororo/caster.git; git fetches with your own credentials
#   --branch, --tag, --rev   the commit of URL to install (default: its default branch)
#   --root DIR   install into DIR/bin (default: cargo's own, ~/.cargo/bin; ~/.local/bin for --dist)
#   --plan       print what would run, and run nothing
#
# The guard is installed in its own cargo invocation (cargo unifies features within one invocation, and the
# guard needs the policy engine without its primary-side rules), with the home, cargo home and source paths
# remapped as `cargo xtask guard-scan` builds it.
set -eu

here="$(cd "$(dirname "$0")/.." && pwd)"
mode=source
dist=""
git_url=""
ref_flag=""
ref_value=""
root=""
plan=false

fail() {
  echo "install: $*" >&2
  exit 1
}

while [ $# -gt 0 ]; do
  case "$1" in
    --dist) dist="${2:?--dist needs a directory}"; mode=dist; shift 2 ;;
    --git) git_url="${2:?--git needs a URL}"; mode=git; shift 2 ;;
    --branch | --tag | --rev)
      [ -z "$ref_flag" ] || fail "give one of --branch, --tag and --rev"
      ref_flag="$1"
      ref_value="${2:?$1 needs a value}"
      shift 2 ;;
    --root) root="${2:?--root needs a directory}"; shift 2 ;;
    --plan) plan=true; shift ;;
    -h | --help) sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "install: unknown argument $1" >&2; exit 2 ;;
  esac
done
[ -z "$dist" ] || [ -z "$git_url" ] || fail "--dist and --git exclude each other"
[ -z "$ref_flag" ] || [ "$mode" = git ] || fail "--branch, --tag and --rev need --git"

# Runs a command, or prints it with --plan.
run() {
  if $plan; then
    echo "$*"
  else
    "$@"
  fi
}

# A path as the native tools see it (C:\... under Git Bash on Windows).
native() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -w "$1"
  else
    printf '%s\n' "$1"
  fi
}

case "$(uname -s)" in
  Linux) os=unknown-linux-gnu; ext="" ;;
  Darwin) os=apple-darwin; ext="" ;;
  MINGW* | MSYS* | CYGWIN*) os=pc-windows-msvc; ext=".exe" ;;
  *) fail "unsupported OS $(uname -s)" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) fail "unsupported architecture $(uname -m)" ;;
esac
target="$arch-$os"

install_dist() {
  [ -d "$dist" ] || fail "no directory $dist: run cargo run -p xtask --locked -- dist first"
  sums="$dist/sha256sums.txt"
  if [ ! -f "$sums" ]; then
    # A common slip: pointing at one build inside the dist dir (build/dist/caster-<version>-<target>).
    parent="$(dirname "$dist")"
    [ ! -f "$parent/sha256sums.txt" ] ||
      fail "$dist has no sha256sums.txt, but its parent does: try --dist $parent (the dir cargo xtask dist wrote, not one build inside it)"
    fail "$dist has no sha256sums.txt, so it is not the output of cargo xtask dist"
  fi
  found=""
  for d in "$dist"/caster-*-"$target"; do
    [ -d "$d" ] || continue
    [ -z "$found" ] || fail "$dist holds more than one build for $target"
    found="$d"
  done
  [ -n "$found" ] || fail "$dist holds no build for $target"
  name="$(basename "$found")"
  for bin in caster caster-cockpit caster-engine caster-guard; do
    file="$name/$bin$ext"
    expected="$(awk -v f="$file" '$2 == f { print $1 }' "$sums")"
    [ -n "$expected" ] || fail "sha256sums.txt has no entry for $file"
    if command -v sha256sum >/dev/null 2>&1; then
      actual="$(sha256sum "$dist/$file" | cut -d' ' -f1)"
    else
      actual="$(shasum -a 256 "$dist/$file" | cut -d' ' -f1)"
    fi
    [ "$expected" = "$actual" ] || fail "checksum mismatch for $file"
  done
  bin_dir="${root:-${HOME:?HOME is not set}/.local}/bin"
  run mkdir -p "$bin_dir"
  for bin in caster caster-cockpit caster-engine caster-guard; do
    run cp "$dist/$name/$bin$ext" "$bin_dir/$bin$ext"
    run chmod 0755 "$bin_dir/$bin$ext"
  done
  $plan || echo "install: $name installed in $bin_dir (checksums verified)"
}

# The guard's rustc flags: RUSTFLAGS, then the remapped paths, most specific last (rustc applies the last
# matching prefix), separated by the unit separator of CARGO_ENCODED_RUSTFLAGS, which keeps paths with spaces
# whole. A remote install builds from cargo's git checkouts, under the cargo home.
guard_flags() {
  sep="$(printf '\037')"
  cargo_home="${CARGO_HOME:-${HOME:?HOME is not set}/.cargo}"
  flags=""
  for w in ${RUSTFLAGS:-}; do flags="$flags$w$sep"; done
  flags="$flags--remap-path-prefix=$(native "$HOME")=/home$sep--remap-path-prefix=$(native "$cargo_home")=/cargo"
  [ "$mode" = git ] || flags="$flags$sep--remap-path-prefix=$(native "$here")=/src"
  printf '%s' "$flags"
}

# One `cargo install`, for package $1.
install_package() {
  pkg="$1"
  if [ "$mode" = git ]; then
    set -- --git "$git_url"
    [ -z "$ref_flag" ] || set -- "$@" "$ref_flag" "$ref_value"
    set -- "$@" "$pkg"
  else
    set -- --path "$here/crates/$pkg"
  fi
  [ -z "$root" ] || set -- "$@" --root "$root"
  if [ "$pkg" != caster-guard ]; then
    run cargo install --locked "$@"
  elif $plan; then
    echo "CARGO_ENCODED_RUSTFLAGS=\"$(guard_flags | tr '\037' ' ')\" cargo install --locked $*"
  else
    env -u RUSTFLAGS CARGO_ENCODED_RUSTFLAGS="$(guard_flags)" cargo install --locked "$@"
  fi
}

if [ "$mode" = dist ]; then
  install_dist
else
  $plan || command -v cargo >/dev/null 2>&1 || fail "cargo is required (Rust 1.95 or newer, from rustup)"
  if [ "$mode" = git ]; then
    # The repository is private: let git fetch, so that your credential helper or SSH key is used.
    export CARGO_NET_GIT_FETCH_WITH_CLI=true
    $plan && echo "export CARGO_NET_GIT_FETCH_WITH_CLI=true"
  fi
  for pkg in caster caster-cockpit caster-engine caster-guard; do
    install_package "$pkg"
  done
  $plan || echo "install: caster, caster-cockpit, caster-engine and caster-guard installed${root:+ in $root/bin}"
fi
$plan || echo "install: next, in a project: caster setup, then caster doctor"
