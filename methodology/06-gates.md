# 06. Gates

**Principle.** The commit is the verify, and the merge is the authoritative gate. A gate is just a command the project already trusts; caster's job is to make sure it runs, runs on the right tree, and cannot be weakened by the work it judges.

## Rule

- **The gate is a command.** `[gate] verify` is any shell command (`cargo test --workspace`, `npm test`, `make check`), run by `sh`. `[gate] fast` is a cheaper command for changes that only touch `fast_paths`, such as docs.
- **Every commit runs the gate** through the pre-commit hook. The hook is plain POSIX sh with the verify command baked in, so humans and executors are gated too, with or without caster installed.
- **A pass counts for one tree and one verify command.** The record in `gate.log` is keyed by the tree hash and a digest of the verify command string; a dirty worktree's run cannot be reused.
- **`gate.log` is a convenience, never the authority.** Any local process could append to it. It only saves re-running the gate on commit.
- **The merge re-runs the gate** on the merged tree with the verify command read from the integration branch, before the merge commit. That run is the authority.
- **Long gates detach.** Claude Code caps a foreground Bash call at 10 minutes, and lanes may not run background tasks, so a gate whose recent median exceeds `detach_after_min` (8) runs detached and the lane polls it.
- **Hooks are never skipped and the hooks dir is never swapped.**

## How caster enforces it

- `caster gate install` renders `.caster/hooks/pre-commit` and `.caster/hooks/pre-push` with the verify command, the fast-path `case` and any chained hooks baked in; `caster gate check` verifies them.
- The pre-commit hook: if `gate.log` already has a pass for the staged tree and the current verify digest, it exits at once; otherwise it picks fast or full from the staged paths, runs the gate, appends the result, then runs chained hooks.
- `caster gate run` runs the gate by hand, reading `verify`, `fast` and `fast_paths` from the trusted config (R-CFG-01), never from the lane's copy. `--detach` returns `GATE_RUNNING` (exit 5) and `caster gate wait --timeout 540` blocks for up to nine minutes, repeatable. Where a detached process cannot survive the end of the tool call, `verify` may be a list of steps and `gate run` resumes from the first unfinished one.
- `caster gate last` shows the last record for a tree; `caster gate run --explain` prints how the mode was chosen.
- `caster lane commit` pins the main root's hooks dir, so a worktree reset of `core.hooksPath` or an edited copy of the hooks never runs.
- The PostToolUse hook flags a commit whose tree has no gate pass: "commit skipped the gate; run `caster gate run` now; the merge re-runs it".
- R-GIT-02 denies `--no-verify` and its prefixes, `-n` on commit or merge (also bundled, as in `-an`), `core.hooksPath` overrides, and variables that disable hooks or redirect git config.
- `caster merge finish` re-runs gate and acceptance with `verify` from the integration HEAD before the merge (R-GATE-01), so a staged change to `caster.toml` cannot weaken the gate that judges it.
- `.caster/hooks/pre-push` rejects other remotes, refs outside `push_refs` and non-fast-forward updates.

## What it costs when skipped

A skipped gate is the most expensive failure in the list of P2 ([01](01-principles.md)): the untested work reaches review, a reviewer spends a full packet on it, and the merge fails anyway. A gate that runs in the foreground past 10 minutes is killed with the tool call and leaves no record, so the lane either retries blind or commits without a pass. The origin project ([case study](case-study.md)) serialized every merge through one integration branch, so one gate run judged each slice; caster keeps that and makes the run read its command from the integration branch.
