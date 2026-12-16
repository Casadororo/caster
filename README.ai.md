# caster: reference for AI agents

This file is for AI agents and LLMs that need to understand, adopt or drive caster. It is precise and complete
rather than short; people should start at [README.md](README.md). Everything here is true of the 0.3 line (the workspace still reads 0.2.0 until the release). When
this file and the generated reference disagree, the generated reference wins: [CLI](docs/src/reference/cli.md),
[MCP](docs/src/reference/mcp.md), [hooks](docs/src/reference/hooks.md), [configuration](docs/src/reference/config.md),
[data contracts](docs/src/reference/contracts.md), [errors and exit codes](docs/src/reference/errors.md).

## 1. What caster is

caster is a methodology plus a toolkit (the `caster` CLI, `caster-engine`, a desktop app and a Claude Code
plugin) for running three to eight AI coding agents in parallel on one git repository. The engine plans and
runs the loop; lanes build in isolated worktrees; a gate checks every commit; blind reviewers judge claims;
a read-only decider handles every finding; the engine integrates mechanically; only `caster push` reaches the
remote. One human, the owner, answers questions and owns every decision.

- Source-available (fair source): the Functional Source License 1.1, MIT Future License (FSL-1.1-MIT, [LICENSE.md](LICENSE.md)); you may use, change and redistribute caster, at work too, but not sell it or offer a competing product with it, and each version becomes MIT two years after its release. Distributed from source only: no packages, release downloads or hosted docs, and no hosted CI yet.
- Written in Rust (MSRV 1.95). Developed and tested on Windows; other OS checks run where someone invokes `xtask ci`.
- Project-side commands work without Claude Code; engine agent steps, interactive agents, hooks and MCP need it.

## 2. Vocabulary

| Term | Meaning | Where it lives |
|---|---|---|
| Owner | The human who decides scope, gates, sign-offs, answers, hold and go | owner acts in the ledger, with provenance |
| Engine | One caster process that reads `next`, runs mechanical steps and starts short reasoning steps | `@ops/engine/`, `caster engine status` |
| Step | One unit of engine work, mechanical or a `claude -p` role; recorded with state, session, result and cost | `@ops/engine/steps/` |
| Slice | 3 to 4 hours of agent work with one goal and numeric acceptance, keyed by an ID such as `T1` | `docs/process/plan.toml` |
| Slice ID | `<track>[-<step>]`; default track `[A-Z]+[0-9]+`, step `[A-Z][A-Z0-9]*` | `[ids]` in `caster.toml` |
| Brief | The slice's contract: 400 words or fewer, fixed sections and executable acceptance | `docs/process/briefs/<ID>.md` |
| Lane | A `caster:lane` build step that builds one slice in its own worktree and returns a ten-line report | branch `lane/<ID>` |
| Gate | The project's verify command, run by pre-commit and again at merge | `[gate] verify` |
| Review packet | Brief claims plus lane claims, pinned to one commit | `caster review packet <ID>` |
| Review record | The reviewer's `caster.review/1`: lens scores, verdict and numbered findings | the ops dir |
| Decision | `fix`, `no-change` or `later`, with a reason, for every finding | `caster review decide` |
| Owner act | Hold, go, sign-off, answer, protected-path allowance, engine start/stop or answer release | `caster owner state` |
| Owner gate | A named set of slices the owner signs off together | `[[owner_gates]]` |
| Ledger | Append-only launches, steps, costs, cuts, merges and owner acts | the ops dir, outside the repository |
| Ops dir | Per-project state: ledger, lanes, questions, queue, quota cache and engine records | `[ops] root` |
| Specialist | A declared front of work (`[specialists.<id>]`) with its own canon, owned paths, models and exam; caster ships templates, never named ones | `specialists/<id>/`, `caster specialist list/show` |
| Head | The specialist whose charter covers the exam instruments (`[proof] instrument_paths`) | `[specialists.head]` |
| Charter | The slice track `<TRACK>0`, steps `S<n>`, opened by an owner act; the only slice that may change a specialist's canon and exam | `caster charter open`, `specialist hire` |
| Exam | `specialists/<id>/proof/exam.toml`: items (program, threshold, scenes, lease) grouped in classes; a lane cannot weaken it | `caster.exam/1` |
| Receipt | The engine's record of a proof job: each run's value and evidence for one lane head | `proof.ran`, `caster.receipt/1`, `caster proof show <ID>` |
| Ratchet | The merge's comparison of a changed exam with the integration head's: it may only tighten unless the owner's Allow names item, field and value | `RATCHET` |
| Kill table | Each judge item run against goldens, known-bads and mutants: an item that kills nothing proves nothing | proof job, `unkilled` |
| Lease | `@machine/display` or `@machine/quiet` in `touches`, or an item's `lease`: two pieces of work do not share the screen | `caster machine`, `[proof] night` |
| Desktop app | The owner's window: engine, steps, questions, work and budget | `caster app` |

State derives from evidence (commit trailers, the ledger, review and step records, and the remote), never from
narration. Stages are `planned`, `briefed`, `building`, `built`, `reviewed`, `merged`, `pushed`, `signed_off`.
`caster slice explain <ID>` prints the evidence chain.

## 3. The loop

| Step | Who | What happens |
|---|---|---|
| 1. Read state | engine | `caster status --card` and `caster next` rank actions with ready `do` payloads |
| 2. Plan | `caster:planner`, then mechanical `slices` | structured slices are checked and committed with `slice new --commit`; partial progress resumes |
| 3. Brief | `caster:brief-writer`, then engine | returned text is written, linted and committed; lint findings go back once |
| 4. Prepare and build | engine, then `caster:lane` | engine creates `lane/<ID>` and runs setup; lane builds, tests and uses `lane commit` |
| 5. Review | `caster:reviewer`, then engine | exact packet, pinned sha, structured `caster.review/1`, applied by `review record` |
| 6. Decide | `caster:decider`, then engine | one checked decision per open finding, applied by `review decide` |
| 7. Fix when needed | `caster:fixer`, then engine | integration merges into the lane; allowed fixes commit through `lane commit`; fix scope is checked |
| 8. Merge | engine | `merge stage <ID>` and `merge finish <ID>` re-run acceptance and gate, write STATUS and commit |
| 9. Push | engine | `push --plan`, then `push` to the checked private origin |
| 10. Sign off | owner | app confirm, terminal `caster signoff <gate>`, or the owner's typed skill |

A merge with no FIX items is mechanical. A merge with FIX items or a conflict becomes a lane fix step; no agent
writes the main checkout. An action failed twice in a row is left to the owner with its last error; starting the engine again retries it.

The owner starts and stops the engine in the app or with `caster engine start` and `caster engine stop`. Stop
cancels agent trees and leaves resumable steps. Start after an interruption follows live processes, applies
completed streams or resumes lost agents once. Usage limits hold agent steps while mechanical steps continue.

## 4. Rules and their real strength

Every rule in [`methodology/rules.toml`](methodology/rules.toml) states strength, mechanism and proving tests;
`cargo xtask rules` fails when an enforced rule has no matching test. **Hard** rules rest on mechanisms outside
the agent's reach. **Soft** rules hold while Claude Code hooks fire. caster is **not a sandbox**.

| Failure mode | Enforcement | Rules, strength |
|---|---|---|
| Mechanical coordination spends model tokens | The engine reads `next` and performs records, worktrees, merges, cleanup and push itself | engine design |
| Work called done without tests | Commit runs verify; merge re-runs acceptance and gate under integration config | R-GATE-01, R-ACC-01, hard |
| Reviewer agrees with the builder | Claims-only pinned packet, read allowlist, no reviews/decisions/ops reads | R-REV-01 to R-REV-03, soft |
| Findings quietly dropped | One decision per finding; `review check` and merge refuse undecided work | merge gate |
| Agent acts for owner | Provenance-only acts; owner commands denied; engine cannot make owner acts | R-OWN-01, R-OWN-02, soft |
| Force-push or wrong remote | Only checked `caster push`; explicit refspec, private origin, fast-forward | R-GIT-01, soft on client |
| Lane edits its judging rules | Protected paths refused unless owner allows exact paths; in the hooks only a charter `S` step writes its own specialist's canon and exam, and only its owner-opened charter slice merges them (`CHARTER_SCOPE`); a changed exam merges only when it lints clean against the integration head's config (`EXAM_INVALID`) and does not weaken the integration head's exam beyond what the owner's Allow for that commit loosens by item, field and value, nor change a rubric item without such a loosening, remove or change a known-bad, a mutant spec or a golden, or add a golden that is neither engine evidence of a passed receipt nor the owner's own commit, and merges no change to that data or to an instrument without the engine's passing kill table for its lane head (`RATCHET`), which runs a changed instrument only after the owner's Allow of that commit | R-LANE-04, hard; R-SPEC-02, soft; R-SPEC-01, hard; R-PROOF-02, hard; R-PROOF-01, hard |
| Work merged without its proof | Merge selects the exam items again from the integration head and needs a passing receipt the engine recorded for the lane head, backed by its done proof step (`PROOF_MISSING`); a receipt of an older integration head stands only while nothing changed since touches what its runs depend on (`PROOF_STALE`); the items a plan entry rebaselines merge only with the owner's accept of that lane head, given after a refusal recorded after the receipt that stands (`REBASELINE_PENDING`) | R-SPEC-03, hard |
| Consumer moves its own target | An exam item's `threshold_from` bound is read from the integration head's file, never the lane's tree; merge refuses a change to a file another specialist's `produces` lists from a slice off that specialist's tracks (`FOREIGN_HANDOFF`), which no Allow lifts | merge gate |
| Agent writes integration or forges step output | Step-token registration; read-only reasoning roles; ops refuse engine-step writers | R-PATH-01/02, R-LANE-02 |
| Usage cut loses work | Step record, pid plus start time, bounded resume; interactive `recover` payloads | recovery |
| Workflow message forks a writer | SendMessage only to recorded Agent lanes and known sessions | R-WF-01, soft |

Hard, in full: commit and merge gate; checked acceptance; protected paths; secret writes; pinned credential
hosts; tools never initiating contact; workflows never committing, pushing or messaging; no vendored executables;
config scope. Soft, in full: per-role policies, review blindness, SendMessage, context guard, and agent-facing
owner and push rules. `caster doctor --rules` reports the live set.

Specialist and proof rules, by their real strength. **Hard** (the merge or the CLI refuses, outside the agent's
reach): R-SPEC-01 (canon, exam and instruments only through an owner-opened charter slice and the owner's
commit-bound Allow), R-SPEC-03 (no merge without the engine's passing receipt for the lane head), R-PROOF-01 (an
exam never weakens without an Allow naming item, field and value) and R-PROOF-02 (an exam's files are protected and
outside the measured specialist's paths). **Soft** (hooks and `next`; the merge stays the backstop): R-SPEC-02 (only
the registered charter step writes its canon and exam), R-SPEC-04 (no display name in an engine prompt) and R-SPEC-05
(a paused or held specialist starts nothing, while its merges go on). Lane code and proof jobs run with the owner's
rights and the ops dir is lane-writable, so receipts raise the bar and do not close it; caster is not a sandbox
([methodology 18](methodology/18-specialists.md)).

### Known gaps in 0.2

- Terminal owner acts are heuristic; a detached process with a new console can pass.
- Client push checks can be skipped; remote branch protection is the hard backstop.
- Secret and capability scans are pattern matching.
- Some Claude Code facts remain unverified until live confirmation, with conservative fallbacks and doctor `FCT001`.
- There is no hosted CI; checks hold where someone runs them.

See the [security model](docs/src/security.md) and [CHANGELOG](CHANGELOG.md#known-gaps).

## 5. Driving caster as an agent

- Use `--json` for parsed output. Every command prints one envelope and exits with its error code; findings exit 10.
- Every writing command takes `--plan` (alias `--dry-run`) and changes nothing with it.
- Read the card and `caster next`; the engine owns the normal loop. Interactive sessions inspect, help with work left to the owner, or drive explicitly requested interactive lanes.
- Never act for the owner: hold, go, signoff, ask answer/release, allow-protected, attest-private, request, cancel, charter open, specialist hire, baseline accept, machine and engine start/stop are refused from agent shells.
- Lanes commit only with `caster lane commit`; the engine merges; only `caster push` reaches the remote.
- Never message a workflow agent or an unrecorded target.
- Never open, print or grep credential files, token stores or engine step tokens.
- A refusal names its remedy in `remediation` or `recovery`; do not work around it.

### Global flags

`--json`, `--format text|json|jsonl|md`, `--plan`, `-C/--project <DIR>`, `--config <FILE>`, `--yes`, `--quiet`,
`--no-color`, `--timings`, `--contract <N>`. Text uses a small terminal palette; `NO_COLOR`, `CLICOLOR_FORCE`,
`TERM=dumb` and `CLICOLOR` follow the generated CLI reference. JSON never contains terminal colour codes.

### Command families

| Job | Commands |
|---|---|
| Adopt and maintain | `init`, `setup`, `adopt commit`, `doctor`, `config ...`, `rollback`, `uninstall`, `version`, `report`, `completions` |
| State | `status`, `next`, `slice list/show/explain`, `session list`, `engine status`, `owner state`, `queue show`, `specialist list/show`, `proof show`, `evidence file` (these four not reviewers') |
| Plan | `slice new`, `brief new/lint/show/commit` |
| Build | `lane plan/setup/commit/report/show/list/clean`, `gate run/wait/last/install/check`, `accept`, `workflow render` |
| Review | `review packet/record/show/decide/check` |
| Integrate | `merge plan/stage/finish/abort`, `push` |
| Owner | `hold [<name>]`, `go [<name>]`, `signoff`, `ask add/list/answer/board/release`, `decision add/list`, `allow-protected`, `attest-private`, `request`, `cancel`, `charter open`, `specialist hire`, `baseline accept`, `machine`, `engine start/stop`, `queue note` |
| Budget and recovery | `quota`, `budget`, `recover`, `measure cost/timeline/context/forks` |
| Interfaces | `app`, `mcp serve`, `hook` (Claude Code only), `schema list/show/dump` |

Specialist and proof commands: `request <name>... "<text>"` and `cancel <R-id>` (owner) ask the team by name;
`charter open <specialist> "<goal>"` opens a charter slice and `specialist hire <id> [--from build/hire/<id>]`
adds a specialist and its preparation slices (owner); `baseline accept <ID> <sha8>` accepts a rebaseline and
`baseline accept --env <sha8>` the engine's re-measure of the proof environment (owner); `machine` lets the proofs
that wait for the screen run now (owner); `slice new` takes `--class`, `--touches`, `--request` and
`--rebaseline <specialist>.<item>`; `proof show <ID>` and `evidence file` read receipts and their evidence (not the
reviewers'). The owner's errors from the merge are `CHARTER_SCOPE`, `EXAM_INVALID`, `RATCHET`, `FOREIGN_HANDOFF`
and `REBASELINE_PENDING`; the gate's is `PROOF_MISSING` (and `PROOF_STALE`): their remedy is in the error.

The [CLI reference](docs/src/reference/cli.md) is generated from the binary and authoritative.

## 6. JSON contracts

The envelope, `caster/1`:

```json
{
  "contract": "caster/1",
  "op": "review.check",
  "data_contract": "caster.review.check/1",
  "ok": true,
  "data": { "...": "the op's output, per data_contract" },
  "warnings": [{ "code": "W_OVERLAP", "message": "..." }],
  "meta": { "version": "0.2.0", "project": "acme-api", "elapsed_ms": 42 }
}
```

On failure `ok` is false and `error` is `caster.error/1`: code, category, message, retryable, and optional
remediation or recovery. Exit codes: 2 usage, 3 policy, 4 not found/config, 5 precondition, 6 owner only,
7 provider, 10 findings/document, 1 other. Warnings do not change the exit code.

Schemas live in [`schemas/v1/`](schemas/v1), generated by `xtask schemas`. Common contracts:

| Contract | From |
|---|---|
| `caster.status.card/1` | compact project, branch, hold, running, ready, owner, budget and next state |
| `caster.status/1` | full state for CLI and app |
| `caster.next/1` | verdict, ranked actions with `do`, and waiting slices with their blockers |
| `caster.engine.status/1` | engine state, reason, steps, waiting questions and limit hold |
| `caster.slice.explain/1` | evidence per stage |
| `caster.review/1` | reviewer output and numbered findings |
| `caster.ledger/1` | one ledger line, including step cost |

Commit trailers include `Caster-Slice`, `Caster-Stage`, `Caster-Plan`, `Caster-Source` and `Caster-Executor`.
Subjects follow `[commits]` templates. The merge reads the brief and verify command from integration HEAD.

## 7. The MCP server `team`

`caster mcp serve` is registered as server `team`; tools are `mcp__plugin_caster_team__<tool>`. Stdio, compact
schemas and pull-only: sessions call it and it pushes nothing.

- Default families: `status`, `next`, `slices`, `slice`, `budget`, `quota`, `recover`, `ask_add`, `questions`,
  `owner_state`, `queue_note`, `brief_lint`, `lane_plan`, `lane_report`, `gate_last`, `review_packet`, `decide`,
  `review_digest`, `cost`.
- Admin opt-in: `doctor`, `merge_plan`, `runs`.
- Only `ask_add`, `queue_note`, `review_packet` and `decide` write. No MCP tool commits, merges, pushes, starts
  the engine or acts for the owner.
- In an engine step, `ask_add` gets its step from the session registration and running engine record, never from
  model text or a tool argument. The PreToolUse hook permits it only to roles and sessions allowed to ask.

See the [MCP reference](docs/src/reference/mcp.md).

## 8. The Claude Code plugin

`caster setup` installs the embedded plugin from a local marketplace, keeping plugin and binary versions equal.
Until installed, doctor reports inactive hooks, agents and MCP tools. See [plugin/](plugin/README.md).

**Agents**, invoked as `caster:<name>`:

| Agent | Model | Job |
|---|---|---|
| `caster:planner` | sonnet | Read-only plan step; returns checked slices |
| `caster:brief-writer` | sonnet | Read-only brief step; returns one brief |
| `caster:lane` | opus | Builds in its worktree and commits through the gate |
| `caster:reviewer` | sonnet | Read-only blind review; returns `caster.review/1` |
| `caster:decider` | sonnet | Read-only decisions on every open finding |
| `caster:fixer` | opus | Verifies and applies allowed fixes in the lane |
| `caster:digest` | haiku | Reads one long item for the owner's session; returns at most ten lines |
| `caster:scribe` | haiku | Queue notes, STATUS wording and owner summaries |

**Skills**: `caster`, `brief`, `recover`, `adopt`, owner acts `hold`, `go`, `signoff`, and agent contracts
`lane-contract` and `review-contract`.

**Hooks** run `caster hook <event>` for role resolution, per-role policy, owner provenance, launch checks, report
and review capture, and cut recording. Engine-step failure paths fail closed. Hooks exit 0 with Claude Code's
hook JSON; PreToolUse returns a denial when policy requires it.

## 9. The desktop app

`caster app` starts the owner's desktop window. Its launcher creates, opens and sets up projects through Git,
Adopt (including the gate command), Set up, Check, Commit the adoption and optional Private origin. An open
project shows **Needs you**, **Overview** with the Engine panel, **Agents**, **Work map**, **Budget**, decisions
and queue. Owner acts require the app owner check and native confirmation.

The app never runs the engine loop itself, never composes a session message and never sends keypresses or Enter.
Starting, stopping and releasing answers use in-process owner ops. See [the app guide](docs/src/guides/app.md).

## 10. Economy

- `caster quota` reads Claude's 5-hour and weekly windows through the pinned host; caches hold numbers only.
- `caster budget` combines readings, pace and learned cost: `go`; `slow` skips new opus steps; `hold` starts no
  agent step. Owner hold stops all new steps, mechanical included. `caster hold <name>` (or `hold <Name>` typed)
  holds one specialist until `caster go <name>`: it starts nothing, its merges and the rest of the work go on, and
  the hold on all work neither lifts it nor is lifted by it (R-SPEC-05, soft).
- `caster budget --calibrate` reports `n` and `r2`, remaining `uncalibrated` below their thresholds.
- `next` respects `max_parallel`, each specialist's own `max_parallel`, dependencies and overlapping `touches`
  (`@machine/display` and `@machine/quiet` there are machine leases, also held by a fix step under way and by a
  running proof job whose items take one, and reserved by a due proof; the engine starts no proof on a held lease),
  and offers no launch, brief, review, decision or lane resume of a retired, held or engine-paused specialist (its
  merges stay); `[engine] max_agents` caps agent steps. The engine runs a launch's `[lane] setup` commands as a
  job outside its tick, which takes no agent slot; the build starts when they end.
- `caster measure cost`, `timeline`, `context` and `forks` measure spend and incidents. Every engine step sums
  the cost of all its runs.

See [Budget and calibration](docs/src/guides/budget-and-calibration.md).

## 11. Adoption

The app is the primary path. Terminal equivalents are `caster init --plan --verify <CMD>`, `init --yes --verify
<CMD>`, `setup --plan`, `setup --yes`, `doctor`, `adopt commit --plan` and `adopt commit`.

Init writes `caster.toml`, managed agent instructions, `docs/process/` and POSIX hooks. Existing hook managers
and Git LFS are chained. The generic preset installs a bootstrap verify command that passes until replaced;
doctor `GIT003` warns. `adopt commit` stages only init's recorded changes and commits through the gate on the
integration branch. Private origin adds a validated remote and records the owner's attestation; without it there
is no push. `rollback` and `uninstall` reverse their own transactions.

Guides: [install](docs/src/start/install.md), [adopt](docs/src/start/adopt.md), [first slice](docs/src/guides/first-slice.md),
[the engine](docs/src/guides/engine.md).

## 12. Local CI, release and images

| Where | What runs |
|---|---|
| pre-commit | fmt, clippy `-D warnings`, workspace tests, `xtask check` |
| `cargo xtask ci` | commit checks plus doctests, release scan, generated references, screenshots, quickstart, and installed optional tools |
| `cargo xtask dist` | scanned release binaries with SHA-256 sums and quickstart; uploads nothing |
| `cargo xtask screenshots` | CLI SVG and headless app images from isolated demos; `--check` detects drift |

There is no hosted CI. `cargo xtask <cmd>` means `cargo run -p xtask --locked -- <cmd>`. The README quickstart
block is executed against a fresh repository. [CONTRIBUTING.md](CONTRIBUTING.md) maps the checks.

## 13. Repository map

| Path | What |
|---|---|
| [`methodology/`](methodology/00-on-one-page.md) | Method chapters, case study and rule matrix |
| [`crates/caster`](crates/caster) | CLI, MCP and hook wiring from the op registry |
| [`crates/caster-engine`](crates/caster-engine) | Detached loop, step store, scheduling, Claude steps and recovery |
| [`crates/caster-contracts`](crates/caster-contracts) | Shared contracts, config, ledger, state and schemas |
| [`crates/caster-op`](crates/caster-op) | Op trait, registry, context, providers, environment and capabilities |
| [`crates/caster-core`](crates/caster-core) | Config, IDs, locale, economy and owner derivation |
| [`crates/caster-io`](crates/caster-io) | Process, git, transactions, ledger, gate log and quota cache |
| [`crates/caster-formats`](crates/caster-formats) | Briefs, reviews, reports, questions, plans and secret lint |
| [`crates/caster-policy`](crates/caster-policy) | Pure shell, git, path and policy rules |
| [`crates/caster-claude`](crates/caster-claude) | Only crate reading Claude data or spawning Claude |
| [`crates/caster-state`](crates/caster-state) | Stages, status, next, budget, recovery and owner ops |
| [`crates/caster-flow`](crates/caster-flow) | Brief, lane, gate, accept and workflow ops |
| [`crates/caster-merge`](crates/caster-merge) | Review, merge and push ops |
| [`crates/caster-adopt`](crates/caster-adopt) | Init, setup, adoption commit, uninstall and rollback |
| [`crates/caster-doctor`](crates/caster-doctor) | Doctor, config, schema, report and version ops |
| [`crates/caster-hooks`](crates/caster-hooks) | Claude Code hook handlers |
| [`crates/caster-cli`](crates/caster-cli), [`crates/caster-mcp`](crates/caster-mcp) | CLI and MCP adapters |
| [`crates/caster-app`](crates/caster-app) | Desktop app, in its own Cargo workspace |
| [`crates/caster-templates`](crates/caster-templates) | Embedded templates and rendering |
| [`crates/caster-testkit`](crates/caster-testkit) | Fixture repositories, canary server and fake Claude |
| [`xtask/`](xtask) | Codegen, checks, CI, dist and screenshots |
| [`plugin/`](plugin/README.md), [`templates/`](templates) | Plugin and its sources; project templates |
| [`schemas/v1/`](schemas/v1) | Generated JSON Schemas |
| [`scripts/`](scripts) | Install, quickstart and screenshot demos |
| [`docs/`](docs/src/SUMMARY.md) | mdBook and image assets |

## 14. Documentation map

- **Start**: [Install](docs/src/start/install.md) · [Adopt](docs/src/start/adopt.md)
- **Method**: [one page](methodology/00-on-one-page.md), then [principles](methodology/01-principles.md) through
  [adoption](methodology/17-adoption.md); the [case study](methodology/case-study.md) is history.
- **Guides**: [engine](docs/src/guides/engine.md) · [first slice](docs/src/guides/first-slice.md) ·
  [reviews and decisions](docs/src/guides/reviews-and-decisions.md) · [merges](docs/src/guides/merges.md) ·
  [recovery](docs/src/guides/recovering-from-a-cut.md) · [budget](docs/src/guides/budget-and-calibration.md) ·
  [app](docs/src/guides/app.md)
- **Reference**: [CLI](docs/src/reference/cli.md) · [MCP](docs/src/reference/mcp.md) ·
  [hooks](docs/src/reference/hooks.md) · [configuration](docs/src/reference/config.md) ·
  [contracts](docs/src/reference/contracts.md) · [errors](docs/src/reference/errors.md)
- **Security**: [model](docs/src/security.md) · [SECURITY.md](SECURITY.md)
- **Design**: [architecture](docs/design/architecture.md) · [engine](docs/design/engine.md) ·
  [build plan](docs/design/build-plan.md)
- **Building caster**: [AGENTS.md](AGENTS.md) · [CONTRIBUTING.md](CONTRIBUTING.md)
