#!/bin/sh
# The repository's gate (AGENTS.md): the checks every commit passes. Plain shell and cargo; caster is not used to
# develop caster.
#
#   sh scripts/gate.sh          the full gate on the working tree: fmt, clippy, every workspace test, xtask check
#   sh scripts/gate.sh --fast   the docs-only gate: genericity of the staged files
#
# The pre-commit hook (scripts/git-hooks/pre-commit) runs it; run it by hand after a rebase moved a commit, since a
# rebase runs no hook. On a machine short of memory, CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 lighten it.

# Each step runs without the variables git exports to a hook to locate the repository: a step finds the repository
# from its own directory, so a test's `git init` in a scratch dir never acts on this one.
step() {
  echo "gate: $1" >&2
  (
    unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES \
      GIT_COMMON_DIR GIT_NAMESPACE GIT_PREFIX GIT_QUARANTINE_PATH
    sh -c "$1"
  )
}

top=$(git rev-parse --show-toplevel) || exit 1
cd "$top" || exit 1

if [ "${1:-}" = "--fast" ]; then
  step 'cargo run -q -p xtask --locked -- genericity --staged'
  exit $?
fi

step 'cargo fmt --all -- --check' || exit $?
step 'cargo clippy --workspace --all-targets --locked -- -D warnings' || exit $?
step 'cargo test --workspace --locked --features caster-claude/canary-endpoint' || exit $?
step 'cargo run -q -p xtask --locked -- check' || exit $?
echo "gate: passed" >&2
