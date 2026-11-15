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
| The whole local CI, before a push or a release | `cargo run -p xtask --locked -- ci` (`--plan` lists the steps, `--nightly` adds mutants and the hook latency) |
| Release binaries with SHA-256 sums, into `build/dist/` | `cargo run -p xtask --locked -- dist` |
| Rules, chapter 14's table | `cargo run -p xtask --locked -- rules` (`--check` to verify only) |
| Schemas | `cargo run -p xtask --locked -- schemas` (`--check` to verify only) |
| Reference pages | `cargo run -p xtask --locked -- reference` (`--check` to verify only) |
| The README's screenshots in `docs/assets/` | `cargo run -p xtask --locked -- screenshots` (`--check` to verify only; it needs `caster` and `caster-cockpit` built, and `sh`) |
| Genericity | `cargo run -p xtask --locked -- genericity` (`--untracked` adds new files, `--staged` checks the index) |
| Install from the checkout | `cargo run -p xtask --locked -- install`, or `sh scripts/install.sh` |
| The book | `mdbook build docs` |
| Full workspace (between waves) | `cargo build --workspace --locked`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint` |

The credential tests exist only with the `canary-endpoint` features, so the full test run enables them. The toolchain is pinned in `rust-toolchain.toml`; the minimum supported Rust is 1.95. The workspace forbids `unsafe` and denies `dbg!`.

## Local CI

The repository is private and has no hosted CI: GitHub Actions is not available to it, so nothing runs on a push or a pull request unless someone ran it. Every check runs locally, in two places:

- **The pre-commit gate**, on every commit: the `[gate] verify` steps of `caster.toml` (fmt, clippy, the workspace tests with the canary features, `xtask check`), or the genericity check alone for a docs-only change.
- **`cargo run -p xtask --locked -- ci`**, before a push or a release. It runs the steps below in order, each even when an earlier one failed (`--fail-fast` stops at the first failure), and ends with a summary table of each step's result, time and command. A step whose tool is not installed prints `skipped: <tool> not installed` and does not fail the run; it exits 1 when any step failed. `--nightly` adds the nightly checks; `--plan` lists the steps without running them, and `--only <step>` runs just the named ones (for example `--nightly --only hook-latency`). Release binaries come from `cargo run -p xtask --locked -- dist`, which uploads nothing.

Each check of the former workflows (`ci.yml`, `docs.yml`, `supply.yml`, `nightly.yml`, `release.yml`) and where it runs now:

| Check | Where it runs now |
|---|---|
| `cargo fmt --all -- --check` | gate; `xtask ci` step `fmt` |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | gate; `xtask ci` step `clippy` |
| clippy of `caster-policy --no-default-features` (the guard's build) | `xtask ci` step `clippy-guard` |
| `cargo build --workspace --bins` | `xtask ci` step `build` |
| the workspace tests with the canary features (nextest in the workflow) | gate (`cargo test`, doctests included); `xtask ci` steps `test` (`--tests`) and `doctest` (`--doc`) |
| `cargo test -p caster-policy --no-default-features` | `xtask ci` step `test-guard` |
| `xtask check` (schemas, manifests, rules, budgets, capabilities, genericity, hooks-json, stubs) | gate; `xtask ci` step `check`. The extra genericity terms that came from a secret come from a local file named by `CASTER_GENERICITY_TERMS` |
| `xtask guard-scan` (the release guard alone, path-remapped and scanned; no canary marker in the release `caster`) | `xtask ci` step `guard-scan`; `xtask dist`, on the binaries it ships |
| MSRV build and test on the `rust-version` toolchain | `xtask ci` steps `msrv-build` and `msrv-test`, in `<target>/msrv`, when that toolchain is installed (`rustup toolchain install 1.95 --profile minimal`) |
| `mdbook build docs` and the offline `lychee` link check | `xtask ci` steps `book` and `links`, when mdbook and lychee are installed |
| `xtask reference --check` | `xtask ci` step `reference` |
| the README's screenshots match a fresh render (new) | `xtask ci` step `screenshots` (`xtask screenshots --check`), when `sh` is installed; not in the gate |
| the README quickstart against a fixture repository | `xtask ci` step `quickstart` (debug binaries); `xtask dist` (the release binaries it wrote) |
| `claude plugin validate . --strict` | `xtask ci` step `plugin-validate`, when the Claude Code CLI is installed, with its config dir under `build/ci/` |
| cargo-deny, cargo-audit, cargo-machete | `xtask ci` steps `deny`, `audit` and `machete`, when each is installed |
| mutants on caster-policy (score 90 % or more), caster-formats and caster-state | `xtask ci --nightly`, when cargo-mutants is installed |
| the spawned hook latency in release, kept as a trend | `xtask ci --nightly` step `hook-latency`; the trend is `build/ci/hook-latency.tsv` |
| the MCP and skill budgets | inside `xtask check` (gate and `xtask ci`), which builds `caster` first for the MCP part; when that build fails, `check` says so and the budgets step fails on the missing binary or measures the last one built, but in `xtask ci` the `build` step has then already failed the run |
| the full scenario on Windows, Linux and macOS | the `test` step, on the machine that runs it: no other OS is tested unless someone runs `xtask ci` there |
| release binaries for six targets, packaged with `sha256sums.txt` | `xtask dist`: the host target only, the three binaries and `sha256sums.txt` in `build/dist/` (gitignored) |
| the smoke test of the installed release (`caster doctor`) | `xtask dist`'s quickstart run, and `sh scripts/install.sh --dist build/dist` |
| dropped | the change classification and OS matrix, actionlint, the lexer-versus-bash differential job (it ran caster-policy's ignored tests, and `xtask stubs` allows none, so it had nothing to run), git-cliff release notes (CHANGELOG.md is the release record), provenance attestations and the GitHub release |

Install the optional tools with `cargo install --locked mdbook lychee cargo-deny cargo-audit cargo-machete cargo-mutants` (into your own cargo home) to turn their steps on; a run names every step it skipped. On Windows a running executable cannot be replaced, so `xtask ci` first moves its own executable to `<target>/xtask-ci/` (a rename, which Windows allows), and its build steps relink `<target>/debug/xtask.exe` freely.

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
- **The README quickstart** (the first `sh` block after the `caster quickstart` marker) is executed against a fresh repository by `cargo xtask ci` and `cargo xtask dist`; keep every command in it runnable there.
- **The README's screenshots** (`docs/assets/cockpit*.svg`, `docs/assets/cli-*.svg`) are drawn by `cargo xtask screenshots` from the real cockpit (`caster cockpit --demo --cells`) and from the real CLI run by `scripts/screenshots-demo.sh` in a demo repository; never edit them by hand. A change to the cockpit's views or to a captured command's output makes `xtask ci` fail until they are drawn again. The logo and the how-it-works diagram (`logo-*.svg`, `how-it-works-*.svg`) are drawings, edited by hand.
- **README.md is for people, README.ai.md for agents.** Keep the README short and visual; precise contracts, command families, rule strengths and known gaps go in README.ai.md.

## Adding a rule

1. Add a `[[rule]]` to `methodology/rules.toml` with its `id`, `tags`, `text`, `why`, `strength`, `applies_to`, `audience`, `enforced_by` and `tests`.
2. Write the tests it names. A policy rule gets a table in `fixtures/policy/` with at least three deny and three allow cases.
3. Run `cargo run -p xtask --locked -- rules` to regenerate chapter 14's table, and cite the rule in the chapter it belongs to.

## Pull requests

- The repository's hooks path is `.caster/hooks`, with the hooks `caster gate install` writes for this `caster.toml` (caster gates its own commits). The pre-commit hook runs the gate (the full verify steps, or the genericity check alone for a docs-only change; a pass already in `gate.log` for the staged tree counts), then the staged-content checks of `.caster/hooks/pre-commit.d/staged-content` (secrets, LF endings, 1 MiB, genericity). After changing `[gate]`, run `caster gate install` again. Never skip the hooks.
- To run the gate by hand, prefer an installed caster (`cargo run -p xtask --locked -- install`) to `cargo run -p caster -- gate run`. On Windows a running `caster.exe` cannot be replaced, so when `gate run` finds that it runs from the target dir its steps build into, it points their `CARGO_TARGET_DIR` at `<target>/caster-gate` (one extra build the first time).
- Run `cargo run -p xtask --locked -- ci` before a push: no hosted CI runs it for you.
- Fill in the PR template's **Verification** (every command run and what it printed, with the `xtask ci` summary) and **Not verified** (what the change was not tested against, the steps `xtask ci` skipped, or "nothing") sections.
- Every change is reviewed by the repository owner (CODEOWNERS).
- Add a line to [CHANGELOG.md](CHANGELOG.md) under "Unreleased" for anything a user would notice.
