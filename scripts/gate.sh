#!/bin/sh
# The repository's gate (AGENTS.md). Plain shell and cargo; caster is not used to develop caster.
#
#   sh scripts/gate.sh [--full]  the full gate on the working tree: fmt, clippy, every workspace test, xtask check.
#                                A pass on a clean worktree is recorded as `pass <HEAD tree> full <secs> <utc>` in
#                                <git common dir>/gate.log, which the pre-push hook requires for each pushed tip.
#   sh scripts/gate.sh --commit  the commit gate: fmt, genericity of the index, then clippy, the workspace binaries
#                                and the tests of the packages the staged paths touch; the full gate instead when a
#                                staged path is a workspace-wide input.
#   sh scripts/gate.sh --fast    the docs-only gate: genericity of the staged files.
#   sh scripts/gate.sh --map     reads paths on stdin, one per line, and prints the gate they need: `fast` (every
#                                path a doc), `full` (a workspace-wide input) or `commit [<package>...]`.
#
# The pre-commit hook (scripts/git-hooks/pre-commit) runs the mode --map names. The full gate runs once per batch:
# run it by hand on the chain's tip every few changes and before a push (the pre-push hook runs it when the pushed
# tip is HEAD of a clean worktree), and after a rebase moved a commit, since a rebase runs no hook. On a machine
# short of memory, CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 lighten it.

# The gate a list of paths needs, by a small explicit table. A path the table does not name, and that is not a
# doc, adds no package: the full gate checks it before the push.
map() {
  root=$1
  docs=yes
  full=no
  n=0
  pkgs=
  while IFS= read -r p; do
    [ -n "$p" ] || continue
    n=$((n + 1))
    pkg=
    case $p in
      Cargo.toml | Cargo.lock | rust-toolchain.toml | .cargo/* | clippy.toml | .clippy.toml | scripts/gate.sh | \
        scripts/git-hooks/*) full=yes ;;
      # Outside the workspace (Cargo.toml `exclude`): the full gate does not build it; xtask ci's app steps do.
      crates/caster-app/*) ;;
      crates/*/*)
        pkg=${p#crates/}
        pkg=${pkg%%/*}
        # A workspace crate's package name is its dir name; a dir that is not a crate takes the full gate.
        [ -f "$root/crates/$pkg/Cargo.toml" ] || { pkg= full=yes; }
        ;;
      xtask/*) pkg=xtask ;;
      templates/* | plugin/*) pkg=caster-templates ;;
      methodology/*) pkg=caster-contracts ;;
    esac
    case $p in
      *.md | docs/* | methodology/*) ;;
      *) docs=no ;;
    esac
    [ -n "$pkg" ] && pkgs="$pkgs$pkg
"
  done
  if [ "$full" = yes ]; then
    echo full
  elif [ "$docs" = yes ] && [ "$n" -gt 0 ]; then
    echo fast
  else
    # shellcheck disable=SC2046
    echo commit $(printf '%s' "$pkgs" | LC_ALL=C sort -u)
  fi
}

if [ "${1:-}" = "--map" ]; then
  map "$(cd "$(dirname "$0")/.." && pwd)"
  exit $?
fi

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

# HEAD when the worktree has no staged, unstaged or untracked change and no file git is told to skip
# (assume-unchanged or skip-worktree), else nothing.
clean_head() {
  [ -z "$(git --no-optional-locks status --porcelain --untracked-files=normal)" ] || return 0
  [ -z "$(git ls-files -v | grep '^[a-zS]')" ] || return 0
  git rev-parse -q --verify HEAD
}

full() {
  before=$(clean_head)
  start=$(date +%s)
  step 'cargo fmt --all -- --check' || exit $?
  step 'cargo clippy --workspace --all-targets --locked -- -D warnings' || exit $?
  step 'cargo test --workspace --locked --features caster-claude/canary-endpoint' || exit $?
  step 'cargo run -q -p xtask --locked -- check' || exit $?
  if [ -n "$before" ] && [ "$(clean_head)" = "$before" ]; then
    common=$(cd "$(git rev-parse --git-common-dir)" && pwd -P) || exit 1
    tree=$(git rev-parse "$before^{tree}") || exit 1
    printf 'pass %s full %s %s\n' "$tree" "$(($(date +%s) - start))" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
      >>"$common/gate.log" || exit 1
    echo "gate: passed; recorded for tree $(printf '%s' "$tree" | cut -c1-7) in $common/gate.log" >&2
  else
    echo "gate: passed (not recorded: the worktree had changes or skip-flagged files, or HEAD moved); git status:" >&2
    git --no-optional-locks status --short --untracked-files=normal | head -n 20 >&2
  fi
}

commit() {
  paths=$(git -c core.quotePath=false diff --cached --name-only --no-renames) || exit 1
  plan=$(printf '%s\n' "$paths" | map "$top") || exit 1
  # shellcheck disable=SC2086
  set -- $plan
  if [ "$1" = full ]; then
    echo "gate: a staged path is a workspace-wide input; the full gate runs" >&2
    full
    return
  fi
  shift
  step 'cargo fmt --all -- --check' || exit $?
  step 'cargo run -q -p xtask --locked -- genericity --staged' || exit $?
  if [ $# -eq 0 ]; then
    echo "gate: passed (the staged paths touch no package)" >&2
    return
  fi
  flags=
  features=
  for p in "$@"; do
    flags="$flags -p $p"
    [ "$p" = caster-claude ] && features=' --features caster-claude/canary-endpoint'
  done
  step "cargo clippy$flags --all-targets --locked -- -D warnings" || exit $?
  step 'cargo build --workspace --bins --locked' || exit $?
  step "CI=true cargo test$flags --locked$features" || exit $?
  echo "gate: passed for$flags; the full gate runs before the push" >&2
}

case ${1:-} in
  "" | --full) full ;;
  --commit) commit ;;
  --fast) step 'cargo run -q -p xtask --locked -- genericity --staged' || exit $? ;;
  *)
    echo "gate: unknown mode $1 (--full, --commit, --fast or --map)" >&2
    exit 2
    ;;
esac
