# D6a: App packaging, install and the owner guide
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
`cargo xtask dist` ships the desktop app (the portable `caster-app.exe` and the per-user NSIS installer, summed and within the size budget), `cargo xtask install --app` puts `caster-app.exe` beside the installed `caster.exe` so `caster app` finds it, and the owner guide explains how to install, launch and use the app. This is the packaging half of the design's D6; tray and notifications stay in D6b.

## Inputs
- `docs/design/app.md` §7 "D6" (the packaging, install and guide parts only), §3.12, §5.7, §5.9 (size rows), §9 Q-A4.
- `docs/design/build-plan.md` §1; `xtask/src/dist.rs` and `xtask/src/install.rs` as R2 left them.

## Behaviours
- `xtask dist`, when Node is present, builds the frontend and `caster-app.exe` in release with `custom-protocol`, copies it into `build/dist/caster-<version>-<target>/` and lists it in `sha256sums.txt`; without Node it says why it skipped the app.
- When a Tauri CLI 2 is available (the `app/` devDependency `@tauri-apps/cli`, run through npm), dist builds the NSIS installer (`currentUser` install mode, a Start menu entry) and sums it; otherwise it says `skipped: tauri-cli not installed`.
- Over-budget sizes fail dist: portable exe 24 MB or less, installer 10 MB or less.
- `xtask install --app` (honouring `--install-root`) builds and copies `caster-app.exe` beside `caster.exe`; `caster app`'s not-found message now names a command that exists.
- `docs/src/guides/app.md` (and its SUMMARY line): install, launch, the screens, keys, what the app never does, the residual risk of §4.1, and the owner checks still pending (the window check, VA5, VA6).

## Code map
- xtask/src/dist.rs:1 - the local distribution
- xtask/src/install.rs:22 - `--install-root`
- xtask/src/app.rs:1 - the app build helpers dist reuses
- crates/caster/src/app.rs:26 - `NOT_FOUND`, which names `cargo xtask install --app`
- crates/caster-app/tauri.conf.json:1 - its `bundle` section

## Acceptance
```acceptance
run: cargo test -p xtask --locked
run: cargo clippy -p xtask --all-targets --locked -- -D warnings
run: cargo run -p xtask --locked -- dist
run: cargo run -p xtask --locked -- check
run: cargo fmt --all -- --check
entry: cargo run -p xtask --locked -- install --app --install-root build/D6a/inst leaves caster-app.exe beside caster.exe there
bar: portable exe <= 24 MB and installer <= 10 MB, both listed in sha256sums.txt
```

## Out of scope
The app's Rust and frontend code beyond `tauri.conf.json`'s `bundle` section (D5a runs there), tray and notifications (D6b), signing, upload, MSI, auto-update, the real home's install.

## Coordination
D5a runs in parallel and owns `crates/caster-app/**` (except the `bundle` section) and `app/**`.
touches: xtask/src/dist.rs, xtask/src/install.rs, xtask/src/app.rs, crates/caster/src/app.rs, crates/caster-app/tauri.conf.json, docs/src/guides/app.md, docs/src/SUMMARY.md, docs/design/architecture.md

## Stop rule
Time box 2.5 hours. Stop and report when the installer needs administrator rights or a size is over budget without a clear fix.

## Effort
high
