# Secondary executors

A secondary executor is another CLI agent that builds a slice unattended in its own sandboxed clone. It never
reaches or learns of this repository's primary setup: separate sparse clone, isolated home, scrubbed
environment, a guard on its tool calls, and leak-linted files.

## When to route a slice to an executor

- The slice is narrow and its cause is known: the brief can say exactly what to change and how to prove it.
- It needs nothing from the primary's context, sessions or tools.
- The budget verdict is not `go`, or the executor is idle and the slice fits.
- An A/B comparison (the same kind of slice through a lane and through the executor, measured) supports it.

Open-ended work, design questions and slices that touch protected paths stay with lanes.

## The route

1. **Brief**: `caster brief new <ID> --executor <name>`, written within the executor's `brief_max_words`.
   `caster brief lint <ID> --executor <name>` must be clean, including the leak lint: no assistant or vendor
   model names, no primary paths, no project `forbidden_terms`.
2. **Commit** the brief: `caster brief commit <ID> -m "<summary>"`.
3. **Run**: `caster run <ID> --executor <name>` with the Bash tool's `run_in_background` (the `next` action
   `launch_executor` carries `background: true`). It refuses during a hold, for an unlinted or uncommitted
   brief, and while another run of the slice holds the lock.
4. **Wait** for the completion notice; do not poll. MCP `runs` shows running and finished runs.
5. **Fetch**: `caster executor fetch <name> <ID>` brings the branch in as `refs/caster/<name>/<ID>`.
6. **Review and merge** it like a lane: review packet, decisions, `caster:merger`.

## Set-up (once per machine and executor)

- `caster executor clone <name>`, `caster executor install <name>`, then `caster executor smoke <name>`:
  the CLI is logged in and the guard blocks a write outside the clone (exit 10 means it did not).
- `caster doctor` runs the EXE checks, including the leak lint of the clone's visible tree.
