# D8c: Executors from the app: allow, configure, clone, install, log in, smoke
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
From the Executors section of Projects the owner adds a secondary executor (Kimi first, the code generic over the preset kinds) up to a passing smoke: allow, configure, clone and install as confirmed CLI steps, login in a visible terminal the app never reads, then smoke. `caster setup --executor <N>` writes the machine entry that is a hand edit today.

## Inputs
- `docs/design/app.md` §10.13 "D8c": the single source for owner paths, work and acceptance; read §10.8, the D8c rows of §10.9 to §10.12 (VA20), and §10.3, §10.7 (the console).
- `docs/design/architecture.md` §12, §16; `docs/src/guides/adding-an-executor.md`; `docs/design/build-plan.md` §1; the merged D8b brief.

## Behaviours
- `setup --executor <N>` (repeatable, additive to `caster.setup/1`) adds one `[[executors]]` entry per preset kind with the defaults of §10.8, keeps an existing entry, refuses a name the project does not allow and a generic kind, and records the entry so uninstall removes it (`setup_adds_executor_entry_once`, `setup_executor_needs_project_allowance`, `uninstall_removes_setup_executor_entry`).
- `executor.list` joins `READ_OPS`; each step is offered only when the one before holds.
- Allow, configure and install show their plan, plan again before applying, and wait for a native confirm; clone waits for one too; smoke needs none and shows exit 10 as unsafe (`executor_steps_use_fixed_argv`, `executor_smoke_unsafe_guard_is_shown`).
- `name` must be a listed executor, or a preset kind for allow (`executor_name_must_be_listed`).
- `ConsoleCommand::ExecutorLogin` opens the launcher at `caster_dir(home)` joined with `launcher_name()`, from `resolve` in Rust (`executor_login_opens_the_launcher_only`).
- While that console is open the app polls `doctor --check EXE002` every 10 s for at most 15 minutes, then runs smoke once. It reads no file of the executor home and uses no clipboard (`executor_login_polls_status_only`).
- The guides gain `caster setup --executor` and the app steps.

## Code map
- crates/caster-contracts/src/input.rs:155 - `SetupInput`
- crates/caster-adopt/src/setup.rs:159 - setup; `user_config_edit` at line 57 adds the projects entry
- crates/caster-adopt/src/record.rs:22 - `Record`, what uninstall removes
- crates/caster-exec/src/paths.rs:112 - `resolve` and its placement checks
- crates/caster-exec/src/paths.rs:25 - `caster_dir`; `launcher_name` is in crates/caster-exec/src/adapters.rs:250
- crates/caster-exec/src/doctor.rs:159 - EXE002, a credential file's presence only
- crates/caster-exec/src/smoke.rs:142 - not logged in is `PROVIDER_AUTH`
- crates/caster-app/src/reads.rs:21 - `READ_OPS`
- docs/src/guides/adding-an-executor.md:31 - the machine entry, a hand edit today

## Acceptance
```acceptance
run: CI=true cargo test -p caster-adopt -p caster-contracts --locked
run: cargo clippy -p caster-adopt -p caster-contracts --all-targets --locked -- -D warnings
run: cargo fmt -p caster-adopt -p caster-contracts -- --check
run: cargo run -p xtask --locked -- schemas
run: git diff --exit-code -- schemas/
run: cargo run -p xtask --locked -- reference --check
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D8c/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D8c/target-app --all-targets --locked -- -D warnings
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo run -p xtask --locked -- app smoke
run: cargo run -p xtask --locked -- capabilities
run: cargo run -p xtask --locked -- rules
run: cargo run -p xtask --locked -- check
entry: a caster-adopt test runs setup --executor kimi twice on an allowing project and finds one [[executors]] entry; an app test runs the configure step with the fake confirm and finds one `setup --executor kimi --yes --json` call
bar: files read under an executor home by the app == 0
```

## Out of scope
Generic executors, other locations than the defaults (Q-A11), `executor fetch` and runs, briefs for executors, D8a's and D8b's work.

## Coordination
D8b is merged. Another slice may hold caster-adopt or caster-contracts; the change is additive.
touches: crates/caster-adopt/**, crates/caster-contracts/src/input.rs, schemas/v1/**, docs/src/reference/**, crates/caster-app/**, app/**, methodology/rules.toml, methodology/14-safety.md, docs/src/guides/adding-an-executor.md, docs/src/guides/app.md, docs/design/architecture.md

## Stop rule
Time box 4 hours. Stop and report if the launcher cannot run in a new console (VA20) or setup's record cannot carry the entry without a format change.

## Effort
high
