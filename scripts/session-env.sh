#!/bin/sh
# Claude Code SessionStart hook of this repository (.claude/settings.json, AGENTS.md "One warm target dir").
#
# Every worktree of the repository builds into the main checkout's target dir, so a new worktree under
# .claude/worktrees/ builds warm instead of compiling the workspace from scratch. The hook appends an `export` to
# the file Claude Code names in CLAUDE_ENV_FILE, which it sources before each later shell command of the session
# (https://code.claude.com/docs/en/hooks.md, "Persist environment variables"; on Windows only for hooks that run
# in Git Bash, not PowerShell). It does nothing outside such a hook, and keeps a CARGO_TARGET_DIR already set.

[ -n "${CLAUDE_ENV_FILE:-}" ] || exit 0
[ -z "${CARGO_TARGET_DIR:-}" ] || exit 0

# The git common dir is the main checkout's .git for the main checkout and for every linked worktree alike.
here=$(cd "$(dirname "$0")" && pwd) || exit 0
common=$(git -C "$here" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || exit 0
target="$(dirname "$common")/target"

printf 'export CARGO_TARGET_DIR="%s"\n' "$target" >>"$CLAUDE_ENV_FILE"
exit 0
