# E7b: Remove the secondary executors, step 2: the caster-exec crate
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The second of the five steps of docs/design/engine.md §11. The `caster-exec` crate goes in one commit, together
with everything that names it, so the workspace builds before and after:
- the crate, its members entry, its dependency in `crates/caster`, both lock files and both `deny.toml` files;
- its ops (`executor.*`, `run`), their registration (`crates/caster/src/lib.rs`), its doctor checks EXE001-EXE005,
  the Kimi quota reader, and their schemas (`schemas/v1/caster.executor.*.json`, `caster.run.json`) and catalog;
- its `canary-endpoint` feature and its canary tests. The gate, AGENTS.md, CONTRIBUTING.md and xtask's
  `CANARY_FEATURES` already run without it (foundation, owner-approved); touch no protected path;
- the tests and snapshots that call those ops; the rule tests `methodology/rules.toml` names (the `cli:executor.install`
  enforcer goes here), so that `xtask check` finds every test it lists; the
  generated reference (`xtask reference`).
- Leave `Family::Exec`, `fixtures/exec/*` and the `economy.rs` doc line to E7d; make no CHANGELOG edit. Keep
  `EXECUTOR_FAILED`, `RUN_ACTIVE`, `EnvPolicy::Clear` and `ExecEvent`: other code uses them.
- **Keep** `crates/caster-testkit`'s `fake-exec` binary: the headless and engine tests run it as a fake `claude`.
  Its docs say so.
The contracts' executor types, the brief lint's executor mode and the policy's executor actor stay until E7d.

## Inputs
- docs/design/engine.md §11.

## Behaviours
- `caster_executor_and_caster_run_are_unknown_commands`
- `doctor_has_no_executor_checks`
- `the_gate_command_names_no_removed_crate`
- `fake_exec_still_builds_for_the_headless_tests`

## Code map
- Cargo.toml:42 - the workspace dependency
- crates/caster/src/lib.rs:45 - `caster_exec::register`; :143 doctor checks; :244 the quota reader
- crates/caster-testkit/src/lib.rs:52 - `fake-exec` stays
- methodology/rules.toml:74 - R-EXEC-01 and its tests

## Acceptance
```acceptance
run: cargo test --workspace --locked --features caster-claude/canary-endpoint
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
run: cargo run -q -p xtask --locked -- reference --check
entry: `caster executor list` and `caster run` fail as unknown commands, and `cargo test -p caster-claude --test headless` passes with `fake-exec`
```

## Out of scope
- caster-guard (E7c); the contract surface (E7d); templates, plugin and docs (E7e).

## Coordination
After E7a.
touches: crates/**, xtask/**, schemas/**, docs/src/reference/**, methodology/rules.toml, fixtures/**, Cargo.toml, Cargo.lock, deny.toml

## Stop rule
Time box 4 hours.

## Effort
high
