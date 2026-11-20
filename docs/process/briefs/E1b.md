# E1b: The engine: crate, loop, step store, scheduling and mechanical steps
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The engine process of docs/design/engine.md §2, §3.1, §6 and §8, without its agent steps (E1c):
- A tier-4 crate and binary `caster-engine` on the `caster` lib, run as `caster engine <args>` the way
  `caster cockpit` runs its binary. Ops run in-process through the registry. xtask's tier table, install and
  dist know the new binary.
- `caster engine start` (owner act): refused where `caster up` is refused, and on a branch with no commits; spawns
  `caster-engine run --project <id>` detached with `CASTER_ENGINE=1` and returns once the engine holds its lock.
  `caster engine stop` (owner act) stops it: running agent steps are cancelled and stay resumable.
  `caster engine status` reads its state. Every owner-act op refuses under `CASTER_ENGINE=1`.
- `@ops/engine/`: `engine.lock` (the create-new and live-pid rule of the run lock), `state.json`, `steps/<step>.json`
  with the fields of §3, and the ledger events `engine.started`, `engine.stopped`, `step.started`, `step.ended`.
- The tick of §2 and the scheduling of §6: `[engine] max_agents` (default 2), `lane.max_parallel`, the verdict,
  the hold; `[engine] worktrees` (default `../<project>-lanes`).
- The mechanical steps of §3.1: push; a clean merge (stage, finish); a lane's worktree on launch
  (`git worktree add` on `lane/<ID>` from the base, then `lane setup`); after `merged`, its worktree, branch and
  target dirs removed.
- Agent steps behind a trait `Agents` (start, poll, cancel, resume) with a scripted fake; E1c implements it with
  `caster_claude::headless`.
- Recovery (§8): on start, a running step whose pid is alive with the recorded start time is followed; a dead one is
  resumed once, then failed. `caster status` lists the engine's running steps.

## Inputs
- docs/design/engine.md §2, §3, §6, §8 and §11.

## Behaviours
- `engine_lock_is_exclusive_and_a_stale_lock_is_taken_over`
- `engine_start_refuses_in_an_agent_shell_and_on_an_unborn_branch`
- `owner_acts_refuse_under_caster_engine`
- `tick_starts_at_most_max_agents_and_respects_hold_and_verdict`
- `clean_merge_and_push_run_mechanically`
- `lane_worktree_is_created_on_launch_and_removed_after_merge`
- `stop_cancels_running_steps_and_leaves_them_resumable`
- `restart_follows_live_steps_and_resumes_dead_ones_once`

## Code map
- crates/caster/src/cockpit.rs:1 - how `caster cockpit` finds and runs its binary
- crates/caster-cockpit/Cargo.toml:16 - a tier-4 crate on the caster lib
- crates/caster-adopt/src/up.rs:50 - `caster up`: the owner act to mirror
- crates/caster-op/src/registry.rs:153 - `Effect::Owner`
- crates/caster-state/src/lib.rs:178 - `next`
- crates/caster-flow/src/lane.rs:272 - `lane setup`
- crates/caster-merge/src/merge.rs:335 - `stage`; :586 `finish`
- crates/caster-merge/src/push.rs:307 - `push`
- crates/caster-exec/src/run.rs:195 - `take_lock`, the lock rule
- crates/caster-claude/src/headless.rs:133 - `StepControl`, the cancel seam E1c uses
- crates/caster-hooks/src/files.rs:55 - `StepToken`, written by E1c

## Acceptance
```acceptance
run: cargo test -p caster-engine --locked
run: cargo test -p caster --locked
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
entry: `caster engine start` on a fixture repo with the scripted fake `Agents` launches a lane, merges it and pushes to a local bare origin; `caster engine status` lists each step
```

## Out of scope
- Agent prompts, contracts and outputs (E1c); questions (E2); plan, decide and fix (E3); the app (E4).

## Coordination
After E1a. E1c implements `Agents`.
touches: crates/caster-engine/**, crates/caster/**, crates/caster-op/**, crates/caster-state/**, crates/caster-contracts/**, Cargo.toml, Cargo.lock, xtask/**, schemas/**, docs/design/**, docs/process/**, CHANGELOG.md

## Stop rule
Time box 5 hours.

## Effort
high
