# 01. Principles

**Principle.** A method for agents must be checkable by machines, because agents follow what is enforced more reliably than what is written. Every principle below is either built into a tool or proven by a test.

## Rule

- **P1. The methodology is the product.** Every rule names how it is enforced (a hook, a CLI refusal, a git hook, or discipline only), how hard that enforcement is, and which tests prove it. A rule nobody enforces is labelled `discipline` and says so.
- **P2. Agents are the primary users.** A feature earns its place by doing at least one of three things:
  - removing agent turns from mechanical work;
  - shrinking the owner's interactive session's context;
  - preventing an expensive failure: an untested hand-off, a forked agent, a lost report, a skipped gate, or a lane launched into an exhausted usage window.
- **P3. One source of truth per fact.** One operation registry generates the CLI, the MCP tools, the JSON Schemas and the reference docs. One rules file generates the safety table and the agent rule blocks. One brief, committed on the integration branch, defines a slice.
- **P4. State is derived from evidence.** The evidence is git subjects and trailers, the append-only ledger, engine step records and review records. Nothing is narrated, nothing is kept by hand, and an agent's prose becomes state only through a checked operation.
- **P5. Owner authority has provenance.** A hold, a go, a sign-off or an answer counts only when it comes from the owner's own typed prompt, a terminal, or a confirmed click in the desktop app. A model cannot produce one.
- **P6. Generic by default.** Any repository, language and build system works. The gate is a command; IDs, commit subjects and paths are patterns with defaults.
- **P7. Nothing executable is vendored into a project.** A project receives config, docs and POSIX git hooks that run without caster installed.
- **P8. Tools never initiate contact.** They send no notifications, messages, keypresses or Enter. MCP is pull-only, and hooks answer only their own session's events.
- **P9. Isolation is layered, not absolute.** caster is not a sandbox. Each layer is documented with its strength, and the hard backstops (git hooks, the merge gate, the remote) sit outside any agent's reach.

## How caster enforces it

- P1: `methodology/rules.toml` holds `strength`, `enforced_by` and `tests` for every rule ID; `cargo run -p xtask -- rules` fails when an enforced rule has no matching test or a chapter cites an unknown rule; `caster doctor --rules` lists the live rules with their strength.
- P3: `cargo run -p xtask -- schemas` and `-- reference` regenerate the schemas and the reference pages from the registry; with `--check` they fail on drift instead.
- P4: `caster slice explain <ID>` prints the evidence chain behind a stage; `caster status`, `caster next` and `caster engine status` read recorded evidence.
- P5: R-OWN-02 (provenance) and R-OWN-01 (agents cannot run owner commands). The engine starts and stops only through owner acts.
- P7: R-LOC-01; `caster init` writes no executables except the generated sh hooks.
- P8: R-SEND-01; the hooks file has no asynchronous entries, and the app never injects text into a session.
- P9: the security page lists every layer with its strength and its known limits.

## What it costs when skipped

The origin project ran mostly on prose rules. The [case study](case-study.md) records what that cost: a guard that stripped quotes instead of parsing commands, so it could neither see a command nested inside `sh -c` nor tell a commit message from a command; subagents that never marked themselves finished, so their state had to be inferred; and a coordinating session that consumed about two thirds of all Claude spend. Each principle above answers one of those failures.
