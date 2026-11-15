# D1a: App crate and the Projects screen: read-only status of every project
<!-- caster mode=FULL executor=claude effort=xhigh -->
## Goal
`caster app` opens a hardened Tauri 2 desktop window that shows the live, read-only status of every caster project in the user config, built from its own cargo workspace so the root lock stays tokio-free.

## Inputs
- `docs/design/app.md` §7 "D1a": the single source for owner paths, work and acceptance; read the sections it lists and the §8 items touching D1a.
- `docs/design/build-plan.md` §1; `docs/design/architecture.md` §2, §6, §8.2.

## Behaviours
- `caster app` finds `caster-app` beside its executable before PATH, starts it detached with the launch handshake, exits 4 when missing.
- The window shows the §2.1 frame and the §2.3 Projects screen (a card per configured project, switcher, both themes, shortcuts, §2.12 states).
- Status refreshes on rounds, the slow refresh and F5; watching is D1b's.
- The owner check is shown; nothing is written beyond the app's own settings files.
- The webview gets only the app's commands (§4.4); no command takes a path, URL, command or glob.
- `--dump-ipc` writes the IPC data without a window; TypeScript under `app/src/lib/gen/` comes from the xtask generator.
- `cargo xtask app build|gen|run` fail with the §5.5 message without Node.

## Code map
- crates/caster-state/src/lib.rs:198 - `Collector`, the status source the app drives itself
- crates/caster-state/src/lib.rs:159 - `snapshot`, the `caster.status/1` producer
- crates/caster-op/src/env.rs:154 - `Capabilities::compute`, the owner check to show
- crates/caster-op/src/registry.rs:1 - the registry and its `Effect::Read` ops the app allowlists
- crates/caster/src/main.rs:16 - how `caster cockpit` dispatches to a sibling binary; `caster app` follows it
- crates/caster/src/cockpit.rs:1 - finding the sibling binary beside the executable
- crates/caster-testkit/src/lib.rs:1 - where `worlds` joins the testkit
- xtask/src/main.rs:1 - the xtask subcommand table (`app` is new)

## Acceptance
```acceptance
run: cargo run -p xtask --locked -- app build
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D1a/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D1a/target-app --all-targets --locked -- -D warnings
run: cargo fmt --manifest-path crates/caster-app/Cargo.toml -- --check
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo test -p caster -p xtask -p caster-testkit --locked
run: cargo clippy -p caster -p xtask -p caster-testkit --all-targets --locked -- -D warnings
run: cargo run -p xtask --locked -- capabilities
run: cargo run -p xtask --locked -- check
entry: caster-app --dump-ipc build/D1a/ipc.json --data-dir build/D1a/app-data -C . exits 0 and the file holds a caster.status/1 for this repository
bar: tokio entries added to the root Cargo.lock == 0 (git diff --exit-code -- Cargo.lock)
```

## Out of scope
- Other D slices' work (D1b, D2, D3, D5a, D5b, D6); `caster.toml`; root dependencies (root `Cargo.toml` gets the `exclude` line only).

## Coordination
- D3 runs in parallel and owns the core crates (contracts, op, state, merge, policy), `schemas/v1/**` and `methodology/**`: do not touch them. D1b regenerates the app's types after D3.
- Node is at `C:\Program Files\nodejs`. Use the npm `@tauri-apps/cli` 2 devDependency for `npx tauri icon` instead of `cargo install tauri-cli`, and update app.md §5.1 to match.
- The by-hand window check is the owner's, after merge.
- touches: crates/caster-app/**, app/**, xtask/src/app.rs, xtask/src/tsgen.rs, xtask/src/main.rs, crates/caster/src/app.rs, crates/caster/src/main.rs, crates/caster/src/lib.rs, crates/caster-testkit/src/worlds.rs, crates/caster-testkit/src/lib.rs, Cargo.toml, .gitignore, docs/design/app.md

## Stop rule
Time box 4 hours. Stop and report instead of guessing when a Tauri 2 API the design relies on does not exist or behaves differently on Windows (record it as a VA item result), when the app needs tokio in the root lock, or when an acceptance line cannot pass without touching D3's paths.

## Effort
xhigh
