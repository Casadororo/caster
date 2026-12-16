# D3b: Core follow-ups to D3: register the feed contract, bounded script reads in the hooks, card copy and doctor provenance
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
`caster.session.feed/1` is a served, schema-checked contract, the R-OWN-01 script-file form runs in production hooks, and the hook card and the doctor name app acts and protected requests.

## Inputs
- The D3 lane's Open items (a), (b) and (d), carried here: see `git show 1c33787` and the items below.
- `docs/design/app.md` §3.10, §4.1, §4.8; `docs/design/architecture.md` §6, §7, §15; `docs/design/build-plan.md` §1.

## Behaviours
- `("caster.session.feed/1", s::<session::SessionFeed>)` is in CATALOG; the registry test lists it under `not_ops` (no op serves it until D4); `schemas_cover_every_data_contract` covers it; `xtask schemas` and `xtask reference` leave no drift.
- `BashContext.read_script` is a bounded reader in `caster-hooks` pre_tool and `caster-flow` accept (UTF-8 only, size cap, relative to the call's cwd); a hook-level test runs a script on disk that launches the app and is denied; the R-OWN-01 text drops its qualifier.
- The hook's card copy shows `protected_waiting`; the doctor prints an app act as made in the desktop app.

## Code map
- crates/caster-contracts/src/schema.rs:35 - CATALOG
- crates/caster-contracts/src/session.rs:76 - `SessionFeed` and its types
- crates/caster/tests/registry.rs:171 - `not_ops`
- crates/caster-hooks/src/pre_tool.rs:250 - `BashContext::default()` without `read_script`
- crates/caster-flow/src/accept.rs:31 - the same
- crates/caster-hooks/src/facts.rs:161 - the hook's card text
- crates/caster-doctor/src/checks/rules.rs:231 - provenance wording

## Acceptance
```acceptance
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint
run: cargo run -p xtask --locked -- schemas
run: cargo run -p xtask --locked -- reference --check
run: cargo run -p xtask --locked -- check
run: cargo fmt --all -- --check
entry: a caster-hooks test drives pre-tool-use with a Bash call running a script file that starts the app, and gets the R-OWN-01 denial
bar: script reads above the size cap or not UTF-8 that are allowed == 0
```

## Out of scope
The app crate, `app/**`, xtask code (D1b), caster-state, caster-cli and the queue (Q2), caster-claude and the cockpit (D4).

## Coordination
D1b and Q2 run in parallel.
touches: crates/caster-contracts/**, crates/caster/tests/registry.rs, crates/caster-hooks/**, crates/caster-flow/**, crates/caster-doctor/**, crates/caster-policy/**, fixtures/policy/**, methodology/rules.toml, methodology/14-safety.md, schemas/v1/**, docs/src/reference/**

## Stop rule
Time box 2 hours. Stop and report when a change cannot stay additive or the hook latency test regresses.

## Effort
high
