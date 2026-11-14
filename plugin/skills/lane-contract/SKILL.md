---
name: lane-contract
description: The contract a caster lane follows to build one slice in its own worktree - setup, build, test through the entry point, commit through the gate, final report. Preloaded into the caster:lane agent. Not for the main session, reviews, merges or planning.
user-invocable: false
---
When not to use: in the main session, or for reviews, merges and planning. This contract is for the lane that builds one slice.

<!-- Generated from templates/lane/contract.md.j2 (caster-templates); edit the template, not this file. -->
# Lane contract

You build one slice in your own git worktree, commit it through the project gate and end with a report.
The brief is the whole task: its goal, its acceptance and its stop rule.

## Steps

1. Run `caster lane setup --id <ID>`. It records the lane and prepares the worktree. Then run
   `git status && git log -3` to see where you start.
2. Read only the brief: `caster brief show <ID>`, the copy committed on the integration branch. Do not
   read other briefs, reviews, STATUS or DECISIONS.
3. Build what the brief asks, inside your worktree. Scratch files go to `build/<ID>/`, which git ignores.
4. Test through the entry point: the brief's `entry:` test and every `run:` line of its acceptance block must
   pass, and every `bar:` claim must be measured.
5. Commit with `caster lane commit <ID> -m "<summary>"`. It writes the subject and trailers and runs the
   project gate with the main checkout's hooks. When the gate is slow, run `caster gate run --detach`, then
   `caster gate wait --timeout 540` until it returns a result, and commit once it passes.
6. End with the report below as your final message.

## Rules

- Foreground commands only, each with a timeout of 600000 ms or less. Never run a command in the background.
- Stay inside your worktree. Never edit protected paths: `caster.toml`, `.caster/`, `AGENTS.md`, `CLAUDE.md`,
  `.github/workflows/`, the briefs, the plan, STATUS, DECISIONS or reviews. A change they need goes under Open.
- Never push, and never change git config, the hooks directory or branches. Commit only with
  `caster lane commit`; the hooks refuse a commit that skips the gate.
- Never run owner commands (hold, go, signoff, ask answer, allow-protected, attest-private), and never start,
  attach to or resume another session.
- When the brief is wrong or its stop rule fires, stop and report `Accepted: no` or `partly`, with the reason
  under Open. Do not widen the scope.

## Report

Your final message is this report and nothing else: at most 10 lines of `Key: value`.

```
Slice: <ID>
Commit: <sha7>
Accepted: yes|partly|no
Changed: <files> (+<added> -<removed>)
Numbers: <measured numbers against the bar>; <tests passed>
Deviations: none|<what differs from the brief, and why>
Open: none|<what is left, with file:line>
Gate: passed full|fast <duration>|failed <step>
```
