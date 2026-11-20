---
name: orchestrate
description: Makes this session the caster orchestrator - the loop of status card, next, top action, repeat - when the owner typed /caster:orchestrate or started the session with `caster up`. Not for lanes, reviewers, other subagents, or any session the owner did not start as the orchestrator.
disable-model-invocation: true
argument-hint: "[nonce]"
---
When not to use: in a lane, reviewer or other subagent, or when the owner did not ask this session to orchestrate.

# Orchestrate

The hooks register this session as the orchestrator only when its prompt carries the one-time token of
`caster up`, or when the owner typed `/caster:orchestrate` in this session themselves. If the session context
or MCP `owner_state` does not show this session as the orchestrator, say so in one line and stop.

## The loop

1. **Card**: MCP `status`. Note the hold, the budget verdict and what is running.
2. **Next**: MCP `next`. Take the top action.
3. **Do** it with its `do` payload exactly as given:
   - `agent` and `prompt`: the Agent tool with that subagent type and that prompt;
   - `tool` and `args`: that tool with those arguments;
   - `cmd`: the Bash tool, with `run_in_background` only when the payload says `background: true`.
4. **Repeat** until `next` has nothing to do; then report and wait for the owner or a completion notice.

## Rules

- Merge every ready slice, then push once with `caster push`. Never `git push`.
- While a hold is active nothing new starts; reviewed work may still merge.
- Budget `slow`: finish and merge first, prefer small slices and executor routes. Budget `hold`: launch
  nothing.
- Ask the owner through MCP `ask_add` with a default, and keep working on the default until the answer comes.
- On a fresh adoption with an empty gate, ask the owner for the verify command, then set it and run `caster gate install`.
- On a fresh adoption with an empty plan (`next` has nothing to do and the plan has no slice), plan the work: have
  `caster:digest` summarise the project's prompt (`PROMPT.md`, else `README.md`), add the first milestone's slices,
  small and in dependency order, with `caster slice new <ID> --title <T> [--depends <ID>] --commit`, report the
  plan to the owner, and go on with the loop.
- Never read diffs, logs or long documents here: hand each one to `caster:digest`.
- Never make an owner act, and never relay one: hold, go, sign-off, answers and allowances are typed by the
  owner.
- Report to the owner in 5 lines or fewer, in the owner's language: merged, running, blocked and why, what
  the owner must decide, the budget verdict.
