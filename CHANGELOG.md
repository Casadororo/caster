# Changelog

All notable changes to caster are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow semantic versioning. This file is the release record: it keeps the changes, decisions, omissions and known gaps of each version, which commit subjects cannot carry.

## [Unreleased]

The first release, 0.1.0.

### Added

- **The methodology**: chapters 00 to 17, a case study of the project it was extracted from, and `methodology/rules.toml`, one row per rule with its strength, roles, audience, enforcement and tests.
- **`caster`**, one binary generated from one operation registry:
  - the CLI, with `--json` on every command, a typed error envelope and documented exit codes;
  - the MCP server (`caster mcp serve`): pull-only, compact schemas, tool families, no owner or write-to-remote tools;
  - the Claude Code hook handlers (`caster hook <event>`): role resolution, the policy engine, owner provenance, launch checks, report and review capture, cut recording.
- **Project adoption**: `init` and `setup` as journaled transactions with plans shown as diffs, managed blocks, key-by-key JSON settings merge, chaining of existing hook managers and Git LFS, `rollback` and `uninstall`.
- **The slice lifecycle**: plan, briefs with lint rules BR001 to BR009 and PLACEHOLDER, lanes in worktrees, gates with detached runs, blind reviews from recorded packets, decisions, serialized merges that re-run acceptance and the gate under the integration branch's config, and `push` as the only route to the remote.
- **Owner surfaces**: hold, go, sign-off, answers and protected-path allowances as owner acts with provenance; questions with defaults in the owner's language; an append-only DECISIONS file.
- **Economy and recovery**: quota readers, pace, a cost model learned from the ledger, budget calibration, `next` with ready payloads, `recover` after a cut, and the `measure` family.
- **Secondary executors**: `kimi`, `codex` and `generic` adapters in a separate sparse clone with an isolated home, a scrubbed environment, the `caster-guard` binary and a leak lint.
- **`caster-cockpit`**, the owner's terminal cockpit, launched as `caster cockpit`, rebuilt on the shared crates from the origin project's dashboard.
- **The Claude Code plugin**, embedded in the binary and installed from a local marketplace: skills, seven subagents, hooks and the MCP registration.
- **JSON Schemas** for every data contract under `schemas/v1/`, and the mdBook documentation with generated reference pages.
- **No hosted CI; a local one.** GitHub Actions is not available to the repository, so it has no workflows. The pre-commit gate runs on each commit, and `cargo xtask ci` runs every other check before a push or a release: fmt, clippy (also for the guard's build), the tests with the canary features, the guard's tests, doctests, `xtask check`, the guard scan, the reference pages, the README quickstart, and, when their tools are installed, the MSRV build and tests, the book and its links, `claude plugin validate`, cargo-deny, cargo-audit and cargo-machete, with a summary table and a `skipped: <tool> not installed` line for each missing tool. `--nightly` adds mutation testing and the release hook-latency trend. CONTRIBUTING.md maps every former workflow check to its step.
- **`caster app`**, the owner's desktop app: a Tauri 2 + WebView2 window over every project, read-only by default, with Projects, Needs you, Work map, Budget, Decisions and queue, and Session screens. Owner acts require a native confirm; Session hand-off puts text on the clipboard and opens a visible terminal, never sending keystrokes.
- **The desktop tray and Settings**: a needs-you count, safe window recreation, close to tray with the WebView2 tree destroyed, `--hidden`, Ctrl+W/Q, and process-tree memory measurement. Local notifications remain disabled and hidden until owner question Q-A1 allows them. `xtask dist` packages a portable exe and a per-user NSIS installer; `xtask install --app` installs the app beside caster.
- **The owner's whole path in the app** (wave 6): on Projects the owner adds a folder, reads `caster init`'s and `setup`'s plans as text and applies each after a native confirm (planned again first; Undo for the app's own init), runs the checks with their fix buttons, adds a secondary executor up to a passing smoke (its login in a visible console the app never reads), and starts the orchestrator with `caster up` in a visible console. `caster setup --executor <N>` writes the machine's executor entry, a hand edit before.
- **The app's launcher** (wave 7, D9): the app opens on a compact launcher with the projects and their state (ready, needs setup, config error, folder missing), Create new project (a checked name, a picked location, one confirm, the folder and `git init`), Open folder as project, the owner language, and a row menu with Show in Explorer, Remove from list (`caster uninstall --scope machine`, plan then confirm) and Delete (Remove from list, then the folder to the Recycle Bin, refused for unsafe folders). Adoption is a setup flow with one step and one primary button at a time, doctor only after setup, fix buttons wired to the folder, and Try again on a failed step; it is tested end to end against the real CLI. One project is open per window: the switcher and the multi-project Projects screen are gone, Project and Close project (Ctrl+Shift+W) replace them, and only the open project has a slot, watchers, notifications and the tray. Paths reach the screen without `\\?\`, and every CLI call gets `--config` when the app runs on a non-default user config.
- **Gate steps in a linked worktree** (found during D9): the pre-commit hook's steps, `caster gate run`'s shell steps and every child the app starts no longer inherit the variables git exports to locate a repository (`GIT_DIR`, `GIT_INDEX_FILE` and the rest). In a lane `GIT_DIR` is absolute, and a test's `git init` in a scratch dir had re-initialised the main checkout as bare. Re-run `caster gate install` in an adopted project to get the new hook.
- **Fixes from the first real adoption (Q4)**: `caster setup` reinstalls a local plugin installation that is present but disabled (doctor PLG001's fix now works); the status of a repository whose integration branch has no commit yet reads an empty head instead of failing on `git rev-parse`; the launcher never mixes `\` and `/` in a path.
- **A fresh project starts itself (Q5)**: on an adoption with an empty plan, the orchestrator has its prompt (`PROMPT.md`, else `README.md`) summarised, plans the first milestone's slices with `caster slice new --commit`, reports the plan and goes on; before, `next` had nothing to do and the session waited.
- **A hidden owner button says why (Q6)**: while owner acts are off, Project and Session name the owner check's reasons where Start orchestrator, checks, executor steps and Send would be, and how to reopen the app so it acts; a failed read of the start state is shown instead of hiding Start orchestrator.
- **Wave 5 dogfood fixes (Q1 to Q3)**: gate reuse by mode, `lane commit` with a slow gate, failed-run logs, build-cache cleaning, waiting slices in `next --json`, CLI colour, and the local-time queue.
- **`cargo xtask dist`** builds the release binaries on the machine it runs on (the guard alone, with its paths remapped), scans them, writes them with `sha256sums.txt` to `build/dist/` and runs the README quickstart with them. It uploads nothing.
- **Private source distribution.** caster is never published. `scripts/install.sh` and `scripts/install.ps1` install from a clone (`cargo install --path`), from the binaries of `xtask dist` (checked against their sums), or from the private remote with the git credentials the user already has; there are no release downloads, crates.io packages or site. The installed guard is built with the same path remapping as the scanned one.
- **The engine's base (E1b)**: `caster-engine`, started as the owner act `caster engine start` and stopped with `caster engine stop` (both refused under the new `CASTER_ENGINE` marker), runs a project's loop. It holds a lock, keeps state and step records under `@ops/engine/`, reads `caster engine status`, schedules by `next` within `[engine] max_agents`, the hold and the budget verdict, and runs pushes, clean merges and lane worktrees (`lane/<ID>`) mechanically. It never touches a merge it did not stage, cleans up only its own lane dirs (retrying a failed cleanup), and leaves an action to the owner after two failures in a row, saying so in `engine status`. A second start waits for the first, and an engine that does not take its lock in time is killed. Agent steps sit behind a trait, with a scripted fake for tests; E1b's binary runs mechanical steps only. A stop leaves its steps resumable, and a restart follows live steps and resumes lost ones once. The install scripts install `caster-engine` too.
- **The engine's agent steps (E1c)**: `caster-engine` runs brief, build and review steps as `claude -p` sessions through the user config's `[claude] cli` (`ClaudeAgents`). A build gets `lane plan`'s prompt and its final message goes to `lane report`; a review gets the review packet, returns `caster.review/1` as structured output and is recorded with `review record`; a brief returns `{"brief": ...}`, which the engine writes, lints and commits. Each session gets its role's tools (without Write and Edit outside a worktree), model, turn limit and an engine contract (`@ops/engine/contracts/<kind>.md`, from `templates/engine/`), a fresh session UUID and a one-time step token written before the spawn. An output an op refuses, or a brief's lint findings, goes back once by `--resume`; a stall is resumed once with `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1`; `is_error`, a failed subtype, a second stall or the role's timeout fail the step. The cost of every run adds up on the step and on its `step.ended` line (new `cost` field). A session writes its stream straight to the step's JSONL, so it outlives an engine that ends and the next engine follows it by its pid. The fake `claude` of the tests (`fake-exec`) plays a queue of runs (`FAKE_EXEC_QUEUE`), substitutes `{head}` and takes a commit message.

### Decisions

- **MSRV 1.95**, not the 1.88 of the design: the cockpit's pinned `sysinfo` 0.40.1 declares `rust-version = "1.95"`. Every other dependency builds on 1.88.
- **Toolchain pinned to 1.99.1**, the stable release current at bootstrap (2026-11-01), so a new stable with new lints cannot break `-D warnings`.
- **`gray_matter` 0.3.2** parses the YAML frontmatter of skill and agent files.
- **`caster.toml` at the repository root** holds the project's process facts; `.caster/` holds only git hooks.
- **The repository is private, all rights reserved**, and caster is distributed from source only (owner, 2026-11-15; owner question Q1): `publish = false`, no licence file, no hosted CI.
- **Rendered reviews are committed** to projects by default (`review.commit_rendered = true`, owner question Q2).
- **The plugin installs from a local marketplace** embedded in the binary by default (owner question Q3).
- **Tauri 2 with WebView2** for the desktop app, with every plugin used from Rust only; the webview has no plugin commands.
- **The app runs no work actions**: no lanes, merges, pushes or reviews. Since wave 6 it runs caster's own adoption, executor and `up` commands as a child CLI from one confined site, each behind a native confirm, and types nothing into the consoles it opens.
- **Notifications are built but off**, with their switch hidden, until owner question Q-A1 is answered.
- **The per-user installer keeps Tauri's `%LOCALAPPDATA%\caster` folder**; its uninstaller removes only its own files and leaves caster's data in place.
- **One project per window** (owner, 2026-11-20): the app is a launcher plus one open project, like Unity Hub or Obsidian's vault manager; the global multi-project view is gone. The app never edits the user config itself: Remove from list is `caster uninstall --scope machine`, and Delete only ever uses the Recycle Bin.
- **App memory is measured as the process tree's private working set** (Task Manager's Memory column), not a working-set sum that counts shared pages more than once.

### Not in 0.1

These are deliberate omissions:

- a Codex plugin manifest;
- translated docs;
- a public docs site, or any published package or release download;
- signed or attested release binaries (`xtask dist` writes SHA-256 sums only);
- generated release notes (this file is the release record);
- hosted CI of any kind, and a test matrix of operating systems: an OS is tested where someone runs `cargo xtask ci` on it;
- skill evals in `xtask ci` (they run locally through `claude plugin eval`, by hand, because they need Claude credentials);
- real-provider runs in `xtask ci` (`xtask real` runs only with the owner's go);
- a caster HTTP or daemon mode;
- a `caster update` command (re-running `setup` upgrades);
- scrubbing the primary's files from an executor clone's history (the sparse checkout hides them from the tree only).

### Known gaps

- R-EXEC-01 and R-OWN-02 are soft in 0.1 (release review R1): the executor runs under the owner's OS account with no process sandbox, so the guard sees command lines, not what a script or build step reads; and a terminal owner act is a heuristic (terminals, no marker, no agent host among the ancestors) that a detached process with a new console passes. An OS boundary for executors (a separate account or a container) is left for a later release ([security model](docs/src/security.md#known-limits)).
- Without hosted CI, the checks outside the commit gate (the guard scan, the MSRV build, cargo-deny, cargo-audit, cargo-machete, the book's links, mutation testing and the release hook latency) hold only as far as someone runs `cargo xtask ci` or `cargo xtask dist`, and a step whose tool is missing is skipped. Linux and macOS are tested only where someone runs `xtask ci` on them.
- R-GIT-01 is soft on the client: the pre-push hook checks the push's shape, `--no-verify` skips it and the forge API bypasses git (the policy refuses `gh api` writes to refs, contents, merges and branches and GraphQL mutations, but any other client of the API is outside it). Remote branch protection, which the owner configures, is the hard backstop.
- The secret lint and the CAP008 capability scan are pattern matching: a secret in an unknown shape, or a send hidden behind an indirection the scan does not name, passes them.
- The executor clone's history still contains the files its sparse checkout hides ([security model](docs/src/security.md)).
- Claude Code facts that need a live session ship with their fallback active and are reported by doctor `FCT001` until confirmed locally.
- Hooks are soft: a tool path the hooks do not observe is caught only by the git hooks, the merge gate and the remote.
- The reference has no generated doctor-check or file-format pages yet: doctor checks carry an ID and a family but no description to generate from, so `caster doctor --json` (each check's message and fix) and architecture §6.6 stand in.
- With `kind = "codex"`, the guard is a Codex `PreToolUse` hook: Codex lets a tool call through when the hook errors or times out and hooks no hosted tool (web search), so the workspace-write sandbox and the PATH shim are the outer limits there. `executor install` and `executor smoke` say so. The per-run switches that turn the hook on (`-c features.hooks=true`, `--dangerously-bypass-hook-trust`) come from Codex's docs and are unverified until a live run confirms that Codex calls the hook ([adding an executor](docs/src/guides/adding-an-executor.md)).
- The app's real-desktop owner checks are still pending: the window check, VA5 confirm dialogs, VA6 Session hand-off, and VA4 notifications if Q-A1 allows them ([app guide](docs/src/guides/app.md#checks-only-you-can-do)).
- The app's own workspace remains outside the root gate until owner question Q-A8 allows the `app gate` step.
