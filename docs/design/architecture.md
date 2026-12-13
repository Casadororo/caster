# caster architecture

> **Naming (owner, 2026-11-01), overrides anything below.** The toolkit is **caster** (private repo Casadororo/caster). The owner's TUI is the **cockpit**: package `caster-cockpit` in `crates/caster-cockpit`, binary `caster-cockpit`, launched as `caster cockpit [args]` (the `caster` binary execs `caster-cockpit` found next to its own executable, then on PATH; `xtask install` installs both). Where this document says `cockpit` as a crate, package or binary name, read `caster-cockpit`. Names stay generic: no bee, hive or origin-project metaphors anywhere; the adopting project's process folder is `docs/process/`.

> **Hosted CI and distribution (owner, 2026-11-15), overrides anything below.** GitHub Actions is not available to this repository. Every check runs locally: the pre-commit gate on each commit and `cargo xtask ci` before a push or a release; release binaries come from `cargo xtask dist`. The repository is private and caster is distributed from source; it is never published.

> **Secondary executors removed (owner, 2026-11-20), overrides anything below.** caster 0.2 has no secondary executors, `caster-exec` or `caster-guard` (docs/design/engine.md §11). §7.6's guard, §7.8, §11's guard and §12 are history.

> **The orchestrator session is removed in 0.2 (engine.md §11): `caster up`, its registration and the merger are history below.**

Status: the design for v0.1, dated 2026-11-01, revised the same day after the design review. It replaces the two proposals and the four reader reports. `docs/design/build-plan.md` cites this document by section number, so section numbers must not change; new material is added as new subsections or paragraphs, never by renumbering. Where a section says **verify**, the fact must be confirmed against the current Claude Code before it is relied on; §20 lists each one with its method and its fallback.

## 1. Positioning

caster has two parts: a **methodology** for running a software project with a team of AI agents, and the **tools** that make that methodology executable and enforce it. The team has these members:

- an **owner** (a human) who decides scope, gates and sign-offs;
- one **orchestrator**, a Claude Code background session that decides and delegates;
- **lanes**, Agent subagents in git worktrees, each building one slice;
- **blind reviewers**, which check claims and never see opinions;
- one **merger** at a time, integrating into one integration branch;
- optional **secondary executors** (Kimi Code today, Codex CLI, any CLI agent), each running unattended in a sandboxed clone.

**What ships.**

- The methodology in `methodology/`, which is the heart of the project.
- Three global Rust binaries:
  - `caster`: the CLI, the MCP server (`caster mcp serve`) and the hook handler (`caster hook <event>`);
  - `caster-guard`: the policy guard copied into each executor home;
  - `cockpit`: the owner's cockpit TUI.
- A Claude Code plugin (skills, subagents, hooks, MCP registration). It is embedded in the `caster` binary and also offered through a marketplace manifest in the private repository.
- Templates for `caster init`.
- JSON Schemas for every machine output.

**Audience.** An owner or small team already using Claude Code who wants 3 to 8 agents working in parallel on a real repository without losing control of scope, quality or spend.

**Design rules.**

- **D1. The methodology is the product.** Each rule in `methodology/rules.toml` names how it is enforced (hook, CLI refusal, git hook, sandbox, or discipline only) and which tests prove it.
- **D2. Agents are the primary users.** A feature earns its place by doing at least one of three things:
  - removing orchestrator turns;
  - shrinking orchestrator context;
  - preventing an expensive failure: an untested hand-off, a forked agent, a lost report, a skipped gate, or a lane launched into an exhausted window.
- **D3. One operation registry.** The CLI tree, the MCP tools, the JSON Schemas, the reference docs and the CLI/MCP parity tests are all generated from it (§7.2).
- **D4. State is derived from evidence.** The evidence is git subjects and trailers, the append-only ledger, and review records. Nothing is narrated, nothing is kept by hand, and nothing parses the orchestrator's prose.
- **D5. Owner authority has provenance.** An owner act (hold, go, sign-off, answer) is recorded only from one of three sources: the owner's own typed prompt, a TTY, or a cockpit key. A model cannot produce one (§10.5).
- **D6. Generic.**
  - It works with any repository, language and build system.
  - The gate is a command.
  - IDs, subjects and paths are patterns with defaults.
  - Executors are adapters.
  - Claude Code specifics live only in `caster-claude`, the hooks and the plugin.
- **D7. Nothing executable is vendored into a project.** A project receives plain files only: config, docs, and POSIX git hooks that run without caster installed.
- **D8. Tools never initiate contact.** They send no notifications, no messages, no keypresses and no Enter. MCP is pull-only. Hooks answer only their own session's events.

**Non-goals.** caster is not an agent runtime (Claude Code is), not CI, not a ticket tracker, and not a sandbox. Its isolation is layered and documented, not absolute.

**Against the quality bar (rea).** caster adopts rea's product habits:

- approval-gated, idempotent setup;
- a typed error contract with remediations;
- a router skill whose `references/` load on demand;
- compact schema profiles and tool families;
- a verification trail;
- layered gates.

It goes past rea wherever rea relies on prose:

- rules are machine-checked and mapped to tests;
- owner acts carry provenance;
- setup is a journaled transaction with `rollback`;
- one registry generates the CLI, the MCP surface, the schemas and the docs;
- the orchestrator's context and spend are product metrics with budgets checked on every commit;
- recovery after a usage cut is designed in;
- executor isolation is built into the structure: a guard binary with no Claude code, a scrubbed environment, and a leak lint.

## 2. Repository layout and crate graph

```
caster/
  Cargo.toml  Cargo.lock  rust-toolchain.toml  deny.toml  .gitattributes
  README.md  AGENTS.md  CLAUDE.md  SECURITY.md  CONTRIBUTING.md  CHANGELOG.md  caster.toml
  methodology/            the method: 00..17 chapters, case-study.md, rules.toml
  crates/
    caster-contracts/     shared data types, Secret, schemas source (serde + schemars)
    caster-op/            Op trait, Registry, Ctx, provider traits, DoctorCheck, env facts, capabilities
    caster-core/          config load/scope/trust, IdGrammar, conventions, locale, economy, owner/hold derivation
    caster-io/            process runner, gitx, fsx (atomic, Txn, managed blocks, JSON merge), ledger, quota cache
    caster-formats/       briefs, reviews, lane reports, questions, decisions, STATUS, queue, plan, secret lint
    caster-policy/        pure guard engine: sh/PowerShell lexer, git argv model, path normalizer, rules
    caster-guard/         bin `caster-guard` (links caster-policy without its `primary` feature)
    caster-claude/        the ONLY crate that reads Claude Code data or spawns `claude`; measure.* ops
    caster-exec/          Executor trait, kimi/codex/generic adapters; executor.* ops, `run`, EXE doctor checks
    caster-state/         stage derivation, status/StatusCard, next, budget, recover, owner ops; implements CharterPath
    caster-flow/          brief, lane, gate, accept, workflow render ops; implements GateRunner
    caster-merge/         review, merge, push ops (gate and acceptance through the injected GateRunner)
    caster-adopt/         init, setup, uninstall, rollback, up, specialist hire (slices through the injected CharterPath)
    caster-doctor/        doctor (every family except EXE), config, schema, report, version
    caster-hooks/         Claude Code hook handlers
    caster-cli/           lib: CLI adapter generated from the Registry (clap), envelope, exit codes
    caster-mcp/           lib: MCP stdio server generated from the Registry
    caster-templates/     embedded templates/ + minijinja rendering
    caster-testkit/       dev-only: FixtureRepo, canary vendor server, fake-exec bin
    caster/               lib (registry() + context()) and bin `caster`
    cockpit/               bin `caster-cockpit`
    caster-engine/        lib and bin `caster-engine`: the engine's loop, step store, mechanical steps and
                          `claude -p` agent steps (docs/design/engine.md); started detached by `caster engine start`
    caster-app/           bin `caster-app`, the desktop app (Tauri 2): a cargo workspace of its own, outside the
                          root one (docs/design/app.md §3.1)
  app/                    the desktop app's frontend (Svelte 5, Vite, TypeScript)
  xtask/                  codegen and checks (schemas, manifests, rules, budgets, reference docs)
  plugin/                 Claude Code plugin root (§10)
  .claude-plugin/marketplace.json
  templates/              scaffolding sources (§16)
  schemas/v1/             generated JSON Schemas, committed, drift-checked
  docs/                   mdBook site; docs/design/ holds this file and the build plan
  evals/                  skill trigger evals, MCP token budgets
  fixtures/               policy cases, hook stdin samples, transcripts, legacy configs, cockpit-tests.txt,
                          genericity.sha256 (hashed denylist, §18)
  scripts/                install.ps1, install.sh (from a clone, from build/dist with sha256 verify, or from the
                          private remote), readme-quickstart.sh
  .github/                issue forms, PR template, CODEOWNERS, dependabot (no workflows: there is no hosted CI)
```

**Crate tiers.** Dependencies only point down.

| Tier | Crates | May depend on |
|---|---|---|
| 0 | contracts, policy | serde-level libraries only (policy depends on nothing caster) |
| 1 | op | contracts, policy (for the `PolicySource` trait's types) |
| 2 | core, io, formats, templates, testkit, claude, guard | tiers 0 and 1 (claude: contracts and op; guard: policy) |
| 3 | exec, state, flow, merge, adopt, doctor, hooks, cli, mcp | tiers 0 to 2 (cli and mcp: contracts and op only); never another tier-3 crate |
| 4 | caster (lib and bin), cockpit, xtask | anything below |
| 4 | caster-engine (lib and bin) | anything below, including the `caster` lib, like the cockpit |
| 4 | caster-app (the desktop app, outside the root workspace) | anything below, including the `caster` lib, like the cockpit |

**The desktop app** (`crates/caster-app`, docs/design/app.md) is tier 4 but not a member of the root workspace: the root `Cargo.toml` excludes it, and it has its own `[workspace]`, `Cargo.lock` (seeded from the root lock, with every shared pin kept: `app_lock_matches_root_pins`) and `deny.toml`. Tauri runs on tokio, which the root workspace forbids; keeping the app outside keeps the root lock tokio-free and keeps the commit gate and `cargo test --workspace` from compiling Tauri. The app's `deny.toml` allows tokio only below Tauri's crates. `xtask capabilities` checks the app as an extra member: the tier rules and CAP006 as for every crate, and CAP011 confines each sensitive API to one file (process spawns to `src/version.rs`, `WebviewWindowBuilder` to `src/window.rs`, data locations to `src/paths.rs`, the clipboard and `open_terminal` to `src/send.rs`, notifications to `src/notify.rs`, no `unsafe`). Its checks run in `cargo xtask app check` and in the `app-*` steps of `cargo xtask ci`.

Tier-3 crates never depend on each other. Where one needs another's behaviour, the dependency is a trait in `caster-op` that the `caster` lib wires at startup (`GateRunner`, `PolicySource`, `CharterPath`, `DoctorCheck`, the card and cost functions of the hooks). This is what lets every tier-3 crate be built in parallel.

**Feature unification.** Cargo unifies a crate's features across every package built in the same invocation. The guard needs `caster-policy` without its `primary` feature, so the guard is always built in its own invocation (`cargo build -p caster-guard --release`, and a separate `cargo install … caster-guard`); `xtask dist`, `xtask guard-scan`, `xtask install` and the install scripts do so.

**Capability rules**, checked by `cargo xtask check` and cargo-deny:

- `ureq` (network) is a dependency only of `caster-claude` and `caster-exec`, enforced with a cargo-deny `wrappers` rule. Until the cockpit port (build plan I1a) removes cockpit's own network code, `cockpit` is listed as a temporary wrapper; I1a deletes that line.
- **HTTP clients** in both crates are https-only, follow no redirects (`max_redirects = 0`), and never forward an auth header. Each provider pins its hosts in code: Claude to `api.anthropic.com`, each executor adapter to the hosts its vendor documents. Config may choose among the pinned hosts by key, never supply a host. A local test endpoint exists only behind the non-default cargo feature `canary-endpoint`, which release builds never enable; `cargo xtask guard-scan` checks that the release `caster` binary lacks the feature's marker string (run by `cargo xtask ci`, and by `cargo xtask dist` on the binary it ships).
- Only `caster-claude` **reads** Claude Code data (files under the Claude home, credentials, transcripts, the output of the `claude` CLI) or **spawns** `claude` (including `claude plugin …` and `claude --bg`). Other crates reach Claude Code only through the provider traits of §7.2: `SessionSource`, `TranscriptSource`, `QuotaSource`, `PluginSource` and `SessionLauncher`. xtask greps every other crate for reads of the Claude home and for spawns of `claude`.
  - Other crates may **name** Claude paths and commands only in order to deny them. Today that is the PolicySpec builders in caster-hooks.
  - The Claude home path reaches them as a fact: `Ctx.claude_home`, resolved by the `caster` lib through caster-claude.
  - `caster-hooks` receives transcript paths from hook stdin and hands them to an injected caster-claude parser.
- `caster-claude` depends on contracts and op only. It does not depend on io: it has its own small process helper (no console window) and its own pinned HTTP client.
- **Environment reads.** Edition 2024 makes `std::env::set_var` unsafe, and the workspace forbids `unsafe_code`, so tests cannot set the process environment. Every environment read therefore goes through `EnvFacts` (§7.2), which the `caster` lib captures once; tests construct `EnvFacts` directly. xtask fails on `std::env::var` or `std::env::vars` outside `caster`, `caster-op` (`EnvFacts::detect`), `caster-guard`'s `main`, `xtask` and `caster-testkit`.
- `caster-policy` has no built-in Claude literals. Every list of paths and commands to deny is `PolicySpec` data. The crate has a default feature `primary` that compiles the non-executor actors and the rule texts; `caster-guard` depends on it with `default-features = false`, so the guard carries only the executor rules and neutral messages.
- `caster-guard`'s release binary must not contain, case-insensitively, any of `claude`, `anthropic`, `opus`, `sonnet`, `haiku`, `orchestrat`, `caster-ops`, `projects/` or `credentials`. `cargo xtask guard-scan` checks this (run by `cargo xtask ci`, and by `cargo xtask dist` on the guard it ships), and shares its term list with the leak lint (§12.4). The guard is built with `--remap-path-prefix` so that dependency source paths in panic strings cannot trip the scan.
- `ratatui`, `portable-pty` and `vt100` are used only by cockpit.
- There is no async runtime anywhere: no tokio, sync I/O only, so every invocation starts in milliseconds.
- Crates that embed files with `include_dir` (`caster-templates`, `caster-adopt`) have a `build.rs` that prints `cargo:rerun-if-changed` for the embedded directory, so a change under `plugin/` or `templates/` always rebuilds them.

**Install.** caster is distributed from source only (owner note above). Any of these:

- `scripts/install.{ps1,sh}` from a clone: `cargo install --path crates/<package> --locked` for `caster` and `caster-cockpit`, then `caster-guard` on its own (feature unification, above), built with the guard-scan path remapping. `cargo xtask install` does the same.
- `scripts/install.{ps1,sh}` with `--dist build/dist` (`-Dist`): the binaries `cargo xtask dist` wrote, checked against its `sha256sums.txt`.
- `scripts/install.{ps1,sh}` with `--git <URL>` (`-Git`), or `cargo install --git <URL> --locked caster caster-cockpit` and then `caster-guard` on its own. The repository is private, so this sets `CARGO_NET_GIT_FETCH_WITH_CLI=true` and git fetches with the user's own credentials.

MSRV is `rust-version = "1.95"` (edition 2024 with let-chains). The design minimum was 1.88; it was raised to 1.95 because the cockpit's pinned `sysinfo` 0.40.1 declares `rust-version = "1.95"` (every other dependency builds on 1.88), and CHANGELOG records why. If a dependency needs a newer compiler again, it is raised the same way. `rust-toolchain.toml` pins an exact stable release (the bootstrap records the current one), so a new stable with new lints cannot break `-D warnings`; `cargo xtask ci` builds and tests on the MSRV in its own target dir when that toolchain is installed, and says it skipped them otherwise. Raising the pinned toolchain is an ordinary reviewed change.

**Line endings.** `.gitattributes` holds `* text=auto eol=lf`, `*.sh text eol=lf`, `*.snap text eol=lf`, `.caster/hooks/* text eol=lf`, and `binary` for image and archive types. Hook scripts, insta snapshots, `include_dir` templates and fixture SHAs are therefore identical on every OS.

## 3. Concepts and conventions

### 3.1 Roles

| Role | Runs as | Default model / effort | May | May not |
|---|---|---|---|---|
| owner | human (TTY, own prompts, cockpit) | n/a | everything; only source of hold, go, sign-off, answers | n/a |
| orchestrator | main session, `claude --bg` | opus / high | decide, brief (through brief-writer), launch, record decisions, ask, push through `caster push`, run `caster run` in the background | read diffs, docs or logs in bulk; write code; make owner acts; raw `git push` |
| lane | `caster:lane`, worktree | opus / high | edit inside its worktree, commit through the gate | push, edit STATUS, DECISIONS or protected paths (§4.1 `[guard]`), run background commands, leave its worktree |
| reviewer | `caster:reviewer` | sonnet | read the code, run allowlisted read-only commands and the configured test commands (§11) | write files outside its scratch dir, git writes, read other reviews or decisions |
| fixer | `caster:fixer` | opus / medium | verify each FIX finding against the code, then fix it | push, edit protected paths |
| brief-writer | `caster:brief-writer` | sonnet | write under `paths.briefs` | other writes |
| merger | `caster:merger` | sonnet (escalates to opus on conflict) | `merge stage` / `finish`, edits inside the integration worktree only | push, writes outside the integration worktree |
| scribe | `caster:scribe` | haiku | queue notes, STATUS wording, owner summaries | code edits |
| digest | `caster:digest` | haiku | read one log, doc or diff; return 10 lines or fewer with `file:line` | writes |
| planner | `caster:planner`, an engine plan step only (engine §3.2) | sonnet | read the project; return the first milestone's slices as JSON, which the engine checks and adds | writes, read reviews, decisions or ops |
| decider | `caster:decider`, an engine decide step only (engine §3.2) | sonnet | read the review's findings and the lane's code; return one decision per open finding as JSON, which the engine records | writes; read reviews, decisions or ops with its tools (the findings come in its prompt) |
| executor | secondary CLI in its clone | per adapter | edit and commit in its clone | push, leave its clone, reach the primary |

The models are configured in `[roles]` (§4.1). The table shows defaults.

### 3.2 Slices and IDs

A **slice** is about 3 to 4 hours of agent work, with one goal and a numeric acceptance. Its ID keys everything: the brief, the branch, commits, the review, the ledger and the STATUS line.

**ID grammar.** Defining it structurally lets one description compile to both a Rust regex and the POSIX ERE that `git log -E --grep` needs. Ad-hoc regexes cannot guarantee that the two agree.

```toml
[ids]
track = "[A-Z]+[0-9]+"        # restricted pattern subset (below)
step = "[A-Z][A-Z0-9]*"
separator = "-"                # must be non-empty
step_required = false          # G2-S1, G3-E2B, and also D1, W4
review_key = "{id|lower}"      # file key; also {track}, {step}, {step|lower}
```

**The subset** allowed in `track` and `step`:

- allowed: literals, `[...]` classes with ranges, `( | )` groups, and the quantifiers `? * + {m} {m,n}`;
- rejected: `\d`, `\w`, `(?`, anchors, backreferences and lookaround. Loading such a pattern fails with error `CONFIG_INVALID`, pointing to `ids.track`.
- `separator` must be non-empty; an empty one would make track and step ambiguous (`CONFIG_INVALID`).

**Compilation.**

- Rust: `^(?<track>T)(?:S(?<step>P))?$` for whole tokens. `find_all` uses token boundaries `(?:^|[^A-Za-z0-9])`.
- ERE: `(^|[^A-Za-z0-9])T(S(P))?([^A-Za-z0-9]|$)`. Ranges are kept ASCII-only, and `gitx` runs every git command with `LC_ALL=C`, so locale collation cannot make `[A-Z]` match lowercase letters.
- A property test generates IDs from the grammar and asserts that both compiled forms accept them, using real `git log --grep` in a fixture repo as the oracle.

**Known IDs only.** The default grammar also matches ordinary tokens such as `UTF8`, `SHA256`, `HTTP2` or `ES6`. Grammar matching therefore only proposes **candidates**. An ID exists only if it is in the known set (`ids::Ids`): the plan, a brief file name, an `Caster-Slice` or `Caster-Plan` trailer, or a ledger event. Every consumer goes through `Ids::find_known`, so free text never creates a slice. The cockpit rule also applies everywhere: a short ID shared by two slices names neither. On Windows and macOS, two known IDs whose `review_key` differs only by case produce warning `W_ID_CASE_COLLISION`.

**Planned slices** live in `paths.plan` (TOML, §6.6). A legacy fallback reads study commits (`slices W3-W11`) behind `ids.legacy_studies = true`.

### 3.3 Stages

Stage is derived. The highest stage with evidence wins.

| Stage | Evidence (first match) |
|---|---|
| `planned` | ID in `plan.toml`; or `Caster-Plan: <ID>` trailer; or legacy study commit |
| `briefed` | `<paths.briefs>/<ID>.md` on the integration branch; or a commit with `Caster-Stage: brief` naming the ID |
| `building` | ledger `lane.started` for the ID with no `lane.reported`; or a lane-branch commit `Caster-Stage: lane` not yet merged; or a running executor run |
| `built` | ledger `lane.reported` (accepted yes/partly); or a lane commit plus a gate record; or an executor run summary with a fetched ref |
| `reviewed` | `<ops>/reviews/<key>.json` whose `sha` is a lane commit of the ID |
| `merged` | a commit on the integration branch with `Caster-Stage: merge` and `Caster-Slice: <ID>`, or (fallback) a subject matching `commits.merge` |
| `pushed` | that merge commit is reachable from `<remote>/<integration_branch>` |
| `signed_off` | ledger `owner.act` signoff for a gate whose `covers` matches the ID |

**Flags** shown next to the stage:

- `held`: a hold is active and the slice has not started;
- `rejected`: report `accepted: no`;
- `diagnose`: rejected, with a diagnosis slice planned;
- `stalled`: building, with a transcript idle longer than `lane.stall_min`;
- `cut`: ledger `cut` with no report since;
- `undecided`: the review has findings without a decision;
- `stale_review`: the lane branch HEAD moved after the review's `sha`, so the review no longer covers the work; `next` proposes a new review instead of a merge;
- `gate_missing`: a lane commit without a gate record;
- `run_dead`: an executor run lock whose process is gone, with no summary written (§12.3).

`caster slice explain <ID>` prints the evidence chain behind the stage.

### 3.4 Commits, trailers and branches

**Subjects** are templates for humans. **Trailers** are for machines. A subject is parsed only when the trailers are missing, for example on commits made by hand or before adoption.

| Kind | Default subject | Trailers caster writes |
|---|---|---|
| brief | `Brief {ids}: {summary}` | `Caster-Slice: <ID>` (repeated), `Caster-Stage: brief` |
| lane | `{id}: {summary}` | `Caster-Slice`, `Caster-Stage: lane` |
| merge | `{id} merged ({executor} {sha7}): {summary}` | `Caster-Slice`, `Caster-Stage: merge`, `Caster-Source: <sha>`, `Caster-Executor: <name>` |
| plan | `Plan {track}: {summary}` | `Caster-Plan: <ID>` (repeated) |
| owner | `Owner {date}: {summary}` | `Caster-Stage: owner` |

**Template placeholders:** `{id}`, `{ids}` (joined by `, `), `{summary}`, `{executor}`, `{sha7}`, `{date}`, `{track}`.

The templates compile into parse regexes, with each placeholder becoming a capture. `{ids}` captures a list of IDs.

`commits.legacy_direct = true` (the default) makes a bare `<ID>: ...` commit on the integration branch count as merged. This is the old behaviour.

**Branches.**

- Lane branches are recognised by `git.lane_branch_globs`. Each glob carries a kind, from the Claude Code defaults:
  - `worktree-agent-*` is an `agent` lane;
  - `worktree-wf_*` is a `workflow` lane;
  - `lane/*`, the engine's lanes (engine.md §3.1), is an `agent` lane.
- Executor branches are `<executor>/<ID>` in the executor's clone. They are fetched into the primary as `refs/caster/<executor>/<ID>`.

### 3.5 Files in the project

These are the defaults. All are configurable in `[paths]`.

```
caster.toml                      project process facts (§4.1)
AGENTS.md  CLAUDE.md             agent contract; CLAUDE.md = "@AGENTS.md" + caster block
.caster/hooks/pre-commit         POSIX sh gate (verify baked in, §8.3)
.caster/hooks/pre-push           remote / fast-forward guard
.caster/hooks/<name>.d/          chained hooks of a previous hook manager (§16)
.caster/hooks/post-checkout ...  LFS delegates, generated only when the repo uses Git LFS (§16)
docs/process/briefs/<ID>.md         briefs
docs/process/plan.toml              planned slices
docs/process/STATUS.md              one line per merge
docs/process/DECISIONS.md           append-only owner decisions
docs/process/reviews/<key>.md       rendered review, committed at merge (review.commit_rendered)
docs/process/methodology.md         the project's adaptation of the method
docs/process/pipeline_log.md        measurements: finding -> number -> lesson
build/<ID>/                      lane scratch (gitignored)
```

## 4. Configuration

There are two files, kept strictly apart:

- **Project process facts** live in the committed `caster.toml`. The owner decides them.
- **Machine and user facts** live in the user config.

The loader rejects a key placed in the wrong file with `CONFIG_SCOPE`, and the error names the file that owns the key. `caster config explain <key>` prints the owning file, the default and the documentation. Both files carry `schema = 1`, except a `caster.toml` with a specialist or a `[proof]` value other than its default, which must say `schema = 2` (CFG003 otherwise), so a caster that reads only schema 1 refuses it instead of dropping those tables and their protection (docs/design/specialists.md §9.1). A newer schema fails with `CONFIG_SCHEMA_NEWER`, and `caster config migrate --plan` previews the change: it raises a file to the schema it needs, never lower.

### 4.1 `caster.toml` (repository root, committed, found by walking up from cwd)

The minimal valid file is `schema = 1`, `[project] id`, and `[gate] verify`. Every other key below shows its default. An empty `gate.verify` (the `generic` preset's value) still loads, with a `CFG001` warning, so `status` and `config validate` work right after `init`; the gate refuses every commit until it is set, and the generated pre-commit hook does too.

```toml
schema = 1

[project]
id = "acme-api"                  # key into the ops dir and user config; set by init (repo dir slug)
name = "Acme API"
owner_language = "en"            # locale preset: en | pt-BR | custom [questions] markers
milestone = ""

[git]
remote = "origin"                # the only push target
remote_url = ''                  # optional regex the remote URL must match
require_private = "verify"       # verify | attest | false: how push knows the origin is private (§8.3)
integration_branch = "main"
integration_worktree = ""        # "" = main checkout
protected = ["main", "release/*"]
push_refs = ["main"]
hooks_path = ".caster/hooks"
hooks_chain = []                 # previous hook dirs found by init, run after caster's hooks (§16)
lane_branch_globs = [{ glob = "worktree-agent-*", kind = "agent" }, { glob = "worktree-wf_*", kind = "workflow" },
  { glob = "lane/*", kind = "agent" }]

[guard]
# Paths no lane, fixer or executor may change; a lane commit touching one
# is refused at merge (PROTECTED_PATH_TOUCHED) unless the owner allows it.
protected_paths = ["caster.toml", ".caster/**", ".claude/settings*.json", ".claude-plugin/**",
  ".github/workflows/**", ".gitattributes", ".gitmodules", "AGENTS.md", "CLAUDE.md",
  "{paths.briefs}/**", "{paths.plan}", "{paths.status}", "{paths.decisions}", "{paths.reviews}/**",
  "specialists/*/canon/**", "specialists/*/proof/**", "tools/proof/**"]
# Whatever this list says, each [specialists.<id>]'s canon/** and proof/** and every
# [proof] instrument_paths glob are protected too (docs/design/specialists.md §3.1).

[ids]                            # §3.2
track = "[A-Z]+[0-9]+"
step = "[A-Z][A-Z0-9]*"
separator = "-"
step_required = false
review_key = "{id|lower}"
legacy_studies = false

[commits]                        # §3.4
brief = "Brief {ids}: {summary}"
lane = "{id}: {summary}"
merge = "{id} merged ({executor} {sha7}): {summary}"
plan = "Plan {track}: {summary}"
owner = "Owner {date}: {summary}"
legacy_direct = true

[paths]                          # "@ops/" prefix = durable ops dir (§5)
briefs = "docs/process/briefs"
plan = "docs/process/plan.toml"
status = "docs/process/STATUS.md"
decisions = "docs/process/DECISIONS.md"
reviews = "docs/process/reviews"
methodology = "docs/process/methodology.md"
pipeline_log = "docs/process/pipeline_log.md"
questions = "@ops/questions.md"
scratch = "build/{id}"

[gate]
verify = "cargo test --workspace"          # any shell command, run by sh (preset value)
fast = "cargo fmt --check"                 # docs-only path; "" disables
fast_paths = ["**/*.md", "docs/**"]
timeout_min = 30
detach_after_min = 8                       # lanes use `gate run --detach` + `gate wait` above this

[lane]
setup = []                                 # commands for a fresh worktree, timed per step
link_dirs = []                             # immutable, content-addressed caches only: hard-linked file by file
copy_dirs = []                             # caches that are written in place: copied (reflink when possible)
report_max_lines = 10
stall_min = 20
max_parallel = 4

[brief]
max_words = 400
sections = ["Goal", "Inputs", "Behaviours", "Code map", "Acceptance", "Out of scope", "Coordination", "Stop rule", "Effort"]
require_entry_point_test = true

[review]
lenses = ["correctness", "tests", "architecture", "blast radius", "security", "docs/scope"]
scale = 10
max_findings = 12
commit_rendered = true
test_commands = []                         # commands reviewers may run, besides gate.verify and gate.fast

[merge]
regen = ""                                 # run twice; the second run must leave no diff
rerun_acceptance = true

[roles]
orchestrator = { model = "opus", effort = "high" }
lane = { model = "opus", effort = "high" }
fixer = { model = "opus", effort = "medium" }
reviewer = { model = "sonnet" }
brief_writer = { model = "sonnet" }
merger = { model = "sonnet", escalate = "opus" }
scribe = { model = "haiku" }
digest = { model = "haiku" }
planner = { model = "sonnet" }                 # the engine's plan step
decider = { model = "sonnet" }                 # the engine's decide step

[owner]
go_words = []                              # added to the locale's (en: "go")
hold_words = []                            # en: "hold", "pause"
hold_blocks = ["lane", "brief-writer", "executor"]
request_grace_s = 60                       # requests to specialists (docs/design/specialists.md §2)
quote_hold_over = 15
vocative = false
away_after_days = 3

# [[owner_gates]]: none by default; example below

[orchestrator]
context_guard = "deny"                     # deny | warn | off
max_read_lines = 200
snapshot_max_age_min = 10                  # an older snapshot.json is recomputed before a launch check

[engine]                                   # the engine (engine.md §2, §6)
max_agents = 2                             # the most agent steps running at once
worktrees = "../{project}-lanes"           # the lanes' worktrees, relative to the main checkout
claude_auth = "subscription"               # subscription | inherit: whether steps keep ANTHROPIC_API_KEY
cargo_jobs = 2                             # CARGO_BUILD_JOBS of every agent step

[policy]                                   # added to the built-in rules (§11)
deny_bash = []                             # none by default; example below
secret_paths = []                          # extra globs never readable by agents

[executors]                                # executors this project allows (process fact); none by default

[[areas]]                                  # cockpit work map; default: one area
name = "All"
groups = []
```

The defaults above are generic. The following are **examples only**; `init` never writes them unless asked (`init --executor kimi` adds the executor block):

```toml
[[owner_gates]]                            # example
name = "release-1"
covers = ["G3-*"]                          # ID globs

[[policy.deny_bash]]                       # example: a project-specific rule (R-PROJ-*)
pattern = '^\./scripts/load-test\b'
unless = '--quick'
reason = "Load tests run only in a quiet window."

[executors.kimi]                           # example, written by `init --executor kimi`
enabled = true
brief_max_words = 300
forbidden_terms = []                       # added to the leak lint (§12.4)
tools = ["git", "cargo", "rustc"]          # toolchain binaries linked into the executor's PATH shim (§12.2)
hide = []                                  # extra paths hidden from the executor's sparse checkout (§12.2)
```

### 4.2 User config `<config_dir>/caster/config.toml`

Where the file lives:

| Platform | Path |
|---|---|
| Windows | `%APPDATA%\caster\config.toml` |
| Linux | `~/.config/caster/config.toml` |
| macOS | `~/Library/Application Support/caster/config.toml` |

`CASTER_CONFIG=<file>` overrides the location. The file holds locations and measurements. It never holds secrets.

```toml
schema = 1

[claude]
home = ""                        # "" = $CLAUDE_CONFIG_DIR, else ~/.claude
cli = "claude"
plugin_dir = ""                  # "" = none; else every engine step runs with --plugin-dir <it> (engine §4.1)

[ops]
root = ""                        # "" = <data_local_dir>/caster/ops (Windows %LOCALAPPDATA%\caster\ops)

[projects.acme-api]              # example project entry, written by setup
repo = "C:/src/acme-api"         # lets cockpit and doctor find the repo from anywhere
orchestrator = "auto"            # or a job name / short id

[[executors]]                    # example; none by default
name = "kimi"
kind = "kimi"                    # adapter: kimi | codex | generic
project = "acme-api"
clone = "C:/work/acme-exec"      # separate clone; never a worktree of the primary
home = "~/.kimi-code-acme"       # isolated vendor home; caster records the location, never the contents
cli = "kimi"
quota = true
path_extra = []                  # extra directories allowed on the executor's PATH (§12.2)
env_pass = []                    # extra variable names passed through, e.g. RUSTUP_HOME, CARGO_HOME

[budget.claude]
window = "5h"
window_share_of_week = 0.0       # 0 = uncalibrated; set by `budget --calibrate` once measured
measured = ""                    # date of that measurement

[cost_weights.default]           # cost_eq weights relative to input tokens; per model family,
input = 1.0                      # e.g. [cost_weights.opus]; defaults are the list-price ratios
cache_write = 1.25               # at release time and should be checked against current pricing
cache_read = 0.1
output = 5.0

[quota]
claude = true
refresh_secs = 300

[cockpit]
refresh_secs = 5
recent_days = 3
plan_days = 30
```

### 4.3 Discovery and precedence

`Project::discover(cwd)` walks up from `cwd` to the first directory that contains `caster.toml`. That directory is the **root**; inside a lane it is the worktree root. It then resolves the **main root** with `git rev-parse --git-common-dir`.

The ops dir is `<ops.root>/<project.id>/`, so every worktree and the main checkout share it.

Precedence, highest first:

1. CLI flag;
2. environment variable (`CASTER_*`);
3. user `[projects.<id>]` block, for machine facts only;
4. `caster.toml`;
5. preset defaults.

**Trusted config.** A lane can edit or delete the `caster.toml` in its own worktree, so anything that enforces policy never reads that copy. `Project::discover_trusted(cwd)` resolves the main root without spawning git (it follows the worktree's `.git` file to `gitdir`, then `commondir`) and reads the config from there:

| Consumer | Config source |
|---|---|
| hooks (every handler), guard spec building | `<main_root>/caster.toml` (or `integration_worktree` when set) |
| `accept`, `merge stage`, `merge finish`, `gate run` inside the integration worktree | `git show <integration>:caster.toml` at the integration HEAD before the staged change |
| `gate run` and `lane commit` in a lane | the main root's config and the main root's hooks dir |
| read-only ops (`status`, `slice`, `next` …) | the discovered root, as above |

Lanes cannot write the main root (R-PATH-02) or protected paths (R-LANE-04), and the merge refuses lane commits that touch them, so the trusted copy changes only through owner-approved merges.

**Known project, bad config.** A project is **known** when any of these holds: an `caster.toml` exists at the main root or the worktree root, `<git-common-dir>/caster/` exists, or the user config lists the repo under `[projects]`. If a known project's trusted config is missing or invalid, hooks do not allow everything: they run the **universal rules** (R-GIT-01, R-GIT-02, R-PATH-01, R-OWN-01, R-CLAUDE-01, R-LANE-04 with the default protected paths) with built-in defaults (`remote = "origin"`, integration `main`), and return a `systemMessage` "caster config invalid: <code>; universal rules only". Only a repository that is not a known project gets the no-op path.

## 5. Data written by tools, and where

| Location | Writer | Contents |
|---|---|---|
| repo (committed) | init, flow ops, merger | `caster.toml`, AGENTS/CLAUDE.md, `.caster/hooks/*`, `docs/process/**` (briefs, plan, STATUS, DECISIONS, rendered reviews) |
| `<git-common-dir>/caster/` | git hooks, `gate run` | `gate.log` (one line per gate result, §6.6), `gate/<run>.log` (detached gate output) |
| `refs/caster/<executor>/<ID>` | `executor fetch` | executor work fetched into the primary |
| ops dir `<ops.root>/<id>/` | CLI, hooks, MCP writes | `ledger.jsonl`, `sessions.json`, `lanes.json`, `snapshot.json`, `questions.md`, `queue/<date>.md`, `reviews/<key>.json`, `reviews/<key>.packet.json` (packet prompt hash, §10.4), `runs/<executor>/<ID>.{jsonl,summary.json,lock}`, `up-token.json` (one-time, §8.3), `private-origin.json` (§8.3), `txn/<id>/`, `hooks.log` (errors only, never payloads) |
| `<data_local_dir>/caster/` | setup, quota | `marketplace/` (the embedded plugin materialised as a local marketplace, §10.1), `quota/{cache,history}.jsonl` (numbers only), `txn/<id>/` (machine transactions) |
| `<data_local_dir>/caster/app/` (the app data dir; `--data-dir` or `CASTER_APP_DATA` moves it) | the desktop app (§21) | `settings.json` (theme, close to tray, notifications, compose drafts), `window.json` (geometry, last screen and project), `webview2/` (the WebView2 profile, incognito), `app.log` (errors only: op, code, fixed message; rotated at 1 MiB); app.md §3.11. The app's quota tick writes the CLI's quota cache above, and its owner acts and queue notes go to the ops dir through the ops |
| `<data_local_dir>/caster/` (`%LOCALAPPDATA%\caster\`) | the app's per-user NSIS installer, run by the owner (app.md §5.7) | `caster-app.exe`, `uninstall.exe`; a Start menu entry `caster`; its uninstall entry under the user's registry hive. Uninstalling removes those two files and the entries, never recursively, and leaves caster's data in place. The folder is shared with the data above because the Tauri 2 NSIS template has no install-dir setting |
| user config dir | setup, `config` ops | `config.toml` |
| executor home | `executor install` | managed block in the vendor config; `caster/caster-guard[.exe]`; `caster/guard-policy.json`; `caster/bin/` (PATH shim); `user/` (the executor's `HOME`, with a minimal `.gitconfig`) |
| executor clone | the executor | its branch, `build/<ID>/handoff.md`, scratch |

The ops dir lives outside every repository, so an executor clone never contains it, and it survives the end of a Claude Code job.

**Concurrency.**

- Every ops-dir write takes an exclusive advisory lock on `<ops>/.lock` (fs4; LockFileEx on Windows), with a 2 s timeout that fails with `LOCK_TIMEOUT`.
- Ledger appends are single `write` calls of 4 KiB or less.
- JSON state files use atomic replace (write a temp file, then rename).

## 6. Contracts

### 6.1 Envelope

Every command supports `--json`, which prints exactly one envelope on stdout. `--format jsonl` prints one envelope per item, for streaming commands.

```json
{"contract":"caster/1","op":"slice.list","data_contract":"caster.slice.list/1","ok":true,
 "data":{"rows":[]},"warnings":[{"code":"W_STALE_WORKTREE","message":"2 merged worktrees"}],
 "meta":{"version":"0.1.0","project":"acme-api","elapsed_ms":38}}
```

On failure, `ok` is `false`, `data` is absent, and `error` is present:

```json
{"code":"GATE_FAILED","category":"gate","message":"verify failed at step 2 (exit 101)","retryable":false,
 "remediation":{"action":"run","command":"caster gate run --explain"},"recovery":null}
```

### 6.2 Errors and exit codes

`ErrorCode` is one enum. xtask generates the error schema and `docs/src/reference/errors.md` from it.

| Category | Codes |
|---|---|
| usage | `USAGE`, `CONTRACT_UNSUPPORTED` |
| config | `CONFIG_MISSING`, `CONFIG_INVALID`, `CONFIG_SCOPE`, `CONFIG_SCHEMA_NEWER` |
| policy | `POLICY_DENIED`, `CAPABILITY_DENIED`, `SECRET_DETECTED` |
| owner | `OWNER_ONLY`, `OWNER_ANSWER_REQUIRED`, `PROTECTED_PATH_TOUCHED` |
| git | `GIT_FAILED`, `DIRTY_TREE`, `MERGE_CONFLICT`, `NOT_FAST_FORWARD`, `PUSH_REMOTE`, `NOT_PRIVATE` |
| gate | `GATE_FAILED`, `GATE_MISSING`, `GATE_RUNNING`, `REGEN_DIRTY` |
| review | `REVIEW_MISSING`, `REVIEW_UNDECIDED`, `REVIEW_INVALID`, `REVIEW_STALE` |
| flow | `NOT_FOUND`, `BRIEF_LINT`, `BRIEF_LEAK`, `BRIEF_UNCOMMITTED`, `ACCEPTANCE_FAILED`, `HOLD_ACTIVE`, `BUDGET_HOLD`, `RUN_ACTIVE`, `REPORT_INVALID` |
| provider | `PROVIDER_UNAVAILABLE`, `PROVIDER_AUTH`, `EXECUTOR_FAILED` |
| io | `IO`, `TXN_FAILED`, `TXN_CONFLICT`, `LOCK_TIMEOUT` |
| internal | `INTERNAL`, `VERSION_SKEW` |

**Exit codes:**

| Code | Meaning |
|---|---|
| 0 | ok |
| 1 | internal error |
| 2 | usage |
| 3 | refused by policy or capability, including `SECRET_DETECTED` |
| 4 | not found |
| 5 | precondition not met: dirty tree, gate red or missing, hold active, undecided or stale review, uncommitted brief, run already active, acceptance failed, conflict, not fast-forward |
| 6 | owner action required, including `PROTECTED_PATH_TOUCHED` |
| 7 | the provider did not do the work: unavailable (`PROVIDER_UNAVAILABLE`, retryable), refused the credentials (`PROVIDER_AUTH`) or the executor failed (`EXECUTOR_FAILED`); read `retryable` |
| 10 | findings reported: lint, doctor, `review check`, `config validate` |

Each `ErrorCode` maps to exactly one exit code through `ErrorCode::exit_code()`. The exit code follows the meaning and the category the area, so they can differ: `LOCK_TIMEOUT` (io) and `VERSION_SKEW` (internal) are preconditions (5). `BUDGET_HOLD` and `VERSION_SKEW` are hook reason codes: the Agent launch hook denies with `BUDGET_HOLD` and SessionStart reports `VERSION_SKEW`, and hooks exit 0, so no command returns them as an envelope error. Warnings (`W_*`) never change the exit code; `docs/src/reference/errors.md` lists every code (`caster_contracts::WARNING_CODES`).

**Error message rules.** Messages are fixed strings plus non-secret values. HTTP provider errors (the quota readers) are limited to `request failed: timeout|network|error`, `http <n>` and `bad json`. A CLI provider's error (`claude plugin list` failing, for example) names the command and its exit and adds the child's first output line, clipped to 200 characters. Every op error passes the secret redactor before it leaves the registry (`caster_op::set_error_redactor`), so an argument echoed into a message or a child's output line shows `[redacted: <class>]` instead of a secret. `SECRET_DETECTED` names the pattern class (for example `private key`, `bearer token`) and never echoes the matched value.

### 6.3 Versioning

- **The envelope** is `caster/<major>`.
- **Each data contract** has its own major, `caster.<op>/<n>`.
  - Within a major, changes are additive only.
  - A breaking change ships the new major and serves the old one for one minor release, selected with `--contract <n>`.
- **Ledger lines** carry `v`. Readers accept every known version.
- **Release versions.** Crates, `plugin.json` and `marketplace.json` share one SemVer version, which xtask keeps in sync.
- **The plugin and the binary handshake** at SessionStart (§10.4).

### 6.4 Data contract catalog

Each op's output type lives in `caster-contracts`. xtask writes each schema to `schemas/v1/<contract>.json` (draft 2020-12).

The catalog: `init`, `setup`, `uninstall`, `rollback`, `up`, `doctor`, `config.*`, `status` (full), `status.card` (StatusCard), `next`, `slice.list`, `slice.show`, `slice.explain`, `budget`, `quota`, `session.list`, `recover`, `brief.lint`, `brief.show`, `lane.plan`, `lane.report`, `lane.list`, `lane.clean`, `gate.run`, `gate.last`, `accept`, `review.packet`, `review.record`, `review.check`, `review.show`, `merge.plan`, `merge.stage`, `merge.finish`, `push`, `ask.*`, `decision.*`, `owner.*`, `queue.*`, `executor.*`, `run`, `measure.cost`, `measure.timeline`, `measure.context`, `measure.forks`, `workflow.render`.

The exact fields are the Rust types in §7.1. Fields are only ever added (§6.3); recent additions are `slice.new`'s `subject` and `sha` (the plan commit of `slice new --commit`; the subject also under `--plan`) and `executor.install`'s `notes` (what the vendor's hook does not cover, such as Codex's fail-open tool hook). Two contracts are the ones agents read most, so their shapes are fixed here.

**`caster.status.card/1`** (StatusCard, 1.5k tokens or fewer):

```json
{"project":"acme-api","at":"2026-11-01T14:02:11Z",
 "integration":{"branch":"main","head":"4be1c07","ahead":2,"behind":0,"dirty":0},
 "hold":{"active":false,"since":null,"reason":null},
 "running":[{"id":"G2-S3","kind":"agent","agent_id":"a3f9c2e1b07d44a51","age_min":74,"state":"working","stalled":false}],
 "ready":{"brief":["G3-S1"],"launch":["G2-S4"],"review":["G2-S1"],"decide":["G1-S5"],"merge":["G1-S4"],"push":1},
 "owner":{"open_questions":2,"gates_waiting":["milestone-1"],"needs_owner":true},
 "budget":{"window_used_pct":41,"pace":"on","verdict":"go","resets_in_min":132},
 "executors":[{"name":"kimi","running":"G2-S7","window_used_pct":22}],
 "next":[{"rank":1,"kind":"merge","id":"G1-S4","why":"reviewed, 3/3 decided","do":{"agent":"caster:merger","prompt":"Merge G1-S4: caster merge stage G1-S4, apply FIX items, caster merge finish G1-S4."}}],
 "warnings":["2 merged worktrees not cleaned"]}
```

`at` is in whole seconds. `budget.pace` is `on`, `ahead` or `behind`, and empty when there is no quota reading to pace against (`caster budget` gives `null` then).

**`caster.next/1`**: `{verdict, actions:[{rank, kind, id?, why, do:{agent?, prompt?, tool?, args?, cmd?, background?}, est_window_pct?}]}`. It also carries `waiting:[{id, stage, on}]` (omitted when empty): planned or briefed slices whose dependencies have not merged, shown and never acted on; `caster.status/1` carries the same list.

- `kind` is one of `push`, `merge`, `decide`, `review`, `resume`, `relaunch`, `check_stalled`, `check_run`, `launch`, `launch_executor`, `brief`, `ask_owner`.
- `do` is ready to execute: the orchestrator copies `prompt` into the Agent tool, or `args` into the named tool, without composing anything itself. `background: true` (only on `launch_executor`) tells the orchestrator to run `cmd` with the Bash tool's `run_in_background` (§12.3).

**Where the card is shown.** The JSON contract above carries the `do` payloads. The text copy that hooks put into `additionalContext` (§10.4) omits every `do` payload and every imperative sentence: it states facts only ("G1-S4 is ready to merge"). Agents fetch the payloads with `next`.

### 6.5 Ledger (`<ops>/ledger.jsonl`)

One JSON object per line:

```json
{"v":1,"ts":"2026-11-01T14:02:11Z","src":{"hook":"SubagentStop","session_id":"…","agent_id":"a3f9…"},
 "kind":"lane.reported","id":"G1-S2","report":{"sha":"9c1e2d4","accepted":"yes","changed":["src/x.rs"],"numbers":["p95 41 ms"],"deviations":[],"open":[]}}
```

**`src`** is one of:

- `{hook, session_id, agent_id?}`
- `{cli: op, role}`
- `{cockpit: true}`
- `{import: true}`
- `{app: true}` (the desktop app's owner acts, §21)

**`kind`** is one of:

- `session.role`
- `lane.started`, `lane.reported`, `lane.stalled`
- `commit`
- `gate.passed`, `gate.failed`
- `review.recorded`, `finding.decided`
- `acceptance.run`
- `merged`, `pushed`
- `merge.refused`
- `ask.added`, `owner.act`
- `cut`, `recovered`
- `executor.run`
- `cost`
- `txn`

**`owner.act`** carries `{act: hold|go|signoff|answer|claim_orchestrator|allow_protected|attest_private, …, provenance}`, where `provenance` is one of `{user_prompt:{session_id, prompt_sha}}`, `{tty:{user}}` or `{cockpit_key:{}}`. `allow_protected` names a slice and the protected paths it may change (§8.3 `merge stage`), and for a specialist's directory and the instrument paths the refused commit it binds to (`sha`, specialists.md §9.3); `attest_private` names a remote URL (§8.3 `push`).

The desktop app adds the provenance `{app:{}}`, written with `src` `{app: true}`: the owner clicked the act in the app and confirmed it in a native dialog while the app's owner check passed (app.md §4.1, §4.2). Readers accept any provenance kind, so an app act takes effect everywhere at once; a reader built before the variant cannot parse such a line and skips it.

**`merge.refused`** carries `{id, code, paths, sha}`: `merge stage` appends it under the ops lock before it returns `PROTECTED_PATH_TOUCHED`, naming the protected paths the slice changes and the lane head it refused (app.md §3.10, specialists.md §9.3). `owner state` lists, as `protected`, each slice's latest such refusal that no later `allow_protected` act for the slice covers and no later `merged` event ends; the StatusCard's `owner.protected_waiting` names those slices and counts them in `needs_owner`.

**`session.role`** records how a session got its role: `{role, via: up_token|user_prompt|step_token}`, with `step` and `slice` for an engine step (§10.4, docs/design/engine.md §5). It is not an owner act.

The ledger is append-only. Rotation renames it to `ledger.<yyyy-mm>.jsonl` at 64 MiB, and readers read the rotated files too.

### 6.6 File formats

Each format is specified in `docs/src/reference/formats/` and has round-trip tests.

**Brief** (`<ID>.md`):

~~~markdown
# G1-S2: Parse the config file
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
## Inputs            exact pointers: grep targets, path:line ranges, commits to show
## Behaviours
## Code map          path:line - what is there
## Acceptance
```acceptance
run: cargo test -p parser
entry: tests/cli.rs::parses_through_main
bar: p95_ms <= 50
```
## Out of scope
## Coordination      files other lanes touch; optional line `touches: src/parser/**, tests/cli.rs`
## Stop rule
## Effort
~~~

- `mode` is `FULL` or `SPIKE`.
- The word count covers prose only; fenced blocks are excluded.
- In the acceptance block:
  - `run:` lines are executable;
  - `entry:` names at least one test that goes through the real entry point;
  - `bar:` lines are numeric claims the reviewer checks.
- **`run:` lines are untrusted input.** Lint rule BR009 rejects a `run:` line that uses the network (`curl`, `wget`, `Invoke-WebRequest`, `ssh`, `scp`, `nc`, package installs), `git push`, `git config`, or any credential path. `accept` additionally passes each line through `check_bash` with the merger's policy before spawning it (§8.3).
- **A brief counts only once committed.** The brief that lanes, `accept` and `merge finish` use is the one on the integration branch, read with `git show <brief_commit>:<path>`; `lane plan` and the Agent launch check refuse a brief that is not committed there (`BRIEF_UNCOMMITTED`). An edited copy in a lane worktree is ignored.
- `touches:` lists the paths the slice expects to change. `next` never proposes a launch whose `touches` overlap a running lane's, and `lane plan` warns `W_OVERLAP`. Overlap is approximated by literal glob prefixes, so it errs toward warning.

**Lane report.** The final message has at most `report_max_lines` lines of `Key: value`, parsed leniently:

```
Slice: G1-S2
Commit: 9c1e2d4
Accepted: yes|partly|no
Changed: src/parser.rs, tests/cli.rs (+212 -18)
Numbers: p95 41 ms (bar 50); 34 tests
Deviations: none
Open: none
Gate: passed full 3m12s
```

**Review record.** The reviewer returns `caster.review/1` JSON in a fenced `json` block:

```json
{"id":"G1-S2","sha":"9c1e2d4","reviewer":"sonnet","lenses":[{"name":"correctness","score":8}],
 "verdict":"merge|merge_with_fixes|rework|diagnose","confirmed":"…",
 "findings":[{"n":1,"severity":"MUST|SHOULD|NICE","lens":"tests","file":"src/x.rs","line":42,
   "summary":"…","evidence":"…","failure_scenario":"…","fix":"…","decision":null}],"also":[]}
```

`decision` is `{value: fix|no_change|later, reason}`. A review with any `decision: null` is undecided.

The rendered Markdown keeps the origin format:

- a title: `# <ID> blind review (<sha7>, <ref>), <model>`;
- a `Scores:` line with the total, followed by `Verdict:`;
- a `Confirmed:` line;
- the findings, each as `N. MUST path:line — text -> FIX: reason`.

**Questions** (`@ops/questions.md`). The markers come from the locale; pt-BR uses Pergunta, Contexto, Opções, Padrão, Bloqueia and Resposta:

```markdown
## A. Blocks the milestone
### 3. Retry policy
**Question:** …  **Context:** …  **Options:** (a) …; (b) …
**Default:** a   **Blocks:** G2-S4   **Source:** docs/design.md ~120
**Answer:**
```

- Group headings are unnumbered.
- A question is open while its `Answer:` line is empty.
- The legacy cockpit layout (`## 21. Title`, `(padrão: …)`) parses through the `legacy` locale.

**Other formats:**

- **STATUS line:** `- 2026-11-01 G1-S2 merged (claude 9c1e2d4): <summary>. Review 47/60; 3 fixed, 1 later.`
- **DECISIONS entry:** `## 2026-11-01 — Q3 Retry policy` followed by `Decision: b — <text>. Source: owner prompt (session 1a2b…). Affects: G2-S4.`
  - The file is append-only. `doctor DEC001` checks this in history.
- **Queue note:** `queue/2026-11-01.md` contains lines of the form `- 14:05 <text>`.
- **plan.toml:** `[[slice]] id, title, depends = [], executor = "claude", gate = "", touches = []`; a charter slice adds `goal` (what it must produce, for its brief; specialists §6.1), and each optional key is left out when empty, so an older plan reads as it is.
- **gate.log:** `pass|fail <tree> <full|fast> <seconds> <iso-ts> <verify-sha8>`.
  - A pass counts only for the same tree and the same verify command digest.
  - `verify-sha8` is a digest of the verify **command string**, not of the scripts or tools it runs; changing a script the command calls does not invalidate old passes.
  - `gate.log` is a plain file that any local process could append to. It is a **convenience** that saves re-running the gate on commit. The authoritative gate is the re-run at `merge finish`, and nothing that merges or pushes trusts `gate.log` alone.

**Secret lint.** Every write of free text that ends up committed or in the ops dir (answers, `decision add`, queue notes, briefs, plan entries, rendered reviews, lane reports) passes `formats::secrets::scan` first. A hit refuses the write with `SECRET_DETECTED`, naming only the pattern class. The patterns cover private-key blocks, common provider token prefixes, bearer and basic auth headers, and long high-entropy strings next to `token`, `key`, `secret` or `password`.

## 7. Crates and public APIs

The signatures below are fixed by the bootstrap, as stubs whose bodies are `todo!("<slice>")`. Implementers may add private items and new `pub` items in files they own. Changing a fixed signature is a change request handled by the contract-patch protocol (build-plan §1.2).

**Built to grow without breaking.** So that additive patches never break a crate that is being built against them:

- every public struct in `caster-contracts` derives `Default`, carries `#[serde(default)]` and `#[non_exhaustive]`; other crates construct one with `Default::default()` and field assignment, or with a constructor the contracts crate provides;
- every public enum in `caster-contracts` and `caster-op` is `#[non_exhaustive]`, so matches outside the crate always have a wildcard arm;
- a patch may add fields, variants, methods and types; it may not rename, remove or retype anything.

### 7.1 caster-contracts

```rust
pub const ENVELOPE: &str = "caster/1";
#[derive(Serialize, Deserialize, JsonSchema)] pub struct Envelope { pub contract: String, pub op: String,
    pub data_contract: String, pub ok: bool, pub data: Option<Value>, pub error: Option<CasterError>,
    pub warnings: Vec<Warning>, pub meta: Meta }
pub struct Meta { pub version: String, pub project: Option<String>, pub elapsed_ms: u64 }
pub struct Warning { pub code: String, pub message: String }
#[derive(Debug, thiserror::Error, Serialize, Deserialize, JsonSchema)] #[error("{code:?}: {message}")]
pub struct CasterError { pub code: ErrorCode, pub category: Category, pub message: String, pub retryable: bool,
    pub remediation: Option<Remediation>, pub recovery: Option<Recovery> }
impl CasterError { pub fn new(code: ErrorCode, msg: impl Into<String>) -> Self; pub fn with_run(self, cmd: &str) -> Self; }
#[serde(rename_all = "SCREAMING_SNAKE_CASE")] pub enum ErrorCode { /* §6.2 */ }
impl ErrorCode { pub fn category(self) -> Category; pub fn exit_code(self) -> u8; pub fn retryable(self) -> bool; }
pub enum Recovery { RetryAfter { seconds: u64 }, Run { command: String }, AskOwner { question: String }, Resume { agent_id: String } }

pub mod config;   // ProjectConfig, UserConfig and every section struct of §4 (serde defaults, JsonSchema)
pub mod ids;      // SliceId { raw, track, step }
pub mod ledger;   // LedgerLine { v, ts, src: Source, event: Event }, Event (tag "kind"), OwnerAct, Provenance, Role
pub mod hook;     // HookInput (lenient: #[serde(default)], extra: Map), HookOutput, PreToolUseOutput, PermissionDecision
pub mod review;   // Review, LensScore, Finding, Severity, Decision, Verdict  (caster.review/1)
pub mod report;   // LaneReport { slice, sha, accepted: Accepted, changed, numbers, deviations, open, gate }
pub mod state;    // StatusSnapshot, StatusCard, SliceRow, SliceDetail, StageExplain, Stage, Flag, NextAction, OwnerState
pub mod economy;  // Usage, Window, QuotaPoint, TokenUsage, CostRow, Budget, Pace, Calibration, Verdict
pub mod flow;     // BriefLint, LanePlan, GateRecord, AcceptanceResult, ReviewPacket, MergePlan, MergeResult, PushResult
pub mod adopt;    // TxnPlan { id, steps: [{path, action, diff}] }, TxnResult, DoctorReport { checks: [CheckResult] }, JsonEdit
pub mod exec;     // RunSummary (caster.run/1), ExecEvent, ExecutorInfo, SmokeResult
pub mod measure;  // AgentCost, Timeline, InitContext, ForkReport
pub mod rules;    // RulesFile { rule: [Rule { id, tags, text, why, strength, applies_to, audience, enforced_by, tests }] } (§15)
pub const LEAK_TERMS: &[&str];  // the static leak terms of §12.4, shared by formats::leak and `xtask guard-scan`
pub mod secret;   // Secret(Zeroizing<String>): no Debug/Display/Serialize; expose(&self) -> &str
pub fn schemas() -> Vec<(&'static str, schemars::Schema)>; // (contract name, schema) for xtask
```

Every op `Input` type also lives here and derives `clap::Args`, `Deserialize` and `JsonSchema`, so the CLI and MCP share one definition.

### 7.2 caster-op

```rust
pub enum Family { Adopt, State, Owner, Brief, Lane, Gate, Review, Merge, Exec, Measure, Meta }
pub enum Effect { Read, Ops, Repo, Remote, Machine, Owner }   // MCP exposes Read and Ops only
pub enum McpFamily { Core, Review, Owner, Economy, Recovery, Admin }
pub struct McpMeta { pub tool: &'static str, pub family: McpFamily, pub roles: &'static [Role] }

pub trait Op: 'static {
    const NAME: &'static str;                 // "slice.list"
    const CLI: &'static [&'static str];       // ["slice", "list"]
    const FAMILY: Family;
    const EFFECT: Effect;
    const ABOUT: &'static str;                // one line, <= 100 chars
    const DATA_CONTRACT: &'static str;        // "caster.slice.list/1"
    const MCP: Option<McpMeta> = None;
    type Input: clap::Args + DeserializeOwned + JsonSchema + Send;
    type Output: Serialize + JsonSchema + RenderText;
    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError>;
}
pub trait RenderText { fn render_text(&self, out: &mut String, opts: &RenderOpts); }
pub struct Rendered { pub json: Value, pub text: String }
pub struct OpEntry { pub name: &'static str, pub cli: &'static [&'static str], pub family: Family,
    pub effect: Effect, pub about: &'static str, pub data_contract: &'static str, pub mcp: Option<McpMeta>,
    pub augment: fn(clap::Command) -> clap::Command,
    pub run_matches: fn(&Ctx, &clap::ArgMatches) -> Result<Rendered, CasterError>,
    pub run_json: fn(&Ctx, Value) -> Result<Rendered, CasterError>,
    pub input_schema: fn() -> schemars::Schema, pub output_schema: fn() -> schemars::Schema }
pub struct Registry { /* Vec<OpEntry> */ }
impl Registry { pub fn new() -> Self; pub fn add<O: Op>(&mut self); pub fn get(&self, name: &str) -> Option<&OpEntry>;
    pub fn iter(&self) -> impl Iterator<Item = &OpEntry>; pub fn run_json(&self, ctx: &Ctx, name: &str, v: Value) -> Result<Rendered, CasterError>; }

pub struct Ctx { pub cwd: PathBuf, pub project: Option<ProjectHandle>, pub user: UserConfig, pub user_file: Option<PathBuf>,
    pub claude_home: Option<PathBuf> /* a fact for deny lists; only caster-claude reads it */, pub env: EnvFacts, pub caps: Capabilities,
    pub clock: Arc<dyn Clock>, pub providers: Providers, pub checks: Arc<Vec<Box<dyn DoctorCheck>>>, pub opts: GlobalOpts }
pub struct ProjectHandle { pub id: String, pub config: ProjectConfig, pub config_source: ConfigSource, pub root: PathBuf,
    pub main_root: PathBuf, pub ops_dir: PathBuf }
pub enum ConfigSource { MainRoot, IntegrationRef { sha: String }, Worktree, Defaults /* known project, invalid config (§4.3) */ }
pub struct GlobalOpts { pub json: bool, pub format: Format, pub plan: bool, pub yes: bool, pub quiet: bool, pub contract: Option<u32> }
pub struct EnvFacts { pub vars: BTreeMap<String, String> /* captured once; the only env access (§2) */, pub agent_markers: Vec<String>,
    pub stdin_tty: bool, pub stdout_tty: bool, pub sandbox: bool, pub role_hint: Option<Role> }
impl EnvFacts { pub fn detect() -> Self; pub fn from_vars(vars: BTreeMap<String, String>, stdin_tty: bool, stdout_tty: bool) -> Self;
    pub fn get(&self, k: &str) -> Option<&str>; }
pub struct Capabilities { pub read_claude_data: bool, pub owner_act: bool, pub network: bool, pub write_machine: bool }
impl Capabilities { pub fn compute(env: &EnvFacts, cwd: &Path, user: &UserConfig) -> Self;
    pub fn require(&self, c: Capability) -> Result<(), CasterError>; }
pub struct Providers { pub sessions: Arc<dyn SessionSource>, pub quotas: Vec<Arc<dyn QuotaSource>>,
    pub transcripts: Arc<dyn TranscriptSource>, pub plugins: Arc<dyn PluginSource>, pub launcher: Arc<dyn SessionLauncher>,
    pub gate: Arc<dyn GateRunner>, pub policy: Arc<dyn PolicySource>, pub charter: Arc<dyn CharterPath> }
pub trait PolicySource: Send + Sync {                       // implemented by caster-hooks; used by `accept` in caster-flow
    fn spec(&self, ctx: &Ctx, actor: Actor, worktree: Option<&Path>) -> PolicySpec; }
pub trait SessionSource: Send + Sync { fn sessions(&self, all: bool) -> Result<Vec<SessionInfo>, CasterError>;
    fn subagents(&self, session_id: &str) -> Result<Vec<SubagentInfo>, CasterError>; }
pub trait QuotaSource: Send + Sync { fn name(&self) -> &str; fn read(&self) -> Result<Usage, CasterError>; }
pub trait TranscriptSource: Send + Sync { fn cost(&self, path: &Path) -> Result<AgentCost, CasterError>;
    fn idle_minutes(&self, path: &Path) -> Option<f64>; }
pub trait PluginSource: Send + Sync {                       // every `claude plugin …` call goes through this
    fn installed(&self) -> Result<Vec<PluginInfo>, CasterError>;
    fn marketplace_add(&self, source: &str, scope: Scope) -> Result<(), CasterError>;
    fn marketplace_remove(&self, name: &str) -> Result<(), CasterError>;
    fn install(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError>;
    fn update(&self, plugin: &str) -> Result<(), CasterError>;
    fn uninstall(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError>;
    fn validate(&self, dir: &Path) -> Result<Vec<String>, CasterError>; }  // findings; empty = valid
pub trait SessionLauncher: Send + Sync {                    // `caster up`
    fn up(&self, req: &LaunchRequest) -> Result<LaunchedSession, CasterError>; }  // cwd, prompt, env, name -> short id
pub trait GateRunner: Send + Sync {                         // implemented by caster-flow, used by caster-merge
    fn run(&self, ctx: &Ctx, dir: &Path, mode: GateMode, verify: &str) -> Result<GateRecord, CasterError>;
    fn accept(&self, ctx: &Ctx, id: &SliceId, dir: &Path, brief_commit: &str) -> Result<AcceptanceResult, CasterError>; }
pub trait CharterPath: Send + Sync {                        // implemented by caster-state, used by the hire in caster-adopt
    fn open(&self, ctx: &Ctx, op: &str, act: OwnerAct, slices: &[CharterSlice], commit: bool)
        -> Result<OpenedCharter, CasterError>; }  // the act, a charter.opened per slice, the plan (specialists §9.3)
pub trait DoctorCheck: Send + Sync { fn id(&self) -> &'static str; fn family(&self) -> &'static str;
    fn run(&self, ctx: &Ctx) -> CheckResult; }
pub trait Clock: Send + Sync { fn now(&self) -> DateTime<Utc>; }
pub mod fakes;   // FixedClock, FakeSessions, FakeQuota, FakeTranscripts, FakePlugins, FakeLauncher, FakeGate, FakePolicy, FakeCharter,
                 // git_test_env(dir) (the hermetic git environment of §17, for every test that spawns git)
```

**Registry wrappers.** Before an op runs, the wrappers check:

- `Effect::Owner` requires `caps.owner_act`, otherwise the op fails with `OWNER_ONLY`.
- `Effect::Machine` requires `!env.sandbox`.
- Every effect other than `Read` honours `opts.plan`: the op returns its plan and writes nothing.

**Capabilities.**

- `owner_act` is false whenever any of these holds:
  - any agent marker is set (`CLAUDECODE`, `CASTER_AGENT_SHELL`, `CASTER_SANDBOX`, `CASTER_ENGINE` (the engine, engine.md §5), or an executor marker);
  - stdin is not a TTY;
  - stdout is not a TTY.
- In a sandbox, or when cwd is under a configured executor clone, `read_claude_data`, `network` and `owner_act` are all false.

### 7.3 caster-core

```rust
pub mod config {
    pub struct Project { pub cfg: ProjectConfig, pub root: PathBuf, pub main_root: PathBuf, pub file: PathBuf }
    impl Project { pub fn discover(cwd: &Path) -> Result<Self, CasterError>; pub fn load(file: &Path) -> Result<Self, CasterError>;
        pub fn discover_trusted(cwd: &Path) -> Result<Trusted, CasterError>;   // §4.3; no git spawn
        pub fn load_from_git(main_root: &Path, rev: &str) -> Result<Self, CasterError>; // `git show <rev>:caster.toml`
        pub fn handle(&self, user: &UserConfig) -> ProjectHandle; }
    pub enum Trusted { Project(Project), KnownInvalid { main_root: PathBuf, error: CasterError }, NotAProject }
    pub fn load_user(explicit: Option<&Path>) -> Result<(UserConfig, Option<PathBuf>), CasterError>;
    pub fn user_config_path() -> Option<PathBuf>;
    pub fn ops_root(user: &UserConfig) -> PathBuf;
    pub fn validate(p: &ProjectConfig) -> Vec<ConfigFinding>;            // CFG ids, path, message
    pub fn explain(key: &str) -> Option<KeyDoc>;                          // owner file, default, doc
    pub fn scope_check(raw_project: &toml::Table, raw_user: &toml::Table) -> Vec<ConfigFinding>;
    pub enum Preset { Rust, Node, Python, Go, Dotnet, Generic }
    pub fn detect_preset(root: &Path) -> Preset; pub fn preset(p: Preset, id: &str) -> ProjectConfig;
}
pub mod ids {
    pub struct IdGrammar { /* compiled */ }
    impl IdGrammar { pub fn from_cfg(c: &IdsSection) -> Result<Self, CasterError>; pub fn parse(&self, s: &str) -> Option<SliceId>;
        pub fn is_id(&self, s: &str) -> bool; pub fn find_all<'a>(&self, text: &'a str) -> Vec<&'a str>;
        pub fn sort_key(&self, id: &SliceId) -> (String, u64, String); pub fn review_key(&self, id: &SliceId) -> String;
        pub fn to_ere(&self) -> String; pub fn glob_match(&self, glob: &str, id: &SliceId) -> bool; }
    // find_all returns candidates only; consumers use Ids::find_known (§3.2)
    pub struct Ids { /* known-ID set; a short ID shared by two slices names neither (cockpit rule) */ }
    impl Ids { pub fn from_sources(g: &IdGrammar, src: &KnownSources) -> Self;   // plan, brief files, trailers, ledger
        pub fn find_known(&self, g: &IdGrammar, text: &str) -> Vec<SliceId>; pub fn contains(&self, id: &str) -> bool;
        pub fn case_collisions(&self, g: &IdGrammar) -> Vec<(String, String)>; }
}
pub mod conventions {
    pub enum CommitKind { Brief { ids: Vec<SliceId> }, Lane { id: SliceId }, Merge { id: SliceId, executor: Option<String>,
        source: Option<String> }, Plan { ids: Vec<SliceId> }, Owner, Docs, Other }
    pub struct Conventions { /* compiled templates */ }
    impl Conventions { pub fn from_cfg(c: &CommitsSection, g: &IdGrammar) -> Result<Self, CasterError>;
        pub fn classify(&self, subject: &str, trailers: &[(String, String)]) -> CommitKind;
        pub fn subject(&self, kind: &CommitKind, summary: &str, sha7: Option<&str>) -> String;
        pub fn trailers(&self, kind: &CommitKind) -> Vec<(String, String)>;
        pub fn lane_kind(&self, branch: &str) -> Option<LaneKind>; }
}
pub mod locale { pub struct Locale { pub answer: String, pub default: String, pub question: String, pub context: String,
    pub options: String, pub blocks: String, pub source: String, pub go: Vec<String>, pub hold: Vec<String>,
    pub signoff: Vec<String>, pub recommend: Vec<String> }
    pub fn preset(tag: &str) -> Locale; pub fn resolve(p: &ProjectConfig) -> Locale; }   // en, pt-BR, legacy
pub mod economy {
    pub fn cost_eq(u: &TokenUsage, w: &CostWeights) -> f64; // in + cw*w.cache_write + cr*w.cache_read + out*w.output; weights per model (§4.2)
    pub mod pace;                                           // cockpit limits.rs, functions unchanged
    pub fn calibrate(points: &[(f64, f64)]) -> Calibration; // cost_eq -> window %, least squares; n, r2
    pub fn budget(usage: &[Usage], history: &[QuotaPoint], cal: &Calibration, cfg: &BudgetCfg, now: DateTime<Utc>) -> Budget;
}
pub mod owner { pub fn hold_state(events: &[LedgerLine]) -> HoldState; pub fn signed_off(events: &[LedgerLine], gate: &str) -> bool;
    pub fn allowed_protected(events: &[LedgerLine], id: &str, paths: &[String]) -> bool;   // §8.3 merge stage
    pub fn attested_private(events: &[LedgerLine], remote_url: &str) -> bool;              // §8.3 push
    pub fn match_owner_act(prompt: &str, loc: &Locale, extra: &OwnerSection) -> Option<OwnerAct>; }
```

### 7.4 caster-io

```rust
pub mod proc { pub struct RunOpts { pub cwd: Option<PathBuf>, pub timeout: Option<Duration>, pub env: EnvPolicy, pub stdin: Option<Vec<u8>> }
    pub enum EnvPolicy { Inherit, Clear { keep: Vec<String>, set: Vec<(String, String)> } }
    pub fn run(program: &str, args: &[&str], o: &RunOpts) -> Result<Output, CasterError>;  // no console window, utf-8 lossy
    pub fn spawn_detached(program: &str, args: &[&str], o: &RunOpts, log: &Path) -> Result<u32 /*pid*/, CasterError>;
        // unix: setsid + stdio to the log; Windows: CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB,
        // retried without breakaway if the job forbids it (V14)
    pub fn pid_alive(pid: u32) -> bool;
    pub fn hide_window(cmd: &mut std::process::Command); }
pub mod gitx { pub struct Git { /* repo dir */ }
    // every call: --no-optional-locks, -c core.quotePath=false, LC_ALL=C, GIT_TERMINAL_PROMPT=0
    impl Git { pub fn open(dir: &Path) -> Result<Self, CasterError>;
        pub fn show_file(&self, rev: &str, path: &str) -> Result<Option<String>, CasterError>;   // trusted reads (§4.3)
        pub fn changed_paths(&self, range: &str) -> Result<Vec<String>, CasterError>;            // protected-path check
        pub fn sparse_checkout(&self, patterns: &[String]) -> Result<(), CasterError>;           // non-cone mode (§12.2)
        pub fn toplevel(&self) -> &Path; pub fn common_dir(&self) -> Result<PathBuf, CasterError>;
        pub fn head(&self) -> Result<String, CasterError>; pub fn integration(&self, branch: &str, remote: &str, days: i64) -> Result<Integration, CasterError>;
        pub fn log(&self, range: &str, grep_ere: Option<&str>, days: Option<i64>) -> Result<Vec<CommitInfo>, CasterError>; // with trailers
        pub fn refs(&self, glob: &str) -> Result<Vec<RefInfo>, CasterError>; pub fn worktrees(&self) -> Result<Vec<WorktreeInfo>, CasterError>;
        pub fn dirty(&self) -> Result<u32, CasterError>; pub fn write_tree(&self) -> Result<String, CasterError>;
        pub fn worktree_matches_index(&self) -> Result<bool, CasterError>;
        pub fn merge_tree(&self, base: &str, ours: &str, theirs: &str) -> Result<MergeTreeOutcome, CasterError>;
        pub fn cherry_pick_no_commit(&self, shas: &[String]) -> Result<(), CasterError>;
        pub fn commit(&self, subject: &str, body: &str, trailers: &[(String, String)], hooks_path: &Path) -> Result<String, CasterError>;
        pub fn push(&self, remote: &str, branch: &str) -> Result<PushOutcome, CasterError>;
            // never --force; runs `git -c push.default=nothing push --porcelain --no-recurse-submodules
            // --no-follow-tags <remote> refs/heads/<b>:refs/heads/<b>`, so a configured remote.*.push cannot force
        pub fn remote_url(&self, remote: &str, push: bool) -> Result<String, CasterError>;
        pub fn is_ancestor(&self, a: &str, b: &str) -> Result<bool, CasterError>;
        pub fn fetch(&self, from: &str, refspec: &str) -> Result<(), CasterError>;
        pub fn watched(&self, branches: &[&str]) -> Vec<PathBuf>; pub fn stamp(paths: &[PathBuf]) -> Stamp; } }
pub mod fsx { pub fn atomic_write(p: &Path, bytes: &[u8]) -> Result<(), CasterError>;
    pub fn managed_block(text: &str, name: &str, comment: &str, body: &str) -> String;   // "# >>> caster <name>" ... "# <<< caster <name>"
    pub fn worktree_root(cwd: &Path) -> Option<PathBuf>;                                  // walk up to a .git file or dir, no git call
    pub fn json_merge(text: &str, fragment: &Value) -> Result<(String, Vec<JsonEdit>), CasterError>; // §16 settings merge
    pub fn json_unmerge(text: &str, edits: &[JsonEdit]) -> Result<String, CasterError>;
    pub struct Txn { /* journal dir */ }
    impl Txn { pub fn begin(journal_root: &Path, label: &str) -> Result<Self, CasterError>;
        pub fn write(&mut self, path: &Path, bytes: Vec<u8>, mode: WriteMode) -> &mut Self;  // Create | Replace | Merge | JsonMerge
        pub fn plan(&self) -> TxnPlan;                                                     // unified diffs
        pub fn apply(self) -> Result<TxnResult, CasterError>;                              // backup + sha256, atomic, readback
        pub fn rollback(journal_root: &Path, id: &str) -> Result<TxnResult, CasterError>;
        pub fn list(journal_root: &Path) -> Vec<TxnSummary>; } }
pub mod ledger { pub struct Ledger { /* ops dir */ }
    impl Ledger { pub fn open(ops_dir: &Path) -> Result<Self, CasterError>; pub fn append(&self, ev: Event, src: Source) -> Result<(), CasterError>;
        pub fn read(&self, f: &Filter) -> Result<Vec<LedgerLine>, CasterError>; pub fn read_from(&self, offset: u64) -> Result<(Vec<LedgerLine>, u64), CasterError>; } }
pub mod gatelog { pub fn path(common_dir: &Path) -> PathBuf; pub fn format(r: &GateRecord) -> String; pub fn parse_line(l: &str) -> Option<GateRecord>;
    pub fn find_pass(common_dir: &Path, tree: &str, verify_sha8: &str) -> Option<GateRecord>; pub fn append(common_dir: &Path, r: &GateRecord) -> Result<(), CasterError>;
    pub fn verify_digest(cmd: &str) -> String; }                                         // same format the sh hook writes (§6.6)
pub mod opsfs { pub fn lock(ops_dir: &Path) -> Result<OpsLock, CasterError>; pub fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T>;
    pub fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<(), CasterError>; }
pub mod quota_cache { pub struct QuotaCache; impl QuotaCache { pub fn new(dir: PathBuf) -> Self;
    pub fn load(&self, name: &str) -> Option<Usage>; pub fn store(&self, name: &str, u: &Usage); }
    pub fn history(dir: &Path, since: DateTime<Utc>) -> Vec<QuotaPoint>; pub fn read_or_cached(fresh: Result<Usage, CasterError>, c: &QuotaCache, name: &str) -> Option<Usage>; }
```

### 7.5 caster-formats

```rust
pub mod brief { pub fn parse(text: &str) -> Result<Brief, FormatError>; pub fn lint(b: &Brief, cfg: &BriefSection, lc: &LintCtx) -> Vec<LintFinding>;
    pub fn leak_lint(text: &str, forbidden: &[String]) -> Vec<LintFinding>; pub fn acceptance(b: &Brief) -> &[AcceptanceCheck]; }
pub mod review { pub fn from_json(v: &Value) -> Result<Review, FormatError>; pub fn extract_json(message: &str) -> Option<Value>;
    pub fn parse_md(text: &str) -> Result<Review, FormatError>; pub fn render_md(r: &Review, cfg: &ReviewSection) -> String;
    pub fn undecided(r: &Review) -> Vec<u32>; pub fn decide(r: &mut Review, n: u32, d: Decision) -> Result<(), FormatError>;
    pub fn packet_prompt(p: &ReviewPacket) -> String; }
pub mod report { pub fn parse_lane_report(text: &str, max_lines: usize) -> Result<LaneReport, FormatError>; }
pub mod questions { pub fn parse(text: &str, loc: &Locale) -> Vec<Question>; pub fn parse_item(body: &str, loc: &Locale) -> ParsedQuestion;
    pub fn add(text: &str, q: &NewQuestion, loc: &Locale) -> (String, u32); pub fn answer(text: &str, n: u32, a: &str, loc: &Locale) -> Result<String, FormatError>;
    pub fn board_html(qs: &[Question], loc: &Locale) -> String; }
pub mod decisions { pub fn append(text: &str, e: &DecisionEntry) -> String; pub fn parse(text: &str) -> Vec<DecisionEntry>;
    pub fn is_append_only(old: &str, new: &str) -> bool; }
pub mod status { pub fn line(e: &StatusEntry) -> String; pub fn append(text: &str, line: &str) -> String; }
pub mod queue { pub fn note(time: &str, text: &str) -> String; }
pub mod plan { pub fn parse(text: &str) -> Result<Plan, FormatError>; pub fn add(text: &str, s: &PlannedSlice) -> Result<String, FormatError>; }
pub mod secrets { pub fn scan(text: &str) -> Vec<SecretHit>;             // SecretHit { class, line }; never the value
    pub fn guard(text: &str) -> Result<(), CasterError>; }                   // SECRET_DETECTED on any hit
pub mod leak { pub use caster_contracts::LEAK_TERMS as TERMS;               // shared with `xtask guard-scan` (§2, §12.4)
    pub fn scan(text: &str, extra: &[String]) -> Vec<LintFinding>; }
```

`LintCtx` carries the compiled ID regex as a `&dyn Fn(&str) -> bool`, so formats does not depend on core. Lint rule IDs: `BR001`…`BR009` (§8.2, `brief lint`). `brief::leak_lint` is `leak::scan` applied to a brief. Every writer in formats (`questions::answer`, `decisions::append`, `queue::note`, `plan::add`, `review::render_md`) calls `secrets::guard` on the user-supplied text; the callers in other crates call it for briefs and reports.

### 7.6 caster-policy, caster-guard

See §11. The public API is `PolicySpec`, `GuardSpec`, `Actor`, `Verdict`, `check_bash(&PolicySpec, &str, Shell, bool) -> Verdict`, `check_path(&PolicySpec, &str, &Path /*cwd*/, Access, canon) -> Verdict`, `guard_check(&GuardSpec, &GuardInput) -> Verdict`, `lex::split`, and `paths::normalize`. The `primary` feature (default) gates everything that only the Claude side needs (§2).

`caster-guard` is a bin with these commands:

- `caster-guard check --policy <file> [--format toolcall|argv]`: `toolcall` reads a JSON object with `tool_name` and `tool_input` on stdin (the shape executor CLIs send to their hooks); `argv` takes the command after `--`. Exit 0 allows; exit 2 blocks with `Blocked: not permitted in this sandbox.` on stderr, plus a neutral hint such as "stay inside this repository". Deny messages never carry a rule ID or rule text. It fails closed: an unreadable policy, unparsable input or a panic blocks.
- `caster-guard explain --policy <file> -- <command>`, for the owner's debugging; it prints the matched rule kind, still in neutral words.

### 7.7 caster-claude

```rust
pub struct ClaudeHome { pub root: PathBuf }               // $CLAUDE_CONFIG_DIR > user [claude] home > ~/.claude
impl ClaudeHome { pub fn locate(user: &UserConfig, env: &EnvFacts) -> Self; }   // env read through EnvFacts (§2)
pub struct ClaudeSessions { home: ClaudeHome, cli: String }   // impl SessionSource: `claude agents --json --all`, fallback jobs/*/state.json
pub struct ClaudeTranscripts;                               // impl TranscriptSource
pub struct ClaudePlugins { cli: String }                    // impl PluginSource: `claude plugin list --json`, marketplace add/remove,
                                                            // install/update/uninstall, validate
pub struct ClaudeLauncher { cli: String }                   // impl SessionLauncher: `claude --bg "<prompt>"` with the given env
pub struct ClaudeQuota { home: ClaudeHome }                 // impl QuotaSource; host pinned to api.anthropic.com
pub mod transcript { pub struct TranscriptReader; /* incremental from byte offset, re-read tail on shrink (cockpit) */ }
pub mod subagents { pub fn read(home: &ClaudeHome, session_id: &str, recent_days: i64) -> Vec<SubagentInfo>; }
pub mod orchestrator { pub fn pick<'a>(s: &'a [SessionInfo], name: &str, repo: &Path) -> Option<&'a SessionInfo>; pub fn parse_feed(lines: &[Value]) -> Feed; }
pub mod cost { pub fn agent_cost(path: &Path) -> Result<AgentCost, CasterError>; }  // dedupe usage by message id
pub mod timeline { pub fn longest_waits(path: &Path, n: usize, categories: &[(String, String)]) -> Timeline; }
pub mod context { pub fn init_context(paths: &[PathBuf]) -> InitContext; }       // turn 1/10/20 tokens, docs vs code
pub mod forks { pub fn analyse(path: &Path) -> ForkReport; }                     // uuid/parentUuid leaves
pub fn register(r: &mut Registry);                                               // measure.* ops
```

**Token handling.** This code is ported from cockpit's `quota.rs`, and the function bodies keep their behaviour.

- The token is read only at fetch time, from the CLI's own credential store. On macOS that store is the Keychain (verify V8); `security find-generic-password … -w` is spawned with piped stdout and stderr, so the token never reaches an inherited terminal.
- It is wrapped in `Secret`.
- It is sent only to the pinned host, over https, with redirects disabled (§2).
- Errors are fixed strings.
- The cache and the history store numbers only.
- The `canary-endpoint` feature (tests only) adds a constructor that points the client at a local endpoint; without the feature that constructor does not exist.

### 7.8 caster-exec

```rust
pub trait Executor: Send + Sync {
    fn kind(&self) -> &'static str;
    fn preflight(&self, env: &ExecEnv) -> Vec<Check>;
    fn install(&self, env: &ExecEnv, policy: &PolicySpec, txn: &mut Txn) -> Result<(), CasterError>; // managed block + guard copy
    fn command(&self, run: &RunRequest) -> Result<std::process::Command, CasterError>;         // cwd = clone; env per §12.2
    fn parse_line(&self, line: &str) -> Option<ExecEvent>;
    fn summarize(&self, events: &[ExecEvent], meta: &RunMeta) -> RunSummary;
    fn quota(&self, env: &ExecEnv) -> Option<Box<dyn QuotaSource>>;
}
pub struct ExecEnv { pub name: String, pub clone: PathBuf, pub home: PathBuf, pub cli: String, pub project: ProjectExecutor,
    pub integration: String, pub tools: Vec<String>, pub path_extra: Vec<PathBuf>, pub env_pass: Vec<String> }
pub struct RunRequest { pub env: ExecEnv, pub id: SliceId, pub brief: PathBuf, pub timeout: Duration }
pub fn adapter(kind: &str) -> Option<Box<dyn Executor>>;      // kimi, codex, generic
pub fn clone_for(ctx: &Ctx, env: &ExecEnv) -> Result<(), CasterError>;   // includes the sparse checkout (§12.2)
pub fn child_env(ctx: &Ctx, env: &ExecEnv) -> Result<ChildEnv, CasterError>; // allowlisted PATH + shim dir, redirected HOME (§12.2)
pub fn guard_spec(ctx: &Ctx, env: &ExecEnv) -> GuardSpec;     // no secret paths, no ops or Claude roots (§12.2)
pub fn run(ctx: &Ctx, req: &RunRequest) -> Result<RunSummary, CasterError>;   // foreground, holds the run lock (§12.3)
pub fn fetch_back(ctx: &Ctx, env: &ExecEnv, id: &SliceId) -> Result<String /*sha*/, CasterError>;
pub fn register(r: &mut Registry);                             // executor.*, run
pub fn doctor_checks() -> Vec<Box<dyn DoctorCheck>>;           // the EXE family, aggregated by the caster lib
```

### 7.9 – 7.12 Op families

Each family crate exposes `pub fn register(r: &mut Registry)` and one Rust type per op, each implementing `Op`. Bootstrap writes every op with its `Input` and `Output` from §8.2. The other public items:

- **caster-state**:
  - `pub fn gather(ctx: &Ctx) -> Result<Evidence, CasterError>`
  - `pub fn derive(e: &Evidence, g: &IdGrammar, c: &Conventions, now: DateTime<Utc>) -> Vec<SliceState>`, a port of cockpit's `pipeline::build`, generalised
  - `pub fn snapshot(ctx: &Ctx, detail: Detail) -> Result<StatusSnapshot, CasterError>`
  - `pub fn card(ctx: &Ctx) -> Result<StatusCard, CasterError>`, which writes `snapshot.json`
  - `pub fn next(ctx: &Ctx, limit: usize) -> Result<Vec<NextAction>, CasterError>`
  - `pub struct Collector`, cockpit's collector: `new(ctx_factory)`, `snapshot()`, `spawn() -> (Receiver<StatusSnapshot>, Sender<Command>)`
- **caster-flow** (brief, lane, gate, accept, `workflow render`):
  - `pub fn gate_run(ctx: &Ctx, dir: &Path, mode: GateMode, verify: &str, hook: bool) -> Result<GateRecord, CasterError>`, used by `gate run` and `lane commit`;
  - `pub fn accept(ctx: &Ctx, id: &SliceId, dir: &Path, brief_commit: &str) -> Result<AcceptanceResult, CasterError>`;
  - `pub struct FlowGate;` implementing `GateRunner` with the two functions above.
- **caster-merge** (review, merge, push): reaches the gate and acceptance only through `ctx.providers.gate`, so it never depends on caster-flow. Its tests use `op::fakes::FakeGate`; the scenario test of §17 uses the real one.
- **caster-adopt** (init, setup, uninstall, rollback, up): reaches Claude Code only through `ctx.providers.plugins` and `ctx.providers.launcher`.
- **caster-doctor** (doctor, config, schema, report, version): `pub fn doctor_checks() -> Vec<Box<dyn DoctorCheck>>` for every family except EXE. The `doctor` op runs `ctx.checks`, which the `caster` lib fills from `caster_doctor::doctor_checks()` and `caster_exec::doctor_checks()`.
- **caster-hooks**:
  - `pub fn handle(event: HookEvent, input: HookInput, deps: &HookDeps) -> HookOutput`
  - `pub struct HookDeps<'a> { pub ctx: &'a Ctx, pub registry: &'a Registry, pub card: &'a dyn Fn(&Ctx) -> Result<StatusCard, CasterError>, pub cost: &'a dyn Fn(&Path) -> Result<AgentCost, CasterError> }`
  - `pub fn policy_spec(ctx: &Ctx, actor: Actor, worktree: Option<&Path>) -> PolicySpec` builds the Claude-side spec from the trusted config (§4.3): config, built-in credential paths, protected paths and denied commands.
  - `pub fn universal_spec(main_root: &Path, actor: Actor, worktree: Option<&Path>) -> PolicySpec`, the degraded-mode spec for a known project with a missing or invalid config.
  - `pub struct HooksPolicy;` implementing `PolicySource` with `policy_spec`, so `accept` in caster-flow gets the merger's spec without depending on this crate.

The hooks crate never depends on state or claude. The `caster` crate injects those functions. The `registry` field supplies `McpMeta.roles`, which the MCP role gating uses.

### 7.13 caster-cli and caster-mcp (libraries)

```rust
// caster-cli
pub fn command(reg: &Registry) -> clap::Command;                       // full tree + global flags + `hook`, `mcp` stubs
pub fn run(reg: &Registry, argv: Vec<OsString>, make_ctx: &dyn Fn(&GlobalOpts) -> Result<Ctx, CasterError>) -> u8; // exit code
pub fn envelope(op: &OpEntry, r: Result<Rendered, CasterError>, meta: Meta) -> Envelope;
pub fn completions(reg: &Registry, shell: clap_complete::Shell) -> String;
// caster-mcp
pub struct ServeOpts { pub families: Vec<McpFamily>, pub schema: SchemaProfile }   // Compact | Full
pub fn serve(reg: &Registry, ctx: Ctx, opts: ServeOpts, r: impl BufRead, w: impl Write) -> Result<(), CasterError>;
pub fn tool_list(reg: &Registry, opts: &ServeOpts) -> Value;                        // for budgets and docs
```

### 7.14 caster (lib and bin)

- `pub fn registry() -> Registry` calls `register` in adopt, doctor, state, flow, merge, claude and exec, in that order.
- `pub fn context(opts: &GlobalOpts) -> Result<Ctx, CasterError>` discovers the project, loads the user config, captures `EnvFacts::detect()`, computes capabilities, and wires the providers: `ClaudeSessions`, `ClaudeQuota`, executor quotas, `ClaudePlugins`, `ClaudeLauncher`, `caster_flow::FlowGate` and `caster_hooks::HooksPolicy`. It fills `ctx.checks` from `caster_doctor::doctor_checks()` and `caster_exec::doctor_checks()`. Providers are wired lazily; nothing runs until it is used.
- `main` dispatches `hook <event>` to caster-hooks, `mcp serve` to caster-mcp, and everything else to caster-cli.
- The `hook` path never panics outward. A panic is caught and logged to `hooks.log`. The answer depends on the role resolved before the panic (§10.4, failure policy): a deny with a generic reason for subagents, an allow plus a `systemMessage` for the orchestrator and interactive sessions.

### 7.15 caster-templates, 7.16 caster-testkit and xtask

**caster-templates**:

- `pub fn render(name: &str, ctx: &TemplateCtx) -> Result<String, CasterError>`
- `pub fn list(prefix: &str) -> Vec<&'static str>`
- the source is `templates/`, embedded with `include_dir` (with the `build.rs` of §2) and rendered with minijinja (strict undefined).

**caster-testkit** (dev only):

- `FixtureRepo::new(branch)` gives a real git repo plus a bare origin, with a fixed author and fixed dates, under the hermetic git environment of §17.
  - Builder methods: `.config(toml)`, `.brief(id)`, `.lane(id, files)`, `.merge(id)`, `.push()`, `.commit(subject, trailers)`.
  - The subjects and trailers it writes come from `caster-core`'s default `Conventions`; a test asserts that they classify back to the intended kind.
- `CanaryServer`, a local HTTP server that records requests, for proving the token never leaks (used with the `canary-endpoint` feature).
- The `fake-exec` bin, which emits a stream-json script, or dumps its environment in `env-dump` mode.
- `built_bin(name) -> PathBuf`, which finds a workspace binary in the target dir and panics with "run `cargo build -p <crate> --bins` first" when it is missing. Cargo sets `CARGO_BIN_EXE_*` only for the package under test, so cross-package binaries need this.

**xtask:** `schemas`, `manifests` (version sync), `rules`, `budgets` (skills and MCP tokens), `reference` (generated docs, by running the built `caster` binary), `capabilities` (§2 rules, including the environment-read rule), `genericity` (§18), `guard-scan` (§2), `hooks-json` (wrapper and matcher checks, §10.4), `stubs` (no `todo!(` left), `check` (all of them), and `real` (local only; verifies the `live` facts of §20 with the owner's go).

## 8. CLI

### 8.1 Global rules

- **Global flags:**
  - `--json`
  - `--format text|json|jsonl|md`
  - `-C, --project <dir>`
  - `--config <file>`
  - `--plan` (alias `--dry-run`) on every op whose effect is not `Read`
  - `--yes`
  - `--quiet`
  - `--no-color`
  - `--timings` (written to stderr)
  - `--contract <n>`
- **`--json` works on every command**, with no exceptions. The `json_*_is_one_envelope_*` tests of `crates/caster/tests/json_everywhere.rs` enforce this by running each registry op's `--help` and its error path with `--json`; they are workspace tests, so the commit gate runs them.
- **Text output** is compact by default. `--full` expands it where offered. Agents should use `--json`.
- **Writes** go through `Txn` or the ledger lock. Nothing writes outside the repo, the ops dir, the user config dir, `<data_local_dir>/caster/`, or a configured executor clone or home.
- **The desktop app** (§21) keeps to the same places: its own files only under the app data dir (`<data_local_dir>/caster/app/`, or `--data-dir`, §5), the quota cache through the `quota` op, and owner acts and queue notes in the ops dir through the registry ops. Its own process writes no repository file; after a native confirm it runs `git init` or the `caster` CLI with fixed arguments, which write exactly what they write from a terminal (app.md §10.3). It never calls `dirs`, Tauri's path resolver or `app_data_dir()` outside `src/paths.rs` (app.md §3.11, §4.8).

### 8.2 Command tree

Abbreviations: **E** = effect (R Read, O Ops, P rePo, M Machine, Rm Remote, W Owner). **MCP** = tool name when exposed. "Exit" lists the codes beyond 0, 1 and 2.

| Command | Flags | E | Data contract | MCP | Exit |
|---|---|---|---|---|---|
| `init` | `--preset auto\|rust\|node\|python\|go\|dotnet\|generic --lang L --id ID --executor N… --hooks chain\|refuse --plan --yes` | P | `caster.init/1` (TxnPlan/Result) | | 5 |
| `setup` | `--plugin local\|github\|none --economy --executor N… --plan --yes` | M | `caster.setup/1` | | 5,7 |
| `uninstall` | `--scope project\|machine --plan --yes` | M | `caster.uninstall/1` | | |
| `rollback <TXN>` | `--yes`, `--list` | M | `caster.rollback/1` | | 4 |
| `doctor` | `--check ID… --rules --fix-plan` | R | `caster.doctor/1` | `doctor` (admin) | 10 |
| `up` | `--name N` | W | `caster.up/1` (through `SessionLauncher`) | | 6 |
| `engine start` | `--plan` | W | `caster.engine.start/1` (starts the detached `caster-engine`, docs/design/engine.md §2) | | 4,5,6 |
| `engine stop` | `--wait S` | W | `caster.engine.stop/1` | | 6 |
| `engine status` | `--limit N` | R | `caster.engine.status/1` | | |
| `config show\|get K\|validate\|paths\|explain K\|migrate` | `--effective`, `--plan` | R/P | `caster.config.*/1` | | 10 |
| `schema list\|show N\|dump DIR` | | R | `caster.schema.*/1` | | 4 |
| `report` | `--out FILE` | R | `caster.report/1` | | |
| `version` | | R | `caster.version/1` | | |
| `completions <shell>` | adapter-level command in caster-cli, not a registry op | | text | | |
| `status` | `--card\|--full` | R | `caster.status/1`, `caster.status.card/1` | `status` (core) | |
| `next` | `--limit N` | R | `caster.next/1` | `next` (core) | |
| `slice list` | `--stage S --track T --since D --flag F --cursor C --limit N` | R | `caster.slice.list/1` | `slices` (core) | |
| `slice show <ID>` / `explain <ID>` | `--include evidence,review,brief` | R | `caster.slice.show/1` / `.explain/1` | `slice` (core) | 4 |
| `slice new <ID>` | `--title T --depends ID… --executor N --gate G --commit` | P | `caster.slice.new/1` | | 5 |
| `session list` | `--all` | R | `caster.session.list/1` | | 7 |
| `budget` | `--calibrate` | R | `caster.budget/1` | `budget` (economy) | 7 |
| `quota` | `--provider P --history H` | R | `caster.quota/1` | `quota` (economy) | 7 |
| `recover` | | R | `caster.recover/1` | `recover` (recovery) | |
| `brief new <ID>` | `--mode full\|spike --executor N` | P | `caster.brief.new/1` | | 5 |
| `brief lint [<ID>\|--all]` | `--executor N` | R | `caster.brief.lint/1` | `brief_lint` (core) | 10 |
| `brief show <ID>` | `--section S --from-transcript F` | R | `caster.brief.show/1` | | 4 |
| `brief commit <ID>…` | `-m SUMMARY` (subject `Brief <IDs>: <SUMMARY>`) | P | `caster.brief.commit/1` | | 5,10 |
| `lane plan <ID>` | `--base SHA --pick SHA… --inline --resume DIR` | R | `caster.lane.plan/1` | `lane_plan` (core) | 5 |
| `lane setup [DIR]` | `--id ID` (records the lane's ID itself, V11) | P | `caster.lane.setup/1` | | 5 |
| `lane commit <ID>` | `-m SUMMARY` | P | `caster.lane.commit/1` | | 5 |
| `lane report <ID>` | `--stdin --file F` (records a report) | O | `caster.lane.report/1` | | 10 |
| `lane show <ID>` | (the recorded report) | R | `caster.lane.show/1` | `lane_report` (core) | 4 |
| `lane list` | | R | `caster.lane.list/1` | | |
| `lane clean` | `--merged --plan --yes` | P | `caster.lane.clean/1` | | |
| `gate run` | `--fast\|--full --hook --detach --explain` | O | `caster.gate.run/1` | | 5 |
| `gate wait` | `--timeout SECS` (≤ 540) | R | `caster.gate.run/1` | | 5 |
| `gate last` | `--tree T` | R | `caster.gate.last/1` | `gate_last` (core) | 4 |
| `gate install` / `gate check` | | P / R | `caster.gate.install/1` | | 10 |
| `accept <ID>` | `--on DIR` | O | `caster.accept/1` | | 5 |
| `review packet <ID>` | `--sha SHA` (records the packet hash, §10.4) | O | `caster.review.packet/1` | `review_packet` (review) | 4,5 |
| `review record <ID>` | `--stdin --file F` | O | `caster.review.record/1` | | 10 |
| `review decide <ID> <N> fix\|no-change\|later` | `--reason T` | O | `caster.review.decide/1` | `decide` (review) | 4 |
| `review check [<ID>\|--all]` | | R | `caster.review.check/1` | | 10 |
| `review show <ID>` | `--digest` | R | `caster.review.show/1` | `review_digest` (review) | 4 |
| `merge plan <ID>…` | | R | `caster.merge.plan/1` | `merge_plan` (admin) | 5 |
| `merge stage <ID>` | | P | `caster.merge.stage/1` | | 5,6 |
| `merge finish <ID>` | `--summary T` | P | `caster.merge.finish/1` | | 5 |
| `merge abort <ID>` | | P | `caster.merge.abort/1` | | |
| `push` | `--plan` | Rm | `caster.push/1` | | 3,5 |
| `ask add` | `--title --question --context --option K=TEXT… --default K --blocks ID… --group G` | O | `caster.ask.add/1` | `ask_add` (owner) | |
| `ask list` | `--open --cursor C --limit N` | R | `caster.ask.list/1` | `questions` (owner) | |
| `ask answer <N> <TEXT>` | | W | `caster.ask.answer/1` | | 6 |
| `ask release` | | W | `caster.ask.release/1` (the engine's waiting steps resume now, docs/design/engine.md §7) | | 6 |
| `ask board` | `--html OUT` | R | `caster.ask.board/1` | | |
| `decision add` | `--from-question N` (O) or `TEXT` (W) | O/W | `caster.decision.add/1` | | 6 |
| `decision list` | | R | `caster.decision.list/1` | | |
| `owner state` | | R | `caster.owner.state/1` | `owner_state` (owner) | |
| `hold` / `go` / `signoff <GATE>` | `--reason R` | W | `caster.owner.act/1` | | 6 |
| `allow-protected <ID>` | `--path GLOB…` `--sha HEX` `--loosen ITEM.FIELD=VALUE…` | W | `caster.owner.act/1` | | 6 |
| `attest-private` | `--remote R` | W | `caster.owner.act/1` | | 6 |
| `queue note <TEXT>` / `queue show` | `--date D` | O / R | `caster.queue.*/1` | `queue_note` (core) | |
| `executor list` / `runs [N]` | `--cursor C --limit N` (runs) | R | `caster.executor.list/1`, `.runs/1` | `runs` (admin) | |
| `executor clone <N>` | `--id ID` | M | `caster.executor.clone/1` | | 5 |
| `executor install <N>` | `--plan --yes` | M | `caster.executor.install/1` | | 5 |
| `executor smoke <N>` | | R | `caster.executor.smoke/1` | | 7,10 |
| `executor fetch <N> <ID>` | | P | `caster.executor.fetch/1` | | 4,5 |
| `run <ID>` | `--executor N --timeout MIN` (foreground; the orchestrator backgrounds it, §12.3) | O | `caster.run/1` | | 3,5,7 |
| `measure cost <TARGET>…` | `--by role\|category --compare` | R | `caster.measure.cost/1` | `cost` (economy) | 4 |
| `measure timeline <TARGET>` | `--top N` | R | `caster.measure.timeline/1` | | 4 |
| `measure context <RUN>…` | | R | `caster.measure.context/1` | | |
| `measure forks <TRANSCRIPT>` | | R | `caster.measure.forks/1` | | |
| `workflow render lanes\|review-fix` | `--ids ID… --out FILE` | R | `caster.workflow.render/1` | | |
| `hook <event>` (hidden) | | | HookOutput on stdout | | always 0 |
| `mcp serve` | `--families F,… --schema compact\|full` | | MCP stdio | | |
| `cockpit [args]` | adapter-level command: execs `caster-cockpit` beside the binary, then on PATH | W | TUI | | |
| `app [args]` | adapter-level command: starts `caster-app` (beside the binary, then on PATH) detached, after the launch handshake of app.md §4.1; `-C DIR --project ID --user-config F --data-dir DIR --hidden`; `cargo xtask install --app` puts the app beside the binary | W | desktop app | | 4 |

**Brief lint rules:**

| ID | Rule |
|---|---|
| BR001 | required section missing |
| BR002 | over `max_words`, or over the executor's limit |
| BR003 | no acceptance block |
| BR004 | no `run:` line |
| BR005 | no `entry:` line (when required) |
| BR006 | code map lacks `path:line` |
| BR007 | the ID does not match the file name or the grammar |
| BR008 | executor brief leaks a forbidden term (§12.4) |
| BR009 | a `run:` line uses the network, `git push`, `git config` or a credential path (§6.6), or the merger's policy refuses it as `accept` would (§8.3) |
| PLACEHOLDER | a line still holds the `brief new` skeleton's placeholder text (`<...>`, the sample acceptance line) |

A leak term in any brief (the static leak terms and `forbidden_terms`) and a secret (the secret lint) are reported too, under their own rule IDs.

### 8.3 Notable behaviours

**`gate run`** decides the mode, runs the gate and records the result:

- **Config.** `verify`, `fast` and `fast_paths` come from the trusted config (§4.3), never from the lane's copy of `caster.toml`.
- **Mode.** If `--fast` is not given and every staged path matches `fast_paths`, it runs `fast`. Otherwise it runs `verify` through `sh -c` (Git Bash on Windows).
- **Detach.** When the median recent duration is above `detach_after_min`, or with `--detach`, it runs the gate through `proc::spawn_detached`, writing `gate/<run>.log`, and returns `GATE_RUNNING` (exit 5). `gate wait --timeout 540` then blocks for up to 9 minutes; it can be repeated.
  - This keeps every foreground call under the Bash tool's 10-minute cap without using background tasks, which lanes must not use.
  - On Windows the child is created with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB`; if the job object forbids breakaway, it retries without that flag. Whether the child survives the end of the Bash tool call is fact V14. If it does not, the fallback is the **resumable foreground gate**: `gate.verify` may be a list of steps, and `gate run` runs steps in the foreground for up to 540 s, records the finished steps against the tree, and returns `GATE_RUNNING`; the next `gate run` continues from the first unfinished step.
- **Record.** It appends a `pass` or `fail` line to `gate.log`, keyed by `git write-tree`, only when the worktree matches the index. Otherwise the record is marked `dirty` and cannot be reused. The record's trust level is that of §6.6: a convenience, never the authority.

**`.caster/hooks/pre-commit`** is POSIX sh, generated by `caster gate install` with `verify` baked in:

1. If `gate.log` already has a `pass` for the staged tree and the current verify digest, exit 0 and say so.
2. Otherwise apply the fast-path test, which is generated as a `case` on the staged paths.
3. Run the gate and append the result to the log.
4. Run the chained hooks (§16), if any.

The hook never calls `caster`, so humans and executors are verified too. Each gate step runs without the variables git exports to a hook to locate the repository (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR` and the rest): the step finds the repository from its own directory. In a linked worktree, such as a lane, `GIT_DIR` is absolute, and a test that ran `git init` in a scratch dir would otherwise re-initialise the main repository (found 2026-11-20). The chained hooks keep git's environment. `caster gate run` applies the same rule to its shell steps (`caster-flow` `GIT_LOCATORS`).

**`.caster/hooks/pre-push`** rejects:

- any push to a remote other than `git.remote`;
- refs not in `push_refs`;
- non-fast-forward updates.

When the repository uses Git LFS, it then runs `git lfs pre-push "$@"` (§16).

**`lane commit <ID> -m S`** builds the subject and trailers from conventions, then runs `git -c core.hooksPath=<main_root>/<hooks_path> commit`, with the **main root's** hooks directory as an absolute path. This defeats the hooksPath reset that comes with worktree creation, and it means a lane's edited copy of `.caster/hooks/` is never the one that runs. Before the commit it runs, resumes or waits on the gate for the staged tree (at most 540 s per call; `GATE_RUNNING` names the command that continues), so the hook only finds the recorded pass and git's timeout never cuts a slow gate; it refuses hooks generated for another verify (`GATE_MISSING`). It then confirms that a gate record exists for the new tree. Before the gate, it refuses (`EXAM_INVALID`, nothing committed) a staged proof file of a configured specialist that the merge would refuse whatever the owner allows (specialists.md §7.6: an exam, a rubric or mutant specs that does not parse, an exam that does not lint, a rubric item the lane adds or changes that does not lint or names a golden that is no file, a noise floor no counted `proof.ran` receipt measured), so the lane fixes it instead of the owner meeting it at the merge. A full request (`gate run --full`, or the plan of a code tree) is answered only by a full pass; a fast pass never satisfies it. Every failed run keeps its log, and the error names the failing step with the log's tail.

**`brief commit`, `slice new --commit` and a hire** commit on the integration branch through the main root's hooks with `Git::commit_gated`. With caster's generated pre-commit hook there (its `caster_verify_sha8=` line), the commit must leave a pass for its exact tree: anything the commit leaves out (an unstaged change, an untracked file that is not ignored) refuses it before it runs (`DIRTY_TREE`, naming the paths), since the hook's gate would run on those files too and record nothing while git commits anyway; and a commit for whose tree the hook recorded no pass is put back (`GATE_MISSING`): the branch moves to its parent again, only while it still points at the commit, and the caller restores its index. Without caster's hook no gate runs, and the commit is a plain one.

**`accept <ID> [--on DIR]`** reads the brief from the integration branch at its brief commit (§6.6), never from the lane tree. Each `run:` line is checked with BR009 and with `check_bash` under the merger's policy (`ctx.providers.policy.spec(ctx, Actor::Merger, …)`) before it is spawned; a denied line fails with `POLICY_DENIED` and nothing runs. The lines run with a timeout of `gate.timeout_min`.

**`merge stage <ID>`** runs in the integration worktree:

1. It refuses on a dirty tree, and while a merge for another slice is staged. A hold does not block it, because finished work may still merge. The staged merge's ID is kept in `<ops>/merge.lock.json`.
2. It refuses with `REVIEW_STALE` when the lane HEAD moved after the review's `sha` (§3.3).
3. It lists the paths the lane commits change (`gitx::changed_paths`). If any matches `[guard] protected_paths` (read from the integration branch), it refuses with `PROTECTED_PATH_TOUCHED` (exit 6), naming the paths. Only an owner act `allow_protected` for this slice and those paths (`caster allow-protected <ID> --path …` on a TTY, or the typed prompt `allow-protected <ID>`) lifts the refusal.
4. It runs `cherry-pick -n` of the lane commits (from the report and the lane branch), or of `refs/caster/<exec>/<ID>`.
5. It runs `merge.regen` twice; the second run must be clean, or the command fails with `REGEN_DIRTY`.
6. It prints the FIX list.

**`merge finish <ID> --summary S`** goes through these steps:

1. It requires `review check <ID>` to be clean (no undecided finding).
2. It re-runs the acceptance `run:` lines on the merged tree through `ctx.providers.gate.accept`, with the brief and its `run:` lines read from the integration branch and policy-checked as in `accept`.
3. It runs the gate through `ctx.providers.gate.run`, with `verify` read from `git show HEAD:caster.toml` (the integration HEAD before this merge), so a staged change to `caster.toml` cannot weaken the gate that judges it.
4. It appends the STATUS line, renders the review to `paths.reviews` when `commit_rendered` is set, and commits with the merge subject and trailers through the hook.
5. It records `merged`.

**`push`** is the only route to the remote for any agent: R-GIT-01 denies raw `git push` to every hook-observed role, orchestrator included. It fails with `PUSH_REMOTE` (or `NOT_PRIVATE`, as marked) unless all of these hold:

- the remote URL matches `remote_url`, when one is set;
- the origin is known to be private (`NOT_PRIVATE`), according to `git.require_private`:
  - `"verify"` (default): `doctor` or `push` checks through the forge CLI (`gh repo view --json visibility` for GitHub; other forges have no built-in check and need `attest`). The result is cached in `<ops>/private-origin.json`, keyed by the remote URL, for 24 hours; a changed URL invalidates it; "never verified" refuses;
  - `"attest"`: an owner act `attest_private` for this exact remote URL, recorded in the ledger; a changed URL needs a new attestation;
  - `false`: no check, for public projects;
- the branch is the integration branch;
- the push is a fast-forward;
- a gate pass exists for HEAD's tree;
- the caller is not a subagent.

When all hold, it runs `Git::push` (§7.4): an explicit full refspec, `push.default=nothing`, `--porcelain`, `--no-recurse-submodules`, `--no-follow-tags`, never with force. It records `pushed`. The `verify` mode needs an authenticated `gh` on the machine; doctor check `GIT006` reports when it is missing.

**`up`** is an owner act. Through `ctx.providers.launcher` it starts `claude --bg "/caster:orchestrate <nonce>"` with `CASTER_ROLE=orchestrator` and `CASTER_UP_TOKEN=<nonce>` in the session's environment, after writing `<ops>/up-token.json` (`{nonce, created, expires: +10 min}`). The session is registered as orchestrator only when it presents that nonce (§10.4), and the token is consumed on first use. It then prints the job's short ID.

**`doctor`** runs `ctx.checks`. Each check has an ID, a severity, evidence and a fix command. The families are CFG (config, scope), GIT (hooks path, chained managers `GIT004`, LFS delegates `GIT005`, forge CLI for private-origin checks `GIT006`), PLG (plugin version and tree hash), MCP and HK (configured commands resolve), AGT (agent types load, no vendored binaries), WT (stale worktrees), WIN (path length `WIN001`), DEC (DECISIONS append-only), CTX (context budgets), RUL (rules live), FCT (unverified Claude Code facts, §20) and BIN (`BIN001`: another `caster` executable earlier on PATH, as `which -a` would show; an unrelated CLI shares the name), all in caster-doctor, plus EXE (executor install, guard, sparse tree leak lint `EXE003`) in caster-exec.

**`report`** writes a redacted bundle:

- included: versions, the effective config with home paths replaced by `~`, the doctor report, the last 50 ledger lines without prompt text, and `hooks.log`;
- never included: credentials or transcripts.

**`workflow render`** emits Claude Code Workflow scripts for chains of slices, rendered from the same lane contract source as the lane agent (§16). The rendered scripts:

- start with a preamble step that runs `caster owner state --json` and `caster brief lint <ID>` for every slice, and stops the workflow when a hold is active or a brief fails, because the launch checks of §10.4 may not see Workflow-internal agents (V13);
- contain no commit, push or SendMessage steps;
- use only foreground commands with a timeout of 600 s or less.

## 9. MCP server

`caster mcp serve` speaks stdio, newline-delimited JSON-RPC 2.0, protocol `2025-06-18`. It is hand-written (no SDK, no async) over the Registry.

**Protocol.**

- `initialize` returns `capabilities: {tools: {}}`, `serverInfo` and `instructions` of 600 characters or fewer.
- `tools/list` returns, for each tool: `inputSchema` and `outputSchema` (from schemars), `annotations.readOnlyHint` (true for effect R), and a description of 200 characters or fewer.
- `tools/call` returns `structuredContent` (the op's data), the same JSON as a text block, and `isError` set for op failures.
- Unknown tools and invalid arguments are JSON-RPC errors, code -32602.
- Logs go to stderr only.

**Profiles.**

- **Schema profile.** `--schema compact` is the default. Input schemas keep their types and lose annotations (descriptions, titles, examples); each input schema's `required` lists the arguments the op's command line requires. Output schemas keep only their top-level property names, each named once (under `required` when every result carries it, under `properties` otherwise), which every valid result matches; a tool call without a required argument is refused with -32602; the types are in `--schema full`, which serves the complete schemars schemas (several times larger).
- **Families.** `--families` defaults to `core,review,owner,economy,recovery`; `admin` is opt-in.
- **Result size.** List tools take `cursor` and `limit` and return `next_cursor`; a list call without a `limit` is halved until its page fits about 2k tokens. Other results are not truncated (a result over 2k tokens is logged to stderr): `doctor`, `brief_lint --all`, `cost` and `status --full` can exceed it on a real project, so the orchestrator prefers `status --card`, `brief_lint <ID>` and narrow `cost` targets.
- **Budgets.** `evals/mcp_budget.toml` fixes the token budget per tool for the listing and for one representative call. The listing for the default families must stay under 1,800 tokens. `xtask check`, which the commit gate runs, runs `xtask budgets` against these.

**Tools.** The tool names are the MCP column of §8.2:

- `status`, `next`, `slice`, `slices`, `brief_lint`, `lane_plan`, `lane_report`, `gate_last`, `queue_note`
- `review_packet`, `review_digest`, `decide`
- `questions`, `ask_add`, `owner_state`
- `budget`, `quota`, `cost`
- `recover`
- `doctor`, `runs`, `merge_plan`

Each tool's input schema is the op's `Input` and its output schema is the op's `Output`. The registry refuses to register an MCP op whose effect is anything but R or O. **Nothing that commits, merges, pushes, starts a run, or acts for the owner is ever an MCP tool.**

**Role gating.** The MCP server cannot see which agent is calling it, so the PreToolUse hook on `mcp__plugin_caster_team__.*` gates by `agent_type` (§10.4). Plugin subagents that list `tools` explicitly only get the MCP tools they name, so each agent file lists exactly its row below by full name (`mcp__plugin_caster_team__status`, …); the hook is the second layer.

| Role | May call |
|---|---|
| lanes | `status`, `slice`, `slices`, `brief_lint`, `gate_last`; `ask_add` in an engine step's session only (engine §7, E2) |
| scribe | the lane tools plus `queue_note` |
| reviewer, brief-writer | `ask_add` in an engine step's session only (engine §7, E2); none otherwise |
| fixer, planner, decider | `ask_add` in an engine step's session only (engine §3.2, E3); none otherwise |
| digest | none |
| orchestrator | everything |

**Outside an caster repo** (no known project, §4.3), `tools/list` returns an empty list and `initialize` says so in `instructions`. **Binary resolution.** In the default local distribution (§10.1), `setup` writes the absolute path of the `caster` binary into the materialised `.mcp.json` and `hooks.json`, so neither depends on the `PATH` that a GUI-launched Claude Code inherits. The `github` distribution relies on `PATH` (V1); doctor `MCP001` and `HK001` check that the configured command resolves.

## 10. The Claude Code plugin

### 10.1 Manifests and distribution

**`plugin/.claude-plugin/plugin.json`:**

```json
{"name":"caster","displayName":"caster","version":"0.1.0",
 "description":"Run a project with a team of agents: orchestrator, lanes in worktrees, blind review, serialized merges, owner gates.",
 "author":{"name":"Casadororo"},"repository":"https://github.com/Casadororo/caster",
 "keywords":["agents","orchestration","worktrees","review","methodology"]}
```

There are no component keys. The default layout (`skills/`, `agents/`, `hooks/hooks.json`, `.mcp.json`) is discovered automatically, which avoids double registration. There is no `license`: the repository is private, all rights reserved, and the plugin is never published (§20, Q1).

**`.claude-plugin/marketplace.json`** (repository root):

```json
{"name":"caster-team","owner":{"name":"Casadororo"},
 "plugins":[{"name":"caster","source":"./plugin","version":"0.1.0","category":"development",
   "description":"caster team methodology: skills, agents, hooks, MCP"}]}
```

**`plugin/.mcp.json`:**

```json
{"mcpServers":{"team":{"command":"caster","args":["mcp","serve"]}}}
```

The tools then appear to Claude Code as `mcp__plugin_caster_team__<tool>`.

**Distribution: the local mode is the default.**

- The `caster` binary embeds `plugin/` through caster-adopt with `include_dir`.
- `caster setup --plugin local` materialises it at `<data_local_dir>/caster/marketplace/`, with a generated `marketplace.json` named `caster-local`. Materialising rewrites the `command` of `.mcp.json` and of every `hooks.json` entry to the absolute path of the running `caster` binary (§9).
- It then calls `PluginSource::marketplace_add(<dir>)` and, in the project, `PluginSource::install("caster@caster-local", Local)`, which caster-claude runs as `claude plugin marketplace add` and `claude plugin install`.

This gives three properties:

- the plugin version always equals the binary version;
- no GitHub access is needed;
- nothing machine-specific is committed.

**Versions of the materialised plugin.** The local marketplace's plugin version is `<crate version>+<sha8 of the embedded plugin tree>`. When the hash differs from the installed one, `setup` calls `PluginSource::update`, and if the installed copy still differs afterwards (V17) it uninstalls and reinstalls. This keeps development builds with an unchanged crate version from running a stale cached plugin. **Upgrading** is re-running `caster setup` after installing a new binary; there is no separate `update` command in v0.1.

`--plugin github` instead uses `Casadororo/caster` with `--scope project`, for teams that share access.

`doctor` check `PLG002` fails when the plugin version or tree hash differs from the binary's.

### 10.2 Skills (`plugin/skills/<name>/SKILL.md`)

Every skill follows these rules:

- `description` plus `when_to_use` stays at 1,000 characters or fewer (Claude Code truncates at 1,536), with the key use first and the negative triggers stated there ("Not for …"), because the body loads only after the skill has triggered.
- The body also begins with a short "When not to use".
- It stays under 300 lines.
- Its references load on demand.

**Budgets.** The skill listing costs 1,500 tokens or fewer in total, measured by `xtask budgets`. Only `caster` is model-invoked in the main session; the others are user-invoked or preloaded into a subagent, so the trigger evals cover `caster` only. If a later skill becomes model-invoked, it gets its own eval set.

| Skill | Invocation | Outline |
|---|---|---|
| `caster` | model (router) | You are in an caster repo. Read state with the MCP `status`/`next` or `caster status --card --json`. Never read diffs, logs or docs; ask `caster:digest`. Table of job → agent/command. Hygiene card. `references/`: `lifecycle.md`, `owner.md`, `economy.md`, `recovery.md`, `executors.md`, `commands.md` |
| `orchestrate` | `/caster:orchestrate`, `disable-model-invocation` | Become the orchestrator. The hook registers the session (only under the conditions of §10.4). Loop: card → `next` → do the top action with its `do` payload → repeat. Batch merges. Push with `caster push`. Report to the owner in 5 lines, in the owner's language. Ask through `ask_add` with a default and keep working on that default. Nothing new starts while on hold |
| `brief` | preloaded into brief-writer; `/caster:brief <ID>` | Brief anatomy (§6.6), code map from Grep `-n`, the acceptance block with an `entry:` test, the lint loop (`caster brief lint`), and the executor variant |
| `lane-contract` | preloaded into lane; `user-invocable: false` | Generated from `templates/lane/contract.md.j2`. Steps: `caster lane setup`; build; test through the entry point; `caster lane commit`; the report format. Rules: foreground only (timeout ≤ 600000 ms), long gates use `gate run --detach` + `gate wait`, scratch in `build/<ID>/`, never push |
| `review-contract` | preloaded into reviewer | Read the packet, check each claim against the code at the sha (`git show`, read-only), and return `caster.review/1` JSON. Reviewers can be wrong; evidence is required |
| `merge-contract` | preloaded into merger | `merge stage` → for each FIX item, verify then fix (or hand it to `caster:fixer`) → `merge finish` → 5-line digest. On conflict, stop and report with `file:line`. Never push |
| `recover` | `/caster:recover` | After `/login`: run `recover`. Resume Agent lanes with SendMessage while this session still knows them; otherwise re-launch from the surviving worktree with the `relaunch` payload. Resume workflows with `resumeFromRunId`. Never message a workflow agent. Restart cut workflow agents |
| `executor` | `/caster:executor` | Route a narrow slice with a known cause: executor brief (≤ `brief_max_words`, leak lint) → `caster run` with the Bash tool's `run_in_background` → `executor fetch` on completion → review it like a lane. A/B method before routing |
| `adopt` | `/caster:adopt` | `caster init --plan`, owner approval, `setup`, `doctor`, the first slice end to end |
| `hold`, `go`, `signoff` | `disable-model-invocation`; owner-typed | Body: acknowledge in one line. The UserPromptSubmit hook records the act; the skill itself does nothing |

### 10.3 Subagents (`plugin/agents/*.md`, invoked as `caster:<name>`)

Plugin agents ignore `permissionMode`, `hooks` and `mcpServers`. Their restrictions are therefore enforced by the hooks, keyed on `agent_type`. The `skills:` reference form is checked in verify item V2.

```yaml
---
name: lane
description: Builds one caster slice from its brief in an isolated worktree and commits through the project gate. Use only when the orchestrator launches a slice with the prompt from `caster lane plan`. Not for reviews, merges or questions.
tools: Bash, Read, Edit, Write, Grep, Glob, WebFetch, WebSearch, mcp__plugin_caster_team__status, mcp__plugin_caster_team__slice, mcp__plugin_caster_team__slices, mcp__plugin_caster_team__brief_lint, mcp__plugin_caster_team__gate_last
model: opus
effort: high
isolation: worktree
skills: [lane-contract]
color: green
---
Slice contract: follow lane-contract. Start: `caster lane setup --id <ID>`, `git status && git log -3`, then read only the brief.
```

| Agent | Model / effort | Tools | Notes |
|---|---|---|---|
| `lane` | opus / high | as above | prompt from `lane plan`, for example: `Slice G1-S2. Brief docs/process/briefs/G1-S2.md (sha 3f2a91c0). Base 4be1c07. Picks: none.` |
| `reviewer` | sonnet | Read, Grep, Glob, Bash | `skills: [review-contract]`, `color: blue`; read-only enforced by hooks (allowlist, §11); its prompt must be the review packet (§10.4) |
| `fixer` | opus / medium | Bash, Read, Edit, Write, Grep, Glob | verifies each finding first; reports rejected claims with evidence |
| `brief-writer` | sonnet | Read, Grep, Glob, Bash, Write | `skills: [brief]`; writes are confined to `paths.briefs`; ends with a clean lint |
| `merger` | sonnet | Bash, Read, Edit, Write, Grep, Glob | `skills: [merge-contract]`; confined to the integration worktree |
| `scribe` | haiku | Bash, Read, Write, the lane MCP tools, `mcp__plugin_caster_team__queue_note` | queue notes, STATUS wording, owner summaries in the owner's language |
| `digest` | haiku | Read, Grep, Glob, Bash | the orchestrator's eyes: reads one log, doc or diff and returns 10 lines or fewer with `file:line`; read-only allowlist like the reviewer |
| `planner` | sonnet | Read, Grep, Glob | engine plan steps only, no `color:`; confined as a reviewer by the hooks; returns the slices as structured output (engine §3.2) |
| `decider` | sonnet | Read, Grep, Glob | engine decide steps only, no `color:`; confined as a reviewer by the hooks; returns its decisions as structured output (engine §3.2) |

**Fallback when plugin agents fail to load** (incident 2.1.309): `caster lane plan --inline` emits a prompt for `general-purpose` that carries the whole contract. `doctor` check `AGT002` verifies that the agent types load.

### 10.4 Hooks (`plugin/hooks/hooks.json`)

**File shape.** `plugin/hooks/hooks.json` wraps the event map in a top-level `"hooks"` key: `{"hooks": {"PreToolUse": [{"matcher": "...", "hooks": [ ... ]}], ...}}`. `cargo xtask hooks-json` checks the wrapper, that every handler named exists, that no entry has `async`, `asyncRewake` or an `if` field, and that every matcher is a plain alternation.

**Matchers.** The table below escapes `|` as `\|` for Markdown only; the JSON value is the plain alternation, for example `"matcher": "Bash|PowerShell"`.

**No `if` filters.** A permission-rule filter such as `Bash(git commit *)` does not match `git -C dir commit` or `git -c core.hooksPath=… commit`, which is exactly the form `lane commit` uses. Entries therefore carry no `if`; each handler lexes the command itself and returns at once when it has nothing to do.

**Entry format.** Every entry has this shape:

```json
{"type":"command","command":"caster","args":["hook","<handler>"],"timeout":5,"onFailure":"<value>"}
```

- It uses exec form: no shell and no quoting, and it works on Windows without Git Bash. In the local distribution `command` is the absolute path of the binary (§9).
- `onFailure` is set explicitly (V3): the **blocking** value on PreToolUse entries, so that a missing or crashing binary stops tool calls instead of silently allowing them; the non-blocking value on every other event. What Claude Code does when the command cannot be spawned at all is fact V16.

**Handler failure policy.** Handlers always exit 0 and express decisions in JSON.

- **Not a known project** (§4.3): exit 0 with empty output within 5 ms.
- **Known project, trusted config missing or invalid**: run the universal rules of §4.3 and return a `systemMessage` "caster config invalid: <code>; universal rules only". Nothing is allowed wholesale.
- **Internal error or panic in a handler**: logged to `hooks.log`. PreToolUse answers with a deny and a generic reason for every subagent role (and whenever the input carries an `agent_id` but the role could not be resolved); the orchestrator and interactive sessions get an allow plus a `systemMessage` "caster guard degraded: <reason>". Other events return a `systemMessage` only.
- **Backstops**: the git hooks, the pre-push guard, the merge gate (authoritative) and the remote's branch protection.
- `caster-guard` (executors) fails closed.

**What hooks say.** `additionalContext` is always factual: states, counts and IDs, never instructions or `do` payloads (§6.4). Denials name the rule, the reason and the exact command to use instead.

| Event | Matcher | Handler | Behaviour |
|---|---|---|---|
| SessionStart | `startup\|resume\|compact\|clear` | `session-start` | (1) Version handshake: if the binary major differs from the plugin's, or its minor is lower, return a `systemMessage` with `VERSION_SKEW` and the fix. (2) Role: when the env carries `CASTER_UP_TOKEN` matching an unexpired, unconsumed `<ops>/up-token.json`, consume it and register the session as orchestrator (`session.role` via `up_token`; whether the env reaches hooks is V12). `CASTER_ROLE` alone registers nothing. (3) Write `CASTER_AGENT_SHELL=1` and `CASTER_SESSION=<id>` to `$CLAUDE_ENV_FILE` (V4), so every Bash command in the session carries the agent marker. (4) For the orchestrator: `additionalContext` = the StatusCard as fact sentences without `do` payloads (≤ 1,500 chars), plus the recovery facts after a recorded `cut`. (5) Always state the hold if one is active |
| UserPromptSubmit | (all) | `user-prompt` | (1) Orchestrator registration: the prompt `/caster:orchestrate <nonce>` with a valid unconsumed up token (the fallback when the env does not reach hooks, V12), or a bare `/caster:orchestrate` typed under the owner-prompt conditions of (2). (2) Owner acts: the trimmed prompt must match exactly a go word, a hold word (with optional reason), `signoff <gate>`, `allow-protected <ID>` (or `allow-protected <ID> <sha8> --path …`, the commit-bound form of specialists §9.3), `attest-private`, `/caster:hold\|go\|signoff`, or an answer form `Q<n>: <text>`. Refused (never an owner act) when the env has `CASTER_AGENT_SHELL` (a nested session started by an agent; `CLAUDECODE` cannot serve here, because Claude Code may set it for every hook process), when the session entrypoint is print/SDK (V5), or when the prompt contains a relay marker from `fixtures/hooks/relay_markers.toml` (V6). Recorded as `owner.act` with `{user_prompt:{session_id, prompt_sha}}`. Answer text passes the secret lint first; on a hit nothing is recorded and `additionalContext` says "answer not recorded: it matches the <class> pattern". (3) While on hold: `additionalContext` "Work on hold since 14:05 (reason)." |
| PreToolUse | `Bash\|PowerShell` | `pre-tool-use` | Policy (§11) for the resolved role. A correction is a deny whose reason carries the exact command to run instead (for a plain `git commit` in a lane: `Use: caster lane commit G1-S2 -m "…"`); no `updatedInput` is ever returned, because a rewrite needs `permissionDecision: allow`, which would also skip the user's own permission prompt. Orchestrator context guard. Output: `permissionDecision` deny with `R-xxx: <reason>. Use: <command>` |
| PreToolUse | `Edit\|Write\|MultiEdit\|NotebookEdit` | `pre-tool-use` | Path policy: lanes and fixer only inside their worktree and never on a protected path (R-LANE-04), STATUS or DECISIONS; merger only inside the integration worktree (R-PATH-03); reviewer and digest always denied; brief-writer only under briefs; nobody writes `<git-common-dir>/caster/**`, the ops dir, credential paths or executor homes |
| PreToolUse | `Read\|Grep\|Glob` | `pre-tool-use` | Credential paths (built-in list plus `policy.secret_paths`) and executor homes denied for every role. Reviewer, digest, planner and decider: also `paths.reviews`, `paths.decisions` and the ops dir (R-REV-02), so a review never sees another review or a decision. Orchestrator: `Read` of a file longer than `max_read_lines` without `limit` → deny or warn: "ask caster:digest" |
| PreToolUse | `Agent\|Task` | `pre-tool-use` | **Lanes** (`caster:lane`, or a prompt whose first line is `Slice <ID>.`): the brief exists, is committed on the integration branch, and lints clean; no hold for roles in `hold_blocks`; the budget verdict is not `hold` (`slow` → `ask`), read from `snapshot.json`, which is recomputed through the injected `card` function when older than `snapshot_max_age_min` (failure → `ask`); a missing `Base` → deny with the exact prompt from `lane plan`. Registers the pending launch, keyed by the ID on the first line, in `lanes.json`. **Reviewer** (`caster:reviewer`): the SHA-256 of the prompt must equal a packet hash recorded by `review packet` in `<ops>/reviews/*.packet.json`; otherwise deny, with the packet text when it fits under 9,000 characters (R-REV-03). Off-role model → `additionalContext` note |
| PreToolUse | `Workflow` | `pre-tool-use` | The hold and budget checks of the Agent entry, for every slice the workflow names. Whether this event fires is V13; the preamble of `workflow render` (§8.3) is the backstop |
| PreToolUse | `SendMessage` | `pre-tool-use` | Allowed only when `to` is a lane recorded in `lanes.json` with `kind = "agent"`, or a session in `sessions.json`. Everything else is denied for the orchestrator and subagents: a workflow agent with "forks a second live copy; use resumeFromRunId", any other target with "not a recorded caster agent; use the relaunch action of `recover`". Interactive sessions get `ask` for unknown targets |
| PreToolUse | `mcp__plugin_caster_team__.*` | `pre-tool-use` | Role gating (§9) |
| PostToolUse | `Bash` | `post-commit` | Returns at once unless a lexed segment is a `git … commit` (any `-C`/`-c` form) or `caster lane commit`. Then: read the new HEAD tree; with no gate pass for it, return `decision: block`, reason "commit <sha7> skipped the gate (R-GIT-02); run `caster gate run` now; the merge re-runs it". Record `commit` with its gate evidence |
| SubagentStart | (all) | `subagent-start` | Record `lane.started` (agent_id, agent_type, worktree root from cwd, branch, base = HEAD), reading branch and HEAD through the worktree's gitdir file with no git spawn, in the ledger and `lanes.json`. The pending launch is matched by the prompt's first line when the input carries it (V11); otherwise the lane's own first command, `caster lane setup --id <ID>`, completes the record. For lane and merger: `additionalContext` stating the setup command and the scratch dir |
| SubagentStop | (all) | `subagent-stop` | Lane-type: parse `last_assistant_message` as a LaneReport → `lane.reported`; malformed (an `Accepted:` that does not start with yes, partly or no included, the engine's check of a build's or fix's report) and `!stop_hook_active` → `decision: block` once, with the format; still malformed once blocked → nothing recorded, the lane `stopped`. Reviewer: `extract_json` → validate `caster.review/1` → `<ops>/reviews/<key>.json` + `review.recorded`; invalid → block once with the schema error. All: `cost` from `agent_transcript_path` (injected caster-claude parser) → ledger |
| StopFailure | (all) | `stop-failure` | Record `cut` (error class, running lanes from `lanes.json`) as the recovery anchor. If it does not fire for subagent cuts (V15), `recover` also treats a lane without a report whose transcript went idle after the last `cut` or rate-limit error as cut |
| PreCompact | (all) | `pre-compact` | Refresh `snapshot.json` through the injected `card` function |

**Timeouts.** PreToolUse gets 10 s, because it fails closed. UserPromptSubmit and SubagentStart get 5 s. SessionStart and PreCompact get 10 s. SubagentStop gets 15 s.

**Latency budget.** p95 under 50 ms for one spawned `caster hook pre-tool-use` on a local Windows machine, for the optimised binary (`cargo test -p caster --release --test hook_latency`, a separate step from the workspace tests; it measures up to three rounds of 200 spawns and holds the best round to the budget, because a busy machine slows one round while a slower binary slows all of them); `cargo xtask ci --nightly` runs it and appends the best p95 to `build/ci/hook-latency.tsv`, the local trend. The debug build that the default `cargo test` runs only guards against a gross regression (median under 500 ms), so a busy machine cannot make the commit gate fail. Every Bash call costs two spawns (PreToolUse and PostToolUse). To keep within budget:

- PreToolUse never spawns git; raw pushes are denied outright (R-GIT-01), so no remote lookup is needed.
- It parses config once per process.
- It never reads the ledger; it reads only `sessions.json`, `lanes.json` and `snapshot.json`. The only slower path is the stale-snapshot recompute on an Agent launch, which is rare.
- **Native first layer.** The settings fragment (§16) adds Claude Code `permissions.deny` rules for the credential paths and for `Bash(git push *)`, which Claude Code applies without spawning anything; the hooks remain the authoritative layer.

### 10.5 Role resolution and owner provenance

**Role resolution**, first match wins:

1. `CASTER_SANDBOX` or an executor marker → `executor`. This is guard-only; a Claude hook should not see it.
2. `agent_type` = `caster:<name>` → that role.
3. Any other `agent_type` or `agent_id` → `subagent`. It gets the lane restrictions except worktree confinement, which is the conservative choice.
4. `CASTER_ENGINE_STEP` set (a session the engine started, engine.md §5) → the role that step's one-time token registered for this session, else `digest`, which writes nothing. Never `interactive`, so forging the variable only lowers rights; the hook's failure paths, which resolve no role, deny such a session's tool calls as a subagent's (engine.md §5).
5. `session_id` registered in `<ops>/sessions.json` → its registered role. Registration happens only through a one-time token (the up token for the orchestrator, a step token for an engine step) or an owner-typed `/caster:orchestrate` (§10.4), never because a prompt merely starts with that text in a nested or relayed session.
6. Otherwise → `interactive`, which gets the universal rules plus R-GIT-01's raw-push denial.

The resolved role is also published as a matrix: `methodology/rules.toml` lists, for each rule, the roles it applies to and its strength (§15).

**Owner provenance.** An owner act exists only as an `owner.act` ledger line with one of these provenances:

| Provenance | Comes from |
|---|---|
| `user_prompt` | the UserPromptSubmit handler, under the conditions of §10.4 |
| `tty` | an Effect::Owner CLI op run with `caps.owner_act` |
| `cockpit_key` | cockpit's own hold key, in the owner's terminal |
| `app` | the desktop app: an owner click confirmed in a native dialog, while the app's owner check passes (no agent marker, no agent host among its ancestors, a launch proof; app.md §4.1) |

Five layers keep an agent from producing one:

- Agents cannot reach a TTY.
- SessionStart puts `CASTER_AGENT_SHELL` into every agent Bash command.
- Policy denies agent Bash launches of `claude` in print, background, attach, resume or respawn mode.
- Policy denies owner commands (`caster hold|go|signoff|up|ask answer|allow-protected|attest-private`).
- The prompt-side checks reject nested and relayed prompts.

For the desktop app two more apply: policy denies agent launches of `caster app` and `caster-app` by any path and through the indirect forms of app.md §4.1 (R-OWN-01), and the app records an act only while `Capabilities::compute_desktop` grants `owner_act`, which needs the ancestor walk in place of a TTY (app.md §4.1).

## 11. Policy engine and guard

`caster-policy` is pure: it performs no I/O except an optional canonicalisation callback.

```rust
pub struct PolicySpec { pub actor: Actor, pub remote: String, pub integration: String, pub push_refs: Vec<String>,
    pub protected: Vec<String> /* branches */, pub protected_paths: Vec<String> /* [guard], expanded */,
    pub protected_exempt: Vec<String> /* a lane's or fixer's exemption, `!` takes back out (specialists §9.3) */,
    pub hooks_path: String,
    pub roots: Roots, pub secret_paths: Vec<String>, pub denied_commands: Vec<CommandMatch>,
    pub owner_commands: Vec<Vec<String>>,  // e.g. ["caster","go"]
    pub test_commands: Vec<String> /* gate.verify, gate.fast, review.test_commands: the reviewer allowlist */,
    pub deny_bash: Vec<BashRule>, pub orchestrator_guard: GuardMode, pub max_read_lines: u32, pub fail: FailMode }
pub enum CommandMatch { Name { name: String, args: Vec<String> }, Sha256 { basename_sha256: String } } // Sha256: executor specs
pub enum Actor { Interactive, Orchestrator, Lane, Fixer, Reviewer, BriefWriter, Merger, Scribe, Digest, Subagent, Executor }
    // with the `primary` feature off, only Executor exists
pub struct Roots { pub worktree: Option<PathBuf>, pub repo: PathBuf, pub integration: Option<PathBuf>, pub briefs: Option<PathBuf>,
    pub reviews: Option<PathBuf>, pub decisions: Option<PathBuf>, pub git_common: Option<PathBuf>, pub ops: Option<PathBuf>,
    pub executor_homes: Vec<PathBuf>, pub home: Option<PathBuf> }
pub enum Verdict { Allow, Deny { rule: &'static str, reason: String, hint: Option<String> /* the exact command to use */ },
    Ask { rule: &'static str, reason: String } }
pub enum Shell { Sh, PowerShell }
pub fn check_bash(p: &PolicySpec, command: &str, shell: Shell, background: bool) -> Verdict;
pub fn check_path(p: &PolicySpec, raw: &str, cwd: &Path, access: Access, canon: &dyn Fn(&Path) -> Option<PathBuf>) -> Verdict;

// Executor side: the only spec the guard reads. No secret paths, no ops or Claude roots: everything outside the clone is denied.
pub struct GuardSpec { pub clone: PathBuf, pub read_also: Vec<PathBuf> /* shim dir, temp */, pub remote: String,
    pub integration: String, pub hooks_path: String, pub denied_commands: Vec<CommandMatch> /* Sha256 only */, pub fail: FailMode }
pub fn guard_check(g: &GuardSpec, input: &GuardInput) -> Verdict;   // reasons are always neutral (§7.6)
```

**Lexer.** It parses the command properly instead of stripping quotes, which was the origin guard's approach.

- Segments are split on `; && || | & newline`.
- It handles single and double quotes, escapes, and PowerShell backtick escapes.
- `$( )` and backticks become nested segments.
- It unwraps these wrappers to find the real command: `sh|bash|zsh -c STR`, `pwsh|powershell -Command|-c STR`, `cmd /c`, `eval STR`, `env K=V cmd`, `command`, `exec`, `nohup`, `time`, `xargs cmd`, `git -C dir`, `git -c k=v`.
- Environment prefixes are kept with the segment they apply to: POSIX `K=V cmd`, `env K=V cmd`, and PowerShell `$env:K = "V"` (which applies to every later segment of the same command).
- Recursion stops at depth 3.
- Message arguments (`-m`, `--message`, `-F`, `--file`) are data, never commands, so a flag inside a commit message cannot trip a rule.
- A command name that is dynamic (`$X`, `$(…)`, `iex`) is denied for subagents and executors ("write the command literally") and allowed for the orchestrator and interactive roles.

**Git argv model.** Git accepts unique prefixes of long options and bundled short flags, so the model normalises both before any rule looks at them:

- each subcommand rules care about (`commit`, `merge`, `push`, `config`, `reset`, `rebase`, `branch`, `checkout`, `switch`, `worktree`, `clean`) has a table of its long options; an abbreviation that is a unique prefix (`--no-verif`, `--forc`) is expanded to the full option, and an ambiguous one is denied for subagents;
- bundled short flags are split (`-an` → `-a -n`), and `--opt=value` is split into option and value;
- global options before the subcommand (`-C`, `-c`, `--config-env`, `--git-dir`, `--work-tree`, `--exec-path`) are parsed, not skipped.

**Built-in rules.** The ID of each rule maps to one row of `methodology/rules.toml`.

| Rule | Applies to | Denies |
|---|---|---|
| R-GIT-01 | every hook-observed role, orchestrator and interactive included; executors | any raw `git push`, and the push-capable `gh repo sync` and `gh pr merge`; the only route is `caster push` (§8.3). Humans pushing from a terminal meet the pre-push hook instead |
| R-GIT-02 | all | `--no-verify` and its unique prefixes; `-n` on commit or merge, also bundled (`-an`); `-c core.hooksPath=` other than the project's hooks dir (relative, or the main root's absolute path); `--config-env`; `git config … core.hooksPath`; the env prefixes `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_*`, `GIT_CONFIG_VALUE_*`, `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_DIR`, `GIT_WORK_TREE`, `HUSKY=0`, `SKIP=`, `LEFTHOOK=0` |
| R-GIT-03 | all | rewriting protected branches: `reset --hard` / `rebase` / `commit --amend` / `filter-branch` / `filter-repo` while on a protected branch, and `branch -D` or `-f` of a protected branch; for every agent, on any branch, a replace ref: `git replace`, an argument naming `refs/replace`, `update-ref --stdin`, `fast-import` |
| R-GIT-04 | subagents | `checkout`/`switch` to a protected branch; `worktree add/remove`; `clean -fdx` outside scratch; any `git config` write (only `--get`, `--get-all`, `--list` and `--show-origin` forms pass) |
| R-REV-01 | reviewer, digest, planner, decider | everything not on the **read-only allowlist**: git read verbs (`log show diff status rev-parse ls-files ls-tree cat-file grep blame merge-base describe for-each-ref shortlog name-rev`, `branch`/`tag` with list flags only, `worktree list`); read-only utilities (`ls cat head tail wc grep rg sort uniq cut diff cmp stat file pwd echo printf`, and `find` without `-delete`, `-exec` or `-fprint`); `caster` ops with effect Read; and the configured `test_commands` exactly as configured (no other argument, no environment prefix but locale and display variables or what the configured text sets), run inside the lane worktree outside `build/`. Each allowlisted command, its wrappers included, runs by its bare name looked up on PATH: not by a path or a file name, not through cmd, `start` or `Start-Process` (they search the current directory first; cmd's internal commands still run), not through a package or build runner, not from `build/` or after the cwd is lost, and with git or `caster` not pointed at `build/` (SEC.d). Redirections may target only `build/<ID>/`. `sed -i`, `cp`, `tee`, `rm` and `python -c` therefore fail by default |
| R-REV-02 | reviewer, digest, planner, decider | reads of `paths.reviews`, `paths.decisions` and the ops dir, through the Read, Grep and Glob tools and through Bash arguments |
| R-REV-03 | orchestrator | launching `caster:reviewer` with a prompt that is not a recorded review packet (checked in the Agent hook, §10.4) |
| R-OWN-01 | all agents | `caster hold\|go\|signoff\|up\|ask answer\|allow-protected\|attest-private\|decision add <text>`, and `cockpit` |
| R-CLAUDE-01 | all agents | `claude` with `-p/--print/--bg/attach/respawn/resume/--continue/rm/stop`; `caster hook …`, caster's hook entry, which only Claude Code runs (engine §5) |
| R-LANE-01 | subagents | `run_in_background: true` ("foreground, timeout ≤ 600000 ms") |
| R-LANE-04 | lane, fixer, subagent (executor commits that touch protected paths are refused at `merge stage`) | writes to `[guard] protected_paths`, through Edit/Write tools and through Bash write targets (redirections, and the destinations of `cp`, `mv`, `tee`, `rm`, `sed -i`, `touch`, `mkdir`, `ln` as the lexer identifies them), except a lane's or fixer's write that reaches only paths its `protected_exempt` covers (strict containment, specialists §9.3) |
| R-PATH-01 | all | read or write of a credential path or an executor home; for every agent, any read of the engine's step tokens (`@ops/engine/tokens/`, engine §5); writes into the git-common `caster/` dir or the ops dir, including redirections |
| R-PATH-02 | lane, fixer | writes outside the worktree root |
| R-PATH-03 | merger | writes outside the integration worktree |
| R-CTX-01 | orchestrator | `git diff` without `--stat/--name-only/--name-status/--shortstat/--quiet/--exit-code`; `git show` or `log -p` with patches; `cat/type/Get-Content/less/more` of `*.log` or of files above `max_read_lines`, unless piped to `head`, `tail` or `grep` |
| R-PROJ-* | per config | `[policy] deny_bash` rules (regex plus optional `unless`) |
| R-EXEC-01 | executor | everything in R-GIT-*, plus any path outside the clone (read or write), plus the primary's tools, which are passed as hashed `denied_commands` (§12.2); every message is neutral (§7.6) |

The table is the hook-side view. `methodology/rules.toml` holds the full **role × rule matrix** (`applies_to`) and each rule's `strength` (§15), so the docs state exactly what is enforced and how hard.

**Where the deny lists come from.** The R-OWN-01, R-CLAUDE-01 and R-PATH-01 command and path lists are filled into the `PolicySpec` by `caster_hooks::policy_spec` on the Claude side. On the executor side, `caster-exec` builds a `GuardSpec`, which has no named lists at all. The policy crate only evaluates them.

**Path normalisation.**

1. Expand `~`.
2. Convert `/c/Users/...` to `C:\Users\...` on Windows.
3. Strip the `\\?\` prefix.
4. Resolve the path against cwd.
5. Resolve `..` lexically.
6. Compare case-insensitively on Windows.
7. When the parent exists, canonicalise it with dunce, so a junction or symlink inside a worktree cannot point out of it.

The policy cases live in `fixtures/policy/*.toml`, one file per rule. Each rule has at least 3 deny and 3 allow cases, including quoted traps, nested shells, PowerShell, Windows paths, option abbreviations and bundled flags.

## 12. Secondary executors

### 12.1 Contract

An adapter implements `Executor` (§7.8). It ships three presets:

| Preset | Runs | Notes |
|---|---|---|
| `kimi` | `kimi -p --output-format stream-json` | home variable `KIMI_CODE_HOME`; quota from the coding endpoint; the host must be one of the adapter's pinned hosts (§2) and the path must end in `/coding/v1` |
| `codex` | `codex exec --json` in the workspace-write sandbox, hooks switched on per run (`-c features.hooks=true`) | home variable `CODEX_HOME`; the guard is a `[[hooks.PreToolUse]]` group with no matcher. Codex lets a call through when the hook errors or times out and hooks no hosted tool, so the sandbox and the PATH shim are its outer limits: `executor install` and `executor smoke` say so, and only a live run shows Codex calling the hook (the per-run switches come from Codex's docs and are unverified until then) |
| `generic` | a command template with `{brief}`, `{clone}`, `{id}` | optional JSONL field map; no quota |

The project decides which executors are allowed (`[executors.<name>]`, none by default). The machine says where they live (`[[executors]]`).

### 12.2 Sandbox layers

1. **Separate clone** (`executor clone`):
   - cloned from origin's URL, with no `--shared`, no alternates, and never as a worktree of the primary;
   - push URL set to `DISABLED-caster`;
   - `core.hooksPath=.caster/hooks`, so the clone runs the same gate with no caster binary needed;
   - a **non-cone sparse checkout** that hides the primary's files from the working tree: `/*`, then `!/CLAUDE.md`, `!/.claude/`, `!/docs/process/`, `!/.caster/`, then `/.caster/hooks/` back in, plus the project's `hide` list. The history still contains those files, so the leak checks below cover what remains visible, and the security page documents that the clone's history is not scrubbed;
   - branch `<name>/<ID>` at origin's integration head.
2. **Isolated home.** The vendor CLI runs with its own home. caster records only the location and never reads credentials there, except through the adapter's quota reader, at fetch time.
3. **Scrubbed environment** (`child_env`, §7.8).
   - `run` uses `EnvPolicy::Clear`. It keeps `SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT`, `LANG` and `TERM`, plus the names in `env_pass` (for example `RUSTUP_HOME` and `CARGO_HOME`, which rustup's proxies need once `HOME` moves). It points `TEMP`, `TMP` and `TMPDIR` at `<exec home>/user/tmp`, so the executor's temporary files never land in the primary's temp dir, and sets the vendor home variable, `CASTER_SANDBOX=1`, `PYTHONIOENCODING=utf-8` and `GIT_CONFIG_NOSYSTEM=1`. The toolkit's own name is visible to the executor on purpose (`CASTER_SANDBOX`, `<home>/caster/`, `caster-guard`, the `# >>> caster` markers): it tells the executor that a tool wraps it, not which model drives it, and the leak terms (§12.4) cover the primary's names and paths, not the toolkit's.
   - **`HOME` and `USERPROFILE`** (and on Windows `APPDATA` and `LOCALAPPDATA`) point into `<exec home>/user/`, never at the real home, so nothing under the real home (including the primary's data directory) is reachable through them. That directory holds a minimal `.gitconfig`: user name and email for commits, `core.autocrlf=false`, `credential.helper=` (empty), and `safe.directory=<clone>`.
   - **`PATH` is built from an allowlist**, never by filtering the primary's: the OS system directories, then `[[executors]] path_extra`, then the shim dir `<exec home>/caster/bin/`. `executor install` fills the shim dir with links to exactly the binaries named in `[executors.<name>] tools`, resolved on the primary's PATH at install time: a hard link, or a copy when the link fails (cross-volume). The shim never contains `caster`, `cockpit` or the primary CLI; install refuses those names by hash.
   - No `CLAUDE*`, `ANTHROPIC*` or `CASTER_*` variable passes, apart from `CASTER_SANDBOX`.
4. **Guard.** `executor install` writes these into `<home>/caster/`, outside the clone, so no lane can edit them:
   - a copy of `caster-guard[.exe]`;
   - `guard-policy.json`, a `GuardSpec` (§11) with the clone as its only writable root. It holds no secret paths, no ops dir, no Claude home and no user config dir: everything outside the clone and the shim dir is denied by default, so the file needs to name none of them. Its denied commands are stored as `CommandMatch::Sha256` (lowercased basename, no extension), so the file names no primary tool. The path guard also blocks the executor from reading the file;
   - the vendor config's managed block, between `# >>> caster` markers, which adds deny rules and a PreToolUse hook calling the guard with `--format toolcall`. If the merged TOML does not parse, the original is restored.
5. **Fetch-back by the primary only.** The primary runs `git fetch <clone> +refs/heads/<name>/<ID>:refs/caster/<name>/<ID>`. The executor never writes to the primary.

### 12.3 Run and summary

**`caster run <ID> --executor N`** is a **foreground, blocking** command. Executor runs can take an hour, longer than any foreground Bash call may last, so the orchestrator launches it with the Bash tool's `run_in_background` (the `launch_executor` action of `next` says so with `background: true`). That is the orchestrator's own background task, permitted for its role (R-LANE-01 binds subagents only), and Claude Code's native completion notice tells the orchestrator when it ends; caster itself sends nothing (D8). The command:

1. refuses during a hold;
2. refuses a brief that fails lint or leak lint, or that is not committed on the integration branch;
3. takes `<ops>/runs/<N>/<ID>.lock` (`{pid, started_at, host}`), refusing with `RUN_ACTIVE` when a live process holds it; a lock whose pid is dead is taken over and noted;
4. renders the executor brief into `<clone>/build/<ID>/brief.md` (gitignored scratch) and spawns the adapter command with `child_env`, a timeout and UTF-8 output (lossy decode);
5. writes the stream to `<ops>/runs/<N>/<ID>.jsonl` and `<ID>.summary.json` (`caster.run/1`):
   `{executor, id, session_id?, started_at, ended_at, exit, timed_out, events, tool_calls, usage?, last_message (≤ 2000 chars), handoff?: {accepted, sha, text}, branch_head?}`;
6. records `executor.run` and removes the lock.

**Stalled or dead runs.** `next` emits `check_run` for a run whose lock is held but whose JSONL has been silent for longer than `lane.stall_min`, and the stage gets flag `run_dead` when the lock's pid is gone with no summary. `recover` then offers `executor fetch` when the executor branch has commits, or a fresh `caster run` otherwise.

**`executor smoke`** checks two things: the CLI is logged in, and the guard blocks a write outside the clone. Exit 10 means the guard let the write through.

### 12.4 Leak lint (never learns of the primary)

An executor brief is rendered from `templates/executors/brief.md.j2`, which has no Claude references. It must also pass BR008, which rejects any of these:

- the static terms `caster_contracts::LEAK_TERMS`: `claude`, `anthropic`, `opus`, `sonnet`, `haiku`, `orchestrat`, `caster-ops` and `.claude` (case-insensitive);
- the ops root, the Claude home, or the user config dir;
- the primary repository's absolute path;
- the project's `forbidden_terms`.

**The same lint covers every file the executor can see**, not only the brief:

- `guard-policy.json` and the vendor config's managed block, checked by `executor install` before it writes them;
- the sparse tree of the clone, in particular `AGENTS.md`, checked by doctor `EXE003` and by `executor clone`. The AGENTS.md rules block is generated only from rules with `audience = "all"` in `rules.toml`, and its text must pass the lint; Claude-specific rules (R-CLAUDE-01, R-WF-*, R-REV-03, the hook mechanics) go into the CLAUDE.md block, which the sparse checkout hides;
- the guard binary, through `xtask guard-scan`, which uses the same static term list (§2).

`caster-guard` is the only caster artefact present in the executor's world, and it contains no Claude code (§2). Its messages are neutral (§7.6).

## 13. Economy, next and recovery

**Budget** (`caster.budget/1`) combines three inputs:

- quota readings, with the 5-hour window and weekly readings taken from the providers;
- pace, computed by core's `pace` module (cockpit's `limits.rs`, unchanged): burn rate per hour and the projection at reset;
- a cost model learned from the ledger.

At merge, `cost` rows are summed per slice and role. `cost_eq` uses the per-model weights of `[cost_weights]` (§4.2). `budget --calibrate` regresses quota deltas against `cost_eq` over the same intervals and reports `n` and `r2`. Below `n = 5` or `r2 = 0.5` it says `uncalibrated` and does not guess. A fresh install is uncalibrated until it has measured (`window_share_of_week = 0`), and the verdict then rests on the quota readings and pace alone.

The verdict is `go`, `slow` or `hold`, with a one-line reason. For example: projected 79 % at reset with one big lane.

**`next`** ranks actions deterministically:

1. Push owed.
2. Merges ready (reviewed, review not stale, and all findings decided).
3. Findings to decide.
4. Reviews to run, including re-reviews of `stale_review` slices.
5. Cut lanes to resume or relaunch.
6. Stalled lanes and stalled or dead executor runs to check.
7. Launches. Executor-routed slices come first when the Claude verdict is not `go`. Never during a hold, when `max_parallel` is reached, or when the slice's `touches` overlap a running lane's (§6.6).
8. Briefs to write.
9. Owner questions, which are shown, never acted on.

Every action carries a ready `do` payload (§6.4).

**Recovery.**

1. StopFailure records `cut`.
2. After `/login`, SessionStart(`resume`) states the recovery facts.
3. `recover` returns one action per cut item:
   - **Agent lanes, session still alive:** `{tool: "SendMessage", to: <agent_id>, message: "Resume <ID>: run git status && git log -3 in your worktree, continue from the brief, same final report."}`. The SendMessage guard allows it because the lane is recorded with `kind = "agent"`.
   - **Agent lanes, session lost** (a new orchestrator session, or a target the guard does not know): `kind: relaunch`, `{agent: "caster:lane", prompt: <from lane plan <ID> --resume <worktree>>}`. The prompt names the surviving worktree and starts with `git status && git log -3`, so the new lane continues from the committed and uncommitted work.
   - **Workflow lanes:** `{tool: "Workflow", resumeFromRunId}`. Their agents restart from zero.
   - **Executor runs:** as in §12.3.
4. `measure forks` diagnoses past fork incidents.

The SendMessage guard (§10.4) allows messages only to recorded Agent lanes and known sessions, so the fork mistake cannot happen through an unknown target.

## 14. cockpit

cockpit keeps every current feature:

- the cockpit layout;
- the embedded `claude attach`;
- y/n-confirmed pastes without Enter, so the owner sends;
- `--print`, `--json` and `--frame`;
- the quota gauges, the work map and the zoom views.

It is rebuilt on the shared crates:

| Was (cockpit) | Becomes |
|---|---|
| `config.rs` (machine paths, origin-project defaults) | `caster.toml` + user config via `caster::context`; `cockpit --migrate-config` converts `%APPDATA%\cockpit\config.toml` into user-config keys and prints the project keys to add; the old file is read as a fallback for one release |
| `sources/pipeline.rs`, `derive/work.rs` grammar | `caster_core::ids::IdGrammar` + `conventions`; derivation from `caster_state::derive` |
| `sources/git.rs`, `sources/mod.rs` | `caster_io::gitx`, `caster_io::proc` |
| `sources/jobs.rs`, `agents.rs`, `orchestrator.rs`, the Claude half of `quota.rs` | `caster_claude` |
| the Kimi half of `quota.rs`, `kimi_runs.rs` | `caster_exec` (generic executor runs; `kimi` becomes a preset) |
| quota cache and history | `caster_io::quota_cache` (moved to the user data dir; old cache imported once) |
| `limits.rs` | `caster_core::economy::pace` |
| `sources/questions.rs`, `derive/questions.rs` | `caster_formats::questions` with `Locale` (pt-BR and `legacy` presets) |
| `derive/asks.rs` (prose regexes) | typed state (ledger owner acts, questions, `next` owner actions, hold); the prose parser stays behind feature `legacy-prose` (default off) |
| `collect.rs` | `caster_state::Collector`; `cockpit --json` prints `caster.status/1`, the same contract as `caster status --full --json` |

**Changes for the owner:**

- The "Needs you" panel shows open questions with their defaults, gates waiting for sign-off, rejected slices awaiting a diagnosis decision, the hold, and budget verdicts.
- Keys paste text without Enter after a y/n:
  - `g` pastes the go word;
  - `a` pastes `Q<n>: <answer>`;
  - `s` pastes `signoff <gate>`.

  The owner presses Enter, and the hook records the act with provenance.
- `H` writes a hold directly, with provenance `cockpit_key`.
- cockpit refuses owner keys when it detects agent markers in its own environment.

**Tests.** The 77 tests listed in `fixtures/cockpit-tests.txt` keep their function names, wherever their code now lives. The origin project's values become a scrubbed fixture, `fixtures/legacy/origin.caster.toml`, with the pt-BR locale. It is the only file allowed to carry origin-derived settings, and it passes the genericity scan (§18) like every other file. `ratatui::TestBackend` buffer goldens cover the main frames at 160×45 and 120×36.

## 15. Safety invariants and how each is enforced

One ID is one rule. Groups (`git`, `owner`, `lane`, `review`, `exec` …) are tags in `rules.toml`, never IDs. **Strength** says how hard the enforcement is: `hard` = a mechanism outside the agent's reach (merge refusal, git hook, sandbox, remote); `soft` = a Claude Code hook, which depends on hooks firing; `discipline` = prose only.

| ID | Invariant | Strength | Enforcement (backstop) | Mandated tests |
|---|---|---|---|---|
| R-SEND-01 | Tools never send anything to the orchestrator or owner by themselves | hard | No messaging code; MCP pull-only; hooks answer only their own event; no `async`/`asyncRewake` (cockpit pastes without CR after y/n) | `arch_no_outbound`, `cockpit_paste_has_no_cr`, `hooks_json_has_no_async` |
| R-CRED-01 | Credentials go only to their vendor endpoint; never logged, printed or stored | hard | `Secret`; pinned https hosts, no redirects; fixed-string errors; numbers-only cache; `canary-endpoint` feature off in releases (R-PATH-01) | `claude_quota_canary_absent`, `claude_quota_host_pinned`, `http_client_refuses_redirect`, `kimi_quota_canary_absent`, `kimi_quota_host_pinned`, `report_has_no_canary` |
| R-SECRET-01 | Committed and ops files never receive a secret | hard | `formats::secrets::guard` on every free-text write | `secret_lint_*` |
| R-EXEC-01 | A secondary executor never reaches or learns of the primary | soft | Separate sparse clone, isolated home, allowlisted PATH, redirected HOME, `GuardSpec` with clone root, neutral guard, leak lint on every visible file (disabled push URL; `xtask guard-scan`) | `exec_env_scrub`, `exec_sparse_tree_hides_primary`, `exec_guard_spec_passes_leak_lint`, `guard_policy_cases`, `guard_reasons_are_neutral`, `leak_lint_cases` |
| R-LOC-01 | Tools that read Claude Code data live outside project repos | hard | Global binaries; templates hold no code; capability rules (§2) (doctor `AGT003`) | `init_writes_no_executables` |
| R-CFG-01 | Enforcement reads only the trusted config; a bad config never disables the guards | soft | `discover_trusted`; universal rules on a known project with a bad config (merge reads from the integration branch) | `discover_trusted_ignores_worktree_copy`, `hook_uses_trusted_config`, `invalid_config_runs_universal_rules` |
| R-GIT-01 | Only `caster push` reaches the remote: private origin, integration branch, fast-forward, gated, never forced | soft | PreToolUse denial of raw pushes; `caster push` checks (`.caster/hooks/pre-push` checks the remote, the ref and the fast-forward; remote branch protection, documented, is the only hard backstop) | `policy_table_r_git_01`, `git_push_uses_explicit_refspec`, `push_refuses_*` |
| R-GIT-02 | Never skip hooks or swap the hooks dir | soft | PreToolUse with abbreviation, bundle and env-prefix handling (merge re-runs the gate) | `policy_table_r_git_02`, `git_option_abbrev_and_bundles` |
| R-GIT-03 | No history rewrite on protected branches | soft | PreToolUse (remote branch protection, documented) | `policy_table_r_git_03` |
| R-GIT-04 | Subagents stay on their branch and leave git config alone | soft | PreToolUse | `policy_table_r_git_04` |
| R-GATE-01 | The commit is the verify; the merge is the authoritative gate | hard | pre-commit hook from the main root; PostToolUse flags a missing gate; `merge finish` re-runs gate and acceptance with the integration branch's config | `gate_*`, `post_commit_flags_missing_gate`, `merge_finish_reads_verify_from_integration` |
| R-ACC-01 | Acceptance commands are policy-checked and come from the committed brief | hard | BR009; `check_bash` under the merger's policy; brief read from the integration branch | `brief_lint_br009`, `accept_run_line_policy_checked`, `accept_reads_brief_from_integration` |
| R-OWN-01 | Agents cannot run owner commands | soft | PreToolUse; Effect::Owner + capabilities; PreToolUse also denies agent launches of the desktop app, directly or through `Start-Process`, `start`, `explorer.exe`, `rundll32` or (encoded) PowerShell, and a script file that names it, read by `BashContext.read_script_file` (UTF-8 up to 256 KiB); a script it cannot read in full as UTF-8 text is refused, and only a native executable run by its path passes (app.md §4.1) | `policy_table_r_own_01`, `owner_ops_refuse_agent_env`, `mcp_has_no_owner_ops` |
| R-OWN-02 | Owner acts exist only with provenance; the orchestrator role needs the up token or an owner prompt | soft | Provenance-only ledger acts (§10.5); a terminal with no agent marker and no agent host among its ancestors; one-time up token (doctor lists acts); the desktop app: no agent marker, no agent host among its ancestors, a launch proof (`caster app`'s owner check or Explorer), a native confirm per act | `prompt_owner_act_rejects_nested`, `prompt_owner_act_rejects_relay`, `orchestrator_registration_needs_token_or_owner_prompt`, `desktop_owner_check_*`, `owner_act_app_provenance_roundtrip` |
| R-CLAUDE-01 | Agents never start, attach to or resume Claude sessions, nor run caster's hooks by hand | soft | PreToolUse | `policy_table_r_claude_01` |
| R-CTX-01 | The orchestrator's context stays small | soft | StatusCard, `next`, digest agent, R-CTX-01 guard, compact MCP (token budgets in `xtask check`, in caster's commit gate) | `card_under_1500_chars`, `policy_table_r_ctx_01` |
| R-LANE-01 | Subagents never run background commands | soft | PreToolUse | `policy_table_r_lane_01` |
| R-LANE-02 | Lanes never edit STATUS or DECISIONS, record reviews, decide findings nor run a merge | soft | PreToolUse path policy (merge writes STATUS itself); `caster review record` and `review decide` denied; `caster merge stage`, `finish` and `abort` denied to engine step roles, and refused with an engine step's variables set | `hook_lane_status_edit_denied`, `engine_step_sessions_never_run_a_merge` |
| R-LANE-03 | Lanes end with a parseable report | soft | SubagentStop blocks once on a malformed report | `subagent_stop_blocks_malformed_report_once` |
| R-LANE-04 | Lanes, fixers and executors never change protected paths | hard | PreToolUse path and Bash-target policy; `merge stage` refuses with `PROTECTED_PATH_TOUCHED` unless the owner allows | `policy_table_r_lane_04`, `protected_path_write_denied`, `merge_stage_refuses_protected` |
| R-PATH-01 | Nobody reads credential paths or executor homes, no agent reads the engine's step tokens, and nobody writes the ops or gate dirs | soft | PreToolUse; native `permissions.deny` for credential paths | `policy_table_r_path_01` |
| R-PATH-02 | Lanes and fixers write only inside their worktree | soft | PreToolUse (merge takes only the lane's commits) | `policy_table_r_path_02` |
| R-PATH-03 | The merger writes only inside the integration worktree | soft | PreToolUse | `policy_table_r_path_03` |
| R-REV-01 | Reviewers and digests only read, through an allowlist | soft | PreToolUse allowlist | `policy_table_r_rev_01` |
| R-REV-02 | A review never sees other reviews or decisions | soft | PreToolUse read policy | `reviewer_reads_of_reviews_denied` |
| R-REV-03 | A reviewer's prompt is exactly the review packet | soft | Agent PreToolUse hash check | `reviewer_prompt_must_match_packet` |
| R-WF-01 | SendMessage goes only to recorded Agent lanes and known sessions | soft | SendMessage guard (`recover` emits `resumeFromRunId` or `relaunch`) | `sendmessage_to_workflow_denied`, `sendmessage_unknown_target_denied` |
| R-WF-02 | Workflows never commit, push or message | hard | Workflow templates without those steps; preamble hold check | `workflow_template_has_no_commit` |
| R-SCOPE-01 | Config scope separation | hard | `CONFIG_SCOPE` at load (doctor `CFG002`) | `config_scope_*` |

**Where these checks run (owner, 2026-11-15).** There is no hosted CI. Every mandated test in the table is a workspace test, so the pre-commit gate runs it on each commit (with the canary features, so the R-CRED-01 tests exist), and `cargo xtask ci` runs it again; R-CTX-01's token budgets are checked by `xtask check` in the same gate, so neither changes. Two backstops that a hosted job was to run on every push run only when someone runs `cargo xtask ci` or `cargo xtask dist`: the scan that the release guard names nothing of the primary (part of R-EXEC-01) and the check that the release `caster` carries no `canary-endpoint` marker (part of R-CRED-01). `xtask dist` refuses to write binaries that fail either, so a release built with it is covered; a binary built another way is not scanned. No strength changes: R-CRED-01 stays hard because the feature is off by default and only a test run turns it on, the scan is its evidence rather than its mechanism; R-EXEC-01 was already soft.

`methodology/rules.toml` is the single source for this table. Each rule has `id`, `tags`, `text`, `why`, `strength`, `applies_to` (roles), `audience` (`all`, or `claude` for rules that only make sense to Claude Code agents, §12.4), `enforced_by` (`hook:<handler>`, `cli:<op>`, `git:<hook>`, `sandbox:<layer>`, `xtask:<check>`, or `discipline`) and `tests` (test-name globs). The policy rules of §11 that are not invariants above (R-PROJ-*) appear in it too. The bootstrap writes the whole file except `text` and `why`, so the mandated test names are a contract before anyone builds (build plan §1.10). The tooling uses it four ways:

- `xtask rules` fails when an enforced rule has no matching test, when a chapter cites an unknown rule, or when a policy rule ID is missing from the file.
- It generates `methodology/14-safety.md`'s table.
- It generates the AGENTS.md rules block (audience `all`) and the CLAUDE.md block (audience `claude`).
- `caster doctor --rules` shows which rules are live in this project, with their strength.

## 16. Templates and `caster init`

`templates/`, rendered by caster-templates:

```
caster.toml.j2 + presets/{rust,node,python,go,dotnet,generic}.toml   gate.verify/fast, lane.setup, merge.regen
AGENTS.md.j2      commands table, architecture placeholder, Done clause, generated rules block (audience "all")
CLAUDE.md.j2      "@AGENTS.md" + 5-line caster pointer + generated Claude rules block (audience "claude")
process/{methodology.md,STATUS.md,DECISIONS.md,plan.toml,pipeline_log.md}.j2
process/briefs/_TEMPLATE.md.j2 (FULL and SPIKE)    process/reviews/README.md.j2
hooks/{pre-commit,pre-push}.sh.j2   (LF, mode 0755, `git update-index --chmod=+x`; chain and LFS sections)
hooks/lfs.sh.j2                      post-checkout, post-commit, post-merge delegates, only when LFS is in use
gitattributes.fragment               anchored `text eol=lf` rules for each file and directory init writes
                                     (caster.toml, AGENTS.md, .gitignore, .gitattributes, the [paths] files,
                                     the briefs and reviews dirs, the hooks dir); no `*` catch-all, and none for
                                     a file the adopter already had that caster only adds a block to (own_eol)
claude.gitattributes.fragment        the same for .claude/ (.gitattributes, .gitignore, settings.json), in
                                     .claude/.gitattributes, so the root file names no Claude path; on a
                                     core.autocrlf=true checkout a CLAUDE.md init creates is written with CRLF
gitignore.fragment                   build/ (the root .gitignore, which executors see)
claude.gitignore.fragment            worktrees/, in .claude/.gitignore (hidden from executors' sparse tree)
settings.fragment.json               permissions.deny for credential paths and Bash(git push *);
                                     CLAUDE_CODE_AUTO_COMPACT_WINDOW (economy profile)
lane/contract.md.j2                  single source: lane-contract skill body, --inline prompt, workflow preamble
executors/{kimi,codex}.block.toml.j2 executors/brief.md.j2 executors/launcher.{cmd,sh}.j2
owner/{questions.md.j2,board.html.j2}
workflows/{lanes.js.j2,review_fix.js.j2}
```

**`init` as a transaction.** `init` is one `Txn` (§7.4) with these properties:

- It detects the preset.
- It renders the templates.
- It merges into existing text files additively, between `>>> caster` markers. It never edits content it did not create.
- It merges JSON settings by key (below), never with markers.
- It prints the plan as unified diffs and writes only after `--yes`, or a `y` answer on a TTY.
- It sets `core.hooksPath` and, on Windows, `core.longpaths=true` (both journaled, both undone by rollback).
- It is reversible with `caster rollback <txn>`.

**Existing hook managers and Git LFS.** Setting `core.hooksPath` silently disables whatever hooks the repository already runs, and a repository using Git LFS would stop uploading LFS objects on push. Before planning, `init` detects:

- an existing `core.hooksPath` (husky sets `.husky/_`);
- non-sample hooks in `.git/hooks/` (lefthook and the pre-commit framework install there);
- `.husky/`, `lefthook.yml` and `.pre-commit-config.yaml`;
- `filter=lfs` in `.gitattributes`.

It then **chains** instead of replacing: the previous hook directory is recorded in `git.hooks_chain`, and each generated hook runs caster's own check first, then `exec`s the same-named hook of every chained directory, and then every executable in `.caster/hooks/<name>.d/`. When LFS is in use, the generated `pre-push`, `post-checkout`, `post-commit` and `post-merge` end with `git lfs <hook> "$@"`, and fail with Git LFS's own message when `git-lfs` is missing. The plan shows each chained manager by name. `init --hooks refuse` refuses instead, with `CONFIG_INVALID` and a remediation. Doctor `GIT004` detects a manager that later resets `core.hooksPath` (husky does this on `npm install`), and `GIT005` detects LFS without the delegates.

**JSON settings merge.** `.claude/settings.json` cannot hold managed-block markers, so `settings.fragment.json` is merged key by key (`fsx::json_merge`):

- objects are merged recursively; scalar keys are added only when absent; array entries are appended only when no equal entry exists;
- key order is preserved (`serde_json` with `preserve_order`), and the output uses the file's detected indentation;
- if the file has comments, does not parse, or does not re-serialise byte-identically before any change, `init` refuses to touch it and prints the entries to add by hand;
- the Txn journal records each addition as a `JsonEdit` (JSON pointer and exact value). `uninstall` and `rollback` remove exactly those entries, and only while they are still present and unchanged.

**`setup`** is also a transaction, covering:

- the user config and the ops dir;
- with `--executor N` (repeatable, a preset kind the project allows), one `[[executors]]` entry per name: `kind` and `cli` the name, `project` the project's ID, `clone = "<parent of the main root>/<id>-<N>"`, `home = "~/.<N>-<id>"`, `quota = true`. An existing entry is kept and the plan says so; a `generic` kind or a name the project does not allow is `USAGE`. The entry goes into setup's record, so `uninstall --scope machine` removes it while it is unchanged;
- the plugin (§10.1);
- an optional economy profile: autocompact windows and disabled unused connectors, at project scope.

Re-running `setup` after installing a new binary is the upgrade path (§10.1).

**`lane setup`** hard-links `link_dirs` file by file, which is safe only for immutable, content-addressed caches: a tool that writes in place (`target/`, `node_modules/`) would corrupt every lane and the main tree at once. Such directories belong in `copy_dirs`, copied with a reflink when the filesystem supports it. When a hard link fails (different volume), the file is copied and a warning names the directory. Doctor `WIN001` warns when the main root path is longer than 80 characters, because lane worktrees nested under it approach the Windows path limit.

**Template tests.** Every preset renders in a test. `xtask` regenerates `plugin/skills/lane-contract/SKILL.md` from `lane/contract.md.j2` and fails on drift.

## 17. Testing

- **Fixture repos.** `FixtureRepo` builds real git repos with a bare origin, a fixed author and fixed dates, so SHAs and goldens are deterministic. `Ctx` uses `FixedClock`.
- **Hermetic git.** Every test that spawns git uses `op::fakes::git_test_env(dir)`: `GIT_CONFIG_GLOBAL` pointing at an empty file, `GIT_CONFIG_NOSYSTEM=1`, `GIT_TEMPLATE_DIR` pointing at an empty dir, `LC_ALL=C`, and `-c core.autocrlf=false -c commit.gpgsign=false -c init.defaultBranch=main`. The developer's or runner's own git config can therefore change no result.
- **Environment.** Tests never touch the process environment (§2); they build `EnvFacts::from_vars` and pass child-process variables with `Command::env`.
- **Goldens.** `insta` covers each op's text and JSON output, hook stdout per policy row, MCP conversations (initialize, list, call), rendered templates and review Markdown. Snapshots redact temp paths, timestamps, elapsed times and versions. The commit gate's and `cargo xtask ci`'s test runs set `CI=true`, so a missing snapshot fails.
- **Policy.** The tables run under `fixtures/policy` with at least 3 deny and 3 allow cases per rule, one test function per rule file (`policy_table_<rule>`). `proptest` covers the lexer: segments round-trip, and quoting never panics. A cargo-mutants run on caster-policy needs a score of 90 % or more; `cargo xtask ci --nightly` runs it when cargo-mutants is installed. A differential test of the lexer's word splitting against real `bash` was planned for the nightly run but was never written (the nightly job ran caster-policy's ignored tests, and there are none), so the proptests above are the lexer's only generated cases.
- **Grammar.** A proptest checks IdGrammar against the generated ERE, with real `git log -E --grep` in a fixture repo as the oracle, including multi-character separators.
- **Hooks.** There is one stdin fixture per event and role in `fixtures/hooks/`. The in-process handler has a fast benchmark; the spawned binary's p95 is asserted at integration (§10.4).
- **Secrets.** `CanaryServer` plus fake credential stores feed a canary token. Every output surface is grepped for it. These tests exist only with the `canary-endpoint` feature, so the commit gate, `cargo xtask ci` and the wave checks run `cargo test --workspace --features caster-claude/canary-endpoint,caster-exec/canary-endpoint`.
- **MCP.** `structuredContent` is validated against `outputSchema` with jsonschema. CLI/MCP parity tests are generated from the registry: the same input gives the same `data`.
- **Scenario: "a day in the project".** This end-to-end test lives in `crates/caster/tests/`. It runs against a fixture repo and a bare origin, with fake providers and `fake-exec`:
  1. `init --yes`
  2. `doctor` (green)
  3. `slice new`
  4. `brief new` + `lint`
  5. SubagentStart
  6. `lane commit`
  7. SubagentStop report
  8. `review record` + `decide`
  9. `merge stage` + `finish`
  10. `push`
  11. a simulated UserPromptSubmit `signoff`
  12. a StopFailure `cut`
  13. `recover`
  14. an executor `run` + `fetch`

  The goldens are the ledger, `status --card` and STATUS.md.
- **Cockpit.** The 77 tests are tracked by name, plus TestBackend goldens.
- **Real-provider runs.** `cargo xtask real` (hooks against a real `claude -p --plugin-dir`, the `live` facts of §20, and executor smoke) runs locally only, and only with the owner's go, because it spends quota. It is reported separately and is never a step of `cargo xtask ci`.

## 18. CI and release

There is no hosted CI (owner note at the top): the five workflow files the repository had cannot run there, and they were removed. Every check has a local home, and CONTRIBUTING.md maps each former workflow job to it.

- **The pre-commit gate**, on every commit: `caster.toml [gate] verify` (fmt, clippy with `-D warnings`, the workspace tests with the canary features, `cargo xtask check`, which includes `genericity`, `budgets` and `hooks-json`), or the genericity check alone for a docs-only change.
- **`cargo xtask ci`**, before a push or a release. In order: fmt; clippy for the workspace and for `caster-policy --no-default-features`; every binary built; the workspace tests with the canary features; the guard's policy tests without default features; doctests; `cargo xtask check`; `cargo xtask guard-scan` (the release `caster-guard` built alone with its paths remapped and scanned, and the release `caster` checked for the `canary-endpoint` marker); `cargo xtask reference --check`; the README quickstart against a fixture repository. Then, each only when its tool is installed and otherwise reported as `skipped: <tool> not installed`: the MSRV build and tests on the `rust-version` toolchain, `mdbook build` and an offline `lychee` link check, `claude plugin validate . --strict` with an isolated config dir, cargo-deny (licences with `[licenses.private] ignore = true` for the private workspace crates, bans, ureq wrappers), cargo-audit and cargo-machete. It ends with a summary table and exits non-zero on any failure. `--nightly` adds cargo-mutants on policy (90 % or more), formats and state, and the release-mode spawned hook latency (§10.4), appended to `build/ci/hook-latency.tsv`. It runs on the machine it is started on: no other OS is tested unless someone runs it there.
- **`cargo xtask dist`**, for a release: `caster` and `caster-cockpit` built in release, `caster-guard` built alone with the path remapping, both scanned as guard-scan does, and the three binaries copied with `sha256sums.txt` to `build/dist/caster-<version>-<host target>/` (gitignored); then the README quickstart runs with them. It builds for the host target only and uploads nothing: there is no published release, no attestation and no generated release note (CHANGELOG.md is the release record). The install scripts install from a clone, from `build/dist/` after checking the sums, or from the private remote with the user's git credentials (§2, Install).

**Genericity gate.** `cargo xtask genericity` scans every tracked file (`git ls-files`) for origin-specific terms without the denylist itself being a leak:

- the repository holds only `fixtures/genericity.sha256`, the SHA-256 of each denied term, lowercased; a term is matched as whole alphanumeric tokens (multi-word terms as token sequences);
- a local run may add more terms from a file named by the `CASTER_GENERICITY_TERMS` variable (the removed workflow read it from a secret);
- a hit prints the file, the line and the matched token's hash prefix, never a term list;
- there are no exemptions: `fixtures/legacy/origin.caster.toml` is scrubbed and passes like everything else.

**Policies.**

- PRs use a template that requires a "Verification" section (commands run and observed output, with the `xtask ci` summary) and a "Not verified" section (including the steps `xtask ci` skipped). Nothing runs on a pull request by itself.

## 19. Docs map

```
README.md                         what, install, adopt in 10 minutes, first slice
methodology/00-on-one-page.md  01-principles  02-roles  03-slices-and-ids  04-briefs  05-lanes  06-gates
            07-blind-review  08-decisions  09-merge-and-push  10-owner  11-economy  12-resilience
            13-executors  14-safety (generated table)  15-machine-hygiene  16-measurement  17-adoption
methodology/case-study.md         origin project, anonymised: measured numbers and every failure with its fix
methodology/rules.toml
docs/src/SUMMARY.md               Start | Methodology (includes) | Guides | Reference (generated) | Security | Design
docs/src/guides/                  orchestrator-as-background-job, first-slice, reviews-and-decisions, merges,
                                  adding-an-executor, recovering-from-a-cut, budget-and-calibration, cockpit
docs/src/reference/               cli.md, mcp.md, hooks.md, config.md, contracts.md, errors.md, doctor.md, formats/
docs/src/security.md              trust boundaries, credential flow, "not a sandbox", invariant matrix with strengths,
                                  known limits (executor clone history is not scrubbed; hooks are soft)
docs/design/architecture.md       this file
docs/design/build-plan.md
```

**Chapter pattern.** Every methodology chapter follows the same shape: principle, then rule, then "How caster enforces it" (with rule IDs and commands), then "What it costs when skipped" (with measured numbers from the case study).

The case study contains no names, private paths, private IDs or private content.

## 20. Decisions, verify-at-build items, owner questions

**Decisions taken here (judging the two proposals):**

- Proposal 1 provides the structure: registry, CLI tree, envelope, setup transactions, doctor IDs, the safety matrix.
- Proposal 2 provides grafts:
  - `rules.toml`;
  - StatusCard and `next`;
  - budget calibration;
  - recovery with StopFailure and the SendMessage guard;
  - the `digest` agent;
  - commit trailers;
  - a separate policy crate;
  - capabilities and `Secret`.
- Fixes added here, which both proposals missed:
  - a structural ID grammar with a guaranteed ERE twin;
  - argv-level shell parsing instead of quote stripping;
  - the agent-shell marker and nested-session refusal for owner provenance;
  - detached gates for the 10-minute Bash cap;
  - gate records keyed by tree and verify digest;
  - executor environment scrubbing and leak lint;
  - the plugin embedded in the binary as a local marketplace (version lock, no private-repo access);
  - ops-dir locking;
  - junction-safe path checks;
  - a crate graph shaped for parallel construction.
- Configuration is `caster.toml` at the repository root, not `.caster/config.toml`. It is easy to discover and mirrors `Cargo.toml`. `.caster/` holds only git hooks.

**Decisions taken after the design review:**

- Enforcement reads a trusted config, and a bad config degrades to universal rules instead of allowing everything (§4.3).
- Protected paths, a merge refusal that only the owner lifts, and policy-checked acceptance commands from the committed brief (§4.1, §6.6, §8.3).
- Raw `git push` is denied to every agent; `caster push` is the only route and pushes with an explicit refspec (§8.3, §11).
- The executor gets an allowlisted PATH, a redirected HOME, a sparse clone, a `GuardSpec` that names nothing, and neutral messages (§12).
- Tier-3 crates never depend on each other; the gate, doctor checks, session launch and plugin calls are provider traits (§2, §7.2). Flow, merge, adopt and doctor are separate crates so each fits one build slice.
- Contracts are `#[non_exhaustive]` with defaults, so additive patches never break a crate under construction (§7).
- Only known IDs exist; grammar matches are candidates (§3.2).
- Init chains existing hook managers and Git LFS instead of replacing them, and merges JSON settings by key (§16).
- Corrections are denials carrying the exact command, never `updatedInput` rewrites (§10.4).

**Verify at build.** Each fact has a **method**:

- `docs`: confirmed from the current Claude Code docs by the builder named in the build plan;
- `cli-readonly`: confirmed with read-only commands (`claude --help`, `claude plugin validate`, `claude agents --json`);
- `live`: needs a running session. These ship with the fallback active, doctor check `FCT001` reports them as "unverified", and `cargo xtask real --owner-go`, an agent-run session that spends quota, confirms them locally.

Builders record each answer in `fixtures/claude-code-facts/<slice>.toml`; integration merges these into `fixtures/claude-code-facts.toml`, where a fact's record checked later supersedes an earlier one. When a fact fails, the fallback is used.

| ID | Fact | Method | Fallback |
|---|---|---|---|
| V1 | Exec-form hooks and MCP servers resolve `caster` on PATH on Windows | live | already the default in local mode: `setup` writes the absolute path (§9) |
| V2 | `skills:` in plugin agents takes bare names (or needs the `caster:` prefix) | live | inline the contract in the agent body, generated from the same template |
| V3 | The `onFailure` values for blocking and non-blocking | docs | omit the field; handlers always exit 0, so only spawn failures differ (V16) |
| V4 | `CLAUDE_ENV_FILE` is available to plugin SessionStart hooks | live | policy R-OWN-01 / R-CLAUDE-01 plus the `CLAUDECODE` marker |
| V5 | How print/SDK sessions are identified (`CLAUDE_CODE_ENTRYPOINT` or SessionStart fields) | live | treat any session not registered as orchestrator and not started interactively as non-owner |
| V6 | The wrapper text of relayed cross-session messages in UserPromptSubmit `prompt` | live | a conservative default list; owner acts also require the exact short forms |
| V7 | `claude agents --json` fields, and whether `claude --bg` accepts a name flag | cli-readonly | the `jobs/*/state.json` fallback; no name |
| V8 | Claude OAuth credential location per OS (file vs macOS Keychain), from the docs only; no builder opens a credential store | docs | quota shows `unknown` |
| V9 | `effort` and `isolation` accepted in plugin agent frontmatter | docs | model only; `isolation` passed by the orchestrator |
| V10 | SubagentStart/Stop matcher semantics | docs | an unfiltered matcher; the handler filters |
| V11 | The `agent_type` string of plugin subagents (`caster:lane`?), and whether SubagentStart carries the prompt or description | live | the lane's first command, `caster lane setup --id <ID>`, records its own ID; matching by worktree cwd |
| V12 | Whether the environment of `claude --bg` reaches hook processes (`CASTER_UP_TOKEN`), and whether UserPromptSubmit fires for the initial `--bg` prompt and for slash skills | live | the nonce in the `/caster:orchestrate <nonce>` prompt (§10.4) |
| V13 | Whether hooks and `agent_type` fire for Workflow-internal agents, and whether PreToolUse can match the `Workflow` tool | live | the `workflow render` preamble (§8.3); doctor warns that workflow lanes are not hook-guarded |
| V14 | Whether a process detached by `gate run --detach` survives the end of the Bash tool call on Windows | live | the resumable foreground gate with `gate wait` of 540 s (§8.3) |
| V15 | Whether StopFailure fires for subagent usage cuts | live | `recover` infers cuts from idle lanes without reports (§10.4) |
| V16 | What Claude Code does when a hook command cannot be spawned, per `onFailure` value | live | PreToolUse uses the blocking value; doctor `HK001` checks the command resolves |
| V17 | Whether a changed plugin version string alone refreshes the installed plugin from a local marketplace | live | uninstall and reinstall on a tree-hash change (§10.1) |

**Owner questions**, with the default used until answered:

| Q | Question | Default |
|---|---|---|
| Q1 | Licence | answered (owner, 2026-11-15): private, all rights reserved, never published; no licence |
| Q2 | Should rendered reviews be committed to project repos? | yes (`review.commit_rendered = true`) |
| Q3 | Default plugin distribution | local embedded marketplace |
| Q4 | MSRV | 1.95 (design default 1.88, raised for `sysinfo` 0.40.1; see §2) |

## 21. The desktop app

The desktop app: see `docs/design/app.md`. It is the owner's surface in a window (Tauri 2, a Svelte + Vite + TypeScript frontend, a Rust backend `caster-app` that links these crates and reads the same contracts as the cockpit, launched as `caster app`); the cockpit stays (§14). Its slices are D1a to D6, plus D7 only if the owner allows the app to press Enter (app.md §7 and Q-A2, build plan wave 5), and wave 6's D8a adoption and checks, D8b orchestrator start and check fixes, and D8c executors (app.md §10). They amend this document where it touches the app, each in its own slice: §2 (the app crate lives in its own cargo workspace, because Tauri needs tokio), §5 and §8.1 (the app's files), §6.5 and §10.5 (provenance `app`, ledger kind `merge.refused`), §8.2 (`app [args]`) and §15 (R-OWN-01, R-OWN-02; R-SEND-01 and D8 of §1 only if the owner answers app.md Q-A1 or Q-A2 yes). Until those edits land, app.md is the reference for the app.
