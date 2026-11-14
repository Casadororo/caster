# R1-SAFETY: Release review: safety invariants
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
Architecture §15 ("Safety invariants and how each is enforced") is your claim list: every invariant row, its stated strength and its enforcement. For each row: locate the enforcement in the code; check the stated strength is honest (it really enforces what the row says, on Windows and on unix); locate the test that proves it and check the test would fail if the enforcement were removed; and try to break it with a concrete bypass. Angles: shell and PowerShell lexer evasions in caster-policy (quoting, escapes, env expansion, here-strings, aliases, path forms C:\ /c/ UNC 8.3 short names, case); path traversal, symlinks and junctions in the guard and in Txn; secret patterns that slip the lint (split, encoded, unusual prefixes) and secrets reaching logs, doctor bundles, the ledger, transcripts or an executor's environment; credentials sent anywhere but the pinned vendor host; any path where caster sends a message or input to a session without the owner's y/n; executor isolation (sparse clone, isolated HOME, PATH allowlist; the guard binary and every executor-visible file must reveal nothing about the orchestrator); owner-act provenance (agents cannot answer asks or add decisions); protected paths. Build each reproduction under build/R1-SAFETY/ and cite it as evidence.

## Inputs
- `docs/design/architecture.md` §15, `SECURITY.md`, `docs/src/security.md`, `methodology/rules.toml`.

## Behaviours
- Each §15 row holds with its stated strength, enforcement and mandated tests.

## Code map
- docs/design/architecture.md:1812 - the invariant table
- methodology/rules.toml:1 - rule rows, enforcement and test globs

## Acceptance
```acceptance
run: cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint
run: cargo run -q -p xtask --locked -- check
entry: crates/caster-hooks/tests/pre_tool_use.rs::protected_path_write_denied
bar: enforced rules without a matching test == 0
```

## Out of scope
Fixes; this step reports findings only.

## Coordination
Read-only; reproductions go to build/R1-SAFETY/.

## Stop rule
Stop at the finding limit.

## Effort
high
