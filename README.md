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
  <img src="docs/assets/cockpit.svg" width="835" alt="The caster cockpit: the orchestrator waits on one owner question while three agents and an executor build; the question card with its options, the work by stage, and the quota gauges">
</p>
<p align="center"><sub>The owner's cockpit on a demo project: the orchestrator waits on one answer while three agents and an executor keep building.</sub></p>

## Why caster

- **Parallel agents, one plan.** Three to eight Claude Code agents work at once, each on one small planned slice in its own git worktree.
- **Proof, not stories.** Your own test command gates every commit and runs again at merge. Reviewers see the claims, never the narration.
- **You decide, agents ask.** Questions come with their options and, where one makes sense, a default. Hold, go and sign-off are yours: caster records them only from your own prompt, terminal or cockpit key.
- **Spend you can see.** Quota windows, pace and a go, slow or hold verdict before anything launches.

## What it does

### Plan and brief

Work is cut into slices: three or four hours of agent work, one goal, and a number that says it is done. Each slice has a short brief, and the lint checks it before any agent starts: no missing section, no acceptance step that reaches the network.

<p align="center"><img src="docs/assets/cli-brief.svg" width="714" alt="caster slice new plans a slice; caster brief lint lists nine findings in an incomplete brief, then passes a complete one"></p>

### Lanes and the gate

A lane builds one slice in its own worktree and commits through your project's gate, then reports in ten lines or fewer. Every stage of every slice rests on evidence (a commit, a report, a gate pass, the remote), never on someone saying so.

<p align="center"><img src="docs/assets/cli-lane.svg" width="573" alt="caster lane show prints a lane's report; caster slice explain lists the evidence behind each stage of a pushed slice"></p>

### Blind review and decisions

A reviewer gets the brief's goal and the lane's claims, and checks them against the code. Every finding gets a decision (fix, no-change or later, with a reason), and the merge waits until each one has it.

<p align="center"><img src="docs/assets/cli-review.svg" width="654" alt="caster review check reports two undecided findings; the review digest shows each finding with its decision; the check then passes"></p>

### An orchestrator that reads cards, not diffs

One Claude Code session plans and delegates. It reads a status card of a few lines and asks `caster next`, which ranks the next actions, each with a payload ready to copy. Long logs and diffs go to a small digest agent, so the session that decides stays cheap.

<p align="center"><img src="docs/assets/cockpit-conversation.svg" width="835" alt="The cockpit's orchestrator view: its state, the agents it waits on, and its conversation with the owner"></p>

<p align="center"><img src="docs/assets/cli-status.svg" width="768" alt="caster status --card and caster next on the demo project: a push owed, a slice ready to merge, one to launch, two to brief, and an open question"></p>

### The owner's cockpit

`caster cockpit` is your terminal view of the whole team: the orchestrator and what it waits on, what needs you, every slice by area, and the budget. Answering a question pastes your reply into the orchestrator's input; you read it and press Enter yourself. The cockpit never sends anything on its own.

<p align="center"><img src="docs/assets/cockpit-map.svg" width="835" alt="The cockpit's work map: slices by area, pushed, in flight and planned, with the selected slice's evidence"></p>

### The owner's app

The desktop app opens on a launcher: your projects with their state, **Create new project** and **Open folder as project**. A new or existing folder goes through a setup flow one step at a time (git, `caster init`, `caster setup`, then the checks), each write behind a native confirm; then the project opens in the window.

<p align="center"><img src="docs/assets/app-launcher.png" width="760" alt="The caster app's launcher: the projects with their state on the left; Create new project, Open folder as project and the owner language on the right"></p>

An open project shows the orchestrator's conversation as chat. A message is copied and its terminal opens only after your native confirmation; you paste it and press Enter yourself.

<p align="center"><img src="docs/assets/app-session.png" width="835" alt="The caster app's Session screen: the orchestrator's conversation as chat, folded tool calls, and a compose box with a confirmed hand-off"></p>

### Guardrails

Some rules sit outside the agents' reach: the git hooks and the merge gate. Others hold while Claude Code's hooks fire, with the hard ones behind them. caster is not a sandbox, and [README.ai.md](README.ai.md#4-rules-and-their-real-strength) says what each rule really guarantees.

<p align="center"><img src="docs/assets/cli-guard.svg" width="781" alt="caster merge finish refuses while two findings are undecided; caster hold, run from a lane's shell, is refused as an owner act"></p>

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/how-it-works-dark.svg">
    <img alt="The owner answers and decides; the orchestrator plans and delegates; each slice goes from brief to lanes, the gate, blind review, decisions, one merger and caster push" src="docs/assets/how-it-works-light.svg" width="860">
  </picture>
</p>

You talk to one orchestrator. It plans slices, has their briefs written, and launches lanes that build in parallel. Each commit passes your gate; a blind reviewer checks the claims; every finding gets a decision; one merger at a time integrates and checks everything again; and `caster push` is the only way to the remote.

## Quickstart

You need git, a POSIX `sh` (Git Bash on Windows), Rust 1.95 or newer, and access to the private repository. Claude Code runs the team; the project-side commands work without it.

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

`init --plan` shows every change first and writes nothing; `init --yes` applies it as one transaction you can roll back. With a known stack (`rust`, `node`, `python`, `go`, `dotnet`), drop `--preset generic`; with `generic`, set `[gate] verify` in `caster.toml` to the test command you already trust, then run `caster gate install`.

When you are ready, hand the loop to Claude Code and watch it from the cockpit:

```sh
caster up
caster cockpit
```

[Your first slice](docs/src/guides/first-slice.md) walks one slice from brief to push, command by command.

## Learn more

- **[Docs](docs/src/SUMMARY.md)**: [install](docs/src/start/install.md), [adopt in ten minutes](docs/src/start/adopt.md), the guides and the generated reference.
- **[The method on one page](methodology/00-on-one-page.md)**, and the [case study](methodology/case-study.md) it came from.
- **[README.ai.md](README.ai.md)**: the precise version, for AI agents and for anyone who wants every contract, command family, rule strength and known gap.
- **[Security model](docs/src/security.md)** and [SECURITY.md](SECURITY.md).
- **[CHANGELOG](CHANGELOG.md)** and [CONTRIBUTING.md](CONTRIBUTING.md): caster is built with caster.

<sub>Version 0.1 · written in Rust · developed and tested on Windows</sub>

private, all rights reserved
