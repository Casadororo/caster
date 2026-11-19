# D8b: Start the orchestrator from the app, and fix checks
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
When no orchestrator runs, the owner starts one from Session or the Projects card: after a native confirm the app opens a visible terminal running `caster up` in the project's main root, types nothing into it, never starts a second one, and follows the start to the chat. The Checks section gains buttons for the fixes the closed table allows.

## Inputs
- `docs/design/app.md` §10.13 "D8b": the single source for owner paths, work and acceptance; read §10.6 (fix buttons, the gate), §10.7, the D8b rows of §10.9 to §10.12 (VA19), and §2.4, §3.9, §4.3.
- `docs/design/architecture.md` §8.3 (`up`), §10.4, §11 (R-CLAUDE-01), §15; `docs/design/build-plan.md` §1; the merged D8a brief.

## Behaviours
- `attach::open_console(argv, cwd)` opens a new console like `open_terminal`, refuses when the process holds standard handles, and refuses any `claude` program (`open_console_refuses_claude`).
- `src/console.rs`: `ConsoleCommand::Up` builds `[<caster>, "up"]` from `version::find_caster`, with no shell; one console per project; the exit status read with `try_wait` (`console_commands_are_fixed`).
- `session_start` runs `act_refusal`, requires no live orchestrator and no start in flight before and after the click, then opens the console; Cancel opens nothing (`app_start_cancel_opens_nothing`, `app_start_refused_while_an_orchestrator_runs`).
- `StartState` is none, starting, running or failed, with the exit code's meaning; `start:changed`; the session cache is invalidated every 5 s while starting.
- The app records no ledger line for a start (§10.7).
- `checks_fix` maps only the table's fixes; `attest-private` runs in-process and records `{app:{}}` once (`checks_fix_buttons_are_a_closed_table`, `checks_attest_private_records_app_provenance`).
- CAP011: `open_console` only in `src/console.rs`; no `--bg`, `--print`, `"-p"`, `--resume`, `--continue` or `respawn` in the app (`app_has_no_claude_session_flags`).
- The orchestrate skill gains one Rules bullet: a fresh adoption with an empty gate.

## Code map
- crates/caster-claude/src/attach.rs:113 - `open_terminal`; `passes_own_handles` at line 83
- crates/caster-claude/src/cli.rs:134 - `spawn_console`; `console_failure` at line 160 names only the claude CLI
- crates/caster-app/src/send.rs:75 - one console per session, kept as a child
- crates/caster-app/src/acts.rs:182 - `tell_target`: the orchestrator pick and liveness
- crates/caster-app/src/projects.rs:67 - the session cache's `invalidate`
- crates/caster-adopt/src/up.rs:50 - `caster up`: the token, then the launcher
- app/src/screens/Session.svelte:196 - the no-orchestrator text
- app/src/components/ProjectCard.svelte:59 - the card's `orch:` line
- plugin/skills/orchestrate/SKILL.md:25 - the Rules list

## Acceptance
```acceptance
run: CI=true cargo test -p caster-claude --locked --features caster-claude/canary-endpoint
run: cargo clippy -p caster-claude --all-targets --locked -- -D warnings
run: cargo fmt -p caster-claude -- --check
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D8b/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D8b/target-app --all-targets --locked -- -D warnings
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo run -p xtask --locked -- app smoke
run: cargo test -p xtask --locked
run: cargo clippy -p xtask --all-targets --locked -- -D warnings
run: cargo run -p xtask --locked -- capabilities
run: cargo run -p xtask --locked -- rules
run: cargo run -p xtask --locked -- budgets
run: cargo run -p xtask --locked -- check
run: git diff --exit-code -- Cargo.lock
entry: an app test calls session_start with the fake confirm and a recording console and finds one console argv, the caster CLI then `up`; with a live fake orchestrator it finds none
bar: consoles opened with a claude program or a second start in flight == 0
```

## Out of scope
Adoption (D8a), executors and their login console (D8c), pressing Enter (D7), any new ledger act for a start (Q-A12).

## Coordination
D8a is merged. Other slices may hold caster-claude; this one changes only the console code.
touches: crates/caster-claude/src/attach.rs, crates/caster-claude/src/cli.rs, crates/caster-app/**, app/**, xtask/src/capabilities.rs, methodology/rules.toml, methodology/14-safety.md, plugin/skills/orchestrate/SKILL.md, docs/src/guides/app.md

## Stop rule
Time box 3.5 hours. Stop and report if the console's `caster up` fails its owner check (VA19) or a start needs the app to spawn `claude`.

## Effort
high
