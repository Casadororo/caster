# E7c: Remove the secondary executors, step 3: the caster-guard binary
<!-- caster mode=FULL executor=claude effort=medium -->
## Goal
The third of the five steps of docs/design/engine.md §11. `caster-guard`, the PreToolUse guard binary that
secondary executors ran, goes with everything that exists only for it, so the workspace builds before and after:
- the `crates/caster-guard` crate and its workspace entry, both lock files and the `deny.toml` entries;
- `caster-policy`'s guard module and its tests (`src/guard.rs`, `tests/guard_cases.rs`), the guard fixture
  (`fixtures/policy/guard.toml`), and with them GuardSpec, GuardCall, GuardInput, `guard_check(_with)`,
  `View::from_guard`, `GUARD_REASON`, `GUARD_KINDS`, the `neutral_*` helpers, the texts.rs guard test and the
  LEAK_TERMS use in `tests/common/mod.rs`; collapse the `primary` feature if nothing else needs it;
- xtask: the guard scan GS001 and its guard-only build (GS002, which scans `caster-claude`, stays), CAP010, the
  tier and dependency tables, `ENV_BY_ARCHITECTURE`, `dist` and `install` (the guard's own invocation), and their
  tests;
- `scripts/install.{ps1,sh}`: the guard leaves the package lists and their special cases;
- `caster-testkit`'s list of binaries, and any test that builds or runs the guard;
- in rules.toml, only the test names of tests this step deletes. Every `sandbox:*` enforcer and R-EXEC-01 stay
  for E7d. No CHANGELOG, design or prose doc edit: E7e does those.
The hooks' own PreToolUse guard (`caster hook pre-tool-use`) is not this binary and stays untouched.

## Inputs
- docs/design/engine.md §11.

## Behaviours
- `the_workspace_has_no_caster_guard`
- `dist_and_install_list_no_guard`
- `the_guard_scan_keeps_gs002_for_caster_claude`

## Code map
- Cargo.toml:32 - the workspace's note on caster-guard
- xtask/src/capabilities.rs:47 - its tier; :71 CAP010; :351 the CAP010 check
- xtask/src/guard_scan.rs:214 - the guard's release build
- xtask/src/dist.rs:36 - `BINARIES`
- xtask/src/install.rs:19 - `PACKAGES`; :66 the guard's invocation
- scripts/install.ps1:44 - the package list
- crates/caster-policy/src/guard.rs:1 - the guard module

## Acceptance
```acceptance
run: cargo test --workspace --locked --features caster-claude/canary-endpoint
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
run: cargo run -q -p xtask --locked -- guard-scan
entry: `git grep -l caster-guard -- crates xtask scripts fixtures Cargo.toml deny.toml` lists nothing, and `xtask guard-scan` still runs GS002 over the release `caster`
```

## Out of scope
- The contract surface (E7d); templates, plugin and docs (E7e).

## Coordination
After E7b.
touches: crates/**, xtask/**, scripts/**, fixtures/**, methodology/rules.toml, docs/src/reference/**, schemas/**, Cargo.toml, Cargo.lock, deny.toml

## Stop rule
Time box 3 hours.

## Effort
medium
