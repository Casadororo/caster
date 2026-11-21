# caster

caster has two parts: a **methodology** for running a software project with a team of AI agents, and the **tools** that make that methodology executable and enforce it.

## The team

| Member | What it is | What it does |
|---|---|---|
| owner | a human | decides scope, gates, sign-offs and answers; the only source of hold and go |
| orchestrator | one Claude Code background session | decides what runs next and delegates it |
| lanes | Agent subagents, each in its own git worktree | build one slice each and commit through the gate |
| blind reviewers | subagents that only read | check the lane's claims against the code, without seeing anyone's opinion |
| merger | one subagent at a time | brings reviewed slices into one integration branch |
| secondary executors | another vendor's CLI agent, optional | build narrow slices unattended in a sandboxed clone |

Around them sit small helpers (a brief writer, a fixer, a scribe and a digest agent), each with the cheapest model that does its job and exactly the permissions it needs.

## What ships

- **The methodology** in `methodology/`: eighteen short chapters, a case study and `rules.toml`, the machine-readable rule matrix. It is the heart of the project; every rule names how it is enforced, how hard, and which tests prove it.
- **Three CLI binaries**, installed once per machine:
  - `caster`: the CLI, the MCP server (`caster mcp serve`) and the hook handler (`caster hook <event>`);
  - `caster-engine`: the engine that runs waiting agent steps;
  - `caster-guard`: the policy guard copied into each executor's home;
- **The desktop app**, the owner's window onto every project, question, decision and budget.
- **A Claude Code plugin** with skills, subagents, hooks and the MCP registration. It is embedded in the `caster` binary and installed from a local marketplace by `caster setup`.
- **Templates** that `caster init` renders into a project: `caster.toml`, agent instructions, process docs and POSIX git hooks.
- **JSON Schemas** for every machine output, under `schemas/v1/`.

## Who it is for

An owner, or a small team, already using Claude Code who wants three to eight agents working in parallel on a real repository without losing control of scope, quality or spend.

## What it is not

caster is not an agent runtime (Claude Code is), not CI, not a ticket tracker and not a sandbox. Its isolation is layered and documented with the strength of each layer; the [security model](security.md) says exactly what holds and what does not.

## How this book is organised

- **Start**: install the tools and adopt a project.
- **Methodology**: the method itself, chapter by chapter. Each chapter states a principle, the rule, how caster enforces it, and what skipping it cost in the [case study](methodology/case-study.md).
- **Guides**: how to do one job end to end, with commands.
- **Reference**: generated from the code, so it cannot drift: the CLI, the MCP tools, hooks, configuration, contracts and errors.
- **Security**: trust boundaries, the credential flow, the invariant matrix and the known limits.
- **Design**: the architecture and the build plan the tools were built from.
