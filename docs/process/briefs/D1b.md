# D1b: App live updates, smoke, CI and the app's rules
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The app follows each project live (a debounced file watcher with a polling fallback, no read loops), proves itself end to end with `cargo xtask app smoke`, and its checks run in `cargo xtask ci` with clear skips when Node is missing.

## Inputs
- `docs/design/app.md` §7 "D1b": the single source for owner paths, work and acceptance; read the sections it lists and the §8 items touching D1b.
- `docs/design/build-plan.md` §1; `docs/design/architecture.md` §2, §15.

## Behaviours
- First: regenerate `crates/caster-app/ipc.json`, `app/src/lib/gen/` and the app's insta snapshots on D3's schemas; `protected_waiting` shows in the overview's owner summary.
- The watcher ignores `snapshot.json`, `runs/**/*.jsonl`, `hooks.log` and `txn/`; reads never re-trigger a round (`app_read_ops_do_not_mark_dirty`); polling takes over when watching fails.
- `cargo xtask app smoke` launches the built app on a demo project under `build/app/demo/` and reports screens, origin `http://tauri.localhost`, CSP violations and written files.
- `xtask ci` gains the app steps, each skipped with its reason without Node; the app capability rules, the rules scan, the version sync and `app_lock_matches_root_pins` hold.

## Code map
- crates/caster-app/src/worker.rs:1 - rounds and the slow refresh the watcher feeds
- crates/caster-app/src/main.rs:1 - the run modes; `--smoke` joins them
- xtask/src/app.rs:1 - `app build|gen|run`; `smoke|check|gate|dev` are new
- xtask/src/ci.rs:1 - the local CI steps
- xtask/src/capabilities.rs:1 - crate rules; D1a added the app at tier 4

## Acceptance
```acceptance
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D1b/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D1b/target-app --all-targets --locked -- -D warnings
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo test -p xtask --locked
run: cargo run -p xtask --locked -- check
entry: cargo run -p xtask --locked -- app smoke exits 0 with the Projects screen, the app origin and no CSP violation in its report
bar: files written outside build/app/demo/ by the smoke == 0
```

## Out of scope
- `caster.toml` (protected): the owner has not allowed the `app gate` step; report it under Open.
- Read screens (D2), owner acts (D5a), the feed contract registration (D3b).

## Coordination
D3b and Q2 run in parallel and own the core crates, caster-hooks, caster-flow, caster-doctor, caster-cli, `xtask/src/screenshots.rs` and `scripts/`.
touches: crates/caster-app/**, app/**, xtask/src/app.rs, xtask/src/capabilities.rs, xtask/src/ci.rs, xtask/src/manifests.rs, xtask/src/rules.rs, docs/design/architecture.md

## Stop rule
Time box 3.5 hours. Stop and report when the smoke cannot run without an interactive desktop, or a check needs `caster.toml`.

## Effort
high
