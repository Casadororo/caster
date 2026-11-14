# R1-CONTRACTS: Release review: contracts, CLI and MCP
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
Architecture §6 (Contracts) and §8.2 (Command tree) are your claims. Check: every command and flag of §8.2 exists with the documented behaviour, and nothing undocumented exists; every --json output carries the envelope and data_contract of §6 and validates against its schema in schemas/v1 (run commands in a scratch project under build/R1-CONTRACTS/ and validate the output with a small python -I or Rust check); every error code in §6 and docs/src/reference/errors.md exists, is reachable, maps to the documented exit code, and no code used in the source is missing from the table; the MCP server's tool list and input/output schemas match docs/src/reference/mcp.md and §6 (drive `caster mcp serve` over stdio with JSON-RPC from a script: initialize, tools/list, a few tools/call); plugin/hooks, .mcp.json, skills and agents reference only commands, flags and tools that exist; generated reference pages match the binary.

## Inputs
- `docs/design/architecture.md` §6 and §8.2, the `CHANGELOG.md` 0.1.0 entry, `schemas/v1/`, `docs/src/reference/`.

## Behaviours
- The CLI, MCP, schemas, error codes and exit codes match §6 and §8.2.

## Code map
- docs/design/architecture.md:535 - contracts: envelope, errors, exit codes, catalog
- docs/design/architecture.md:1189 - the command tree

## Acceptance
```acceptance
run: cargo test -p caster --locked
run: cargo run -q -p xtask --locked -- check
entry: crates/caster/tests/json_everywhere.rs::json_run_is_one_envelope_for_every_op
bar: data contracts without a schema in schemas/v1 == 0
```

## Out of scope
Fixes; this step reports findings only.

## Coordination
Read-only; scratch projects go to build/R1-CONTRACTS/.

## Stop rule
Stop at the finding limit.

## Effort
high
