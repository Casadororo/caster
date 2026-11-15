# Contributing to caster

caster is built the way it tells projects to work: in slices with one goal and a numeric acceptance, by builders (agents or people) who each own a set of paths, with every change gated, reviewed and committed under its slice ID. The design is [docs/design/architecture.md](docs/design/architecture.md) (cited as A§n) and the plan is [docs/design/build-plan.md](docs/design/build-plan.md). Agents read [AGENTS.md](AGENTS.md), which summarises the same rules.

## Build rules

These are the rules of the build plan's §1, which is the authority when the two differ.

1. **Ownership.** A slice writes only its owner paths and may read anything. Owner paths never include a `Cargo.toml` unless the plan says so. `xtask/src/genericity.rs` and every field of `methodology/rules.toml` except `text` and `why` are frozen. Scratch goes to `build/<SLICE>/`, which is gitignored. A fix that belongs to someone else's paths is reported, not made.
2. **Frozen signatures and change requests.** The public signatures of A§7 are fixed. Add private items, or new `pub` items in files you own; never change a frozen signature, type, field or op `Input`/`Output`. Contract types are built to grow: structs derive `Default` and are `#[non_exhaustive]`, so build them with `Default::default()` and field assignment, and give every match on a contract enum a wildcard arm. When a frozen API lacks something, report `CR <crate>::<item>: <additive change> — <why>` and keep working with a private shim marked `// CR: <item>`, removed once the patch lands. Non-additive changes happen only at a pause, on the orchestrator's decision.
3. **Independence.** No slice depends at compile time on a crate another slice of its wave is building, and no two slices own files in the same crate. Tier-3 crates never depend on each other; shared behaviour goes through the provider traits of `caster-op`.
4. **Cargo.** Use `-p <crate>` for your crates, never `--workspace` while other slices are building, and always `--locked`. Never run `cargo update` or `cargo add`; request a dependency as `DEP <crate> <dependency> [features] — <why>`. Format with `cargo fmt -p <crate>`, never `--all`. Build into your own target dir: `CARGO_TARGET_DIR=build/<SLICE>/target`.
5. **Foreign compile errors.** Never touch a file you do not own. Keep working and retry; report a failure that lasts more than 20 minutes with the file and the error's first line. Keep your own files compiling: write whole functions and run `cargo check -p <crate>` after each file.
6. **Tests.** Test function names are unique in the workspace. Every test that spawns git uses `caster_op::fakes::git_test_env(dir)`, so nobody's git config changes a result. No test touches the process environment: build `EnvFacts::from_vars` and pass child variables with `Command::env`. Snapshots live in the owning crate with temp paths, timestamps and versions redacted, and acceptance runs with `CI=true`, so a new or changed snapshot fails instead of being written. Build fake secrets at run time (`format!`), never as literals: the commit hook refuses a staged key header or token. The test names that `methodology/rules.toml` maps to rules must exist exactly as named.
7. **Safety.** Never open, print or grep credential files or token stores. Never run `claude` in print, background, attach or resume mode, and never run `xtask real` without the owner's go. Confirm Claude Code facts by their method (A§20) and record them in `fixtures/claude-code-facts/<SLICE>.toml`; facts that need a live session ship their fallback and stay `unverified`.
8. **Commits.** Builders never commit or push. The orchestrator commits each accepted slice alone, after a blind review, through the repository's own pre-commit hook, with the subject `<SLICE>: <summary>`, and pushes only to the private origin.
9. **Report.** Every slice ends with a report of ten lines or fewer: `Slice`, `Commit`, `Accepted`, `Changed`, `Numbers`, `Deviations`, `Open` (change requests, dependency requests, foreign blockers) and `Gate`.

## Commands

| Purpose | Command |
|---|---|
| Check a crate | `cargo check -p <crate> --all-targets --locked` |
| Test a crate | `CI=true cargo test -p <crate> --locked` |
| Lint a crate | `cargo clippy -p <crate> --all-targets --locked -- -D warnings` |
| Format a crate | `cargo fmt -p <crate>`, then `cargo fmt -p <crate> -- --check` |
| Every repository check | `cargo run -p xtask --locked -- check` |
| Rules, chapter 14's table | `cargo run -p xtask --locked -- rules` (`--check` to verify only) |
| Schemas | `cargo run -p xtask --locked -- schemas` (`--check` to verify only) |
| Reference pages | `cargo run -p xtask --locked -- reference` (`--check` to verify only) |
| Genericity | `cargo run -p xtask --locked -- genericity` (`--untracked` adds new files, `--staged` checks the index) |
| Install from the checkout | `cargo run -p xtask --locked -- install` |
| The book | `mdbook build docs` |
| Full workspace (between waves) | `cargo build --workspace --locked`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint` |

The credential tests exist only with the `canary-endpoint` features, so the full test run enables them. The toolchain is pinned in `rust-toolchain.toml`; the minimum supported Rust is 1.95. The workspace forbids `unsafe` and denies `dbg!`.

## Architecture rules the checks enforce

- **Network** (`ureq`) only in `caster-claude` and `caster-exec`, https-only, no redirects, pinned hosts.
- **Claude Code data** is read, and `claude` is spawned, only by `caster-claude`. Other crates may name Claude paths and commands only to deny them.
- **Environment reads** go through `EnvFacts`; `std::env::var` is allowed only in the few crates that capture it.
- **No async runtime** anywhere.
- **The guard** builds in its own cargo invocation and its release binary is scanned for any term that would reveal the primary.
- **Genericity.** No origin-project names, private paths or private IDs anywhere in the tree. The denylist is stored as hashes, so the check never names what it looks for.

## Docs

- **Chapters** in `methodology/` follow one pattern: the principle, the rule, "How caster enforces it" (with rule IDs and commands), and "What it costs when skipped" (with numbers from the case study). Each is 1,200 words or fewer, except `case-study.md`.
- **Rule IDs** cited anywhere in the docs must exist in `methodology/rules.toml`; `xtask rules` fails on an unknown one. Cite a group by its tag, not by an invented ID.
- **Chapter 14's table** is generated from `rules.toml`; edit the file, then run `xtask rules`. Audience-`all` rules end up in the `AGENTS.md` block an executor can see, so their text must name no primary tool or model.
- **Reference pages** under `docs/src/reference/` are generated; never edit them by hand.
- **The case study** names no project, person, machine, private path or private content, and remaps IDs.
- **The README quickstart** (the first `sh` block after the `caster quickstart` marker) is executed in CI against a fresh repository; keep every command in it runnable there.

## Adding a rule

1. Add a `[[rule]]` to `methodology/rules.toml` with its `id`, `tags`, `text`, `why`, `strength`, `applies_to`, `audience`, `enforced_by` and `tests`.
2. Write the tests it names. A policy rule gets a table in `fixtures/policy/` with at least three deny and three allow cases.
3. Run `cargo run -p xtask --locked -- rules` to regenerate chapter 14's table, and cite the rule in the chapter it belongs to.

## Pull requests

- The repository's hooks path is `.caster/hooks`, with the hooks `caster gate install` writes for this `caster.toml` (caster gates its own commits). The pre-commit hook runs the gate (the full verify steps, or the genericity check alone for a docs-only change; a pass already in `gate.log` for the staged tree counts), then the staged-content checks of `.caster/hooks/pre-commit.d/staged-content` (secrets, LF endings, 1 MiB, genericity). After changing `[gate]`, run `caster gate install` again. Never skip the hooks.
- To run the gate by hand, prefer an installed caster (`cargo run -p xtask --locked -- install`) to `cargo run -p caster -- gate run`. On Windows a running `caster.exe` cannot be replaced, so when `gate run` finds that it runs from the target dir its steps build into, it points their `CARGO_TARGET_DIR` at `<target>/caster-gate` (one extra build the first time).
- Fill in the PR template's **Verification** (every command run and what it printed) and **Not verified** (what the change was not tested against, or "nothing") sections.
- Every change is reviewed by the repository owner (CODEOWNERS).
- Workflows pin every action by SHA and use least-privilege permissions.
- Add a line to [CHANGELOG.md](CHANGELOG.md) under "Unreleased" for anything a user would notice.
