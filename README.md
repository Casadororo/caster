<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img alt="caster" src="docs/assets/logo-light.svg" width="300">
  </picture>
</p>

<p align="center">
  <b>Run a team of AI coding agents like a disciplined engineering team.</b><br>
  Small planned slices, a gate on every commit, blind review, and one human who decides.
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="docs/src/SUMMARY.md">Docs</a> ·
  <a href="README.ai.md">README for AI agents</a>
</p>

<p align="center">
  <img src="docs/assets/app-project.png" width="835" alt="The caster desktop app: project status, next actions, checks and the engine in one owner window">
</p>
<p align="center"><sub>The owner's desktop app: project state, engine steps, next actions and checks in one window.</sub></p>

## Why caster

- **Parallel agents, one plan.** Three to eight Claude Code agents work at once, each on one small planned slice in its own git worktree.
- **Proof, not stories.** Your own test command gates every commit and runs again at merge. Reviewers see the claims, never the narration.
- **You decide, agents ask.** Questions come with their options and, where one makes sense, a default. Hold, go and sign-off are yours: caster records them only from your own prompt, terminal or a confirmed app action.
- **Specialists with an exam.** A front with its own taste gets a specialist you ask by name; its work merges only with a receipt from an exam its own lane cannot lower ([methodology 18](methodology/18-specialists.md)).
- **Spend you can see.** The engine does mechanical work without model tokens; quota windows, pace and a go, slow or hold verdict govern the reasoning steps.

## What it does

### Plan and brief

Work is cut into slices: three or four hours of agent work, one goal, and a number that says it is done. Each slice has a short brief, and the lint checks it before any agent starts: no missing section, no acceptance step that reaches the network.

<p align="center"><img src="docs/assets/cli-brief.svg" width="714" alt="caster slice new plans a slice; caster brief lint lists nine findings in an incomplete brief, then passes a complete one"></p>

### Lanes and the gate

A lane builds one slice in its own worktree and commits through your project's gate, then reports in ten lines or fewer. Every stage of every slice rests on evidence (a commit, a report, a gate pass, the remote), never on someone saying so.

<p align="center"><img src="docs/assets/cli-lane.svg" width="573" alt="caster lane show prints a lane's report; caster slice explain lists the evidence behind each stage of a pushed slice"></p>

### Blind review and decisions

A reviewer gets the brief's goal and the lane's claims, and checks them against the code. A read-only decider gives every finding a decision (fix, no-change or later, with a reason), and the merge waits until each one has it.

<p align="center"><img src="docs/assets/cli-review.svg" width="654" alt="caster review check reports two undecided findings; the review digest shows each finding with its decision; the check then passes"></p>

### An engine, not a standing chat session

A caster process reads `caster next` and runs the loop. It creates worktrees, writes records, merges and pushes mechanically. Only planning, briefs, builds, reviews, decisions and fixes start a short `claude -p` step, with exactly the role and permissions that step needs.

<p align="center"><img src="docs/assets/cli-status.svg" width="768" alt="caster status --card and caster next on the demo project: a push owed, a slice ready to merge, one to launch, two to brief, and an open question"></p>

### The owner's app

The desktop app opens on a launcher: your projects with their state, **Create new project** and **Open folder as project**. Setup walks through git, adoption with its gate command, machine setup, checks, **Commit the adoption** and the optional **Private origin**, each write behind a native confirm.

<p align="center"><img src="docs/assets/app-launcher.png" width="760" alt="The caster app's launcher: the projects with their state on the left; Create new project, Open folder as project and the owner language on the right"></p>

An open project shows its engine: Overview's Engine panel starts, stops or resumes it, each behind your native confirmation, and the Agents screen shows every step the engine runs, running first, with its agent's live stream. Needs you records answers and can release waiting steps with their answers or defaults.

<p align="center"><img src="docs/assets/app-agents.png" width="835" alt="The caster app's Agents screen: the engine's steps, running first, each with its kind, slice, role and model, and the running build step's live stream with folded tool calls"></p>

The Work map shows every slice, its evidence and its stage. The Budget screen shows quota, pace and recent readings.

<p align="center"><img src="docs/assets/app-work.png" width="835" alt="The caster app's Work map: slices grouped by stage, with flags, reviews, runs and evidence"></p>

### Guardrails

Some rules sit outside the agents' reach: the git hooks and the merge gate. Others hold while Claude Code's hooks fire, with the hard ones behind them. caster is not a sandbox, and [README.ai.md](README.ai.md#4-rules-and-their-real-strength) says what each rule really guarantees.

<p align="center"><img src="docs/assets/cli-guard.svg" width="781" alt="caster merge finish refuses while two findings are undecided; caster hold, run from a lane's shell, is refused as an owner act"></p>

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/how-it-works-dark.svg">
    <img alt="The owner answers and decides; the engine schedules work and runs mechanical steps; each slice goes from brief to lanes, the gate, blind review, decisions, a mechanical merge and caster push" src="docs/assets/how-it-works-light.svg" width="860">
  </picture>
</p>

The engine plans with a read-only agent, has briefs written, and launches lanes that build in parallel. Each commit passes your gate; a blind reviewer checks the claims; a decider records a choice on every finding; fixes happen in the lane; the engine integrates one slice at a time and checks everything again; and `caster push` is the only way to the remote.

## Quickstart

You need git, a POSIX `sh` (Git Bash on Windows), Rust 1.95 or newer, and a clone of the repository. Claude Code runs the agent steps; the project-side commands work without it.

```sh
git clone https://github.com/Casadororo/caster.git && cd caster
sh scripts/install.sh            # on Windows: ./scripts/install.ps1
caster setup --plan              # user config, ops dir, the Claude Code plugin
caster setup --yes
```

Then, in your own git repository:

<!-- caster quickstart -->
```sh
caster init --plan --preset generic
caster init --preset generic --yes
caster slice new T1 --title "First slice"
caster brief new T1 --mode full
caster status --card
caster next
```

`init --plan` shows every change first and writes nothing; `init --yes` applies it as one transaction you can roll back. With a known stack (`rust`, `node`, `python`, `go`, `dotnet`), drop `--preset generic`. The generic gate starts with a bootstrap command; replace `[gate] verify` with the test command you trust, then run `caster gate install`. Commit the adoption with `caster adopt commit`.

When you are ready, start the engine and watch it from the desktop app:

```sh
caster engine start
caster app
```

[Your first slice](docs/src/guides/first-slice.md) walks one slice from brief to push, step by step.

## Learn more

- **[Docs](docs/src/SUMMARY.md)**: [install](docs/src/start/install.md), [adopt in ten minutes](docs/src/start/adopt.md), the guides and the generated reference.
- **[The method on one page](methodology/00-on-one-page.md)**, and the [case study](methodology/case-study.md) it came from.
- **[README.ai.md](README.ai.md)**: the precise version, for AI agents and for anyone who wants every contract, command family, rule strength and known gap.
- **[Security model](docs/src/security.md)** and [SECURITY.md](SECURITY.md).
- **[CHANGELOG](CHANGELOG.md)** and [CONTRIBUTING.md](CONTRIBUTING.md): caster is built with caster.

<sub>Version 0.2 · written in Rust · developed and tested on Windows</sub>

fair source, under the [Functional Source License 1.1, MIT Future License](LICENSE.md) (FSL-1.1-MIT): free to use, change and run at work, not to sell or to offer as a competing product; each version becomes MIT two years after its release
