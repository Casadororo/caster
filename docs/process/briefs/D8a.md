# D8a: Adopt from the app: folder picker, init and setup plans, checks
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
From Projects the owner picks a folder and takes it to an adopted, set-up and checked caster project: `git init` when needed, init's and setup's plans read as text diffs, each applied by the `caster` CLI after a native confirm, then the doctor's findings with their fixes as text.

## Inputs
- `docs/design/app.md` §10.13 "D8a": the single source for owner paths, work and acceptance; read §10.1 to §10.5, §10.6 (checks, no fix buttons), the D8a rows of §10.9 to §10.12, and §2.8, §3.4, §4.1, §4.5.
- `docs/design/build-plan.md` §1; `docs/src/start/adopt.md`; the merged D6b brief.

## Behaviours
- `src/adopt.rs` runs only the closed `CliCall` list (D8a calls) through `caster_io::proc::run`: the CLI `version::find_caster` finds, the folder or main root as working directory, a timeout per call, one call at a time. `FakeCli` drives every test (`adopt_argv_is_fixed`).
- Every CLI text that reaches the webview passes `caster_formats::secrets::redact` (`adopt_output_is_redacted`).
- `Confirm::pick_folder` opens the native picker from Rust; the path never leaves Rust (`adopt_picker_path_stays_in_rust`).
- `owner::setup_refusal` (§4.1 without the config condition, the folder as working directory) gates every step before the dialog and before the call (`adopt_refused_without_owner_check`).
- An apply plans again and refuses a plan that differs from the one shown; Cancel runs nothing; a failed transaction says nothing changed; Undo rolls back only the init the app applied, until setup.
- Plans render as text lines, never `{@html}` or Markdown (`adopt_plan_renders_text_only`).
- CAP011: process starts only in `src/version.rs` and `src/adopt.rs`, the picker only in `src/confirm.rs`.

## Code map
- crates/caster-app/src/version.rs:30 - `find_caster`; `caster_cli` at line 40 runs the CLI
- crates/caster-app/src/owner.rs:91 - `act_refusal`; `setup_refusal` goes beside it
- crates/caster-app/src/confirm.rs:144 - `trait Confirm`; `pick_folder` and `ConfirmRequest::run` are new
- crates/caster-app/src/acts.rs:222 - the act pipeline the steps follow
- crates/caster-app/src/command_list.rs:5 - `COMMANDS`
- crates/caster-adopt/src/init.rs:810 - init; no repository is `NOT_FOUND` with `git init` at line 786
- crates/caster-adopt/src/setup.rs:41 - `caster_exe`: why the CLI runs as a child
- crates/caster-io/src/fsx/txn.rs:384 - `Txn::apply`, all or nothing
- crates/caster-formats/src/secrets.rs:250 - `redact`
- xtask/src/capabilities.rs:168 - `APP_CONFINED`
- app/src/screens/Projects.svelte:18 - the empty state

## Acceptance
```acceptance
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D8a/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D8a/target-app --all-targets --locked -- -D warnings
run: cargo fmt --manifest-path crates/caster-app/Cargo.toml -- --check
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo run -p xtask --locked -- app smoke
run: cargo test -p xtask --locked
run: cargo clippy -p xtask --all-targets --locked -- -D warnings
run: cargo run -p xtask --locked -- capabilities
run: cargo run -p xtask --locked -- rules
run: cargo run -p xtask --locked -- check
entry: an app test picks a scratch folder with the fake picker, applies init with the fake confirm and finds exactly one `init --yes --json` call on the fake CLI, and none on Cancel
bar: CLI calls after a Cancel or a refused owner check == 0
```

## Out of scope
Fix buttons and starting the orchestrator (D8b), executors (D8c), editing the gate, committing the adoption, CLI options other than `--lang`.

## Coordination
No other slice is open in the app crate.
touches: crates/caster-app/**, app/**, xtask/src/capabilities.rs, methodology/rules.toml, methodology/14-safety.md, docs/src/guides/app.md, docs/src/start/adopt.md, docs/design/architecture.md

## Stop rule
Time box 4 hours. Stop and report when a step needs a core change, or the picker returns no path on Windows (VA18).

## Effort
high
