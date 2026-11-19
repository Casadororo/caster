# D6b: App tray, notifications, close to tray and the memory budget
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The app watches from the tray with a passive needs-you count, recreates its window safely, and proves that destroying the webview meets the tray memory budget. Notifications are built but cannot be enabled while Q-A1 is unanswered.

## Inputs
- `docs/design/app.md` §7 "D6" (except D6a's work), §2.9, §2.10 (Ctrl+W/Q), §3.2 (webview lifecycle), §3.12 (`--hidden`, single instance), §4.7, §5.9 (memory), §6.2 (D6 tests) and §6.4 (`--measure-tray`).
- `docs/design/build-plan.md` §1; merged `docs/process/briefs/D5b.md` and `D6a.md`.

## Behaviours
- The tray draws the total needs-you count with a bitmap font (1–9, then 9+), the design's tooltip and project/Open/Quit menu. The taskbar overlay matches (VA3; fallback: tray only).
- Tray, toast and second-launch opens use `window::open_main`; handlers never build webviews. Second launches accept only `--project`/`-C`, focus or add read-only, and never act (`app_second_instance_never_acts`).
- Close and Ctrl+W use close-to-tray (default on): save geometry, show the first-close note, destroy the window and WebView2, and keep watching. Ctrl+Q and Quit exit; window close does not.
- `--hidden` starts the core and tray without an initial webview.
- Only `src/notify.rs` builds toasts for §2.9's Needs-you transitions, coalesced per project per two minutes, with none at startup or for the focused project. Text is facts only, titles clipped to 80 characters; clicks open Needs you through `open_main` (VA4).
- Until Q-A1 is yes, notifications stay off, their switches hidden, Rust refuses or ignores `notifications` patches, and R-SEND-01 stays unchanged. Settings exposes theme and close to tray. `app_notifications_are_facts_only` tests the text builder.
- `app smoke --measure` records process-tree working sets in `build/app/budget.tsv`. `--measure-tray` closes through Ctrl+W, waits 10 seconds, samples, reopens through `open_main`, and checks `app_window_reopens_from_tray`.

## Code map
- crates/caster-app/src/window.rs:38 - window build/close; off-handler `open_main` at line 73
- crates/caster-app/src/lib.rs:136 - second launch; setup and run loop at line 149
- crates/caster-app/src/main.rs:32 - arguments; `--hidden` is parsed but ignored
- crates/caster-app/src/settings.rs:17 - settings; `apply` accepts notifications at line 82
- crates/caster-app/src/smoke.rs:63 - smoke driver for measurement and reopening
- xtask/src/app.rs:42 - smoke CLI; isolated launch and report checks at line 613
- app/src/lib/keys.ts:5 - key actions, dispatched by `app/src/App.svelte:36`
- crates/caster-app/capabilities/main.json:7 - window ACL; notifications stay Rust-only
- crates/caster-app/Cargo.toml:57 - add `tauri-plugin-notification`; update the app lockfile

## Acceptance
```acceptance
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D6b/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D6b/target-app --all-targets --locked -- -D warnings
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo run -p xtask --locked -- app smoke --measure
run: cargo test -p xtask --locked
run: cargo clippy -p xtask --all-targets --locked -- -D warnings
run: cargo run -p xtask --locked -- capabilities
run: cargo run -p xtask --locked -- rules
entry: app_notifications_are_facts_only, app_second_instance_never_acts and the app_window_reopens_from_tray smoke step pass; --hidden builds no initial webview and no notification can be enabled while Q-A1 is unanswered
bar: build/app/budget.tsv records <= 200 MB with the window open and <= 60 MB closed to the tray after 10 seconds, with the webview destroyed before the tray sample
```

## Out of scope
Packaging, install, Start menu shortcut creation and the owner guide (D6a); enabling notifications or changing R-SEND-01 before Q-A1 is yes; autostart (Q-A6); sending Enter (D7); signing, upload and auto-update.

## Coordination
D5b and D6a are merged. Keep D6a's dist/install/guide files unchanged except for shared app-build helpers in `xtask/src/app.rs`.
touches: crates/caster-app/**, app/**, xtask/src/app.rs, CHANGELOG.md

## Stop rule
Time box 4 hours. Stop and report if off-handler reopening fails or the 60 MB tray budget remains unreachable after webview destruction.

## Effort
high
