# E1a: Headless Claude steps: spawn, stream, result, and registered roles
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The engine (docs/design/engine.md) starts each reasoning step as a short `claude -p` session. This slice builds the
parts below the engine:
- `caster-claude::headless`: build the argv of §4.1 from a `StepSpec` (role, model, session ID, cwd, prompt,
  max turns, timeout, optional JSON schema and contract file), spawn with the prompt on stdin and the environment
  of §4.2, stream stdout line by line to a jsonl, parse the final `result` message into a `StepResult`, kill the
  process tree on timeout, and build the `--resume <session>` argv for a follow-up message.
- The stream-json parser moves from `caster-exec/src/stream.rs` to `caster-formats`; caster-exec keeps its behaviour
  until E7 removes it.
- Engine step tokens (§5): a token file under `@ops/engine/tokens/`, consumed once by SessionStart from
  `CASTER_STEP_TOKEN`, which registers the session with its role, step, slice and worktree in `sessions.json`.
  Role resolution gives a registered session its role, before "interactive". `CASTER_ROLE` alone grants nothing.
- `RoleModel` gains `max_turns` and `timeout_min`, with the defaults of §4.3, and the schema is regenerated.

## Inputs
- docs/design/engine.md §4, §5, §14.
- The Claude Code headless facts in §4 (flags, the `result` message, `--resume`).

## Behaviours
- `headless_argv_is_the_designed_command` for a lane and a reviewer with a schema.
- `headless_env_drops_api_keys_unless_inherit`.
- `headless_streams_to_jsonl_and_parses_the_result` (fake claude: success, error_max_turns, is_error).
- `headless_kills_the_tree_on_timeout`.
- `headless_resume_argv_carries_the_session_and_message`.
- `step_token_registers_the_role_once`; an expired or reused token registers nothing.
- `registered_lane_session_is_confined_to_its_worktree`; `caster_role_without_a_token_is_interactive`.
- caster-exec's stream tests still pass after the move.

## Code map
- crates/caster-claude/src/cli.rs:61 - `command`, the `.cmd` retry: reuse for the spawn
- crates/caster-exec/src/stream.rs:71 - `parse_json` and its helpers: move to caster-formats
- crates/caster-exec/src/run.rs:317 - `kill_tree`; :350 `spawn_and_stream`: the pattern to follow
- crates/caster-hooks/src/files.rs:252 - `consume_up_token`: the model for the step token
- crates/caster-hooks/src/role.rs:31 - `resolve_role`
- crates/caster-contracts/src/config.rs:531 - `RoleModel`
- crates/caster-testkit/src/bin/fake-exec.rs:1 - extend with a scripted fake `claude -p`

## Acceptance
```acceptance
run: cargo test -p caster-claude --locked
run: cargo test -p caster-formats --locked
run: cargo test -p caster-exec --locked
run: cargo test -p caster-hooks --locked
run: cargo test -p caster-contracts --locked
run: cargo run -q -p xtask --locked -- check
entry: the caster binary's `hook session-start` with `CASTER_STEP_TOKEN` registers the step's role, and a scripted fake `claude` driven by `headless::spawn` writes the step jsonl and returns the parsed result
```

## Out of scope
- The engine loop and steps (E1b).
- Running the real `claude` binary: tests use the fake only (E6 confirms live).

## Coordination
First slice of wave 8.
touches: crates/caster-claude/**, crates/caster-formats/**, crates/caster-exec/**, crates/caster-hooks/**, crates/caster-contracts/**, crates/caster-testkit/**, schemas/**, docs/design/engine.md, docs/process/**, CHANGELOG.md

## Stop rule
Time box 3 hours. If the hook input cannot tell the session's ID at SessionStart, stop and report.

## Effort
high
