# G1-S2: Parse the config file
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
Read `app.toml` into a typed config and reject unknown keys with their line number.

## Inputs
- `src/config.rs:1-40` - the current loader
- `git show 4be1c07 -- src/config.rs` - the last change to it

## Behaviours
- A missing file gives the defaults.
- An unknown key fails with its line number.
  The message names the key.

## Code map
- src/config.rs:12 - `load` reads the file
- src/main.rs:30 - the call site
  that passes the path

## Acceptance
```acceptance
run: cargo test -p parser
entry: tests/cli.rs::parses_through_main
bar: p95_ms <= 50
```

## Out of scope
The command-line flags.

## Coordination
touches: src/config.rs, tests/cli.rs

## Stop rule
Stop after two hours, or when the parser needs a new dependency.

## Effort
high
