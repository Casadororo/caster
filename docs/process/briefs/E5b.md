# E5b: Remove caster up, its launcher and the orchestrator registration
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The code half of the orchestrator session's removal (docs/design/engine.md §11): nothing starts or registers
an orchestrator session any more. The engine is the orchestrator; the owner's own Claude Code session stays
interactive and keeps the read tools.
- **`caster up` goes**: the op, `UpInput`, `UpOutput`, `UpToken`, `caster.up/1` and its schema, and
  `up-token.json`. The nonce helpers the engine uses stay, moved to `caster-adopt/src/nonce.rs`.
- **The launcher goes**: the `SessionLauncher` provider, `ClaudeLauncher` and `caster_claude::launch`
  (`claude --bg`), `LaunchRequest`, `LaunchedSession`, the fake and the plan-mode launchers. caster then
  spawns `claude` only through `caster_claude::headless` and its read-only calls.
- **The registration goes**: the hooks no longer consume an up token at SessionStart or UserPromptSubmit, and
  `/caster:orchestrate`, bare or with a nonce, registers nothing and is no owner act.
- **What stays readable**: a registration already in `sessions.json` keeps its role until its usual pruning,
  and old ledger lines (`RoleVia::UpToken`, `ActKind::ClaimOrchestrator`) still parse.
- **Interactive reads**: a test pins that MCP `next` and `status` serve an interactive session.
- `methodology/rules.toml` drops the `cli:up` enforcers and the removed test; engine.md §11 gets an "As built
  in E5b" note.

## Inputs
- docs/design/engine.md §5, §11, §12.

## Behaviours
- `caster_up_is_an_unknown_command`
- `orchestrate_prompts_and_up_tokens_register_nothing`
- `a_bare_caster_orchestrate_prompt_is_no_owner_act`
- `next_and_status_are_mcp_tools_of_an_interactive_session`
- `adopt_nonces_differ_and_are_hex` (moved to nonce.rs)

## Decisions
```text
- Kept, so old files read: Role::Orchestrator, RoleVia::UpToken and ::UserPrompt, ActKind::ClaimOrchestrator,
  SessionsFile::register_orchestrator (tests seed it), the SessionStart card of a session registered so, the
  [orchestrator] config and R-CTX-01.
- Kept as defence: CASTER_UP_TOKEN among the variables no step and no engine inherits (an old shell may export
  it), and `caster up` among the hooks' OWNER_COMMANDS (an older binary on PATH still has it).
- The doctor's fact V12 (the environment of claude --bg) stays a recorded fact; nothing reads it.
- The orchestrate skill, the merger agent and every docs page are E5c's.
```

## Code map
- crates/caster-adopt/src/up.rs:28 - `try_nonce`, the part that stays
- crates/caster-adopt/src/ops.rs:89 - `UpOp`
- crates/caster-contracts/src/adopt.rs:236 - `UpOutput`, `UpToken`; session.rs:56 `LaunchRequest`
- crates/caster-op/src/providers.rs:64 - `SessionLauncher`; :91 `Providers.launcher`
- crates/caster-claude/src/lib.rs:326 - `ClaudeLauncher`
- crates/caster-hooks/src/prompt.rs:112 - `orchestrate`; :330 the up token at SessionStart
- crates/caster-hooks/src/files.rs:474 - `consume_up_token`
- crates/caster-core/src/owner.rs:212 - the `orchestrate` owner-act arm
- methodology/rules.toml:206 - R-OWN-01; :237 R-OWN-02

## Delete
```text
crates/caster-adopt/tests/up.rs
crates/caster-claude/src/launch.rs
schemas/v1/caster.up.json
fixtures/hooks/stdin/user-prompt.interactive.orchestrate.json
crates/caster-hooks/tests/snapshots/stdin__stdout@user-prompt__interactive__orchestrate.snap
crates/caster/tests/fixtures/hooks/user-prompt.orchestrate.json
```

## Edit
```text
Lines: foundation 6eb1150; where E5a or E7d moved a line, find it by the item named.
# caster-adopt
src/up.rs               -> src/nonce.rs: keep try_nonce and new_nonce (doc: "the engine's start and step tokens");
                        delete run, UP_TOKEN_FILE, UP_TOKEN_TTL_MIN, ORCHESTRATE_PROMPT
src/lib.rs:1,13,27,29,38   docs and re-exports: `mod nonce; pub use nonce::{new_nonce, try_nonce};`, no UpToken
src/ops.rs:1,89-105,202-218,226   delete UpOp, its RenderText and its registration
tests/common/mod.rs:2,13,26,43,48,55,84   delete the launcher fake
# caster-contracts
src/adopt.rs:5,236-255  delete the LaunchedSession import, UpOutput, UpToken
src/input.rs:191-199    delete UpInput
src/schema.rs:45        delete caster.up/1
src/session.rs:56-77    delete LaunchRequest, LaunchedSession
tests/contracts.rs:45,50,158,326-327,993; tests/inputs.rs:45   drop them from the lists
# caster-op
src/providers.rs:11,64-67,91   delete SessionLauncher and Providers.launcher
src/fakes.rs:9,18,316-355,479,725-732   delete FakeLauncher and its test
src/plan.rs:8,12,21,65-71      delete PlanLauncher
src/lib.rs:28                  drop the re-export
src/registry.rs:329-370        the plan-mode test op: name "launch", contract "caster.test/1", plugins only;
                               assert the `--plan:` refusal on a plugin install instead of a launch
# caster-claude, caster
caster-claude/src/lib.rs:10,27,46,48,60,326-358   delete the launcher, `pub mod launch`, LAUNCH_TIMEOUT
caster-claude/tests/cli_shim.rs:7,115-140         delete claude_session_launcher_argv_against_the_shim
caster/src/lib.rs:22,184       no ClaudeLauncher
caster/tests/registry.rs:232, json_everywhere.rs:237, engine_ops.rs:62,90   drop "up"
caster/tests/scenario.rs:290-315   no registration: the session stays interactive and gets no card; the lane
                               launch goes on from it
caster-engine/src/claude.rs:524,804, caster/src/engine.rs:177   caster_adopt::try_nonce, unchanged path
# caster-hooks, caster-core
caster-hooks/src/prompt.rs:1-2,23-24,82-87,108-165   docs; delete ORCHESTRATE, the branch, orchestrate, register
caster-hooks/src/prompt.rs:318-336,386-408   SessionStart: delete up_token and its registration
caster-hooks/src/files.rs:7,27,469-490,984-1004   delete UP_TOKEN_FILE, UpToken, consume_up_token and its test
caster-hooks/src/role.rs:11-12  "Registration happens only through an engine step token."
caster-hooks/tests/prompts.rs:38-47,208-298,829-846   delete write_token, step_token_never_falls_back_to_the_up_token;
                               replace orchestrator_registration_... with orchestrate_prompts_and_up_tokens_register_nothing
caster-core/src/owner.rs:110,212,462-466   `/caster:orchestrate` is no act
caster-mcp/tests/mcp.rs        new next_and_status_are_mcp_tools_of_an_interactive_session
# rules, demo, design
methodology/rules.toml:206,230,237,254,258   drop "up," and "cli:up"; R-OWN-02 text ends after "desktop app."; the
                               renamed test
scripts/screenshots-demo.sh:152-153   delete the /caster:orchestrate registration
docs/design/engine.md §11      "As built in E5b"
```

## Regenerate
```text
cargo run -q -p xtask --locked -- schemas
cargo build -p caster --bins --locked
cargo run -q -p xtask --locked -- reference
cargo run -q -p xtask --locked -- rules
INSTA_UPDATE=always cargo test --workspace --locked --features caster-claude/canary-endpoint
cargo run -q -p xtask --locked -- screenshots
```

## Acceptance
```acceptance
run: cargo test --workspace --locked --features caster-claude/canary-endpoint
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
run: cargo run -q -p xtask --locked -- reference --check
run: cargo run -q -p xtask --locked -- app gen --check
run: cargo run -q -p xtask --locked -- screenshots --check
bar: code paths that spawn `claude --bg` == 0
entry: `caster up` fails as an unknown command; `caster hook user-prompt` with the prompt `/caster:orchestrate <nonce>` beside a fresh up-token.json registers nothing in sessions.json and leaves the file; `cargo test -p caster-engine --test claude` passes with fresh step-token nonces
```

## Out of scope
- The orchestrate skill, the merger agent and its contract, the plugin texts, docs/src, methodology prose, the
  CHANGELOG and the version (E5c); the app (E5a).

## Coordination
After E7d and E5a; beside E7e. Shared with E7e in hunks that do not touch: scripts/screenshots-demo.sh (E7e
:85, :95-97, :256, :259) and methodology/rules.toml (E7e :102, :343, :354). Generated files are
regenerated by whichever merges second.
touches: crates/caster-adopt/**, crates/caster-contracts/**, crates/caster-op/**, crates/caster-claude/**, crates/caster/**, crates/caster-hooks/**, crates/caster-core/src/owner.rs, crates/caster-mcp/tests/**, schemas/**, fixtures/hooks/**, docs/src/reference/**, methodology/rules.toml, methodology/14-safety.md, scripts/screenshots-demo.sh, docs/assets/**, docs/design/engine.md

## Stop rule
Time box 4 hours.

## Effort
high

## Owner-gated
None: E5b changes no protected path.
