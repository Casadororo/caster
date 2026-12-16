#!/bin/sh
# Every check CI runs (.github/workflows/ci.yml), in one local command: sh scripts/gate.sh
# fmt, genericity, clippy, the workspace binaries, every workspace test, xtask check. About 10 minutes; CI runs the
# same on every pull request, so run this by hand only when a change needs more than the pre-PR checks (AGENTS.md).
# On a machine short of memory, CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 lighten it.

step() {
  echo "gate: $1" >&2
  sh -c "$1"
}

cd "$(git rev-parse --show-toplevel)" || exit 1

step 'cargo fmt --all -- --check' || exit $?
step 'cargo run -q -p xtask --locked -- genericity' || exit $?
step 'cargo clippy --workspace --all-targets --locked -- -D warnings' || exit $?
step 'cargo build --workspace --bins --locked' || exit $?
step 'CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint' || exit $?
step 'cargo run -q -p xtask --locked -- check' || exit $?
echo "gate: passed" >&2
