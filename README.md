# caster

**Run a team of AI coding agents like a disciplined engineering team: small planned slices, a gate on every commit, blind review, and one human who decides.**

caster is a methodology plus the toolkit that makes it executable. A Claude Code orchestrator plans slices and writes briefs; lanes build them in isolated worktrees; a gate checks every commit; blind reviewers judge claims, not narration; every finding gets a decision; one merger integrates; and only `caster push` reaches the remote. The owner answers questions and owns every decision, and nothing an agent writes can pass for the owner.

It is for a developer or a small team already using Claude Code who wants three to eight agents working in parallel on a real repository without losing control of scope, quality or spend.

Version 0.1 · private, all rights reserved · written in Rust · developed and tested on Windows; Linux and macOS are checked only where someone runs `cargo xtask ci` there

[The loop](#the-loop) · [Why](#why-it-exists) · [Quickstart](#quickstart) · [Concepts](#core-concepts) · [Commands](#command-tour) · [Cockpit](#the-cockpit) · [Plugin](#the-claude-code-plugin) · [Executors](#executors) · [Safety](#safety-at-a-glance) · [Economy](#economy) · [Docs](#documentation)

## The loop

```mermaid
flowchart LR
    owner(["Owner: answers, sign-offs, hold / go"])
    orch["Orchestrator: status card + caster next"]
    brief["Slice + brief: committed, linted"]
    lane["Lane: builds in its own worktree"]
    gate{{"Gate: on every commit"}}
    review["Blind reviewer: claims-only packet"]
    decide["Decision per finding: fix / no-change / later"]
    merge["Merger: gate + acceptance re-run"]
    push(["caster push: private origin, fast-forward"])

    owner -- "owner acts, with provenance" --> orch
    orch --> brief --> lane --> gate --> review --> decide --> merge --> push
    orch -. "questions, each with a default" .-> owner
```

In words: the **owner** decides. The **orchestrator** reads a short status card, asks `caster next` what to do, and copies its ready payload. Each **slice** (3 to 4 hours of agent work, one goal, a numeric acceptance) has a committed **brief**. A **lane** builds it in its own git worktree and commits through the **gate**. A **blind reviewer** checks the lane's claims against the code. Every finding gets a **decision**. One **merger** at a time re-runs the gate and the acceptance on the merged tree. `caster push` is the only way out.

## Why it exists

Unsupervised agents fail in the same handful of ways. caster was extracted from a project that hit each of them, and each became a rule that names the mechanism enforcing it and the tests proving it ([case study](methodology/case-study.md)).

| Failure mode | What caster enforces |
|---|---|
| The orchestrator reads everything and becomes the most expensive member of the team (about two thirds of all Claude spend in the origin project) | A status card of 1,500 characters or fewer, `caster next` with ready payloads, a digest agent for reading, and a context guard that denies the orchestrator long diffs and logs (R-CTX-01, soft) |
| Work is called done without the tests having run, or commits silently skip the verify hook | The commit is the verify: the pre-commit hook runs the gate. The merge is the authority: it re-runs the gate and the brief's acceptance under the integration branch's config (R-GATE-01, R-ACC-01, both hard) |
| A reviewer agrees with the builder's story | Reviewers get a claims-only packet whose hash is checked at launch, read only through an allowlist, and never see other reviews or decisions (R-REV-01 to R-REV-03, soft) |
| Review findings are quietly dropped | Every finding gets `fix`, `no-change` or `later` with a reason; `caster review check` fails and `caster merge stage` refuses while one is undecided |
| An agent acts for the owner, or reads a pause as expired | Owner acts (hold, go, sign-off, answers) exist only with provenance: the owner's typed prompt, a terminal, or a cockpit key. A hold lasts until go (R-OWN-01, R-OWN-02, soft) |
| A force-push, or a push to the wrong remote | Only `caster push`: private origin, integration branch, fast-forward, gated, never forced (R-GIT-01, soft on the client) |
| A lane edits the config, hooks or plan it is judged by | Protected paths are refused at merge unless the owner allows them (R-LANE-04, hard) |
| A usage cut loses half-built work | A hook records the cut; `caster recover` returns one action per lane, and a relaunched lane resumes from its surviving worktree |
| A message to a workflow agent forks a second live copy into the same worktree | Messages go only to recorded Agent lanes and known sessions (R-WF-01, soft) |
| A second vendor's agent learns about, or reaches, the primary team | A separate sparse clone, an isolated home, a scrubbed environment, a neutral guard binary and a leak lint (R-EXEC-01, soft) |

**Hard** rules rest on a mechanism outside the agent's reach (the git hooks, the merge gate); **soft** rules hold only while Claude Code's hooks fire, with the hard ones as backstops. [Safety at a glance](#safety-at-a-glance) gives the full split and the known gaps.

## Quickstart

### Install

caster is distributed from source only: there are no release downloads, packages or site. You need git, a POSIX `sh` (Git Bash on Windows), Rust 1.95 or newer, and access to the private repository with the git credentials you already use. Claude Code runs the team; the project-side commands work without it.

```sh
git clone https://github.com/Casadororo/caster.git && cd caster
sh scripts/install.sh            # on Windows: ./scripts/install.ps1
caster setup --plan              # user config, ops dir, the Claude Code plugin
caster setup --yes
```

`install.sh` installs the three binaries, `caster`, `caster-cockpit` and `caster-guard`, with `cargo install --path`. It also installs the checked binaries of `cargo xtask dist` (`--dist build/dist`), or builds from the private remote without a clone (`--git <URL>`). More in [Install](docs/src/start/install.md).

### Adopt it in a repository

In your own git repository:

<!-- caster quickstart -->
```sh
caster init --plan --preset generic
caster init --preset generic --yes
caster slice new T1 --title "First slice"
caster brief new T1 --mode full
caster status --card
caster next
```

This block is executed exactly as written against a fresh repository by the test suite, `cargo xtask ci` and `cargo xtask dist`.

- `init --plan` prints the whole change as diffs and writes nothing. `init --yes` applies it as one journaled transaction: `caster.toml`, a managed rules block in `AGENTS.md` and `CLAUDE.md`, `docs/process/` (plan, STATUS, DECISIONS, the brief template) and POSIX git hooks in `.caster/hooks/`. Existing hook managers (husky, lefthook, the pre-commit framework) and Git LFS are chained, not replaced, and `caster rollback <TXN> --yes` undoes the whole transaction (`caster rollback --list` names it).
- `slice new` plans slice `T1`; `brief new` writes its brief skeleton.
- `status --card` and `next` show the project the way the orchestrator sees it. In a repository named `acme` (your hash, time and path count will differ):

```text
$ caster status --card
Project acme at 2026-11-15 21:53 UTC: main at 2537e68, 0 ahead and 0 behind the remote, 8 changed paths.
Budget verdict: go.
Nothing is running.
Ready: to brief T1.
T1 has no brief (planned: First slice).

$ caster next
Budget verdict: go
1. brief T1: planned: First slice
   do: caster:brief-writer ← Brief T1.
```

With a known stack (`rust`, `node`, `python`, `go`, `dotnet`), drop `--preset generic` and the gate commands come from the detected preset. With `generic`, set `[gate] verify` in `caster.toml` to the command your project already trusts: until then the generated pre-commit hook refuses every commit, which is why the quickstart leaves the plan uncommitted. Then:

```sh
caster gate install       # rewrite the hooks for the new gate
caster config validate
caster doctor             # every finding names its fix
caster doctor --rules     # which rules are live here, and how strong each is
```

Commit the adoption (on Windows, `init --yes` also prints a `git add --chmod=+x .caster/hooks/...` line: run it first, or the hooks will not be executable for teammates on other systems); from then on, `caster slice new T2 --title "..." --commit` commits each plan through the gate. `T1` is already planned with its brief skeleton: [your first slice](docs/src/guides/first-slice.md) picks it up at `caster brief lint T1` and takes it through lane, review, decisions, merge and push, command by command.

### Hand the loop to Claude Code

```sh
caster up
```

`up` is an owner act: it starts a Claude Code background session as the orchestrator, with a one-time token that only that session can present. Its loop: read the status card, ask `caster next`, do the top action with its ready payload, repeat. You watch it from `caster cockpit`, answer its questions, sign off gates, and say `hold` or `go`. See [the orchestrator as a background job](docs/src/guides/orchestrator-as-background-job.md).

## Core concepts

| Concept | What it is | Where it lives |
|---|---|---|
| **Owner** | The human who decides scope, gates, sign-offs, answers, hold and go | owner acts in the ledger, with provenance |
| **Orchestrator** | One Claude Code background session that decides and delegates; reads the card, never diffs | started by `caster up` |
| **Slice** | 3 to 4 hours of agent work with one goal and a numeric acceptance, keyed by an ID such as `T1` | `docs/process/plan.toml` |
| **Brief** | The slice's contract: 400 words of prose or fewer, fixed sections, an `acceptance` block whose `run:` lines execute at merge | `docs/process/briefs/<ID>.md`, linted by `caster brief lint` |
| **Lane** | An Agent subagent that builds one slice in its own git worktree and ends with a report of ten lines or fewer | `caster:lane` |
| **Gate** | Your project's own verify command, run by the pre-commit hook and again at merge | `[gate]` in `caster.toml` |
| **Review packet** | The brief's goal and acceptance plus the lane's claims, and nothing else; its hash must match the reviewer's prompt | `caster review packet <ID>` |
| **Decision** | `fix`, `no-change` or `later`, with a reason, for every review finding | `caster review decide` |
| **Merger** | One at a time: picks the lane's commits, applies the fixes, re-runs gate and acceptance, records the merge | `caster:merger` |
| **Owner act** | Hold, go, sign-off, answer, protected-path allowance; recorded only from the owner's prompt, a terminal or a cockpit key | `caster owner state` |
| **Executor** | Another vendor's coding CLI that builds narrow slices unattended in a sandboxed clone | `caster run <ID> --executor <N>` |
| **Ledger** | The append-only record of launches, costs, cuts and owner acts; with commit trailers and review records, the only source of state | the ops dir, outside the repository |
| **Cockpit** | The owner's terminal view: the orchestrator, what needs you, the work, the budget | `caster cockpit` |

State is derived from evidence, never narrated or kept by hand. `caster slice explain <ID>` prints the evidence behind each stage:

```text
$ caster slice explain T1
T1 is planned
  + planned    plan     docs/process/plan.toml entry
  - briefed    brief    no docs/process/briefs/T1.md on main and no brief commit
  - building   ledger   no running lane, lane commit or executor run
  - built      ledger   no accepted report, gated lane commit or finished executor run
  - reviewed   review   no reviews/t1.json at a lane commit
  - merged     trailer  no merge commit on main
  - pushed     remote   no merge commit on origin/main
  - signed_off ledger   no owner signoff for a gate that covers it
```

## Command tour

Every command takes `--json` and prints exactly one typed envelope; every command that writes takes `--plan` and changes nothing with it. The [CLI reference](docs/src/reference/cli.md) is generated from the code.

| Job | Commands |
|---|---|
| Adopt and maintain | `init`, `setup`, `doctor`, `config validate`, `config explain <KEY>`, `rollback`, `uninstall` |
| See where things stand | `status --card`, `next`, `slice list`, `slice explain <ID>`, `owner state` |
| Plan | `slice new <ID> --commit`, `brief new <ID>`, `brief lint <ID>`, `brief commit <ID>` |
| Build | `lane plan <ID>`, `lane setup`, `lane commit <ID>`, `gate run`, `gate wait`, `accept <ID>` |
| Review | `review packet <ID>`, `review show <ID> --digest`, `review decide <ID> <N> fix\|no-change\|later`, `review check` |
| Integrate | `merge plan <ID>`, `merge stage <ID>`, `merge finish <ID>`, `push --plan`, `push` |
| Owner | `up`, `hold`, `go`, `signoff <GATE>`, `ask list`, `ask answer <N> <TEXT>`, `allow-protected <ID>` |
| Budget and recovery | `quota`, `budget`, `budget --calibrate`, `recover`, `measure cost <TARGET>` |
| Executors | `executor clone <N>`, `executor install <N>`, `executor smoke <N>`, `run <ID> --executor <N>`, `executor fetch <N> <ID>` |
| Interfaces | `cockpit`, `mcp serve`, `hook <event>` (called by Claude Code) |

```sh
caster next --json             # ranked actions, each with a ready "do" payload
caster review check --all      # fails while any finding is undecided
caster push --plan             # what would be pushed, without pushing
caster config explain gate.verify
```

## The cockpit

`caster cockpit` is the owner's terminal view: the orchestrator's session at full height on the left; on the right, **Needs you** (questions with their defaults, gates awaiting sign-off, the hold, budget verdicts), the **Work** map and the **Budget** gauges. This is a real frame: the 120×36 golden snapshot from the cockpit's tests, rendered from a fixture project with times masked. The fixture's owner writes in Portuguese, and the cockpit keeps the owner's own words and language.

```text
  ◆ cockpit                                                5 h ≈96 % by hh:mm      5 need you     Ddd DD Mmm  hh:mm:00

 O R C H E S T R A T O R   acme 0f3c9a1d                              │ N E E D S   Y O U   5  ────────────────────────
                                                                      │
 ● Waiting for you   20m                                 live session │ ╭─ Reply go to resume the work ───────────────╮
                                                                      │ │                                             │
 blocked on  agents stopped; awaiting go                              │ │   paused  today hh:mm, at your word:        │
      needs  reply go to resume; answer questions 21, 22, 23; provide │ │           “hoje não”                        │
             W2 palette                                               │ │                                             │
   waits on  ⠋ Merge G21-S2 with review fixes and a ver…  opus  hh:mm │ │    on go  1  G21-S2 is ready to merge       │
             ⠸ exec builds K2                                    exec │ │              (reviewed, 3/3 decided).       │
                                                                      │ │           2  G30-W5 has no brief (planned). │
 conversation ───────────────────────────────  t shows every tool run │ │                                             │
                                                                      │ │     kept  2 changed files in the            │
 hh:mm Waiting on you: questions 21 and 22.                           │ │           integration worktree              │
       - 22: the plan. The W5 lane waits for this.                    │ │                                             │
                                                                      │ │ g go   Enter session   z all of it          │
 hh:mm  hoje não é para puxar trabalho                                │ ╰─────────────────────────────────────────────╯
                                                                      │
 hh:mm│Understood: nothing today.                                     │  4 more and 1 for later  ·  ↑↓ moves the card
      │                                                               │
      │I'm stopping the two agents I just started, then checking that │
      │the integration tree is clean, with a line long enough to wrap │
      │twice at eighty columns.                                       │ W O R K  ─────────────────────────  m z the map
      │                                                               │ review 1 → pushed 1
      │The queue for when you say go is in queue.md:                  │ ⠦ S2           merging
      │1. finish the S2 merge;                                        │
      │2. write the W5 brief.                                         │
 hh:mm│TaskStop                                                       │
 hh:mm│Merge E6B, E3C, K2 stopped                                     │ B U D G E T  ─────────────────────  read 0s ago
 hh:mm│Your palette sign-off for W2 is still open, as before.         │ claude 5h   ━━━━━━━━━━━━━│━────── 72 % → ≈96 %
                                                                      │ claude week ━━━━──│────────────── 18 % Ddd 12h
 hh:mm│You've hit your 5-hour limit                                   │ exec        ┄┄ K2 building ┄┄┄┄┄┄    ?

  : reply to the orchestrator, or a command
  Tab focus    ↑↓ move    g go    z all of it    : command    ? keys    i notes                                 120×36
```

Keys that act for the owner paste text into the orchestrator's input after a y/n and **never press Enter**: you read it and send it yourself, and the prompt hook records the act with its provenance. `H` writes a hold directly. The cockpit refuses owner keys when it finds agent markers in its own environment, and it never sends anything on its own. `caster cockpit --print`, `--json` (the `caster.status/1` contract) and `--frame` are the non-interactive views. See [the cockpit guide](docs/src/guides/cockpit.md).

## The Claude Code plugin

`caster setup` installs the plugin from a local marketplace embedded in the binary, so the plugin version always equals the binary version; re-running `setup` after an upgrade upgrades it. Until it is installed, `caster doctor` reports that the hooks, agents and MCP tools are inactive and which rules are therefore not live. See [plugin/](plugin/README.md).

**Agents**, invoked as `caster:<name>`. The model split follows the method: the large model builds, the mid model reviews and merges, the small model does busy work.

| Agent | Model | Job |
|---|---|---|
| `caster:lane` | opus | Builds one slice from its brief in an isolated worktree and commits through the gate |
| `caster:reviewer` | sonnet | Checks each claim of a review packet against the code, read-only; returns `caster.review/1` JSON |
| `caster:fixer` | opus | Applies the decided FIX findings, verifying each claim first |
| `caster:merger` | sonnet | Merge stage, FIX items, merge finish; returns a five-line digest |
| `caster:brief-writer` | sonnet | Writes one brief and lints it until clean |
| `caster:digest` | haiku | The orchestrator's eyes: reads one log, diff or transcript and returns ten lines or fewer with `file:line` |
| `caster:scribe` | haiku | Queue notes, STATUS wording, owner summaries in the owner's language |

**Skills**: `caster` (the router), `orchestrate`, `brief`, `recover`, `executor` and `adopt`; the owner acts `hold`, `go` and `signoff`; and the contracts preloaded into agents, `lane-contract`, `review-contract` and `merge-contract`.

**Hooks**: every entry runs `caster hook <event>`, which resolves the role of the session or agent and applies its policy: what it may run, read and write; whether a launch is allowed (brief committed and clean, no hold, budget permits); report and review capture; cut recording.

**MCP server `team`** (`caster mcp serve`): stdio, compact schemas, pull-only (the orchestrator calls it; it pushes nothing). Most tools read; a few record ledger and review entries (`ask_add`, `queue_note`, `review_packet`, `decide`). The default families are `core`, `review`, `owner`, `economy` and `recovery` (`status`, `next`, `slices`, `brief_lint`, `lane_plan`, `review_packet`, `decide`, `questions`, `budget`, `cost`, `recover` and more); `admin` is opt-in. The tool listing has a token budget that caster's own commit gate checks. **Nothing that commits, merges, pushes, starts a run or acts for the owner is ever an MCP tool.** See the [MCP reference](docs/src/reference/mcp.md).

## Executors

A secondary executor is another vendor's coding CLI that takes narrow slices with a known cause and builds them unattended. Kimi Code and Codex CLI have presets; any CLI agent can be driven through the `generic` adapter.

```sh
caster init --executor kimi --plan    # allow it in the project (caster.toml is the owner's)
caster executor clone kimi            # a separate sparse clone with the push URL disabled
caster executor install kimi --plan   # guard, policy, PATH shim and vendor config block
caster executor smoke kimi            # logged in, and the guard blocks a write outside the clone
caster run T7 --executor kimi         # in the foreground; the orchestrator backgrounds it
caster executor fetch kimi T7         # the primary fetches the branch back and reviews it like a lane's
```

The executor never learns of the primary. It gets its own clone (never a worktree), an isolated home, a scrubbed environment with an allowlisted PATH, and `caster-guard` before every tool call; the guard's release binary is scanned for any term that would name the primary, and a leak lint covers every file the executor can see. With Codex, the guard is a Codex `PreToolUse` hook that lets a call through when the hook errors or times out, so the workspace-write sandbox and the PATH shim are the outer limits there; `executor install` and `executor smoke` say so. Run one comparison slice (`caster measure cost --compare`) before an executor carries real work. See [Adding an executor](docs/src/guides/adding-an-executor.md).

## Safety at a glance

caster is **not a sandbox**. Its isolation is layered, and every rule in [`methodology/rules.toml`](methodology/rules.toml) states its strength, its mechanism and the tests that prove it; `cargo xtask rules` fails when an enforced rule has no matching test.

- **Hard**, a mechanism outside the agent's reach: the gate on every commit and again at merge (R-GATE-01); acceptance commands read from the committed brief and policy-checked (R-ACC-01); protected paths refused at merge (R-LANE-04); secrets refused in committed and ops files (R-SECRET-01); credentials sent only to their pinned vendor host and never logged, printed or stored (R-CRED-01); tools that never send anything on their own (R-SEND-01); workflows that never commit, push or message (R-WF-02); nothing executable vendored into a project but the generated sh hooks (R-LOC-01); config scope separation (R-SCOPE-01).
- **Soft**, a Claude Code hook that holds only while the hooks fire: the per-role policies on paths and commands, the reviewer's blindness, the SendMessage guard, the context guard, and the agent-facing side of owner acts and pushes. Behind every soft rule stand hard backstops: the git hooks, the merge gate, the push checks and the remote's branch protection.

Known gaps in 0.1, stated plainly:

- **Executor isolation is soft (R-EXEC-01).** The executor runs under the owner's OS account with no process sandbox: the guard sees command lines, not what a script or build step reads, and it does not restrict the network. The executor clone's history still contains the files its sparse checkout hides.
- **Terminal owner acts are a heuristic (R-OWN-02).** A detached process with a new console can pass it; the owner's typed prompt and the cockpit keys are the stronger provenances.
- **Pushes are soft on the client (R-GIT-01).** `--no-verify` skips the pre-push hook and other API clients bypass git; remote branch protection, which you configure, is the hard backstop.
- **No hosted CI.** Checks outside the commit gate (the guard scan, the MSRV build, cargo-deny, cargo-audit, cargo-machete, the book's links) hold only as far as someone runs `cargo xtask ci` or `cargo xtask dist`, and a step whose tool is missing is skipped.
- **The secret lint and the capability scan are pattern matching.** A secret in an unknown shape passes them.
- **Some Claude Code facts are unverified** until confirmed in a live session. Each ships with its conservative fallback active, and `caster doctor` lists them (`FCT001`).

The trust boundaries, the credential flow and the full invariant matrix are in the [security model](docs/src/security.md); every gap is in the [CHANGELOG](CHANGELOG.md#known-gaps).

## Economy

Usage is a budget, and the most expensive session is the one that decides, not the ones that build.

- `caster quota` reads the 5-hour and weekly windows of each provider. Tokens go only to the vendor's pinned host; caches keep numbers only.
- `caster budget` combines those readings, the pace (burn rate and projection at reset) and a cost model learned from the ledger into a verdict with a one-line reason: `go`; `slow`, where the launch hook asks first; or `hold`, where it denies.
- `caster budget --calibrate` regresses quota deltas against weighted token cost, per provider, and says `uncalibrated` rather than guess.
- `caster next` never proposes a launch on hold, above `max_parallel`, or when a slice's `touches` overlap a running lane's, and ranks executor-routed launches first when the Claude verdict is not `go`.
- `caster measure cost`, `timeline`, `context` and `forks` show where spend went and diagnose past incidents.

See [Budget and calibration](docs/src/guides/budget-and-calibration.md).

## Local CI and release

There is no hosted CI. caster gates its own commits with itself, and everything else runs locally:

| Where | What runs |
|---|---|
| The pre-commit gate, on every commit | fmt, clippy with `-D warnings`, the workspace tests, and `xtask check` (schemas, manifests, rules, budgets, capabilities, genericity, hooks JSON) |
| `cargo xtask ci`, before a push or a release | all of the above, plus the guard's own build and tests, doctests, the release guard scan, the reference pages and this README's quickstart; and, when their tools are installed, the MSRV build, the book and its links, `claude plugin validate`, cargo-deny, cargo-audit and cargo-machete. A missing tool is reported as skipped, never silently |
| `cargo xtask dist`, for a release | release binaries for this machine with `sha256sums.txt` in `build/dist/`, scanned, then this README's quickstart run with them. It uploads nothing |

```sh
cargo run -p xtask --locked -- ci --plan    # list the steps without running them
cargo run -p xtask --locked -- ci
cargo run -p xtask --locked -- dist
```

[CONTRIBUTING.md](CONTRIBUTING.md) maps every check to its step and explains how changes are made.

## Repository map

| Path | What |
|---|---|
| [`methodology/`](methodology/00-on-one-page.md) | The method: chapters 00 to 17, the case study, and `rules.toml`, the rule matrix the tools are checked against |
| [`crates/caster`](crates/caster) | The `caster` binary: CLI, MCP server and hook handler, wired from one op registry |
| [`crates/caster-contracts`](crates/caster-contracts) | Shared data contracts: envelope, errors, config, ledger, state, schemas |
| [`crates/caster-op`](crates/caster-op) | The op trait and registry, context, provider traits, environment facts, capabilities |
| [`crates/caster-core`](crates/caster-core) | Config load, scope and trust; ID grammar; conventions; locale; economy; owner derivation |
| [`crates/caster-io`](crates/caster-io) | Process runner, git access, transactions, JSON merge, ledger, gate log, quota cache |
| [`crates/caster-formats`](crates/caster-formats) | Briefs, reviews, lane reports, questions, decisions, STATUS, queue, plan; secret and leak lints |
| [`crates/caster-policy`](crates/caster-policy) | The pure policy engine: shell lexer, git argv model, path normaliser, rules |
| [`crates/caster-guard`](crates/caster-guard) | The executor's policy guard binary |
| [`crates/caster-claude`](crates/caster-claude) | The only crate that reads Claude Code data or spawns `claude`: sessions, transcripts, quota, plugins, measure ops |
| [`crates/caster-exec`](crates/caster-exec) | Secondary executors: adapters, sandbox, runs |
| [`crates/caster-state`](crates/caster-state) | Stage derivation, status, next, budget, recovery and owner ops |
| [`crates/caster-flow`](crates/caster-flow) | Brief, lane, gate, accept and workflow render ops |
| [`crates/caster-merge`](crates/caster-merge) | Review, merge and push ops |
| [`crates/caster-adopt`](crates/caster-adopt) | Init, setup, uninstall, rollback and up |
| [`crates/caster-doctor`](crates/caster-doctor) | Doctor checks; the config, schema, report and version ops |
| [`crates/caster-hooks`](crates/caster-hooks) | Claude Code hook handlers |
| [`crates/caster-cli`](crates/caster-cli) | The CLI adapter generated from the op registry |
| [`crates/caster-mcp`](crates/caster-mcp) | The MCP stdio server generated from the op registry |
| [`crates/caster-cockpit`](crates/caster-cockpit) | The owner's cockpit TUI |
| [`crates/caster-templates`](crates/caster-templates) | Embedded templates and their rendering |
| [`crates/caster-testkit`](crates/caster-testkit) | Test support: fixture repositories, a canary vendor server, a fake executor |
| [`xtask/`](xtask) | Codegen and repository checks, local CI, dist |
| [`plugin/`](plugin/README.md) | The Claude Code plugin: skills, agents, hooks, MCP registration |
| [`templates/`](templates) | Sources for `caster init` and the plugin: presets, hooks, process files, contracts |
| [`schemas/v1/`](schemas/v1) | Generated JSON Schemas for every machine output |
| [`docs/`](docs/src/SUMMARY.md) | The mdBook: start, guides, generated reference, security, design |

## Documentation

- **Start**: [Install](docs/src/start/install.md) · [Adopt in ten minutes](docs/src/start/adopt.md)
- **The method**: [on one page](methodology/00-on-one-page.md), then the chapters in order, from [principles](methodology/01-principles.md) to [adoption](methodology/17-adoption.md). The [case study](methodology/case-study.md) gives what each failure cost and the fix it led to.
- **Guides**: [the orchestrator](docs/src/guides/orchestrator-as-background-job.md) · [your first slice](docs/src/guides/first-slice.md) · [reviews and decisions](docs/src/guides/reviews-and-decisions.md) · [merges](docs/src/guides/merges.md) · [adding an executor](docs/src/guides/adding-an-executor.md) · [recovering from a cut](docs/src/guides/recovering-from-a-cut.md) · [budget and calibration](docs/src/guides/budget-and-calibration.md) · [the cockpit](docs/src/guides/cockpit.md)
- **Reference**, generated from the code: [CLI](docs/src/reference/cli.md) · [MCP](docs/src/reference/mcp.md) · [hooks](docs/src/reference/hooks.md) · [configuration](docs/src/reference/config.md) · [data contracts](docs/src/reference/contracts.md) · [errors and exit codes](docs/src/reference/errors.md)
- **Security**: [the security model](docs/src/security.md) · [SECURITY.md](SECURITY.md) to report a vulnerability
- **Design**: [architecture](docs/design/architecture.md) · [build plan](docs/design/build-plan.md)

The whole book builds locally with `mdbook build docs`.

## Status

Version 0.1, the first release. [CHANGELOG.md](CHANGELOG.md) is the release record: what is in it, what is deliberately left out, and the known gaps. caster is built with caster; [CONTRIBUTING.md](CONTRIBUTING.md) describes how.

The repository is private, all rights reserved. caster is never published: no packages, no release downloads, no hosted docs and no hosted CI.
