# caster: reference for AI agents

This file is for AI agents and LLMs that need to understand, adopt or drive caster. It is precise and complete
rather than short; people should start at [README.md](README.md). Everything here is true of version 0.1. When
this file and the generated reference disagree, the generated reference wins: [CLI](docs/src/reference/cli.md),
[MCP](docs/src/reference/mcp.md), [hooks](docs/src/reference/hooks.md), [configuration](docs/src/reference/config.md),
[data contracts](docs/src/reference/contracts.md), [errors and exit codes](docs/src/reference/errors.md).

## 1. What caster is

caster is a methodology plus a toolkit (one `caster` binary, the `caster-cockpit` TUI, the `caster-guard` policy
binary, and a Claude Code plugin) for running three to eight AI coding agents in parallel on one git repository.
A Claude Code orchestrator plans slices and writes briefs; lanes build them in isolated worktrees; a gate checks
every commit; blind reviewers judge claims, not narration; every finding gets a decision; one merger integrates;
only `caster push` reaches the remote. One human, the owner, answers questions and owns every decision.

- Private, all rights reserved. Distributed from source only: no packages, release downloads, hosted docs or
  hosted CI.
- Written in Rust (MSRV 1.95). Developed and tested on Windows; Linux and macOS are checked only where someone
  runs `cargo xtask ci` there.
- The project-side commands work without Claude Code; the team (orchestrator, lanes, hooks, MCP) needs it.

## 2. Vocabulary

| Term | Meaning | Where it lives |
|---|---|---|
| Owner | The human who decides scope, gates, sign-offs, answers, hold and go | owner acts in the ledger, with provenance |
| Orchestrator | One Claude Code background session that decides and delegates; reads the card, never diffs | started by `caster up` |
| Slice | 3 to 4 hours of agent work with one goal and a numeric acceptance, keyed by an ID such as `T1` or `B1-INV` | `docs/process/plan.toml` |
| Slice ID | `<track>[-<step>]`; by default track `[A-Z]+[0-9]+`, step `[A-Z][A-Z0-9]*`, separator `-` | `[ids]` in `caster.toml` |
| Brief | The slice's contract: 400 words of prose or fewer, fixed sections, an `acceptance` block whose `run:` lines execute at merge | `docs/process/briefs/<ID>.md`, linted by `caster brief lint` |
| Lane | An Agent subagent (`caster:lane`) that builds one slice in its own git worktree and ends with a report of ten lines or fewer | branch `worktree-agent-*` |
| Gate | The project's own verify command, run by the pre-commit hook and again at merge | `[gate] verify` in `caster.toml` |
| Review packet | The brief's goal and acceptance plus the lane's claims, and nothing else; its hash must match the reviewer's prompt | `caster review packet <ID>` |
| Review record | The reviewer's `caster.review/1` JSON: lenses with scores, verdict, numbered findings | `reviews/<id>.json` at the lane commit |
| Decision | `fix`, `no-change` or `later`, with a reason, for every finding | `caster review decide` |
| Merger | One at a time: picks the lane's commits, applies the FIX items, re-runs gate and acceptance, records the merge | `caster:merger` |
| Owner act | Hold, go, sign-off, answer, protected-path allowance; recorded only from the owner's typed prompt, a terminal or a cockpit key | `caster owner state` |
| Owner gate | A named set of slices the owner signs off together (`covers = ["B1-*"]`) | `[[owner_gates]]` |
| Executor | Another vendor's coding CLI that builds narrow slices unattended in a sandboxed clone | `[executors.<name>]`, `caster run <ID> --executor <N>` |
| Ledger | The append-only record of launches, costs, cuts and owner acts; with commit trailers and review records, the only source of state | the ops dir, outside the repository |
| Ops dir | Per-project state outside the repository: ledger, lanes, questions, queue, quota cache | `[ops] root` of the user config |
| Cockpit | The owner's terminal view: the orchestrator, what needs the owner, the work, the budget | `caster cockpit` |

State is derived from evidence (commit trailers such as `Caster-Slice`, `Caster-Stage`, `Caster-Plan`,
`Caster-Source`; the ledger; review records; the remote), never narrated or kept by hand. Stages, in order:
`planned`, `briefed`, `building`, `built`, `reviewed`, `merged`, `pushed`, `signed_off`. `caster slice explain <ID>`
prints the evidence behind each stage.

## 3. The loop

| Step | Who | Commands |
|---|---|---|
| 1. Read the state | orchestrator | `caster status --card` (1,500 characters or fewer), `caster next` (ranked actions, each with a ready `do` payload) |
| 2. Plan | orchestrator | `caster slice new <ID> --title "..." --commit` |
| 3. Brief | `caster:brief-writer` | `caster brief new <ID>`, edit, `caster brief lint <ID>` until clean, `caster brief commit <ID> -m "..."` |
| 4. Launch | orchestrator | `caster lane plan <ID>` prints the agent type and prompt; the Agent launch hook checks the brief is committed and clean, no hold, the budget |
| 5. Build | `caster:lane` | `caster lane setup --id <ID>`, build, test through the brief's entry point, `caster lane commit <ID> -m "..."` (runs the gate), then the report |
| 6. Review | orchestrator, `caster:reviewer` | `caster review packet <ID>`; the reviewer gets exactly the packet's prompt (R-REV-03) and returns `caster.review/1`, stored by the SubagentStop hook (or `caster review record <ID> --file F`) |
| 7. Decide | orchestrator | `caster review decide <ID> <N> fix\|no-change\|later --reason "..."`; `caster review check <ID>` exits 10 while any finding is undecided |
| 8. Merge | `caster:merger` | `caster merge plan <ID>`, `caster merge stage <ID>` (cherry-picks, prints the FIX list), apply FIX items, `caster merge finish <ID> --summary "..."` |
| 9. Push | orchestrator | `caster push --plan`, `caster push` |
| 10. Sign off | owner | `/caster:signoff <gate>` in the orchestrator's session, the cockpit's `s` key, or `caster signoff <gate>` in a terminal |

`merge finish` re-runs the acceptance `run:` lines and the gate on the merged tree with the brief and the verify
command read from the integration branch, refuses while a finding is undecided (`REVIEW_UNDECIDED`) or the review
covers another commit (`REVIEW_STALE`), appends the STATUS line, commits the rendered review and the merge, and
records the slice as merged. `push` sends only the integration branch to the private origin, fast-forward, with a
gate pass for HEAD's tree, never forced.

The orchestrator's loop is: read the card, ask `caster next`, do the top action with its payload, repeat. It
reads long logs, diffs and transcripts only through `caster:digest`.

## 4. Rules and their real strength

Every rule in [`methodology/rules.toml`](methodology/rules.toml) states its strength, its mechanism and the tests
that prove it; `cargo xtask rules` fails when an enforced rule has no matching test. **Hard** rules rest on a
mechanism outside the agent's reach (git hooks, the merge gate). **Soft** rules hold only while Claude Code's
hooks fire, with the hard ones as backstops. caster is **not a sandbox**.

| Failure mode it answers | What caster enforces | Rules, strength |
|---|---|---|
| The orchestrator reads everything and becomes the most expensive member of the team (about two thirds of all Claude spend in the project caster came from) | The card of 1,500 characters or fewer, `caster next` with ready payloads, a digest agent for reading, a context guard that denies the orchestrator long diffs and logs | R-CTX-01, soft |
| Work called done without tests, or commits that skip the verify hook | The commit is the verify (the pre-commit hook runs the gate); the merge is the authority (gate and acceptance again, under the integration branch's config) | R-GATE-01, R-ACC-01, hard |
| A reviewer agrees with the builder's story | A claims-only packet whose hash is checked at launch, reads through an allowlist, no access to other reviews or decisions | R-REV-01 to R-REV-03, soft |
| Review findings quietly dropped | Every finding gets `fix`, `no-change` or `later` with a reason; `review check` fails and `merge finish` refuses while one is undecided | the merge gate |
| An agent acts for the owner, or reads a pause as expired | Owner acts exist only with provenance (typed prompt, terminal, cockpit key); a hold lasts until go | R-OWN-01, R-OWN-02, soft |
| A force-push, or a push to the wrong remote | Only `caster push`: private origin, integration branch, fast-forward, gated, never forced | R-GIT-01, soft on the client |
| A lane edits the config, hooks or plan it is judged by | Protected paths refused at merge unless the owner allows them (`caster allow-protected <ID>`) | R-LANE-04, hard |
| A usage cut loses half-built work | A hook records the cut; `caster recover` returns one action per lane; a relaunched lane resumes from its worktree | recovery |
| A message to a workflow agent forks a second live copy into the same worktree | Messages go only to recorded Agent lanes and known sessions | R-WF-01, soft |
| A second vendor's agent learns about, or reaches, the primary team | A separate sparse clone, an isolated home, a scrubbed environment, a neutral guard binary, a leak lint | R-EXEC-01, soft |

Hard, in full: the gate on every commit and again at merge (R-GATE-01); acceptance commands read from the
committed brief and policy-checked (R-ACC-01); protected paths refused at merge (R-LANE-04); secrets refused in
committed and ops files (R-SECRET-01); credentials sent only to their pinned vendor host and never logged, printed
or stored (R-CRED-01); tools that never send anything on their own (R-SEND-01); workflows that never commit, push
or message (R-WF-02); nothing executable vendored into a project but the generated sh hooks (R-LOC-01); config
scope separation (R-SCOPE-01).

Soft, in full: the per-role policies on paths and commands, the reviewer's blindness, the SendMessage guard, the
context guard, and the agent-facing side of owner acts and pushes. `caster doctor --rules` says which rules are
live in a given project and how strong each is; until the plugin is installed most rules are not live there.

### Known gaps in 0.1

- **Executor isolation is soft (R-EXEC-01).** The executor runs under the owner's OS account with no process
  sandbox: the guard sees command lines, not what a script or build step reads, and it does not restrict the
  network. The executor clone's history still contains the files its sparse checkout hides.
- **Terminal owner acts are a heuristic (R-OWN-02).** A detached process with a new console can pass it; the
  owner's typed prompt and the cockpit keys are the stronger provenances.
- **Pushes are soft on the client (R-GIT-01).** `--no-verify` skips the pre-push hook and other API clients bypass
  git; remote branch protection, which the owner configures, is the hard backstop.
- **No hosted CI.** Checks outside the commit gate hold only as far as someone runs `cargo xtask ci` or
  `cargo xtask dist`, and a step whose tool is missing is skipped.
- **The secret lint and the capability scan are pattern matching.** A secret in an unknown shape passes them.
- **Some Claude Code facts are unverified** until confirmed in a live session. Each ships with its conservative
  fallback active, and `caster doctor` lists them (`FCT001`).

The trust boundaries, the credential flow and the invariant matrix are in the [security model](docs/src/security.md);
every gap is in the [CHANGELOG](CHANGELOG.md#known-gaps).

## 5. Driving caster as an agent

- Use `--json` for anything you parse. Every command prints exactly one envelope (below) and exits with the code
  of its error; findings (a lint, an undecided review, an invalid config) exit 10.
- Every command that writes takes `--plan` (alias `--dry-run`) and changes nothing with it.
- Read the card and `caster next`; copy the `do` payload of the top action rather than composing your own.
- Never act for the owner: `hold`, `go`, `signoff`, `ask answer`, `allow-protected` and `up` are owner acts and are
  refused (`OWNER_ONLY`, exit 6) from an agent's shell. Ask with `caster ask add` (with a default where one is
  sensible) and wait; a hold lasts until the owner says go.
- Never commit, merge or push by other routes: lanes use `caster lane commit`, mergers `caster merge finish`, and
  only `caster push` reaches the remote.
- Never message a workflow agent; messages go only to recorded Agent lanes and known sessions.
- Never open, print or grep credential files or token stores; quota tokens go only to the vendor's pinned host.
- A refused command names its fix: an error carries `run:` with the command to run next.

### Global flags

`--json`, `--format text|json|jsonl|md`, `--plan`, `-C/--project <DIR>`, `--config <FILE>` (the user config),
`--yes`, `--quiet`, `--no-color`, `--timings`, `--contract <N>` (serve major N of the data contract).

The text format is coloured on a terminal, in one small palette of the terminal's own colours (bold, faint, yellow
for the accent, cyan for the owner, green for done, red for alarms). `--no-color` or a non-empty `NO_COLOR` turns
it off, `CLICOLOR_FORCE=1` turns it on without a terminal, `TERM=dumb` and `CLICOLOR=0` turn it off unless forced,
and `json`, `jsonl` and `md` are never coloured. On Windows caster turns on the console's escape processing, and
prints no colour on a console that refuses it. Control characters in the text output (from a plan title, a brief
or a review finding) are dropped, except caster's own colour codes; the JSON keeps them, escaped.
`queue note` and `queue show` use the owner's local date and time. Notes written before that change are in files
named by their UTC date; when today's UTC date is later than the local one and its file exists, `queue show`
names it.

### Command families

| Job | Commands |
|---|---|
| Adopt and maintain | `init`, `setup`, `doctor` (`--rules`), `config validate\|show\|get\|paths\|explain <KEY>\|migrate`, `rollback <TXN>` (`--list`), `uninstall`, `version`, `report`, `completions` |
| See where things stand | `status --card` / `--full`, `next`, `slice list\|show\|explain <ID>`, `session list`, `owner state`, `queue show` |
| Plan | `slice new <ID> --title T [--depends ID...] [--executor N] [--gate G] --commit`, `brief new <ID> [--mode full\|spike] [--executor N]`, `brief lint <ID>`, `brief show <ID>`, `brief commit <ID> -m S` |
| Build | `lane plan <ID>`, `lane setup --id <ID>`, `lane commit <ID> -m S`, `lane report <ID> --file F\|--stdin`, `lane show\|list\|clean`, `gate run [--detach]`, `gate wait --timeout S`, `gate last`, `gate install`, `gate check`, `accept <ID>`, `workflow render` |
| Review | `review packet <ID> [--sha S]`, `review record <ID> --file F\|--stdin`, `review show <ID> [--digest]`, `review decide <ID> <N> fix\|no-change\|later --reason R`, `review check [<ID>\|--all]` |
| Integrate | `merge plan\|stage\|finish\|abort <ID>`, `push --plan`, `push` |
| Owner | `up`, `hold [--reason R]`, `go`, `signoff <GATE>`, `ask add\|list\|answer\|board`, `decision add\|list`, `allow-protected <ID>`, `attest-private`, `queue note` |
| Budget and recovery | `quota`, `budget` (`--calibrate`), `recover`, `measure cost\|timeline\|context\|forks` |
| Executors | `executor list\|runs\|clone\|install\|smoke\|fetch`, `run <ID> --executor <N>` |
| Interfaces | `cockpit [ARGS]`, `mcp serve [--families F] [--schema compact\|full]`, `hook <event>` (called by Claude Code), `schema list\|show\|dump` |

The [CLI reference](docs/src/reference/cli.md) is generated from the binary's own `--help` and is authoritative.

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
  "meta": { "version": "0.1.0", "project": "acme-api", "elapsed_ms": 42 }
}
```

On failure `ok` is false, `data` is absent and `error` is a `caster.error/1` object: `code` (for example
`REVIEW_UNDECIDED`), `category`, `message`, `retryable`, and, where there is a next step, `remediation` (an
`action` and often the `command` to run; the text form prints it as `run: ...`) or `recovery`. Exit codes follow
the code: 2 usage, 3 policy, 4 not found or no config, 5 a state that must change first, 6 owner only, 7 provider,
10 findings or an invalid document, 1 other. The table is in [errors.md](docs/src/reference/errors.md). Warnings
never change the exit code.

Every data contract has a JSON Schema in [`schemas/v1/`](schemas/v1) (generated; `cargo xtask schemas --check`
fails on drift) and is listed by `caster schema list`. The ones an agent reads most:

| Contract | From |
|---|---|
| `caster.status.card/1` | `status --card`: project, integration branch, hold, running, ready sets, owner summary, budget verdict, executors, next actions |
| `caster.status/1` | `status --full`, `cockpit --json`: the card plus slices, lanes, sessions, runs, questions and quota readings |
| `caster.next/1` | `next`: the budget verdict and ranked actions; each action has `kind`, `id`, `why` and a `do` payload (`agent` + `prompt`, or `tool` + `args`, or `cmd`) |
| `caster.slice.explain/1` | `slice explain`: each stage with its evidence |
| `caster.review/1` | the review record a reviewer returns: `id`, `sha`, `reviewer`, `lenses`, `verdict`, `confirmed`, numbered `findings` (`severity`, `lens`, `file`, `line`, `summary`, `evidence`, `failure_scenario`, `fix`, `decision`) |
| `caster.brief.lint/1` | `brief lint`: per brief, its findings with rule IDs (BR001 a missing section, BR005 no `entry:` line, BR009 a `run:` line with network, `git push`, `git config` or a credential path, and more) |
| `caster.ledger/1` | one line of the ledger |

Commit trailers are part of the contract: `Caster-Slice`, `Caster-Stage` (`brief`, `lane`, `merge`, `owner`),
`Caster-Plan`, `Caster-Source` (the lane head a merge came from) and `Caster-Executor`. Subjects follow the
`[commits]` templates, by default `Plan {track}: {summary}`, `Brief {ids}: {summary}`, `{id}: {summary}` (lane),
`{id} merged ({executor} {sha7}): {summary}` and `Owner {date}: {summary}`.

## 7. The MCP server `team`

`caster mcp serve`, registered by the plugin as server `team` (Claude Code names the tools
`mcp__plugin_caster_team__<tool>`). Stdio, compact schemas, pull-only: the orchestrator calls it and it pushes
nothing. The tool listing has a token budget that caster's own commit gate checks.

- Default families `core`, `review`, `owner`, `economy`, `recovery`: `status`, `next`, `slices`, `slice`, `budget`,
  `quota`, `recover`, `ask_add`, `questions`, `owner_state`, `queue_note`, `brief_lint`, `lane_plan`, `lane_report`,
  `gate_last`, `review_packet`, `decide`, `review_digest`, `cost`.
- Opt-in family `admin` (`--families core,review,owner,economy,recovery,admin`): `doctor`, `merge_plan`, `runs`.
- Only `ask_add`, `queue_note`, `review_packet` and `decide` write (ledger and review entries). **Nothing that
  commits, merges, pushes, starts a run or acts for the owner is ever an MCP tool.**
- `--schema compact` (default) or `--schema full`. See the [MCP reference](docs/src/reference/mcp.md).

## 8. The Claude Code plugin

`caster setup` installs the plugin from a local marketplace embedded in the binary, so the plugin version always
equals the binary version; re-running `setup` after an upgrade upgrades it (`--plugin github` installs from the
private repository instead). Until it is installed, `caster doctor` reports that the hooks, agents and MCP tools
are inactive and which rules are therefore not live. See [plugin/](plugin/README.md).

**Agents**, invoked as `caster:<name>`. The large model builds, the mid model reviews and merges, the small model
does busy work.

| Agent | Model | Job |
|---|---|---|
| `caster:lane` | opus | Builds one slice from its brief in an isolated worktree and commits through the gate |
| `caster:reviewer` | sonnet | Checks each claim of a review packet against the code, read-only; returns `caster.review/1` JSON |
| `caster:fixer` | opus | Applies the decided FIX findings, verifying each claim first |
| `caster:merger` | sonnet | Merge stage, FIX items, merge finish; returns a five-line digest |
| `caster:brief-writer` | sonnet | Writes one brief and lints it until clean |
| `caster:digest` | haiku | The orchestrator's eyes: reads one log, diff or transcript and returns ten lines or fewer with `file:line` |
| `caster:scribe` | haiku | Queue notes, STATUS wording, owner summaries in the owner's language |

**Skills**: `caster` (the router), `orchestrate`, `brief`, `recover`, `executor`, `adopt`; the owner acts `hold`,
`go` and `signoff`; the contracts preloaded into agents, `lane-contract`, `review-contract`, `merge-contract`.

**Hooks**: every entry runs `caster hook <event>`, which resolves the role of the session or agent and applies its
policy: what it may run, read and write; whether a launch is allowed (brief committed and clean, no hold, budget
permits); report and review capture; cut recording. Hooks always exit 0 and answer in Claude Code's hook JSON. See
the [hooks reference](docs/src/reference/hooks.md).

## 9. The cockpit

`caster cockpit` runs `caster-cockpit`: the orchestrator's session at full height on the left; on the right
**Needs you** (questions with their defaults, gates awaiting sign-off, the hold, budget verdicts), the **Work** map
and the **Budget** gauges. Owner keys paste text into the orchestrator's input after a y/n and never press Enter;
`H` writes a hold directly (provenance `cockpit_key`). The cockpit refuses owner keys when it finds agent markers
in its own environment and never sends anything on its own.

Non-interactive forms, for scripts and agents: `--print` (one text snapshot), `--json` (`caster.status/1`),
`--frame [W H]` (the main screens as plain text), `--demo [W H] [--cells]` (the same screens for a built-in demo
project; `--cells` prints each screen as `caster.cells/1` JSON, every cell with its colours and modifiers). See
[the cockpit guide](docs/src/guides/cockpit.md).

## 10. Executors

A secondary executor is another vendor's coding CLI that takes narrow slices with a known cause and builds them
unattended. Kimi Code and Codex CLI have presets; any CLI agent can be driven through the `generic` adapter.

```sh
caster init --executor kimi --plan    # allow it in the project (caster.toml is the owner's)
caster executor clone kimi            # a separate sparse clone with the push URL disabled
caster executor install kimi --plan   # guard, policy, PATH shim and vendor config block
caster executor smoke kimi            # logged in, and the guard blocks a write outside the clone
caster run T7 --executor kimi         # in the foreground; the orchestrator backgrounds it
caster executor fetch kimi T7         # the primary fetches the branch back and reviews it like a lane's
```

The executor never learns of the primary: its own clone (never a worktree), an isolated home, a scrubbed
environment with an allowlisted PATH, and `caster-guard` before every tool call; the guard's release binary is
scanned for any term that would name the primary, and a leak lint covers every file the executor can see. With
Codex, the guard is a Codex `PreToolUse` hook that lets a call through when the hook errors or times out, so the
workspace-write sandbox and the PATH shim are the outer limits there; `executor install` and `executor smoke` say
so. Run one comparison slice (`caster measure cost --compare`) before an executor carries real work. See
[Adding an executor](docs/src/guides/adding-an-executor.md).

## 11. Economy

- `caster quota` reads the 5-hour and weekly windows of each provider. Tokens go only to the vendor's pinned host;
  caches keep numbers only.
- `caster budget` combines those readings, the pace (burn rate and projection at reset) and a cost model learned
  from the ledger into a verdict with a one-line reason: `go`; `slow`, where the launch hook asks first; or `hold`,
  where it denies.
- `caster budget --calibrate` regresses quota deltas against weighted token cost, per provider, and says
  `uncalibrated` rather than guess.
- `caster next` never proposes a launch on hold, above `max_parallel`, or when a slice's `touches` overlap a
  running lane's, and ranks executor-routed launches first when the Claude verdict is not `go`. It proposes no
  brief and no launch for a slice whose dependencies have not all merged; its text lists those slices after the
  ranked actions, with what each waits on (the first five; `--quiet` leaves them out). The waiting slices are not
  in `--json` yet: the data proposes nothing for them.
- `caster measure cost`, `timeline`, `context` and `forks` show where spend went and diagnose past incidents.

See [Budget and calibration](docs/src/guides/budget-and-calibration.md).

## 12. Adoption

`caster init --plan` prints the whole change as diffs and writes nothing; `caster init --yes` applies it as one
journaled transaction: `caster.toml`, a managed rules block in `AGENTS.md` and `CLAUDE.md`, `docs/process/` (plan,
STATUS, DECISIONS, the brief template) and POSIX git hooks in `.caster/hooks/`. Existing hook managers (husky,
lefthook, the pre-commit framework) and Git LFS are chained, not replaced; `caster rollback <TXN> --yes` undoes the
transaction (`caster rollback --list` names it). Presets: `rust`, `node`, `python`, `go`, `dotnet`, `generic`. With
`generic`, `[gate] verify` is empty and the generated pre-commit hook refuses every commit until it is set; after
changing it, run `caster gate install`. On Windows, `init --yes` also prints a `git add --chmod=+x .caster/hooks/...`
line to run before committing. `caster up` (an owner act) starts the orchestrator as a Claude Code background
session with a one-time token. Guides: [install](docs/src/start/install.md), [adopt](docs/src/start/adopt.md),
[your first slice](docs/src/guides/first-slice.md), [the orchestrator](docs/src/guides/orchestrator-as-background-job.md).

## 13. Local CI, release and the README's images

There is no hosted CI. caster gates its own commits with itself, and everything else runs locally.

| Where | What runs |
|---|---|
| The pre-commit gate, on every commit | fmt, clippy with `-D warnings`, the workspace tests, and `xtask check` (schemas, manifests, rules, budgets, capabilities, genericity, hooks JSON) |
| `cargo xtask ci`, before a push or a release | all of the above, plus the guard's own build and tests, doctests, the release guard scan, the reference pages, the README's screenshots against a fresh render, and the README quickstart; and, when their tools are installed, the MSRV build, the book and its links, `claude plugin validate`, cargo-deny, cargo-audit and cargo-machete. A missing tool is reported as skipped, never silently |
| `cargo xtask dist`, for a release | release binaries for this machine with `sha256sums.txt` in `build/dist/`, scanned, then the README quickstart run with them. It uploads nothing |
| `cargo xtask screenshots` | the SVG images in `docs/assets/`: the cockpit from `caster cockpit --demo --cells`, the CLI from the real binary run by `scripts/screenshots-demo.sh` in a demo repository with an isolated home; dates, SHAs and durations masked. `--check` fails on drift |

The demo script runs caster with `CLICOLOR_FORCE=1`, so the CLI images show the colours a terminal shows; the
converter in `xtask/src/screenshots.rs` keeps ANSI colours (and masks the text between them), and only the
`$ command` lines are highlighted by the image itself.

`cargo xtask <cmd>` means `cargo run -p xtask --locked -- <cmd>`. The README quickstart (the first `sh` block after
`<!-- caster quickstart -->` in README.md) is executed as written against a fresh repository by the test suite,
`xtask ci` and `xtask dist`. [CONTRIBUTING.md](CONTRIBUTING.md) maps every check to its step.

## 14. Repository map

| Path | What |
|---|---|
| [`methodology/`](methodology/00-on-one-page.md) | The method: chapters 00 to 17, the case study, and `rules.toml`, the rule matrix the tools are checked against |
| [`crates/caster`](crates/caster) | The `caster` binary: CLI, MCP server and hook handler, wired from one op registry |
| [`crates/caster-contracts`](crates/caster-contracts) | Shared data contracts: envelope, errors, config, ledger, state, schemas |
| [`crates/caster-op`](crates/caster-op) | The op trait and registry, context, provider traits, environment facts, capabilities |
| [`crates/caster-core`](crates/caster-core) | Config load, scope and trust; ID grammar; conventions; locale; economy; owner derivation |
| [`crates/caster-io`](crates/caster-io) | Process runner, git access, transactions, JSON merge, ledger, gate log, quota cache |
| [`crates/caster-formats`](crates/caster-formats) | Briefs, reviews, lane reports, questions, decisions, STATUS, queue, plan; secret and leak lints |
| [`crates/caster-policy`](crates/caster-policy) | The pure policy engine: shell lexer, git argv model, path normaliser, rules |
| [`crates/caster-guard`](crates/caster-guard) | The executor's policy guard binary |
| [`crates/caster-claude`](crates/caster-claude) | The only crate that reads Claude Code data or spawns `claude`: sessions, transcripts, quota, plugins, measure ops |
| [`crates/caster-exec`](crates/caster-exec) | Secondary executors: adapters, sandbox, runs |
| [`crates/caster-state`](crates/caster-state) | Stage derivation, status, next, budget, recovery and owner ops |
| [`crates/caster-flow`](crates/caster-flow) | Brief, lane, gate, accept and workflow render ops |
| [`crates/caster-merge`](crates/caster-merge) | Review, merge and push ops |
| [`crates/caster-adopt`](crates/caster-adopt) | Init, setup, uninstall, rollback and up |
| [`crates/caster-doctor`](crates/caster-doctor) | Doctor checks; the config, schema, report and version ops |
| [`crates/caster-hooks`](crates/caster-hooks) | Claude Code hook handlers |
| [`crates/caster-cli`](crates/caster-cli) | The CLI adapter generated from the op registry |
| [`crates/caster-mcp`](crates/caster-mcp) | The MCP stdio server generated from the op registry |
| [`crates/caster-cockpit`](crates/caster-cockpit) | The owner's cockpit TUI |
| [`crates/caster-templates`](crates/caster-templates) | Embedded templates and their rendering |
| [`crates/caster-testkit`](crates/caster-testkit) | Test support: fixture repositories, a canary vendor server, a fake executor |
| [`xtask/`](xtask) | Codegen and repository checks, local CI, dist, screenshots |
| [`plugin/`](plugin/README.md) | The Claude Code plugin: skills, agents, hooks, MCP registration |
| [`templates/`](templates) | Sources for `caster init` and the plugin: presets, hooks, process files, contracts |
| [`schemas/v1/`](schemas/v1) | Generated JSON Schemas for every machine output |
| [`scripts/`](scripts) | `install.sh`, `install.ps1`, the README quickstart runner, the screenshots demo |
| [`docs/`](docs/src/SUMMARY.md) | The mdBook: start, guides, generated reference, security, design; `docs/assets/` holds the README's images |

## 15. Documentation map

- **Start**: [Install](docs/src/start/install.md) · [Adopt in ten minutes](docs/src/start/adopt.md)
- **The method**: [on one page](methodology/00-on-one-page.md), then the chapters in order, from
  [principles](methodology/01-principles.md) to [adoption](methodology/17-adoption.md). The
  [case study](methodology/case-study.md) gives what each failure cost and the fix it led to.
- **Guides**: [the orchestrator](docs/src/guides/orchestrator-as-background-job.md) ·
  [your first slice](docs/src/guides/first-slice.md) · [reviews and decisions](docs/src/guides/reviews-and-decisions.md) ·
  [merges](docs/src/guides/merges.md) · [adding an executor](docs/src/guides/adding-an-executor.md) ·
  [recovering from a cut](docs/src/guides/recovering-from-a-cut.md) ·
  [budget and calibration](docs/src/guides/budget-and-calibration.md) · [the cockpit](docs/src/guides/cockpit.md)
- **Reference**, generated from the code: [CLI](docs/src/reference/cli.md) · [MCP](docs/src/reference/mcp.md) ·
  [hooks](docs/src/reference/hooks.md) · [configuration](docs/src/reference/config.md) ·
  [data contracts](docs/src/reference/contracts.md) · [errors and exit codes](docs/src/reference/errors.md)
- **Security**: [the security model](docs/src/security.md) · [SECURITY.md](SECURITY.md)
- **Design**: [architecture](docs/design/architecture.md) · [build plan](docs/design/build-plan.md)
- **Building caster itself**: [AGENTS.md](AGENTS.md) (rules for agents that build this repository) ·
  [CONTRIBUTING.md](CONTRIBUTING.md)
