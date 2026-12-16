# caster: how to develop this repository

caster is developed by its owner with Claude Code sessions, one change at a time, each in a git worktree the
session makes itself under `.claude/worktrees/`, with plain git. Never use Claude Code's worktree feature
(`claude --worktree`, the EnterWorktree tool): its session guard blocks ordinary commands. caster is not used to
develop caster: no `caster.toml`, no caster hooks, no engine, no specialists, no local git hooks: GitHub
Actions CI checks every pull request (`.github/workflows/ci.yml`). This file is the process.
[docs/process/README.md](docs/process/README.md) says why it replaced the wave and slice process that built 0.1 and
0.2; that process's build plan, plan and briefs stay as history and bind no new work. Names stay generic: no bee,
hive or origin-project metaphors anywhere.

To use or drive caster (its vocabulary, loop, commands, JSON contracts, MCP tools and the real strength of each
rule), read [README.ai.md](README.ai.md); README.md is the short page for people.

## The loop

1. **One change, one session, one branch, one worktree, made with git.** From the main checkout, which stays on `main`
   and clean: `git fetch origin`, then `git worktree add .claude/worktrees/<name> -b <name> origin/main`, then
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
   nothing wrong. CI runs the whole workspace, so what you run locally is only what you changed.
5. **Review by risk.** Read your whole diff before committing. Get one independent review (a Sonnet subagent
   given the diff and the intent only, asked for at most 12 findings) when the change touches a safety surface:
   hooks, policy, owner acts, protected paths, CI and the ruleset, credentials, or what an engine step may do.
   Fix what holds and say in the commit body what you rejected and why. A release gets the lens review (safety,
   contracts, docs truth) before its tag.
6. **Check, then open a pull request.** Fold the work into one commit (a few when they read better) with the subject
   `<area>: <summary>` (`engine:`, `app:`, `docs:`, `process:`, …); the body says what changed, why, and what was
   verified. A change a user can see adds a line to `CHANGELOG.md` under `[Unreleased]`. Before opening the PR run
   `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and the tests of the
   crates you touched; CI runs everything else. Short of memory, prefix with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`.
   Then `git push -u origin <name>`, `gh pr create` (a short body: what and why) and `gh pr checks --watch`; on a
   failure read `gh run view --log-failed`, fix and push again.
7. **The session that opened the PR merges it, once CI is green:** `gh pr merge --squash --delete-branch`. The
   orchestrating session may tell it to wait when another PR would conflict, and does the very small changes itself.
   History stays linear (the ruleset on `main` allows no force push and no deletion). Then, from the main checkout:
   `git pull --ff-only`, `git worktree remove .claude/worktrees/<name>` and `git branch -D <name>` (a squash merge leaves the branch unmerged).
   `sh scripts/gate.sh` runs everything CI runs, locally, when a change needs more than the checks above.

## Working well and cheaply

- **Short sessions.** Most of the cost is context re-read on every call. Start a new session for each change
  instead of keeping one long session; compact or hand off when the context passes about 150k tokens.
- **The model fits the work.** Opus for design and for engine, hooks or policy changes; Sonnet for docs, tests,
  mechanical edits and reviews.
- **Sessions for changes, few subagents.** A change run in a lane is a background session (Safety, below); a subagent
  is for an independent review or a broad search whose files you will not need afterwards.
- **Lanes, not a queue.** Most of a change's time is cargo, so changes that do not depend on each other run at
  once: up to three lanes, each a worktree and a background session. Each
  lane builds into its own target dir under the main checkout's `target/`: put `CARGO_TARGET_DIR=<main
  checkout>/target/lane-<x>` on every cargo command and every `git commit` of the lane, because the SessionStart
  hook (`.claude/settings.json`, `scripts/session-env.sh`) points every shell at `target/` itself. A lane's first
  build is cold, the next ones warm. A test's `env!("CARGO_MANIFEST_DIR")` keeps the path of the worktree that built
  it, so binaries built in a removed worktree fail later tests: rebuild them. Two builds that share a target dir overwrite each
  other's binaries in `target/debug`: rebuild the binaries before tests that spawn them.
- **Run each test once where it counts.** While working, run the tests of what you changed (a filter, one test
  file); CI runs the workspace on the pull request.
- **Quota.** Look at the usage before a long run; a weekly limit stops all work for days.

## Rules that still hold

- **Tests.** Test function names are unique in the workspace. Tests that spawn git use
  `caster_op::fakes::git_test_env(dir)`. No test touches the process environment: build `EnvFacts::from_vars` and
  pass child variables with `Command::env`. Snapshots live in the owning crate with temp paths, timestamps and
  versions redacted; tests run with `CI=true`, so a new or changed snapshot fails instead of being written.
  Cross-package binaries come from `caster_testkit::built_bin`. The test names `methodology/rules.toml` maps to
  rules exist exactly as named. Build fake secrets at run time (`format!`), never as literals: GitHub's push protection
  refuses a pushed key header or token.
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
- **Safety.** Never open, print or grep credential files or token stores. **Sessions, not subagents** (owner,
  2026-12-15). The main session talks with the owner; each phase or adjustment goes to a background Claude Code
  session started from its own worktree with `claude --bg "<brief>"` (`claude agents` lists them; `claude
  logs|attach|stop <id>`). A session delivers its PRs and merges each when CI is green, unless the main session tells
  it to wait for a conflict; the main session talks to the sessions and does very small PRs itself. A subagent is
  for a quick independent review or a narrow search only.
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
| Everything CI runs, locally | `sh scripts/gate.sh` |
| Genericity of the tree or the index | `cargo run -p xtask --locked -- genericity` (`--untracked`, `--staged`) |
| Other xtask checks | `cargo run -p xtask --locked -- <schemas\|manifests\|rules\|capabilities\|...>` |
| Local CI, before a release | `cargo run -p xtask --locked -- ci` (CI does not run it: packaging, the book, the release) |
