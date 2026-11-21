# caster: rules for agents building this repository

caster is built in slices by parallel AI builders, following `docs/design/build-plan.md` (the plan) and
`docs/design/architecture.md` (the design, cited as A§n). The plan's §1 is the authority; this file is its
working summary. Names stay generic: no bee, hive or origin-project metaphors anywhere.

To use or drive caster (its vocabulary, loop, commands, JSON contracts, MCP tools and the real strength of each
rule), read [README.ai.md](README.ai.md); README.md is the short page for people.

## Build rules (plan §1)

1. **Ownership.** Write only your slice's owner paths (plan §3). Read anything. Never edit a `Cargo.toml` or
   `Cargo.lock` outside your owner paths. Placeholders the bootstrap created inside your paths are yours to
   overwrite; `xtask/src/genericity.rs` and every field of `methodology/rules.toml` except `text` and `why`
   are frozen. Scratch goes to `build/<SLICE>/` (gitignored). Anything you may not change, you report under
   `Open:`.
2. **Frozen signatures.** Public signatures of A§7 are fixed. Stubs are `todo!("<SLICE>")` with `_`-prefixed
   parameters. Add private items and new `pub` items in your own files; never change a frozen signature, type,
   field or op `Input`/`Output`. Contract structs are `#[non_exhaustive]` with defaults: build them with
   `Default::default()` and field assignment, and give every match on a contract enum a wildcard arm. A missing
   API is a change request, `CR <crate>::<item>: <additive change> - <why>`, with a private shim marked
   `// CR: <item>` until the patch lands.
3. **Wave independence.** No slice depends at compile time on a crate another slice of its wave is building.
   Tier-3 crates never depend on each other; shared behaviour goes through the provider traits of A§7.2.
4. **Cargo.** Use `-p <crate>` for your crates; never `--workspace` during waves 1 and 2. Always `--locked`.
   Never `cargo update` or `cargo add`: request a dependency as `DEP <crate> <dependency> [features] - <why>`.
   Format with `cargo fmt -p <crate>`. Build into `CARGO_TARGET_DIR=build/<SLICE>/target`.
5. **Foreign compile errors.** Never touch a file you do not own; keep working and retry. Report a failure
   that lasts more than 20 minutes under `Open:` with the file and the error's first line. Keep your own files
   compiling: write whole functions, run `cargo check -p <crate>` after each file.
6. **Tests.** Test function names are unique in the workspace (ported cockpit tests keep their names). Tests
   that spawn git use `caster_op::fakes::git_test_env(dir)`. No test touches the process environment: build
   `EnvFacts::from_vars` and pass child variables with `Command::env`. Snapshots live in the owning crate with
   temp paths, timestamps and versions redacted; acceptance runs with `CI=true`. Wave-1 crates do not use
   `caster-testkit`. Cross-package binaries come from `caster_testkit::built_bin`. The mandated test names of
   plan §1.10 must exist exactly as named. Build fake secrets at run time (`format!`), never as literals: the
   commit hook refuses a staged key header or token.
7. **Safety.** Never open, print or grep credential files or token stores. Never run `claude` with print,
   background, attach or resume flags, and never run `cargo xtask real`. Confirm Claude Code facts by their
   method (A§20) and record them in `fixtures/claude-code-facts/<SLICE>.toml`; `live` facts ship their fallback
   and stay `unverified`.
8. **Commits.** Builders never commit or push. The orchestrator commits each accepted slice alone, through
   the repository's own pre-commit hook (`core.hooksPath = .caster/hooks`), with the subject
   `<SLICE>: <summary>`.
9. **Final report.** At most 10 lines: `Slice`, `Commit: none`, `Accepted`, `Changed`, `Numbers` (tests
   passed, clippy clean), `Deviations`, `Open` (`CR`, `DEP`, foreign blockers), `Gate` (the acceptance
   commands' result).

## Commands

| Purpose | Command |
|---|---|
| Your target dir | `export CARGO_TARGET_DIR=build/<SLICE>/target` |
| Check a crate | `cargo check -p <crate> --all-targets --locked` |
| Test a crate | `CI=true cargo test -p <crate> --locked` |
| Lint a crate | `cargo clippy -p <crate> --all-targets --locked -- -D warnings` |
| Format a crate | `cargo fmt -p <crate>`, then `cargo fmt -p <crate> -- --check` |
| Genericity of the tree | `cargo run -p xtask --locked -- genericity` (`--untracked` adds new files) |
| Genericity of the index | `cargo run -p xtask --locked -- genericity --staged` |
| Other xtask checks | `cargo run -p xtask --locked -- <schemas\|manifests\|rules\|capabilities\|...>` |
| Local CI, before a push (orchestrator) | `cargo run -p xtask --locked -- ci` (there is no hosted CI) |
| Wave exit (orchestrator) | `cargo build --workspace --locked`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint` |

The toolchain is pinned in `rust-toolchain.toml`; the workspace lints forbid `unsafe` and deny `dbg!`.

## Done

A slice is done when every acceptance command of its plan §3 entry passes, with `--locked` and `CI=true`;
`cargo fmt -p <crate> -- --check` passes for each crate it owns; its row of mandated tests (plan §1.10)
exists and passes; its code holds no placeholder except the `todo!("<SLICE>")` stubs of later slices; it
wrote nothing outside its owner paths; and it ends with the final report above. Nothing is committed by the
builder.
