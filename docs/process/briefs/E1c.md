# E1c: The agent steps: brief, build and review through `claude -p`
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
`ClaudeAgents`, the `Agents` implementation of docs/design/engine.md §3.3, so that the engine runs brief, build and
review steps as `claude -p` sessions and applies their outputs through ops:
- each kind's prompt, contract, `--json-schema` and op, as §3.3's table says;
- the step token and the session ID made before the spawn (§5); one thread per running step; a live step followed
  again after a restart (§8);
- an output that fails its check sent back once by `--resume`; a stall resumed once (§4.4); the role's timeout;
- the step's cost taken from the result;
- `caster-engine run` uses `ClaudeAgents`. Tests give it the `fake-exec` binary as its `cli`: no test runs the real
  `claude`.

## Inputs
- docs/design/engine.md §3.2, §3.3, §4, §5 and §8.

## Behaviours
- `build_step_records_the_lane_report`
- `review_step_records_the_structured_review`
- `brief_step_writes_lints_sends_findings_back_and_commits`
- `step_argv_env_and_token_follow_the_role`
- `bad_output_is_sent_back_once_then_fails`
- `a_stall_is_resumed_once_then_fails`
- `a_step_past_its_timeout_fails`
- `restart_follows_a_live_step_and_applies_its_result`
- `stop_cancels_and_the_next_start_resumes_the_session`

## Code map
- crates/caster-engine/src/agents.rs:80 - the `Agents` trait
- crates/caster-engine/src/scripted.rs:1 - the scripted fake: what each kind applies
- crates/caster-engine/src/main.rs:119 - where the binary picks `NoAgents`
- crates/caster-engine/src/engine.rs:783 - the `AgentTask` a start receives
- crates/caster-claude/src/headless.rs:287 - `spawn`; :108 `resumed`; :380 `parse_result`
- crates/caster-hooks/src/files.rs:55 - `StepToken`; crates/caster-hooks/tests/prompts.rs:299 writes one
- crates/caster-flow/src/ops.rs:105 - `lane.plan`; :160 `lane.report`; :32 `brief.new`; :50 `brief.lint`; :87 `brief.commit`
- crates/caster-merge/src/ops.rs:26 - `review.packet`; :49 `review.record`
- schemas/v1/caster.review.json:1 - the review's schema
- templates/plugin/agents/lane.md.j2:1 - a role's tools
- crates/caster-testkit/src/bin/fake-exec.rs:1 - the fake `claude`

## Acceptance
```acceptance
run: cargo test -p caster-engine --locked
run: cargo test -p caster-claude -p caster-hooks --locked
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
entry: the engine, started through the registry with the owner's capabilities on a fixture repo whose `claude` is `fake-exec`, briefs a slice, builds it, reviews it, merges it and pushes it to a local bare origin
```

## Out of scope
- Questions and `waiting_owner` (E2); the plan, decide and fix steps, and usage limits (E3); the app (E4).

## Coordination
After E1b.
touches: crates/caster-engine/**, crates/caster-claude/**, crates/caster-hooks/**, crates/caster-templates/**, crates/caster-testkit/**, templates/engine/**, crates/caster/**, crates/caster-contracts/**, schemas/**, docs/design/**, docs/process/**, CHANGELOG.md, Cargo.lock

## Stop rule
Time box 5 hours.

## Effort
high
