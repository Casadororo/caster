# caster: how to develop this repository

caster is developed by its owner with Claude Code sessions, one change at a time, each in a git worktree the
session makes itself under `.claude/worktrees/`, with plain git. Never use Claude Code's worktree feature
(`claude --worktree`, the EnterWorktree tool): its session guard blocks ordinary commands. caster is not used to
develop caster: no `caster.toml`, no caster hooks, no engine, no specialists; plain git hooks in `scripts/git-hooks`
(a fresh clone turns them on once with `git config core.hooksPath scripts/git-hooks`). This file is the process.
[docs/process/README.md](docs/process/README.md) says why it replaced the wave and slice process that built 0.1 and
0.2; that process's build plan, plan and briefs stay as history and bind no new work. Names stay generic: no bee,
hive or origin-project metaphors anywhere.

To use or drive caster (its vocabulary, loop, commands, JSON contracts, MCP tools and the real strength of each
rule), read [README.ai.md](README.ai.md); README.md is the short page for people.

## The loop

1. **One change, one session, one worktree, made with git.** From the main checkout, which stays on `foundation`
   and clean: `git fetch origin`, then `git worktree add .claude/worktrees/<name> -b <name> origin/foundation`, then
   `cd .claude/worktrees/<name>` and do every edit, build and commit there. Nothing goes outside the repository: no
   folders next to it (lanes, prototypes, reports) and no scratch in the main checkout; the one exception is a real
   run's throw-away project ("Real runs" below). Scratch goes to the worktree's `build/` (gitignored); an artifact
   worth keeping goes under `docs/` and is committed with the change.
2. **Size it to one session.** A change is what one session finishes and verifies: a fix, a feature of a few
   files, a doc. When it needs more than one session, or adds a crate, a command, a contract or a screen, first
   write a one-page note under `docs/design/` (or a clickable prototype) and get the owner's yes. Code built and
   later removed is the most expensive code there is.
3. **Read narrowly.** This file, the code you change and its tests, and the one design section of the area.
   `docs/design/` is reference, not a brief: do not read a whole design document to make a local change.
4. **Check the crate while you work.** `cargo check -p <crate> --all-targets --locked`, then
   `CI=true cargo test -p <crate> --locked` with a filter or `--test <file>` for what you changed. A test that
   spawns a workspace binary finds it in the target dir (`caster_testkit::built_bin`), and only
   `cargo build --workspace --bins --locked` refreshes it: run that first, or a stale binary fails tests that have
   nothing wrong. The commit gate runs the crates a commit touches, not the crates that depend on them: the full
   gate does, before the push.
5. **Review by risk.** Read your whole diff before committing. Get one independent review (a Sonnet subagent
   given the diff and the intent only, asked for at most 12 findings) when the change touches a safety surface:
   hooks, policy, owner acts, protected paths, the gate or push hooks, credentials, or what an engine step may do.
   Fix what holds and say in the commit body what you rejected and why. A release gets the lens review (safety,
   contracts, docs truth) before its tag.
6. **Commit once, through the commit gate.** Fold the work into one commit. The pre-commit hook runs
   `scripts/gate.sh --commit`: fmt, genericity, then clippy, the workspace binaries and the tests of the packages
   the staged paths touch (`crates/<dir>/` its crate, `xtask/` xtask, `templates/` and `plugin/` caster-templates,
   `methodology/` caster-contracts; other paths, `crates/caster-app/` included, none). A staged `Cargo.toml`,
   `Cargo.lock`, `rust-toolchain.toml`, `.cargo/`, `clippy.toml`, `scripts/gate.sh` or hook takes the full gate
   instead, and a docs-only change the genericity check alone. Never skip it. Short of memory, prefix the commit
   with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`. The subject is `<area>: <summary>` (`engine:`, `app:`,
   `hooks:`, `docs:`, `process:`, …) and the body says what changed, why, and what was verified. A change a user
   can see adds a line to `CHANGELOG.md` under `[Unreleased]`.
7. **The full gate once per batch; integrate linearly.** `sh scripts/gate.sh` is the full gate (fmt, clippy, every
   workspace test, `xtask check`; about 10 minutes). Run it on a clean worktree at the tip of the unpushed chain
   every few changes and always before a push; it checks the tip, not each commit of the chain. A pass is recorded
   for the tip's tree in `<git common dir>/gate.log` (never write it by hand). To integrate: `git fetch origin`,
   then `git rebase origin/foundation`; a rebase makes new trees and runs no hook, so the full gate runs again on
   the rebased tip. No merge commits, no back-merges.
8. **Push when the owner says so**, with `git push origin HEAD:foundation`: the pre-push hook allows only
   `foundation` and `main`, only as a fast-forward, never a delete, and only a tip whose tree has a full pass; when
   the pushed tip is HEAD of a clean worktree without one, the hook runs the full gate first. Then, from the main
   checkout: `git pull --ff-only`, `git worktree remove .claude/worktrees/<name>` and `git branch -d <name>`.

## Working well and cheaply

- **Short sessions.** Most of the cost is context re-read on every call. Start a new session for each change
  instead of keeping one long session; compact or hand off when the context passes about 150k tokens.
- **The model fits the work.** Opus for design and for engine, hooks or policy changes; Sonnet for docs, tests,
  mechanical edits and reviews.
- **Few agents.** A subagent for a change run in a lane, for an independent review, or for a broad search whose
  files you will not need afterwards. No multi-agent workflow for a routine change.
- **Lanes, not a queue.** Most of a change's time is cargo, so changes that do not depend on each other run at
  once: up to three lanes, each a worktree and a session (or a subagent of the session that plans the batch). Each
  lane builds into its own target dir under the main checkout's `target/`: put `CARGO_TARGET_DIR=<main
  checkout>/target/lane-<x>` on every cargo command and every `git commit` of the lane, because the SessionStart
  hook (`.claude/settings.json`, `scripts/session-env.sh`) points every shell at `target/` itself. A lane's first
  build is cold, the next ones warm. Integration (rebase onto the tip, the full gate, the push) runs in one fixed
  worktree, `.claude/worktrees/integration`, never removed: `git checkout --detach <tip>` there, run the full gate
  and push from it. It alone builds in `target/`: cargo reuses a unit built from another worktree with the same
  sources, and a test's `env!("CARGO_MANIFEST_DIR")` keeps that worktree's path, so a gate run in a worktree that is
  later removed leaves binaries that fail in the next gate. Two builds that share a target dir overwrite each
  other's binaries in `target/debug`: rebuild the binaries before tests that spawn them.
- **Run each test once where it counts.** While working, run the tests of what you changed (a filter, one test
  file); the commit gate runs the touched crates and the full gate the workspace. The full gate runs once per
  batch of a few changes, not per change.
- **Quota.** Look at the usage before a long run; a weekly limit stops all work for days.

## Rules that still hold

- **Tests.** Test function names are unique in the workspace. Tests that spawn git use
  `caster_op::fakes::git_test_env(dir)`. No test touches the process environment: build `EnvFacts::from_vars` and
  pass child variables with `Command::env`. Snapshots live in the owning crate with temp paths, timestamps and
  versions redacted; tests run with `CI=true`, so a new or changed snapshot fails instead of being written.
  Cross-package binaries come from `caster_testkit::built_bin`. The test names `methodology/rules.toml` maps to
  rules exist exactly as named. Build fake secrets at run time (`format!`), never as literals: the commit hook
  refuses a staged key header or token.
- **Contracts.** Contract structs are `#[non_exhaustive]` with defaults: build them with `Default::default()` and
  field assignment, and give every match on a contract enum a wildcard arm. A change to a contract type
  regenerates the schemas (`xtask schemas`) in the same commit.
- **Generated files.** Edit the template, not the output: `plugin/` comes from `templates/` (its files say so),
  the reference pages from the CLI. Regenerate and update the snapshots in the same commit.
- **Cargo.** Always `--locked`. Adding or updating a dependency is the owner's call: propose it as
  `DEP <crate> <dependency> [features] - <why>`. Format with `cargo fmt --all`. The toolchain is pinned in
  `rust-toolchain.toml`; the workspace forbids `unsafe` and denies `dbg!`.
- **Frozen files.** `xtask/src/genericity.rs`, `fixtures/genericity.sha256` and every field of
  `methodology/rules.toml` except `text` and `why` change only on the owner's word.
- **Safety.** Never open, print or grep credential files or token stores. Never run `claude` with background,
  attach or resume flags.
- **Real runs are the agent's, not the owner's.** A run against a real Claude Code (`cargo xtask real
  --owner-go`, `claude -p`, the acceptance harness of `docs/design/acceptance.md`) is part of the work and does not
  wait for the owner. Its throw-away project goes to the system temp dir, never under the repository: Claude Code
  loads every `CLAUDE.md` above a session's directory, so a project here would hand this file to every step. Its
  record goes to the worktree's `build/`. Cap turns and time, never push anywhere, never read credential files. It
  spends quota: run it when a change needs a live fact or an acceptance, not as a routine test. The acceptance
  harness is the only stand-in for the owner: it plays owner acts in-process on the project it made, and no agent
  runs an owner act by dropping its own markers. Confirm Claude Code facts by their method (architecture §20) and
  record them in `fixtures/claude-code-facts/`; a fact confirmed live goes into `docs/design/engine.md` §14.

## Commands

| Purpose | Command |
|---|---|
| Check a crate | `cargo check -p <crate> --all-targets --locked` |
| Test a crate | `CI=true cargo test -p <crate> --locked` (after `cargo build --workspace --bins --locked`) |
| Lint the workspace | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| Format | `cargo fmt --all`, then `cargo fmt --all -- --check` |
| The full gate, on the tip before a push | `sh scripts/gate.sh` (records its pass on a clean worktree) |
| The commit gate, on the staged paths | `sh scripts/gate.sh --commit` (`--fast`: the docs-only check) |
| Genericity of the tree or the index | `cargo run -p xtask --locked -- genericity` (`--untracked`, `--staged`) |
| Other xtask checks | `cargo run -p xtask --locked -- <schemas\|manifests\|rules\|capabilities\|...>` |
| Local CI, before a release | `cargo run -p xtask --locked -- ci` (there is no hosted CI) |
