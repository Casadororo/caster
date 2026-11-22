# caster

caster has two parts: a **methodology** for running a software project with a team of AI agents, and the **tools** that make that methodology executable and enforce it.

## The team

| Member | What it is | What it does |
|---|---|---|
| owner | a human | decides scope, gates, sign-offs and answers; the only source of hold and go |
| engine | one caster process per project | reads `next`, runs mechanical steps and starts short agent steps for reasoning |
| planner and decider | read-only `claude -p` steps | return the first milestone's slices and decisions on review findings |
| brief writer and reviewers | read-only `claude -p` steps | return briefs and check lane claims against code without seeing opinions |
| lanes and fixers | `claude -p` steps, each confined to a lane worktree | build one slice or resolve its decided fixes, committing through the gate |

Small scribe and digest helpers remain available in the owner's own Claude Code session. The engine merges and pushes mechanically; no agent writes the integration checkout.

## What ships

- **The methodology** in `methodology/`: seventeen short chapters, a case study and `rules.toml`, the machine-readable rule matrix. Every rule names how it is enforced, how hard, and which tests prove it.
- **Two CLI binaries**, installed once per machine:
  - `caster`: the CLI, the MCP server (`caster mcp serve`) and the hook handler (`caster hook <event>`);
  - `caster-engine`: the detached loop the owner starts and stops from the app or a terminal.
- **The desktop app**, the owner's window onto every project, engine step, question, decision and budget.
- **A Claude Code plugin** with skills, agents, hooks and the MCP registration. It is embedded in the `caster` binary and installed from a local marketplace by `caster setup`.
- **Templates** that `caster init` renders into a project: `caster.toml`, agent instructions, process docs and POSIX git hooks.
- **JSON Schemas** for every machine output, under `schemas/v1/`.

## Who it is for

An owner, or a small team, already using Claude Code who wants three to eight agents working in parallel on a real repository without losing control of scope, quality or spend.

## What it is not

caster is not an agent runtime (Claude Code is), not CI, not a ticket tracker and not a sandbox. Its isolation is layered and documented with the strength of each layer; the [security model](security.md) says exactly what holds and what does not.

## How this book is organised

- **Start**: install the tools and adopt a project through the app.
- **Methodology**: the method itself, chapter by chapter. Each chapter states a principle, the rule, how caster enforces it, and what skipping it cost in the [case study](methodology/case-study.md).
- **Guides**: how to do one job end to end, with commands.
- **Reference**: generated from the code, so it cannot drift: the CLI, the MCP tools, hooks, configuration, contracts and errors.
- **Security**: trust boundaries, the credential flow, the invariant matrix and the known limits.
- **Design**: the architecture and the build plan the tools were built from.
