# caster

caster is a **methodology** for running a software project with a team of AI agents, and the **tools** that make it executable and enforce it. One human owner decides; one Claude Code orchestrator delegates; lanes build slices in git worktrees; blind reviewers check claims; one merger integrates into one branch; and every rule names the mechanism that enforces it and the tests that prove it.

It is for an owner, or a small team, already using Claude Code who wants three to eight agents working in parallel on a real repository without losing control of scope, quality or spend.

## What you get

- **The method**, in [`methodology/`](methodology/00-on-one-page.md): eighteen short chapters, a [case study](methodology/case-study.md) of the project it came from, and [`rules.toml`](methodology/rules.toml), the rule matrix the tools are checked against.
- **`caster`**: the CLI, the MCP server (`caster mcp serve`) and the Claude Code hook handler (`caster hook <event>`), all generated from one operation registry. Every command takes `--json`.
- **`caster-guard`**: the policy guard placed in front of a secondary executor.
- **`caster-cockpit`**: the owner's terminal cockpit, launched as `caster cockpit`.
- **A Claude Code plugin**: skills, subagents (`caster:lane`, `caster:reviewer`, `caster:merger` …), hooks and the MCP registration, embedded in the binary.
- **Templates** for `caster init`, and **JSON Schemas** for every machine output in [`schemas/v1/`](schemas/v1/).

What it is not: an agent runtime (Claude Code is), CI, a ticket tracker or a sandbox. Its isolation is layered and documented; see the [security model](docs/src/security.md).

## Install

caster is distributed from source only. Clone the private repository with the git credentials you already use, then build and install `caster`, `caster-cockpit` and `caster-guard` (Rust 1.95 or newer):

```sh
git clone https://github.com/Casadororo/caster.git && cd caster
sh scripts/install.sh                 # cargo install --path for each package; on Windows: ./scripts/install.ps1
caster setup --plan                   # user config, ops dir, the Claude Code plugin
caster setup --yes
```

To install prebuilt binaries instead, build them once with `cargo run -p xtask --locked -- dist` (into `build/dist/`, with SHA-256 sums) and install them with `sh scripts/install.sh --dist build/dist`, on this machine or after copying `build/dist/` to another one of the same OS and architecture. `sh scripts/install.sh --git <repository URL>` installs from the private remote without a clone. Nothing is downloaded from a release, crates.io or a website. More in [Install](docs/src/start/install.md).

## Adopt in ten minutes

In your repository, initialise the project and plan a first slice:

<!-- caster quickstart -->
```sh
caster init --preset generic --yes
caster slice new T1 --title "First slice"
caster brief new T1 --mode full
caster status --card
caster next
```

`init` writes `caster.toml`, the agent rule blocks in `AGENTS.md` and `CLAUDE.md`, `docs/process/` and the git hooks, after showing them as diffs (`caster init --plan`). It chains hook managers and Git LFS instead of replacing them, and `caster rollback <TXN> --yes` undoes it (`caster rollback --list` names the transaction). With a known stack, drop `--preset generic` and the gate commands come from the detected preset; otherwise set `[gate] verify` in `caster.toml` to the command your project already trusts. The quickstart leaves the plan uncommitted, because the generated pre-commit hook refuses every commit until the gate is set: set `[gate] verify`, run `caster gate install`, commit the adoption, and from then on plan with `caster slice new T2 --commit`, which commits the plan through the gate (`T1` is already planned, with its brief skeleton written: the [first slice guide](docs/src/guides/first-slice.md) picks it up at `caster brief lint T1`). Then check the result:

```sh
caster config validate
caster doctor
```

## The first slice

Start the orchestrator from your own terminal:

```sh
caster up
```

It starts a Claude Code background session that runs one loop: read the status card, ask `caster next` for the next action, do it with its ready payload, repeat. For slice `T1` that means: `caster:brief-writer` writes and commits the brief; `caster:lane` builds it in a worktree and commits through the gate; `caster:reviewer` reviews the commit blind; the orchestrator decides each finding; `caster:merger` merges it with the gate re-run on the merged tree; and `caster push` publishes it. You answer questions, sign off gates, and say `hold` or `go`; nothing an agent writes can pass for you.

[Your first slice](docs/src/guides/first-slice.md) walks through every step with its commands, and [the cockpit](docs/src/guides/cockpit.md) shows the whole team in one terminal.

## Documentation

- [The method on one page](methodology/00-on-one-page.md), then the chapters in order.
- Guides: [the orchestrator](docs/src/guides/orchestrator-as-background-job.md), [first slice](docs/src/guides/first-slice.md), [reviews and decisions](docs/src/guides/reviews-and-decisions.md), [merges](docs/src/guides/merges.md), [adding an executor](docs/src/guides/adding-an-executor.md), [recovering from a cut](docs/src/guides/recovering-from-a-cut.md), [budget and calibration](docs/src/guides/budget-and-calibration.md), [the cockpit](docs/src/guides/cockpit.md).
- [Security model](docs/src/security.md): trust boundaries, the credential flow, the invariant matrix and the known limits.
- Design: [architecture](docs/design/architecture.md) and [build plan](docs/design/build-plan.md).
- The whole book builds with `mdbook build docs`; the reference pages (CLI, MCP, hooks, config, contracts, errors) are generated from the code.

## Status

Version 0.1. The repository is private, all rights reserved. See [CHANGELOG.md](CHANGELOG.md) for what is in this release and what is deliberately not, [CONTRIBUTING.md](CONTRIBUTING.md) for how changes are made, and [SECURITY.md](SECURITY.md) for reporting a vulnerability.
