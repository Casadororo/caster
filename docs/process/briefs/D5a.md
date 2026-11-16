# D5a: Owner acts from the app
<!-- caster mode=FULL executor=claude effort=xhigh -->
## Goal
From the Needs you screen the owner can hold, go, sign off a gate, answer a question, allow a protected request and add a queue note; each act passes the owner check, the secret lint and a native Rust-side confirm, is recorded once with provenance `app`, and "act and tell" hands an `[app]` nudge to the orchestrator through the clipboard and a visible terminal.

## Inputs
- `docs/design/app.md` §7 "D5a": the single source for owner paths, work and acceptance; read §2.2 (acts), §2.7 (queue note), §2.8, §3.4 (D5a rows), §3.9 (hand-off), §3.10, §4.1 to §4.3, §4.6 and the D5a names in §6.2.
- `docs/design/architecture.md` §15 (R-OWN-01, R-OWN-02, R-SEND-01, R-SECRET-01); `docs/design/build-plan.md` §1.

## Behaviours
- `confirm.rs` uses `blocking_show_with_result` with an exhaustive `choice_from`; a fake confirm drives the tests; Cancel records nothing.
- `owner.rs` refuses every act unless `compute_desktop`, the CLI version match, a valid config and the launch proof all hold (`app_refuses_acts_without_launch_proof`).
- `acts.rs` runs the registry ops with the app surface, so each act is recorded once with `{app:{}}`; the `[app]` nudge never re-records an act (checked against `match_owner_act`).
- `send.rs` hand-off: the text goes to the clipboard from Rust and `caster_claude::attach::open_terminal` opens the session; the app writes no keystroke.
- Every text the owner sends or writes passes `caster_formats::secrets::guard` before the confirm opens.
- The Needs you act buttons and keys, the queue note box and the owner-acts banner.
- The owner reference gains the `[app]` paragraph, within its token budget.

## Code map
- crates/caster-app/src/owner.rs:1 - the owner check shown since D1a
- crates/caster-app/src/commands.rs:1 - the handlers; acts are new
- crates/caster-claude/src/attach.rs:54 - `open_terminal_argv` and `open_terminal` (D4)
- crates/caster-op/src/env.rs:154 - `Capabilities::compute`; `compute_desktop` is beside it (D3)
- plugin/skills/caster/references/owner.md:1 - the owner reference

## Acceptance
```acceptance
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D5a/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D5a/target-app --all-targets --locked -- -D warnings
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo run -p xtask --locked -- app smoke
run: cargo run -p xtask --locked -- capabilities
run: cargo run -p xtask --locked -- rules
run: cargo run -p xtask --locked -- budgets
entry: an app test drives act_answer through the IPC with the fake confirm and finds one ledger act with provenance app, and none on Cancel
bar: acts recorded under agent markers or without launch proof == 0
```

## Out of scope
The Session screen and `session_send` (D5b), tray and notifications (D6), pressing Enter (D7, not planned), the core crates.

## Coordination
Q3 runs in parallel in the core crates and caster-flow.
touches: crates/caster-app/**, app/**, plugin/skills/caster/references/owner.md, methodology/rules.toml, methodology/14-safety.md

## Stop rule
Time box 3.5 hours. Stop and report when an act needs a core change or the confirm cannot tell its three buttons apart on Windows.

## Effort
xhigh
