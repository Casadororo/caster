# caster build plan

> **History (owner, 2026-11-26), overrides anything below.** This plan built caster 0.1 and 0.2 in waves of slices by parallel builders. It binds no new work: caster is now developed one change per Claude Code session, each in a worktree under `.claude/worktrees/`, as `AGENTS.md` says; `docs/process/README.md` says why.

> **Naming (owner, 2026-11-01), overrides anything below.** The toolkit is **caster** (private repo Casadororo/caster). The owner's TUI is the **cockpit**: package `caster-cockpit` in `crates/caster-cockpit`, binary `caster-cockpit`, launched as `caster cockpit [args]` (the `caster` binary execs `caster-cockpit` found next to its own executable, then on PATH; `xtask install` installs both). Where this document says `cockpit` as a crate, package or binary name, read `caster-cockpit`. Names stay generic: no bee, hive or origin-project metaphors anywhere; the adopting project's process folder is `docs/process/`.

> **Hosted CI and distribution (owner, 2026-11-15), overrides anything below.** GitHub Actions is not available to this repository. Every check runs locally: the pre-commit gate on each commit and `cargo xtask ci` before a push or a release; release binaries come from `cargo xtask dist`. The repository is private and caster is distributed from source; it is never published.

This plan builds `docs/design/architecture.md` (cited as **A§n**) with parallel AI builders. It was revised on 2026-11-01 after the design review. It has 24 slices in five waves, plus a sixth wave added on 2026-11-15 for the desktop app (wave 5, defined in `docs/design/app.md` §7) and a seventh added on 2026-11-19 (wave 6, defined in `docs/design/app.md` §10):

| Wave | Slices | Mode |
|---|---|---|
| 0 | bootstrap: B0a, B0b | sequential |
| 1 | F1 to F9 | parallel |
| 2 | A1 to A8 | parallel |
| 3 | integration: I1a, I1b (sequential) alongside I2a; then I2b alone | partly parallel |
| 4 | release review: R1 | sequential |
| 5 | the owner's desktop app: D1a, D1b, D2, D3, D4, D5a, D5b, D6 (and D7 only if the owner allows it) | mixed: the app slices are sequential, D3 and D4 run beside them |
| 6 | everything from the screen: D8a, D8b, D8c | sequential |

Each slice is 2 to 4 hours of agent work, and none is over 4 hours. Wave 5 keeps the cap by splitting D1 and D5 with letter suffixes.

The guidance asked for 10 to 16 slices. This plan has 24: 2 bootstrap, 17 build, 4 integration and 1 release review. The review found that the bootstrap, flow, adopt, policy-plus-guard and cockpit slices could not fit 4 hours, so each was split along a crate boundary (rule 1.3 forbids two slices in one crate within a wave). Fewer slices would mean slices over the cap.

## 1. Rules for every builder (shared working tree)

All builders run concurrently in the same checkout, with no worktree isolation. The tree is shared on purpose: builders never commit (rule 1.8), the orchestrator commits each accepted slice by its owner paths, and the ownership and wave rules below keep slices from touching each other's files. These rules keep the workspace building and keep each slice committable on its own.

**1.1 Ownership.**
- A slice writes only its **owner paths**, listed exactly in §3. It may read anything.
- Owner paths never include a `Cargo.toml`, even under an owned `crates/<name>/**`, except where §3 says so explicitly (B0a, and I1a for removals). See 1.4.
- Placeholders that B0a or B0b create inside another slice's paths (`plugin/`, `templates/`, empty `src/lib.rs` files) belong to that slice, which overwrites them. Two B0a files are frozen even inside other slices' paths: `xtask/src/genericity.rs` and every field of `methodology/rules.toml` except `text` and `why`.
- Scratch goes to `build/<SLICE>/`, which is gitignored and owned by that slice.
- Anything outside the owner paths is read-only, even when a fix there looks obvious. Report it in the final report under `Open:`.

**1.2 Frozen signatures and the contract-patch protocol.**
- B0b writes every public signature of A§7 as a stub whose body is `todo!("<SLICE>")`. The argument is the ID of the slice that will implement it. The two exceptions are `doctor_checks()` stubs, which return an empty `Vec`, and `register()` stubs, which register the op types they declare.
- Stub parameters are `_`-prefixed. The implementer renames them.
- A slice may add private items and new `pub` items in files it owns. It must not change a frozen signature, type, field or op `Input`/`Output`.
- Contract types are built to grow (A§7): structs derive `Default` and carry `#[serde(default)]` and `#[non_exhaustive]`; enums are `#[non_exhaustive]`. Construct contract structs with `Default::default()` and field assignment, and give every match on a contract enum a wildcard arm. Then an additive patch never breaks a crate under construction.
- **Change requests.** If a frozen API lacks something, the builder reports it under `Open:` as `CR <crate>::<item>: <additive change> — <why>` and keeps working: it writes a private shim in its own crate, marked `// CR: <item>`, and removes the shim after the patch lands.
- **Patcher.** One designated patcher, a Sonnet subagent launched by the orchestrator, applies change requests. It owns, for the duration of the patch only, `crates/caster-contracts/**`, `crates/caster-op/**`, the stub signatures of crates whose slice has not started, and the manifests (1.4).
- **Batches.** The patcher applies all pending requests in one batch at two fixed windows per wave: when half the wave's slices are accepted, and at wave exit. A request that fully blocks a slice may be patched at once, because additive patches cannot break a compiling crate. A batch passes when `cargo check --workspace --all-targets --locked` reports no new error and `cargo xtask schemas` regenerates cleanly.
- **Non-additive changes** (a rename, a removal, a retype) happen only at a wave pause, with every affected builder stopped, on the orchestrator's decision.

**1.3 Wave independence.**
- Within a wave, no slice depends at compile time on a crate another slice in that wave is building. No two slices own files in the same crate.
- Tier-3 crates never depend on each other (A§2); shared behaviour goes through the provider traits of A§7.2.
- A slice may start as soon as the slices it depends on (§2, "Needs") are accepted. It does not need to wait for its whole wave.

**1.4 Cargo discipline.**
- Use `-p <crate>` for crates you own. Never use `--workspace` during waves 1 and 2.
- Always pass `--locked`.
- Never run `cargo update` or `cargo add`. Never edit a `Cargo.toml` or `Cargo.lock` outside your owner paths. B0a declares every dependency, including dev-dependencies, with a generous baseline (§3, B0a).
- **Dependency requests.** A builder who needs a crate that its manifest lacks reports `DEP <crate> <dependency> [features] — <why>` under `Open:`. The patcher applies dependency requests in the same windows as change requests, with `cargo add -p <crate>` from the repo root, and checks that cargo-deny still passes.
- Format with `cargo fmt -p <crate>`, never `cargo fmt --all`.
- **Target dirs.** Each slice builds into its own target dir: `export CARGO_TARGET_DIR=build/<SLICE>/target`, and `RUSTC_WRAPPER=sccache` when sccache is installed. Nine builders sharing one target dir would serialise on cargo's lock and keep invalidating each other's fingerprints with different `-p` sets. The cost is disk (a few GB per slice) and one cold dependency build per slice; the orchestrator deletes a slice's target dir after accepting it. The wave exit check uses the default `target/`.

**1.5 Foreign compile errors.**
- With per-slice target dirs and wave independence, a crate another slice is editing only matters if you depend on it, which rule 1.3 forbids. If a build still fails in a file you do not own, do not touch it. Keep working on your own files and retry later.
- If the failure lasts more than 20 minutes, report it under `Open:` with the file and the error's first line.
- Keep your own files compiling between edits. Write whole functions at once. Run `cargo check -p <crate>` after each file.

**1.6 Tests.**
- Test function names must be unique in the workspace, with one exception: a test ported from cockpit keeps its function name (§4), so until I1a deletes cockpit's copies, the ported name exists twice. I1a's check then requires every name exactly once.
- Every test that spawns git uses the hermetic environment `caster_op::fakes::git_test_env(dir)` (A§17), so the builder's own git config changes no result.
- No test touches the process environment (A§2). Build `EnvFacts::from_vars`, and pass child variables with `Command::env`.
- Snapshots live under the owning crate, with temp paths, timestamps and versions redacted. Acceptance runs with `CI=true`, so insta fails on new or changed snapshots instead of writing them.
- Wave 1 crates must not use `caster-testkit` (it is being built in the same wave). They create temporary git repos with `tempfile` and `git` directly, under `git_test_env`.
- Cargo sets `CARGO_BIN_EXE_*` only for binaries of the package under test. A test that needs another package's binary (`fake-exec`, `caster-guard`, `caster`) finds it with `caster_testkit::built_bin`, and the slice's acceptance builds it first.
- The test names in §1.10 are mandated: `methodology/rules.toml` maps rules to them, so they must exist with exactly those names (a `*` matches any suffix).

**1.7 Safety while building.**
- Never open, print or grep credential files or token stores.
- Never run `claude` with print, background, attach or resume flags, and never run `cargo xtask real`.
- The facts of A§20 have a method. Builders confirm `docs` facts from the current documentation and `cli-readonly` facts with read-only commands such as `claude --help`, `claude plugin validate` and `claude agents --json`, and record each answer in `fixtures/claude-code-facts/<SLICE>.toml`. `live` facts are not verified by builders: the slice ships the fallback as the active behaviour and records the fact as `unverified`; doctor `FCT001` reports it, and `cargo xtask real` confirms it later with the owner's go.

**1.8 Commits: by the orchestrator, through a gate from the start.**
- Builders never commit.
- B0a installs a hand-written bootstrap `.caster/hooks/pre-commit` and sets `core.hooksPath=.caster/hooks`, so the repository gates its own commits from the first slice on. The bootstrap hook checks only the **staged** content, because the shared tree holds other builders' unfinished files: no secret patterns in the staged diff, LF endings on `*.sh` and hook files, no staged file over 1 MiB, and `cargo run -q -p xtask --locked -- genericity --staged`. Full builds are the wave exit check's job. I2b replaces this hook with the one `caster gate install` generates.
- When a slice passes acceptance, the orchestrator has it blind-reviewed: one Sonnet reviewer per slice, using lenses correctness, tests, architecture, safety and scope.
- The orchestrator records the decisions, has FIX items applied by the same builder (resumed), then commits that slice alone with `git add -- <owner paths>` and the subject `<SLICE>: <summary>`.
- The orchestrator pushes only to the private origin.

**1.9 Final report.** Every slice ends with the lane report format of A§6.6, at most 10 lines:
- `Slice`
- `Commit: none`
- `Accepted`
- `Changed`
- `Numbers` (tests passed, clippy clean)
- `Deviations`
- `Open` (change requests `CR`, dependency requests `DEP`, foreign blockers)
- `Gate` (the acceptance commands' result)

**1.10 Mandated test names.** B0a writes these into `methodology/rules.toml`; each slice's acceptance includes its row.

| Slice | Tests it must contain |
|---|---|
| B0b | `mcp_has_no_owner_ops` |
| F1 | `config_scope_*`, `discover_trusted_ignores_worktree_copy` |
| F2 | `git_push_uses_explicit_refspec` |
| F3 | `leak_lint_cases`, `brief_lint_br009`, `secret_lint_*` |
| F4 | `policy_table_r_git_01` … `policy_table_r_git_04`, `policy_table_r_own_01`, `policy_table_r_claude_01`, `policy_table_r_ctx_01`, `policy_table_r_lane_01`, `policy_table_r_lane_04`, `policy_table_r_path_01` … `policy_table_r_path_03`, `policy_table_r_rev_01`, `policy_table_r_proj`, `git_option_abbrev_and_bundles`, `guard_policy_cases` |
| F5 | `claude_quota_canary_absent`, `claude_quota_host_pinned`, `http_client_refuses_redirect` |
| F6 | `arch_no_outbound` |
| F7 | `hooks_json_has_no_async` |
| A1 | `exec_env_scrub`, `exec_sparse_tree_hides_primary`, `exec_guard_spec_passes_leak_lint`, `kimi_quota_canary_absent`, `kimi_quota_host_pinned` |
| A2 | `card_under_1500_chars`, `owner_ops_refuse_agent_env` |
| A3 | `gate_*`, `workflow_template_has_no_commit`, `accept_run_line_policy_checked`, `accept_reads_brief_from_integration` |
| A4 | `post_commit_flags_missing_gate`, `prompt_owner_act_rejects_nested`, `prompt_owner_act_rejects_relay`, `orchestrator_registration_needs_token_or_owner_prompt`, `hook_lane_status_edit_denied`, `subagent_stop_blocks_malformed_report_once`, `protected_path_write_denied`, `reviewer_reads_of_reviews_denied`, `reviewer_prompt_must_match_packet`, `sendmessage_to_workflow_denied`, `sendmessage_unknown_target_denied`, `hook_uses_trusted_config`, `invalid_config_runs_universal_rules` |
| A5 | `init_writes_no_executables`, `init_chains_existing_hooks`, `init_delegates_lfs`, `settings_json_merge_roundtrip` |
| A6 | `push_refuses_*`, `merge_stage_refuses_protected`, `merge_finish_reads_verify_from_integration` |
| A7 | `report_has_no_canary` |
| A8 | `guard_reasons_are_neutral` |
| I1b | `cockpit_paste_has_no_cr` |

## 2. Waves and critical path

```
Wave 0  B0a workspace+contracts  ->  B0b op kernel+stubs
Wave 1  F1 core  F2 io  F3 formats  F4 policy  F5 claude  F6 testkit+xtask+CI  F7 templates+plugin  F8 cli+mcp*  F9 docs*
Wave 2  A1 exec  A2 state  A3 flow  A4 hooks  A5 adopt  A6 merge  A7 doctor  A8 guard
Wave 3  I1a cockpit sources -> I1b cockpit owner surfaces   ||   I2a integration tests        then I2b alone
Wave 4  R1 release review and fixes
```

Slices marked `*` are **floating**: nothing in wave 2 depends on them, so with limited capacity they may run during wave 2.

**Critical path:** B0a → B0b → F1 / F2 / F3 / F6 → A2 state → I1a → I1b → I2b → R1, about 30 agent hours end to end.

**Launch order when capacity is short:**
1. F1, F2, F3, F6
2. F4, F7, F5
3. A2, A3, A4, A6
4. A1, A5, A7, A8
5. F8, F9 last

**Dependencies of wave-2 slices** (start a slice when these are accepted):

| Slice | Needs |
|---|---|
| A1 | F1, F2, F3, F4, F6, F7 |
| A2 | F1, F2, F3, F6 |
| A3 | F1, F2, F3, F4, F6, F7 |
| A4 | F1, F2, F3, F4, F6, F7 |
| A5 | F1, F2, F3, F6, F7 |
| A6 | F1, F2, F3, F6 |
| A7 | F1, F2, F3, F6, F7 |
| A8 | F4, F6 |

**Wave exit check**, run by the orchestrator after the last commit of the wave, with the default target dir:
- `cargo build --workspace --locked`
- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint` must be green.
  - No test may call a stub that belongs to a later wave. B0a's and B0b's own tests call no stub.
  - A test that can only run after integration is marked `#[ignore = "I2b"]`. I2b removes every such marker.
- `cargo run -p xtask --locked -- genericity`
- from wave 1 on: `cargo run -p xtask --locked -- hooks-json` and `-- capabilities`
- the patcher's batch for the wave, if any requests are pending (1.2).

## 3. Slices

Every acceptance list also includes, for each crate the slice owns, `cargo fmt -p <crate> -- --check`, and the slice's row of §1.10. The **Sections** field names what to implement. Estimates are agent hours.

### Wave 0

#### B0a. Workspace, manifests, contracts, repository hygiene
- **Owner paths:**
  - `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.gitignore`, `.gitattributes`, `AGENTS.md`, `CLAUDE.md`
  - `crates/*/Cargo.toml` for every crate in A§2, plus `xtask/Cargo.toml`
  - `crates/caster-contracts/**`
  - an empty `src/lib.rs` (or `src/main.rs`) for every other crate, so the workspace builds; B0b and later slices replace them
  - `xtask/src/main.rs` (a dispatcher with `genericity` implemented and every other subcommand printing "not built yet") and `xtask/src/genericity.rs`
  - `fixtures/genericity.sha256`, `fixtures/cockpit-tests.txt`
  - `methodology/rules.toml`, complete except `text` and `why`
  - `.caster/hooks/pre-commit` (the bootstrap hook of 1.8) and the repository's `core.hooksPath`
  - placeholders `plugin/.claude-plugin/plugin.json`, `templates/.keep`
  - in `crates/caster-cockpit/Cargo.toml`, only the switch to workspace dependencies and the `legacy-prose` feature (default off)
- **Depends:** none.
- **Sections:** A§2 (layout, tiers, capability rules as manifest structure, line endings, toolchain pin), A§6.1 to A§6.5, A§7 preamble (types built to grow), A§7.1 complete, A§15 (`rules.toml` skeleton), A§18 (genericity gate).
- **Workspace manifest:**
  - `[workspace]` with members `crates/*` and `xtask`, and `resolver = "3"`;
  - `[workspace.package]` with version `0.1.0`, edition 2024, `rust-version = "1.88"` (raise it only if a dependency requires it, and record why; it is now 1.95, raised for the cockpit's pinned `sysinfo` 0.40.1), and `publish = false`;
  - `[workspace.lints]` with `rust.unsafe_code = "forbid"` and `clippy.dbg_macro = "deny"`;
  - `[profile.release]` with `lto = "thin"` and `strip = true`;
  - `rust-toolchain.toml` pinned to the exact current stable release, with `rustfmt` and `clippy` components.
- **`[workspace.dependencies]`:**
  - cockpit's current versions, unchanged;
  - added: clap (derive, env, wrap_help), clap_complete, schemars 1.x, thiserror, toml, toml_edit, regex, globset, fs4, sha2, hex, dunce, which, sysinfo, similar, minijinja, include_dir, zeroize, walkdir, a maintained YAML frontmatter parser (recorded in CHANGELOG), and `serde_json` with `preserve_order`;
  - dev: tempfile, insta (json, redactions), assert_cmd, predicates, proptest, jsonschema.
  - Use `cargo add` once here to get the current compatible versions.
- **Per-crate dependencies.** Every crate gets the **baseline** serde, serde_json, chrono, thiserror, toml and regex, plus:

  | Crate | Depends on (caster crates) | External extras | Features |
  |---|---|---|---|
  | contracts | none | schemars, clap, zeroize | |
  | policy | none | globset | `primary` (default) |
  | op | contracts, policy | clap, schemars | |
  | core | contracts | globset, dirs | |
  | formats | contracts | | |
  | io | contracts | fs4, sha2, hex, similar, toml_edit, dunce, which, sysinfo | |
  | templates | contracts | minijinja, include_dir, frontmatter parser | |
  | testkit | contracts, op | tempfile | |
  | claude | contracts, op | ureq (https only), sysinfo, dirs | `canary-endpoint` (off) |
  | guard | policy with `default-features = false` | | |
  | cli, mcp | contracts, op | clap, clap_complete (cli) | |
  | exec | contracts, op, core, io, formats, policy, templates | ureq (https only), toml_edit, which, sha2 | `canary-endpoint` (off) |
  | state | contracts, op, core, io, formats | globset | |
  | flow | contracts, op, core, io, formats, policy, templates | sha2, globset | |
  | merge | contracts, op, core, io, formats | sha2, globset | |
  | adopt | contracts, op, core, io, formats, templates | include_dir, toml_edit, walkdir | |
  | doctor | contracts, op, core, io, formats, templates | walkdir, frontmatter parser | |
  | hooks | contracts, op, core, io, formats, policy | sha2, globset | |
  | caster (lib and bin) | every crate above except testkit | anyhow | |
  | cockpit | caster, contracts, op, core, io, formats, claude, exec, state | its current dependencies | `legacy-prose` (off) |
  | xtask | contracts | anyhow, walkdir, sha2, hex, frontmatter parser | |

  - `ureq` appears only in claude, exec and (until I1a) cockpit.
  - Dev-dependencies: wave-1 crates (core, io, formats, templates, claude) take `caster-op` for `fakes::git_test_env`; wave-2 crates, `caster` and cockpit take `caster-testkit`; guard takes `caster-contracts` (for `LEAK_TERMS` in its tests only). All crates take tempfile, insta and proptest, and assert_cmd, predicates and jsonschema where A§17 needs them.
  - Because op depends on policy, B0b writes policy's public types (`PolicySpec`, `GuardSpec`, `Actor`, `Verdict` …) in full and only its functions as stubs; F4 must not change those types (1.2).
- **Contracts, complete:**
  - every type in A§7.1, built to grow, with the op `Input` types deriving clap::Args, Deserialize and JsonSchema;
  - `ErrorCode` with `category()`, `exit_code()` and `retryable()` per A§6.2, including the codes added in the review;
  - `schemas()`;
  - `rules::RulesFile` and `LEAK_TERMS`.
- **xtask `genericity`:** scans every tracked file, or with `--staged` only the staged blobs (for the bootstrap hook), against `fixtures/genericity.sha256` and the optional secret term file (A§18).
- **`rules.toml`:** one row per rule ID of A§11 and A§15, with `id`, `tags`, `strength`, `applies_to`, `audience`, `enforced_by` and `tests` (the names of §1.10). `text` and `why` are empty strings for F9 to fill.
- **Genericity:** `fixtures/genericity.sha256` holds the hashes the orchestrator supplies in the brief; the plain terms never enter the repository or the brief text.
- **`AGENTS.md`:** the build rules of §1 of this plan, the commands table and the Done clause. **`CLAUDE.md`:** `@AGENTS.md`.
- **`fixtures/cockpit-tests.txt`:** the output of `cargo test -p caster-cockpit --locked -- --list`, trimmed to test names (77 of them).
- **Acceptance:**
  - `cargo build --workspace --locked`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `cargo test -p caster-cockpit --locked` passes 77
  - `CI=true cargo test -p caster-contracts -p xtask --locked`:
    - every contract type round-trips through serde, and deserialises from `{}` (serde defaults);
    - `schemas()` yields one schema per data contract of A§6.4;
    - each `ErrorCode` maps to the exit code of A§6.2;
    - `rules_toml_skeleton_is_complete` parses `methodology/rules.toml` and checks every field but `text` and `why`;
    - `genericity_detects_hashed_term` and `genericity_passes_clean_tree`.
  - `cargo run -p xtask --locked -- genericity` exits 0 on the tree.
  - `git config core.hooksPath` prints `.caster/hooks`; in a temporary repo, the bootstrap hook refuses a staged fake private-key header and accepts a clean change.
  - `cargo fmt --all -- --check`
- **Model:** opus, xhigh. **Estimate:** 3.5 h.

#### B0b. Op kernel, every stub, the caster crate
- **Owner paths:** `crates/caster-op/**`, `crates/caster/**`, and the stub `src/**` of every other crate except contracts, cockpit and xtask.
- **Depends:** B0a.
- **Sections:** A§7.2 complete, A§7.3 to A§7.13 and A§7.15 to A§7.16 as stubs, A§7.14 complete, A§8.2 (every op declared).
- **Op kernel, complete:**
  - `Registry`, the wrappers (effect and capability checks, plan mode), `Capabilities::compute`, `EnvFacts::detect` and `from_vars`;
  - every provider trait of A§7.2, including `PluginSource` (extended), `SessionLauncher`, `GateRunner`, `PolicySource` and `DoctorCheck`;
  - `fakes`: `FixedClock`, `FakeSessions`, `FakeQuota`, `FakeTranscripts`, `FakePlugins`, `FakeLauncher`, `FakeGate`, `FakePolicy`, and `git_test_env`.
- **Families:**
  - every op of A§8.2 as a type in its family crate (adopt, doctor, state, flow, merge, claude, exec) with its consts, `Input` and `Output`;
  - `register()` complete, with `run` = `todo!`;
  - each `Output` gets a placeholder `RenderText` that prints JSON;
  - `doctor_checks()` stubs in doctor and exec return an empty `Vec`.
- **`crates/caster`:** `registry()`, `context()` (wiring every provider and `ctx.checks`) and `main` dispatch, complete, calling the stubs.
- **Acceptance:**
  - `cargo build --workspace --locked`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `CI=true cargo test -p caster-op -p caster --locked`:
    - `crates/caster/tests/registry.rs` asserts that op names, CLI paths and MCP tool names are unique, that every `DATA_CONTRACT` has a schema, that MCP ops have effect Read or Ops (`mcp_has_no_owner_ops`), and that the op count matches A§8.2;
    - `git_test_env_isolates_config`: a fixture global config with `core.autocrlf=true` does not reach a git spawned under `git_test_env`.
  - `grep -rl 'todo!("' crates/*/src | wc -l` is greater than 0 for every stub crate.
  - `cargo fmt --all -- --check`
- **Model:** opus, xhigh. **Estimate:** 4 h.

### Wave 1

#### F1. caster-core: config, trust, IDs, conventions, locale, economy, owner derivation
- **Owner paths:** `crates/caster-core/**`
- **Depends:** B0b.
- **Sections:** A§3.2, A§3.4, A§4 (all, including the trusted config of A§4.3), A§7.3, A§10.5 (`match_owner_act`), A§13 (`economy::budget`, calibration, cost weights).
- **Work:**
  - discovery and the main root (through `git rev-parse` with std `Command`, under `LC_ALL=C`);
  - `discover_trusted` (no git spawn: `.git` file → `gitdir` → `commondir`), `Trusted::KnownInvalid`, and `load_from_git`;
  - the scope rule and `CONFIG_SCOPE`;
  - precedence, presets and `detect_preset`; the defaults of A§4.1 and A§4.2 with no origin values;
  - the `explain` key table;
  - the IdGrammar subset validator (non-empty separator), with the Rust and ERE compilers;
  - `Ids` (ported from cockpit `derive/work.rs`) with `find_known` and `case_collisions`;
  - Conventions: templates to regex, trailers, `lane_kind`;
  - locale presets en, pt-BR and legacy;
  - `economy::pace`, copied from cockpit `limits.rs` with its 4 tests under the same names;
  - `cost_eq` with `CostWeights`, `calibrate` and `budget`;
  - `owner::hold_state`, `signed_off`, `allowed_protected`, `attested_private` and `match_owner_act`, including `allow-protected` and `attest-private`.
- **Acceptance:**
  - `CI=true cargo test -p caster-core --locked`, including:
    - a proptest with 256 or more generated IDs, checking that the Rust grammar and `git log -E --grep` in a temporary repo agree, also with a multi-character separator;
    - a known-set test: `UTF8`, `SHA256` and `HTTP2` in a commit body are not slices unless known;
    - a scope test for every user-only and project-only key;
    - `discover_trusted` returning the main root's config when the worktree's copy differs, and `KnownInvalid` for a broken one;
    - insta goldens of `explain` output for 5 keys;
    - `pace` tests with the cockpit names.
  - `cargo clippy -p caster-core --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 4 h.

#### F2. caster-io: process, git, transactions, JSON merge, ledger, gate log, quota cache
- **Owner paths:** `crates/caster-io/**`
- **Depends:** B0b.
- **Sections:** A§5 (locking, atomic writes), A§6.5, A§6.6 (`gate.log`), A§7.4, A§16 (JSON settings merge).
- **Work:**
  - `proc`: no console window, utf-8 lossy, timeouts, `EnvPolicy::Clear`, `spawn_detached` (with the Windows creation flags and the breakaway retry) and `pid_alive`.
  - `gitx`: a port of cockpit `sources/git.rs` and `sources/mod.rs` with `LC_ALL=C`, `core.quotePath=false` and no terminal prompt on every call; worktrees, trailers, `show_file`, `changed_paths`, `merge_tree`, `cherry_pick_no_commit`, a commit with the hooksPath pinned, `push` with the explicit refspec and flags of A§7.4, fetch and `sparse_checkout`.
  - `fsx`: atomic write, managed blocks, `worktree_root`, `json_merge` and `json_unmerge`, and `Txn` (plan diffs with `similar`, then backup, sha256, apply, readback and rollback; `WriteMode::JsonMerge` journals `JsonEdit`s).
  - `ledger`: locked append of 4 KiB or less, reads, offsets and rotation.
  - `gatelog`, `opsfs`.
  - `quota_cache`: a port of cockpit's `Cache` and history, numbers only, with its tests.
- **Acceptance:**
  - `CI=true cargo test -p caster-io --locked`, including:
    - a txn round trip with apply, rollback and readback mismatch detection;
    - a JSON merge round trip: merge into a settings file, unmerge, byte-identical result; refusal on a file with comments and on one that does not re-serialise identically;
    - a ledger with 8 threads appending 1,000 lines, with no torn line;
    - a `gatelog` line written by the format function, read back and matched, the same format as the sh hook;
    - `git_push_uses_explicit_refspec`, against a bare origin with a configured `remote.origin.push = +refs/heads/*:refs/heads/*`: the push is a fast-forward of exactly one ref and never forced;
    - a detached child that outlives its parent process (unix and Windows);
    - the ported cockpit tests (git 2, `sources/mod` 2, quota cache) under the same names.
  - `cargo clippy -p caster-io --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 4 h.

#### F3. caster-formats: briefs, reviews, reports, questions, decisions, STATUS, queue, plan, secret and leak lints
- **Owner paths:** `crates/caster-formats/**`, `fixtures/formats/**`
- **Depends:** B0b.
- **Sections:** A§6.6 (all formats, the secret lint), A§7.5, A§8.2 (brief lint rules BR001 to BR009), A§12.4 (leak lint and its static terms).
- **Work:**
  - parsers and renderers with round trips, including `touches:` in briefs and `touches` in plan entries;
  - the questions parser, ported from cockpit (`sources/questions.rs` and `derive/questions.rs`, 6 tests under the same names), generalised by `Locale`, with `add`, `answer` and `board_html`;
  - review JSON extraction from a final message, `render_md` in the origin layout, and `decide`;
  - the lane report parser with lenient keys;
  - `decisions::is_append_only`;
  - `secrets::scan` and `guard`, called by every writer;
  - `leak::TERMS` and `leak::scan`.
- **Acceptance:**
  - `CI=true cargo test -p caster-formats --locked`, including:
    - goldens for each format;
    - one lint case per BR rule, with BR009 cases for `curl`, `git push`, `git config` and a credential path;
    - leak lint cases, case-insensitive;
    - secret lint cases per pattern class, asserting that no message contains the matched value;
    - round trips for brief, review, questions and plan.
  - `cargo clippy -p caster-formats --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 3.5 h.

#### F4. caster-policy
- **Owner paths:** `crates/caster-policy/**`, `fixtures/policy/**`
- **Depends:** B0b.
- **Sections:** A§11 (all), A§7.6 (the library API), A§12.2 item 4 (`GuardSpec`), A§15 (rule IDs).
- **Work:**
  - the sh and PowerShell lexer with nesting, unwrapping and environment prefixes (including PowerShell `$env:` assignments);
  - the git argv model: per-subcommand long-option tables, unique-prefix expansion, bundled short flags, `--opt=value`, global options;
  - every built-in rule of A§11, with the reviewer and digest allowlist and the protected-path Bash write targets;
  - path normalisation with a canonicalisation callback (junction-safe);
  - `CommandMatch::Sha256`;
  - `GuardSpec` and `guard_check` with neutral reasons;
  - the `primary` feature: with it off, only the executor actor, the R-GIT rules, the path rules and neutral texts compile.
- **Acceptance:**
  - `CI=true cargo test -p caster-policy --locked`. One test function per rule file in `fixtures/policy/` (`policy_table_<rule>`), each with 3 or more deny and 3 or more allow cases, including quoted-message traps, `sh -c` nesting, PowerShell, `git -C`, `/c/...` paths, abbreviations and bundles. A proptest runs the lexer over random input (no panic).
  - `cargo test -p caster-policy --no-default-features --locked` passes (the guard's build).
  - `cargo clippy -p caster-policy --all-targets --locked -- -D warnings`, with and without default features.
- **Model:** opus, xhigh. **Estimate:** 4 h.

#### F5. caster-claude: the Claude Code provider and measure ops
- **Owner paths:** `crates/caster-claude/**`, `fixtures/transcripts/**`, `fixtures/claude-code-facts/F5.toml`
- **Depends:** B0b.
- **Sections:** A§2 (capability rules, HTTP client rules), A§7.7, A§8.2 (`measure.*`, `session list` provider), A§10.1 (the `claude plugin` calls), A§13 (cost), A§15 R-CRED-01, A§20 V7 and V8.
- **Work:**
  - `ClaudeHome`;
  - `ClaudeSessions` (`claude agents --json --all`, with `jobs/*/state.json` as fallback; ported from cockpit `jobs.rs`, keeping its process-table check);
  - `TranscriptReader` and `orchestrator` (ported, incremental, shrink-safe, with its 4 tests);
  - `subagents` (ported, 3 tests);
  - `ClaudeQuota` (the Claude half of cockpit `quota.rs`, function bodies kept, wrapped in `Secret`, pinned host, https only, no redirects, Keychain read with piped output); the local endpoint only behind `canary-endpoint`;
  - `ClaudePlugins` (every `PluginSource` method) and `ClaudeLauncher`;
  - the cost (with `CostWeights`), timeline, context and forks parsers (ports of the origin scripts' logic; categories are configurable);
  - the measure ops' `run` bodies.
  - Synthetic transcripts only, in `fixtures/transcripts/`. The `claude` CLI is mocked with a test shim; no test runs the real one.
- **Acceptance:**
  - `CI=true cargo test -p caster-claude --features canary-endpoint --locked`, including:
    - `claude_quota_canary_absent`: a `TcpListener` stands in for the vendor and a fake credential file holds a canary token; the canary must be absent from every error, from `Usage` serialisation and from the cache and history files;
    - `claude_quota_host_pinned` and `http_client_refuses_redirect` (a 302 from the canary server is not followed and leaks no header);
    - cost dedupe by message ID;
    - fork leaves;
    - the `PluginSource` and `SessionLauncher` argv against the shim;
    - the ported tests under the same names.
  - a `compile_fail` doctest shows that the local-endpoint constructor does not exist without the feature.
  - `cargo clippy -p caster-claude --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 4 h.

#### F6. caster-testkit, xtask, CI
- **Owner paths:** `crates/caster-testkit/**`, `xtask/**` except `xtask/src/genericity.rs`, `.github/**`, `deny.toml`, `.config/nextest.toml`, `schemas/**`, `scripts/**`
- **Depends:** B0b.
- **Sections:** A§2 (capability checks including the environment-read rule, cargo-deny wrappers, guard scan), A§6.4 (schemas), A§7.16, A§17, A§18.
- **Work:**
  - `FixtureRepo` under `git_test_env`, with deterministic SHAs (fixed author and committer dates through `GIT_*` variables) and subjects from core's default conventions;
  - `CanaryServer` (including a redirecting mode);
  - the `fake-exec` bin, with an `env-dump` mode;
  - `built_bin`;
  - every xtask subcommand of A§7.16 except `genericity`. `rules`, `budgets`, `hooks-json` and `reference` are tested on small fixture inputs, because their real inputs land in F7, F9 and I2a. `rules` lists test names with the `canary-endpoint` features on (A§17). `guard-scan` builds the guard alone (`cargo build -p caster-guard --release`, A§2 feature unification) with `RUSTFLAGS=--remap-path-prefix=…`, and scans case-insensitively with `caster_contracts::LEAK_TERMS` plus `projects/` and `credentials`; it also checks the release `caster` binary for the `canary-endpoint` marker;
  - workflows `ci.yml` (Ubuntu on branch pushes, the full matrix on pull requests to `main`, on the `full-matrix` label and nightly), `supply.yml`, `docs.yml`, `nightly.yml` and `release.yml` (sha256 sums always, attestations behind a repository variable), with SHA-pinned actions (removed by R2: their checks run in `cargo xtask ci` and `cargo xtask dist`, owner note above);
  - `deny.toml` with `[licenses.private] ignore = true` and the ureq wrappers (claude, exec, and cockpit marked "removed by I1a");
  - issue forms, the PR template (with "Verification" and "Not verified" sections), CODEOWNERS and dependabot;
  - `install.ps1` and `install.sh`, which check for an authenticated `gh` first (R2: they install from a clone, from `build/dist` or from the private remote instead; there are no release downloads).
- **Acceptance:**
  - `CI=true cargo test -p caster-testkit -p xtask --locked`, including `arch_no_outbound` and a `capabilities` case that flags `std::env::var` in a fixture crate
  - `cargo run -p xtask --locked -- schemas`, then `git status --porcelain schemas` shows only new files; then `cargo run -p xtask --locked -- schemas --check` exits 0
  - `cargo run -p xtask --locked -- capabilities`
  - `cargo run -p xtask --locked -- manifests --check`
  - `actionlint` on `.github/workflows`, if installed (the directory no longer exists, owner note above)
  - `cargo clippy -p caster-testkit -p xtask --all-targets --locked -- -D warnings`
- **Model:** opus, medium. **Estimate:** 4 h.

#### F7. Templates and plugin content
- **Owner paths:** `templates/**`, `crates/caster-templates/**`, `plugin/**`, `.claude-plugin/**`, `evals/skills/**`, `fixtures/claude-code-facts/F7.toml`
- **Depends:** B0b.
- **Sections:** A§10.1 to A§10.3, A§10.4 (the `hooks.json` file only; the handlers are A4's), A§12.4 (the executor brief template), A§16, A§20 V2, V3, V9, V10.
- **Work:**
  - every template of A§16, including `lane/contract.md.j2` as the single source of the lane contract, the hook chain and LFS sections, `gitattributes.fragment` and `settings.fragment.json`;
  - the AGENTS.md and CLAUDE.md rules blocks, split by `audience`;
  - `render` and `list`, and `build.rs` with `rerun-if-changed` on `templates/`;
  - plugin manifests;
  - the 12 skills: descriptions with the key use first and the negative triggers, bodies starting with "When not to use"; `lane-contract`'s body is rendered from the template and committed;
  - the 7 agents with the frontmatter of A§10.3, including the full MCP tool names in `tools`;
  - `hooks.json` with the top-level `hooks` wrapper and every entry of A§10.4 (exec form, no `if`, plain matchers, timeouts, `onFailure` per entry);
  - `.mcp.json`;
  - skill evals: 5 should-trigger and 5 should-not-trigger prompts for `caster`.
- **Acceptance:**
  - `CI=true cargo test -p caster-templates --locked`: every template renders for every preset; goldens; the sh hooks have LF endings and a shebang; the executor templates contain no term of `caster_contracts::LEAK_TERMS`; `hooks_json_has_no_async`.
  - `cargo run -p xtask --locked -- hooks-json`, once F6 is accepted (otherwise recorded as pending in the report).
  - `cargo clippy -p caster-templates --all-targets --locked -- -D warnings`
  - `claude plugin validate ./plugin --strict` and `claude plugin validate . --strict`, when `claude` is installed. Otherwise record "not run" in the report.
  - `for f in plugin/skills/*/SKILL.md; do test $(wc -l < "$f") -le 300 || echo "$f"; done` prints nothing.
- **Model:** opus, medium. **Estimate:** 4 h.

#### F8. caster-cli and caster-mcp adapter libraries (floating)
- **Owner paths:** `crates/caster-cli/**`, `crates/caster-mcp/**`, `evals/mcp_budget.toml`
- **Depends:** B0b.
- **Sections:** A§6.1 to A§6.3, A§7.13, A§8.1, A§9.
- **Work:**
  - the clap tree generated from the registry, plus global flags;
  - envelope and exit codes; `--json` on every path, including usage errors (exit 2 with an envelope);
  - `--format jsonl` and `md`; `--timings`;
  - `completions`;
  - the MCP server (initialize, list, call, ping), compact and full schema profiles, families, `structuredContent`, cursors, -32602 errors, and the empty tool list outside a known project.
  - Tests use a test registry of fake ops and `op::fakes`.
- **Acceptance:**
  - `CI=true cargo test -p caster-cli -p caster-mcp --locked`, including:
    - goldens of `--help` and of the envelope for success and for each exit code;
    - an MCP conversation golden;
    - `structuredContent` validated against `outputSchema` with jsonschema;
    - the token-size estimate of the tool listing under budget, on the fake registry.
  - `cargo clippy -p caster-cli -p caster-mcp --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 3.5 h.

#### F9. Methodology and docs (floating)
- **Owner paths:** `methodology/**` (in `rules.toml`, only `text` and `why`), `docs/book.toml`, `docs/src/**` except `docs/src/reference/**`, `README.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CHANGELOG.md`
- **Depends:** B0a, for `rules.toml`.
- **Sections:** A§1, A§3, A§15 (`text` and `why` for every rule), A§19 (all files listed, including the security page's strengths and known limits).
- **Work:**
  - chapters 00 to 17 in the pattern of A§19 (chapter 14's table is a marked block that xtask regenerates);
  - `case-study.md` with the origin's measured numbers and failures, anonymised: no project, person, machine or path names, and IDs remapped;
  - the mdBook skeleton, guides, security page, README quickstart, CONTRIBUTING (which includes the build rules) and CHANGELOG ("Not in 0.1" from §5).
- **Acceptance:**
  - `mdbook build docs`, if installed.
  - `grep -rhoE 'R-[A-Z]+-[0-9]+' methodology docs/src README.md | sort -u` is a subset of the `id`s in `methodology/rules.toml`.
  - `cargo run -p xtask --locked -- genericity` exits 0.
  - Each chapter except `case-study.md` is 1,200 words or fewer: `wc -w $(ls methodology/*.md | grep -v case-study)`.
  - `rules_toml_skeleton_is_complete` still passes (no frozen field changed).
- **Model:** opus, high. **Estimate:** 4 h.

### Wave 2

#### A1. caster-exec: adapters, sandbox and EXE checks
- **Owner paths:** `crates/caster-exec/**`, `fixtures/exec/**`
- **Depends:** F1, F2, F3, F4, F6, F7.
- **Sections:** A§7.8, A§8.2 (`executor.*`, `run`), A§12 (all), A§15 R-EXEC-01 and R-CRED-01.
- **Work:**
  - adapters `kimi`, `codex` and `generic`. Kimi stream parsing and the summary are ported from cockpit `kimi_runs.rs`, keeping its test name. The Kimi quota is the Kimi half of cockpit `quota.rs`: bodies kept, pinned hosts plus the path check, https only, no redirects, `Secret`, local endpoint only behind `canary-endpoint`.
  - `clone_for` (no alternates, push URL disabled, hooksPath, the non-cone sparse checkout, branch);
  - `child_env` (the allowlisted PATH, the shim dir, the redirected HOME with its minimal `.gitconfig`, `env_pass`);
  - `guard_spec` and `install` (managed block, guard copy, `guard-policy.json` with hashed commands, leak lint of everything written, restore when the TOML is invalid);
  - `run` (foreground, run lock, rendered brief in the clone's scratch, JSONL and summary in the ops dir);
  - `fetch_back` and `smoke`;
  - `doctor_checks()`: the EXE family, including `EXE003` (leak lint of the sparse tree);
  - the ops' `run` bodies.
- **Acceptance:**
  - `cargo build -p caster-testkit --bins --locked`, then `CI=true cargo test -p caster-exec --features canary-endpoint --locked`, including:
    - `exec_env_scrub`: fake-exec in `env-dump` mode finds no `CLAUDE*`, `ANTHROPIC*` or `CASTER_*` variable except `CASTER_SANDBOX`; `HOME` and `USERPROFILE` are inside the executor home; no variable value contains the real home or any caster directory; PATH holds only system dirs, `path_extra` and the shim dir;
    - a shim test: `tools = ["git"]` yields a working `git` in the shim, and a request for `caster` is refused;
    - `exec_sparse_tree_hides_primary` on FixtureRepo: `CLAUDE.md`, `.claude/` and `docs/process/` are absent from the clone's tree and `.caster/hooks/` is present; plus the push URL, the absence of `objects/info/alternates`, and the hooksPath;
    - `exec_guard_spec_passes_leak_lint` over `guard-policy.json` and the vendor block;
    - an install round trip on a temporary home, including a corrupt-TOML restore;
    - a run-lock test: a second `run` gets `RUN_ACTIVE`; a dead pid's lock is taken over;
    - smoke against a fake guard; the real-guard smoke is `#[ignore = "I2b"]`;
    - `kimi_quota_canary_absent` and `kimi_quota_host_pinned`.
  - `cargo clippy -p caster-exec --all-targets --locked -- -D warnings`
- **Model:** opus, xhigh. **Estimate:** 4 h.

#### A2. caster-state: stages, status, next, budget, recovery, owner ops
- **Owner paths:** `crates/caster-state/**`, `fixtures/state/**`
- **Depends:** F1, F2, F3, F6.
- **Sections:**
  - A§3.3 (including `stale_review` and `run_dead`), A§6.4 (StatusCard, next, the fact-only text copy);
  - A§7.9 (gather, derive, snapshot, card, next, Collector);
  - A§8.2: `status`, `next`, `slice.*`, `session list`, `budget`, `quota`, `recover`, `ask.*`, `decision.*`, `owner state`, `hold`, `go`, `signoff`, `allow-protected`, `attest-private`, `queue.*`;
  - A§13, A§14 (the Collector contract).
- **Work:**
  - `derive` is cockpit `pipeline::build` generalised: known IDs only, IdGrammar, Conventions, trailers first, ledger evidence, flags. Cockpit's 5 pipeline tests and 3 studies tests are kept by name.
  - the `snapshot.json` cache keyed by git stamp, with its `at` time;
  - `next` ranking per A§13, with `do` payloads, `touches` overlap, `check_run` and `relaunch`;
  - budget with the quota cache and cost weights, uncalibrated by default;
  - `recover` actions, including `relaunch` from a surviving worktree and executor runs;
  - owner ops through the Effect::Owner wrapper, with the secret lint on text;
  - the Collector thread (a port of cockpit `collect.rs`), producing `StatusSnapshot`.
- **Acceptance:**
  - `CI=true cargo test -p caster-state --locked`, including:
    - a stage table test, with one FixtureRepo per stage and per flag;
    - `slice explain` goldens;
    - `next` ranking cases (hold, budget `slow`, cut lane, push owed, stale review, overlapping `touches`, dead run);
    - `card_under_1500_chars`, as a golden, plus a test that the text copy contains no `do` payload;
    - `owner_ops_refuse_agent_env`: refused under the `CLAUDECODE` marker and without a TTY;
    - the ported tests.
  - `cargo clippy -p caster-state --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 4 h.

#### A3. caster-flow: brief, lane, gate, accept, workflow render
- **Owner paths:** `crates/caster-flow/**`, `fixtures/flow/**`, `fixtures/claude-code-facts/A3.toml`
- **Depends:** F1, F2, F3, F4, F6, F7.
- **Sections:** A§8.2 (`brief.*`, `lane.*`, `gate.*`, `accept`, `workflow render`), A§8.3 (`gate run`, the git hooks, `lane commit`, `accept`, `workflow render`), A§3.4, A§16 (`lane setup` link and copy dirs), A§15 R-GATE-01 and R-ACC-01, A§20 V14.
- **Work:**
  - `gate_run` (trusted config, fast-path selection, sh execution, `--detach` through `spawn_detached` and `gate wait`, the resumable step fallback, `gatelog` records only when the worktree matches the index);
  - `gate install` (renders the pre-commit, pre-push and LFS hooks through caster-templates, with the verify command, the fast-path `case`, the chain and the LFS delegates baked in);
  - `lane setup` (timed steps, `--id`, hard links for `link_dirs` with copy fallback, copies for `copy_dirs`, log tail on failure);
  - `lane plan` (including `--inline` and `--resume DIR`, `BRIEF_UNCOMMITTED`, `W_OVERLAP`);
  - `lane commit` (main-root hooks dir pinned), `lane clean`;
  - `brief.*` with the secret lint;
  - `accept` (brief from the integration branch, BR009, `check_bash` under the merger's spec from `ctx.providers.policy`; tests use `FakePolicy`);
  - `FlowGate` implementing `GateRunner`;
  - `workflow render` with the hold and lint preamble.
- **Acceptance:**
  - `CI=true cargo test -p caster-flow --locked`, including:
    - on FixtureRepo with a bare origin: brief, commit, lane plan, lane commit and gate;
    - `gate_detached_wait` with a 2 s fake verify, and `gate_resumable_steps` for the fallback;
    - `gate_records_only_clean_tree`;
    - the generated `pre-commit` hook run by real `git commit` writing the same `gate.log` line format, and running a chained hook after it;
    - `accept_run_line_policy_checked` (a `curl` line is refused and nothing runs) and `accept_reads_brief_from_integration` (an edited brief in the lane tree is ignored);
    - `workflow_template_has_no_commit`.
  - `cargo clippy -p caster-flow --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 4 h.

#### A4. caster-hooks: every handler
- **Owner paths:** `crates/caster-hooks/**`, `fixtures/hooks/**`, `fixtures/claude-code-facts/A4.toml`
- **Depends:** F1, F2, F3, F4, F6, F7.
- **Sections:** A§4.3 (trusted config, universal rules), A§7.9 to A§7.12 (HookDeps, `policy_spec`, `universal_spec`), A§10.4 (all handlers and the failure policy), A§10.5, A§11 (spec building), A§15 (R-CFG-01, R-OWN-*, R-CTX-01, R-LANE-*, R-REV-02, R-REV-03, R-WF-01), A§20 V4 to V6, V11 to V13, V15, V16.
- **Work:**
  - lenient `HookInput` parsing;
  - `policy_spec`, `universal_spec` and `HooksPolicy` (the `PolicySource` the `caster` lib wires for `accept`);
  - role resolution, and the trusted-config and degraded paths;
  - `sessions.json` and `lanes.json`, including the pending launch keyed by ID and the `lane setup --id` completion;
  - each handler, with the outputs of A§10.4: denials with exact commands and no `updatedInput`; fact-only `additionalContext`;
  - `CLAUDE_ENV_FILE` writing;
  - orchestrator registration by up token or owner prompt; owner-act recognition with every refusal path and the secret lint on answers;
  - the reviewer packet-hash check and the reviewer read denials;
  - the SendMessage allowlist guard and the Workflow entry;
  - MCP role gating through `registry` metadata;
  - SubagentStop parsing, with a block issued once;
  - the failure wrapper (catch panics, write `hooks.log`, deny for subagents, `systemMessage` for the orchestrator);
  - no-op in under 5 ms outside known projects.
- **Acceptance:**
  - `CI=true cargo test -p caster-hooks --locked`, including:
    - one stdin fixture per event and role, with stdout goldens;
    - every policy rule exercised through PreToolUse;
    - owner acts accepted from a plain owner prompt, refused under `CASTER_AGENT_SHELL`, refused with a relay marker, and refused in a print-mode session;
    - a panic injected into a handler yields a deny for a lane and an allow with `systemMessage` for the orchestrator;
    - an in-process benchmark of 200 PreToolUse invocations with p95 under 10 ms; the spawned-binary budget is asserted in I2b.
  - `cargo clippy -p caster-hooks --all-targets --locked -- -D warnings`
- **Stop rule.** A4 is the tightest slice. If it cannot finish in 4 hours, it stops with the PreToolUse, UserPromptSubmit, SessionStart and failure-policy work complete, and reports the SendMessage, Workflow and MCP-gating handlers as `Open:`; the orchestrator then launches A4b on the same crate after A4 is accepted.
- **Model:** opus, xhigh. **Estimate:** 4 h.

#### A5. caster-adopt: init, setup, uninstall, rollback, up
- **Owner paths:** `crates/caster-adopt/**`, `fixtures/adopt/**`, `fixtures/claude-code-facts/A5.toml`
- **Depends:** F1, F2, F3, F6, F7.
- **Sections:** A§4.3, A§5, A§8.2 (`init`, `setup`, `uninstall`, `rollback`, `up`), A§8.3 (`up`), A§10.1 (local marketplace materialisation, absolute paths, version with tree hash, upgrade by re-running setup), A§16 (all of `init` and `setup`), A§15 R-LOC-01, A§20 V1 and V17.
- **Work:**
  - `init` as one Txn: detect, render, additive managed-block merges, JSON settings merge, hooksPath, `core.longpaths` on Windows, hook-manager and LFS detection with chaining or `--hooks refuse`, plan diffs;
  - `setup`: user config, ops dir, plugin `local` / `github` / `none` through `ctx.providers.plugins`, the materialised plugin with absolute command paths and the tree-hash version, economy profile;
  - `uninstall` (removing exactly the journaled JSON edits) and `rollback`;
  - `up` through `ctx.providers.launcher`, with the one-time token;
  - `build.rs` with `rerun-if-changed` on `plugin/`.
- **Acceptance:**
  - `CI=true cargo test -p caster-adopt --locked`, including:
    - `init --yes` on an empty FixtureRepo for every preset, with tree goldens;
    - a second `init` that is a no-op;
    - `init` into existing AGENTS.md and CLAUDE.md that changes only the marked blocks;
    - `init_chains_existing_hooks` (an existing `core.hooksPath` and a `.git/hooks/pre-commit` both still run) and `init_delegates_lfs`;
    - `settings_json_merge_roundtrip` (init then uninstall leaves the settings file byte-identical; a file with comments is refused);
    - rollback restoring byte-identical files and git config;
    - `init_writes_no_executables` (only the generated sh hooks are executable, and no binaries);
    - `setup` against `FakePlugins`: marketplace add and install calls, the tree-hash version, and reinstall on a hash change;
    - `up` against `FakeLauncher`: the token file, the env and the prompt nonce.
  - `cargo clippy -p caster-adopt --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 3.5 h.

#### A6. caster-merge: review, merge, push
- **Owner paths:** `crates/caster-merge/**`, `fixtures/merge/**`
- **Depends:** F1, F2, F3, F6.
- **Sections:** A§8.2 (`review.*`, `merge.*`, `push`), A§8.3 (`merge stage`, `merge finish`, `push`), A§6.6 (review records), A§15 R-GIT-01, R-LANE-04 (merge side), R-GATE-01 (merge side).
- **Work:**
  - `review packet` (claims only; records the packet hash), `record`, `decide`, `check` and `show`, with `REVIEW_STALE`;
  - `merge stage` (protected-path refusal and the `allow_protected` owner act, stale review, merge lock), `finish` (gate and acceptance through `ctx.providers.gate`, verify from the integration HEAD), and `abort`;
  - `push` with every check of A§8.3, the three `require_private` modes, the URL-keyed 24-hour cache, and `Git::push`.
- **Acceptance:**
  - `CI=true cargo test -p caster-merge --locked`, with `FakeGate`, including:
    - on FixtureRepo with a bare origin: record, decide, stage, finish and push;
    - refusals: `REVIEW_UNDECIDED`, `REVIEW_STALE`, `REGEN_DIRTY`, `NOT_FAST_FORWARD`, `PUSH_REMOTE`, `NOT_PRIVATE` (verify, attest and a changed URL), `GATE_MISSING` and the subagent caller (`push_refuses_*`);
    - `merge_stage_refuses_protected`, and the same stage passing after an `allow_protected` act;
    - `merge_finish_reads_verify_from_integration`: a staged change to `caster.toml` does not change the verify command used;
    - the merge lock refusing a second slice.
  - `cargo clippy -p caster-merge --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 3.5 h.

#### A7. caster-doctor: doctor, config, schema, report, version
- **Owner paths:** `crates/caster-doctor/**`, `fixtures/doctor/**`
- **Depends:** F1, F2, F3, F6, F7.
- **Sections:** A§8.2 (`doctor`, `config.*`, `schema.*`, `report`, `version`), A§8.3 (`doctor` families, `report`), A§4 (config ops), A§15 R-SCOPE-01, A§20 (`FCT001`).
- **Work:**
  - `doctor_checks()` with every family of A§8.3 except EXE: CFG, GIT (including `GIT004` to `GIT006`), PLG, MCP, HK, AGT, WT, WIN, DEC, CTX, RUL, FCT and BIN, each with an ID, severity, evidence and a fix command; `--rules` reads the embedded `rules.toml` and shows strength; `--fix-plan` is supported;
  - the `doctor` op running `ctx.checks`;
  - `config.*`, `schema.*`, `report` (redaction) and `version`.
  - Claude Code facts come through `ctx.providers.plugins` and the facts file; tests use the fakes.
- **Acceptance:**
  - `CI=true cargo test -p caster-doctor --locked`, including:
    - one passing and one failing case per doctor family;
    - `report_has_no_canary`;
    - `config validate` and `config explain` goldens.
  - `cargo clippy -p caster-doctor --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 3.5 h.

#### A8. caster-guard: the executor guard binary
- **Owner paths:** `crates/caster-guard/**`
- **Depends:** F4, F6.
- **Sections:** A§7.6 (the binary), A§2 (guard scan), A§12.2 item 4, A§15 R-EXEC-01.
- **Work:**
  - `check` with `--format toolcall|argv`, exit 0 or 2, neutral messages and hints, failing closed on an unreadable policy, unparsable input or a panic;
  - `explain`.
- **Acceptance:**
  - `CI=true cargo test -p caster-guard --locked`, including `guard_reasons_are_neutral` (for every deny case of the guard policy fixtures, stderr contains no rule ID and no term of `caster_contracts::LEAK_TERMS`) and fail-closed cases.
  - `cargo run -p xtask --locked -- guard-scan` prints 0 hits on the release build.
  - `cargo clippy -p caster-guard --all-targets --locked -- -D warnings`
- **Model:** opus, high. **Estimate:** 2 h.

### Wave 3: integration

#### I1a. cockpit on the shared crates: sources
- **Owner paths:** `crates/caster-cockpit/**`, including `crates/caster-cockpit/Cargo.toml` for removing dependencies only; the cockpit line of the ureq wrappers in `deny.toml`
- **Depends:** all of waves 1 and 2.
- **Sections:** A§14 (the "Was / Becomes" table), A§4.2 (`[cockpit]`).
- **Work:**
  - Replace cockpit's own sources with core, io, formats, claude, exec and state, following the A§14 table.
  - Config through `caster::context`.
  - Delete the duplicate code and tests now owned elsewhere, and the dependencies they used (including `ureq`); remove cockpit from the ureq wrappers in `deny.toml`.
- **Acceptance:**
  - `CI=true cargo test -p caster-cockpit --locked`
  - `cargo clippy -p caster-cockpit --all-targets --locked -- -D warnings`
  - The name check: `cargo test --workspace --locked -- --list 2>/dev/null | sed -n 's/: test$//p' | sed 's/.*:://' | sort > build/I1a/names.txt`; then every name in `fixtures/cockpit-tests.txt` appears in it exactly once (`comm -23 <(sort -u fixtures/cockpit-tests.txt) <(sort -u build/I1a/names.txt)` prints nothing, and `uniq -d build/I1a/names.txt` prints none of them), the count of matched names is at least 77, and none of them appears in `cargo test --workspace --locked -- --list --ignored`.
  - `cargo deny check bans` passes with cockpit no longer a ureq wrapper.
  - `cargo run -p xtask --locked -- genericity`
- **Model:** opus, high. **Estimate:** 4 h.

#### I1b. cockpit owner surfaces
- **Owner paths:** `crates/caster-cockpit/**` except `Cargo.toml`, `fixtures/legacy/**`
- **Depends:** I1a.
- **Sections:** A§14 (owner changes, tests), A§10.5 (cockpit-key provenance), A§15 R-SEND-01.
- **Work:**
  - `--migrate-config`.
  - The asks panel on typed state, with the prose parser behind `legacy-prose`.
  - The `g`, `a` and `s` paste keys and the `H` hold key (provenance `cockpit_key`, refused under agent markers).
  - `--json` equal to `caster.status/1`.
  - Scrub private values into `fixtures/legacy/origin.caster.toml` (pt-BR locale).
  - TestBackend goldens at 160×45 and 120×36.
  - Rewrite the README to be generic.
- **Acceptance:**
  - `CI=true cargo test -p caster-cockpit --locked`, including `cockpit_paste_has_no_cr`
  - `cargo test -p caster-cockpit --features legacy-prose --locked`
  - `cargo clippy -p caster-cockpit --all-targets --locked -- -D warnings`
  - `cargo run -p xtask --locked -- genericity`
  - `cargo run -p caster-cockpit --locked -- --frame 160 45` renders without panic against a FixtureRepo-based `caster.toml`.
- **Model:** opus, high. **Estimate:** 3.5 h.

#### I2a. Integration tests, dogfood config, reference docs
- **Owner paths:** `crates/caster/tests/**`, `docs/src/reference/**`, `caster.toml` (dogfood), `fixtures/claude-code-facts.toml`, `build/I2a/**`. Tests and docs only: I2a never edits crate sources or hooks.
- **Depends:** all of waves 1 and 2; runs alongside I1a and I1b.
- **Sections:** A§7.14 (provider wiring), A§17 (scenario "a day in the project", parity tests), A§19 (generated reference), A§20 (merge the facts files).
- **Work:**
  - the scenario test of A§17, steps 1 to 14, driving the built `caster` binary through `assert_cmd` and hook stdin fixtures, with the real `FlowGate`;
  - CLI/MCP parity tests generated from `caster::registry()`;
  - the `--json`-everywhere test;
  - a spawned-hook latency test that measures p95 over 200 invocations of the built binary, asserting the budgets of A§10.4;
  - `cargo xtask reference` output committed;
  - `caster.toml` for the caster repository itself;
  - `fixtures/claude-code-facts.toml` merged from the slices' files;
  - a list of seams found, in `build/I2a/seams.md`.
- **Acceptance:**
  - `cargo build -p caster -p caster-testkit --bins --locked`, then `CI=true cargo test -p caster --locked` (scenario, parity and latency tests may be `#[ignore = "I2b"]` only where a seam blocks them, each listed in `seams.md`)
  - `cargo run -p xtask --locked -- reference --check`
- **Model:** opus, high. **Estimate:** 3 h.

#### I2b. Seams, dogfooding and the release candidate
- **Owner paths:** the whole tree, alone. Manifests only for a change the orchestrator approves.
- **Depends:** I1b and I2a.
- **Sections:** A§17, A§18, A§20 (apply fallbacks where facts failed).
- **Work:**
  - fix the seams in `build/I2a/seams.md`;
  - un-ignore every `#[ignore = "<SLICE>"]` test, including A1's real-guard smoke;
  - make `cargo xtask stubs` report zero `todo!`;
  - make `cargo xtask check` fully green: rules mapped to tests, budgets, manifests, capabilities, genericity, hooks-json;
  - prune unused dependencies with `cargo machete`;
  - replace the bootstrap hook with `caster gate install` output (dogfood);
  - real local runs (`cargo xtask real`), only with the owner's go, recorded as "local only".
- **Acceptance:**
  - `cargo build --workspace --locked`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint`, with no ignored tests except `real_*`
  - `cargo build -p caster-guard --release --locked` on its own, then `cargo run -p xtask --locked -- guard-scan`
  - `cargo run -p xtask --locked -- check`
  - `cargo machete` reports nothing
  - `cargo fmt --all -- --check`
  - `claude plugin validate . --strict`, if available
  - `cargo install --path crates/caster --locked --root build/I2b/inst`, then `build/I2b/inst/bin/caster doctor --json` in a fresh `init`-ed fixture repo returns `ok`, with only `FCT001` warnings for unverified facts
  - the spawned `caster hook pre-tool-use` p95 is under 50 ms on this machine: `cargo test -p caster --release --locked --test hook_latency`, run with no other build on the machine (`cargo xtask ci --nightly` runs the same test and keeps the trend)
- **Model:** opus, xhigh. **Estimate:** 3.5 h.

### Wave 4: release review

#### R1. Release blind review and fixes
- **Owner paths:** read-only for the reviewers. The fixer's paths are assigned per FIX item by the orchestrator. Work runs sequentially, alone in the tree.
- **Depends:** I2b.
- **Sections:** A§15 (every invariant and its strength), A§6 (contracts), A§19 (docs truth).
- **Work:** three Sonnet reviewers, each blind and given claims only. Each uses `caster review packet` against the release candidate SHA, which dogfoods the tool.
  - **Safety:** each invariant row against its enforcement, strength and tests.
  - **Contracts:** CLI, MCP, schemas, error codes and exit codes against A§6 and A§8.2.
  - **Docs truth:** every command in the README, the methodology and the guides exists and behaves as written.

  Findings are recorded with `caster review record`. The orchestrator records a FIX, NO CHANGE or LATER decision for each one. An Opus fixer applies the FIX items after checking each claim against the code. The wave-exit check is then run again. LATER items go to CHANGELOG "Known gaps".
- **Acceptance:**
  - `caster review check --all` exits 0
  - the I2b acceptance list is green again
  - `cargo run -p xtask --locked -- check`
- **Model:** sonnet (reviewers) and opus, medium (fixer). **Estimate:** 3 h.

### Wave 5: the desktop app (owner, 2026-11-15)

The owner's desktop app is designed in `docs/design/app.md`. Its slices, D1a to D6 and the conditional D7, are written in this section's format in **app.md §7**, which is their single source: owner paths, dependencies, sections, work, acceptance, model and estimate live there only, and app.md §7 adds three rules to §1 here (the app crate's own `Cargo.toml` and `Cargo.lock`, Node for the app slices, and who regenerates the app's generated types after a contract change).

| Slice | Title |
|---|---|
| D1a | App crate and the Projects screen: read-only status of every project |
| D1b | Live updates, smoke, CI and the app's rules |
| D2 | Read screens: Needs you, Work map, Budget, Decisions and queue; app screenshots |
| D3 | Owner surface in the core crates |
| D4 | Text hand-off helpers and the conversation feed in caster-claude |
| D5a | Owner acts from the app |
| D5b | The Session screen |
| D6 | Tray, notifications, packaging and the guide |
| D7 | Send with Enter after the confirm (only if the owner answers app.md Q-A2 yes) |

D1a and D3 start together; the app slices run one at a time in their crate. Dependencies, estimates and the critical path are in app.md §7.

### Wave 6: everything from the screen (owner, 2026-11-19)

The owner asked to do everything from the screen. Wave 6 lets the app take the owner from an empty folder to a running orchestrator: it adopts a folder, sets it up on the machine, checks it, adds a secondary executor and starts the orchestrator. Each step runs the `caster` CLI with fixed arguments after a native confirm; the orchestrator is started by a visible terminal running `caster up`. The app still never launches lanes, merges, pushes, reviews or edits code. The slices are written in this section's format in **app.md §10.13**, their single source; app.md §7's three rules apply to them. All three own the app crate, so they run one at a time, about 11.5 agent hours in all.

| Slice | Title |
|---|---|
| D8a | Adopt from the app: folder picker, init and setup plans, checks |
| D8b | Start the orchestrator from the app, and fix checks |
| D8c | Executors from the app: allow, configure, clone, install, log in, smoke |

D8a follows D6b; D8b follows D8a, and D8c follows D8b. Dependencies, estimates and acceptance are in app.md §10.13.

## 4. Where cockpit's 77 tests go

B0a captures the names. Each slice that ports code ports its tests under the same function names. I1a deletes cockpit's duplicates. I1a's acceptance proves every name exists exactly once, none is ignored, and at least 77 match.

| Moves to | Slice | Tests |
|---|---|---|
| core | F1 | `limits` (4), and the grammar parts of `work` |
| io | F2 | `git` (2), `sources/mod` (2), the cache and history parts of `quota` |
| formats | F3 | `sources/questions` (1), `derive/questions` (5) |
| claude | F5 | `agents` (3), `jobs` (1), `orchestrator` (4), Claude quota parse |
| exec | A1 | `kimi_runs` (1), Kimi quota parse |
| state | A2 | `pipeline` (5), `studies` (3) |

cockpit keeps `ui/*` (21), `derive/mod` (4), `asks` (6, under `legacy-prose`), `report` (1), `config` (2, rewritten against the legacy fixture in I1b) and the cockpit-specific `work` tests.

## 5. Left out of v0.1

These items are deliberate omissions, recorded in CHANGELOG "Not in 0.1":
- a Codex plugin manifest;
- translated docs;
- a public docs site;
- signed or attested releases (`cargo xtask dist` writes SHA-256 sums only; nothing is published);
- generated release notes (CHANGELOG.md is the release record);
- skill evals in `cargo xtask ci` (they run locally through `claude plugin eval`, by hand, because they need Claude credentials);
- real-provider runs in `cargo xtask ci`;
- an `caster` HTTP or daemon mode;
- an `caster update` command (re-running `setup` upgrades);
- scrubbing the primary's files from an executor clone's history (the sparse checkout hides them from the tree only).
