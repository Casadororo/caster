---
name: executor
description: Routes a narrow caster slice with a known cause to a secondary executor - an executor brief within its word limit and leak lint, `caster run` in the background, `executor fetch` on completion, then a review like a lane. Not for open-ended slices, design questions, or work that needs the primary's context or protected paths.
disable-model-invocation: true
argument-hint: "<ID> <executor>"
---
When not to use: for open-ended or design work, for a slice that touches protected paths, or when no executor is installed (`caster executor list`).

# Route a slice to an executor

## Decide

Route only a slice whose brief can say exactly what to change and how to prove it, that needs nothing from
the primary's sessions or tools, and that an A/B comparison (lane against executor on the same kind of slice,
measured) supports. Executor routes come first when the budget verdict is not `go`.

## Route

1. `caster brief new <ID> --executor <name>`; write the brief within the executor's `brief_max_words`.
2. `caster brief lint <ID> --executor <name>` until clean. The leak lint refuses any assistant or vendor model
   name, the primary's paths and the project's `forbidden_terms`: the executor must not learn of the primary.
3. `caster brief commit <ID> -m "<summary>"`.
4. `caster run <ID> --executor <name>`, with the Bash tool's `run_in_background`. It refuses during a hold,
   for a brief that is unlinted or uncommitted, and while another run of the slice holds its lock.
5. Wait for the completion notice; do not poll. MCP `runs` lists runs and their summaries.
6. `caster executor fetch <name> <ID>`; the work arrives as `refs/caster/<name>/<ID>`.
7. Review and merge it like a lane: `caster review packet <ID>`, `caster:reviewer`, decisions, `caster:merger`.

## When it goes wrong

- `RUN_ACTIVE`: a run already holds the slice; wait for its notice.
- A run that went silent shows as `check_run` in `next`; a dead one as `run_dead`, and `recover` offers a
  fetch or a fresh run.
- `caster executor smoke <name>` checks the login and the guard (exit 10: the guard let a write through; stop
  routing to that executor and tell the owner).
