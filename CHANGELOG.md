# Changelog

All notable changes to caster are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow semantic versioning. This file is the release record: it keeps the changes, decisions, omissions and known gaps of each version, which commit subjects cannot carry.

## [Unreleased]

### Added

- **Specialist and proof config (SP1.a).** `caster.toml` accepts `[specialists.<id>]` and `[proof]` and four `[owner]` keys for requests (`request_grace_s`, `quote_hold_over`, `vocative`, `away_after_days`); a file that sets a specialist or a non-default `[proof]` value must say `schema = 2` (CFG003, which `caster config migrate` fixes), so a 0.2 caster refuses it instead of dropping it. Every specialist's `canon/**` and `proof/**` and every instrument path are protected even when `guard.protected_paths` is set, and the built-in protected paths gain `specialists/*/canon/**`, `specialists/*/proof/**` and `tools/proof/**`.
- **Specialist validation (SP1.b).** `caster config validate` and `caster doctor` check `[specialists]` with CFG030 to CFG035: overlapping slices, owns or class paths between specialists; a charter that is not `<TRACK>0` covered by its own slices, or no `head`; an ID outside `[a-z][a-z0-9-]{0,31}` or a `models` key that is not an engine role; class paths outside `owns` or a `sample` outside 0.05 to 1; a display name that repeats, is an act word (go, hold, sign-off, `cancela`, `ensina`, ...) or looks like `Q<n>` or a slice ID; a `produces` path inside another specialist's `owns` or for an unknown specialist. Each is an error, so the config is refused; every check leans towards silence when unsure, and a glob there that does not compile is CFG009.
- **Charter contracts (SP4.a).** The ledger gains the owner act `charter` (the specialist on `OwnerAct.specialist`, the goal in `reason`) and the event `charter.opened {id, specialist, act}`, and the error code `CHARTER_SCOPE` (owner, exit 6) joins the error table. Nothing records or refuses with them yet; `IdGrammar::charter_track_id` and `is_charter_id` name the charter IDs `<TRACK>0` and `<TRACK>0-S<n>`.
- **Plan entries carry class, request and route (SP8.a).** `caster slice new` takes `--touches`, `--lenses`, `--class`, `--request R<n>` and `--route-rule` with `--route-why`, and writes them into `plan.toml` (a `route = { rule, why }` inline table; keys that are empty are left out, so an existing plan is byte-identical and still loads); the engine's plan entries carry the same fields and its `slices` step forwards them. Nothing sets them yet.
- **Per-specialist models and question groups (SP3.b).** An engine step of a slice a specialist claims (its charter track, else its `slices` globs on the whole slice ID) runs on that specialist's `models.<role>` when set, the slow verdict's opus check included, and a resume keeps it; the step's agent records `specialist` in its step record and in `engine status`. A specialist's step asks the owner in its specialist's ID as the group, whatever group it gives; any other asker's group that names a specialist (ID or display name) becomes `Open`.
- **Specialist names in the app (SP3.c).** The Agents screen and the Engine panel show a specialist's step as `<name> · <seniority> · <area> · lane` ("pleno" in Portuguese, "mid-level" in English, by the owner language setting), and Needs you shows `<name> pergunta` ("asks") for a question whose group is a specialist's ID. `caster engine status` gains `specialists`, the ID, display name and scope of each configured specialist; a step or question of no specialist reads as before.
- **Requests by name (SP7.a).** The owner acts `caster request <name>... "<text>"` and `caster cancel <R-id>`, from a terminal or (through the registry) the desktop app, never from an agent (R-OWN-01). A request names specialists by ID or display name, or the Head as `head` (also in a project without specialists), and records `owner.act {act: request, request: "R<n>", to, text}` with its provenance: one act for all its names (their IDs, in the order named), the next `R<n>` of the ledger, the text secret-linted and refused when it would not fit one ledger line. An unknown, ambiguous or retired (`paused`) name refuses the whole request. `cancel` withdraws a request that is still open (not cancelled; later, no intake outcome) and refuses any other. The acts are recorded only: nothing reads them yet. CFG034 also refuses a display name shaped like `R<n>` or equal to another specialist's ID (or `head`).
- **Requests by name in a prompt (SP7.b).** With `[owner] vocative = true`, which now defaults to `false`, the owner's own Claude Code session takes `<Name>, <text>`, `<Name>: <text>`, `<A> e <B>, <text>` and `Equipe,`/`Pessoal,`/`Head,` (to the Head) as a request and `cancela R12` as a cancel, only in a project that declares specialists and only from the `cli` entrypoint (an allowlist: Claude Code facts U1 and F-ENTRY are unconfirmed, `fixtures/claude-code-facts/SP7.toml`); the prompt is blocked with the acknowledgement or the refusal, and the text passes the secret lint. A name is a display name or a team word, never an ID. Display names may no longer be a cancel or team word (CFG034). A go or hold whose whole reason names a specialist (`go: <Name>`) is refused with a question instead of lifting or starting a hold of all work.
- **Display names stay out of engine prompts (SP7.d, R-SPEC-04).** Every text the engine writes for a step (each prompt, each resume message with the owner's answers) names a specialist as "the `<id>` specialist (`` `<id>` ``)" instead of its display name: whole words, case and accents ignored, the longest name first, also where a display name is an ordinary word; a name glued into a path, file name, identifier or flag (`docs/<name>/`, `<name>.md`, `--<name>`) stays, and a display name that is a specialist's ID is left alone. The ledger, the review records and `caster.toml` keep the owner's words. CFG034 now also compares display names without accents, so two names that differ only by an accent, or a name that is another specialist's ID once its accents go, are refused.
- **Specialist contracts (SP2.b).** An engine step of a specialist's slice gets `@ops/engine/contracts/<kind>-<id>-<rev8>.md`: the step's contract plus the specialist's rules, read through git from `specialists/<id>/canon/` at the integration branch's head (never a working copy): the charter's `## Never` list and `## No-penalty exit`, one line per `##` section of `standards.md`, and `notes.md` quoted as data, display names replaced by IDs. `rev8` is the first 8 hex characters of the text's SHA-256, so the name changes only when the text does; the step records it as `contract_rev` (`engine status`). A specialist's step whose charter is missing at the head or lacks either section does not start. A control (`<TRACK>0-C<n>`) and a step of no specialist keep the plain `<kind>.md`. At engine start, the specialist contracts that no step that may still run or resume names are removed.
- **Specialist reads (SP9.b).** `caster specialist list` shows each specialist of `[specialists]` (ID, display name, scope, charter, owned paths, class names, models, paused, and whether `specialists/<id>/` exists in the integration worktree); `caster specialist show <ID or name>` adds its whole config block, which parts of its directory exist (`canon`, `proof`, `playbook`, `research`, by name only) and its charter track's slices with their stages. Both have `--json` (`caster.specialist.list/1`, `caster.specialist.show/1`) and no MCP tool. Reviewers, digests, planners and deciders cannot run them: the reviewer's allowlist takes every Read op except these, by op name, and denies them first, so a global option whose value spells an allowed op (`caster --config status specialist show x`) does not pass either.

### Fixed

- **Engine steps with a schema lacked `StructuredOutput` (E6a).** Live, a session run with `--agent` gets no tool outside its agent's `tools:`, so the planner's step failed for want of the tool `--json-schema` adds. The brief-writer, reviewer, planner and decider agents and their `--allowedTools` now list `StructuredOutput`, every engine role's agent lists `ask_add`, and a test checks each role's agent against what its step needs.
- **An action left to the owner stayed left after the engine restarted (E6a).** Only the failures of steps that started in the current engine run count toward `max_attempts`, so starting the engine again retries it; two failures in the new run leave it again.

## [0.2.0] - 2026-11-22

The first tagged release; 0.1.0 was never tagged.

### Added

- **The methodology**: chapters 00 to 17, a case study of the project it was extracted from, and `methodology/rules.toml`, one row per rule with its strength, roles, audience, enforcement and tests.
- **`caster`**, one binary generated from one operation registry: the CLI with `--json`, typed errors and documented exit codes; the pull-only MCP server; and the Claude Code hook handlers for role resolution, policy, owner provenance, launch checks, report and review capture, and cut recording.
- **Project adoption**: `init` and `setup` as journaled transactions with plans shown as diffs, managed blocks, key-by-key JSON settings merge, chaining of existing hook managers and Git LFS, `rollback` and `uninstall`.
- **The slice lifecycle**: plan, briefs with lint rules BR001 to BR009 and PLACEHOLDER, lanes in worktrees, gates with detached runs, blind reviews from recorded packets, decisions, serialized merges that re-run acceptance and the gate under the integration branch's config, and `push` as the only route to the remote.
- **Owner surfaces**: hold, go, sign-off, answers and protected-path allowances as owner acts with provenance; questions with defaults in the owner's language; an append-only DECISIONS file.
- **The engine (E1a-E3)**: one detached `caster-engine` process per project runs the loop from `next`. It performs worktrees, records, clean merges, cleanup and pushes mechanically, and starts short `claude -p` steps only for plan, brief, build, review, decide and fix. Each agent run gets a fresh one-time step token, a role-specific tool allowlist, model, turn limit, timeout and engine contract. Plan, brief, review and decide steps write nothing; build and fix write only in their lane worktree. Outputs are validated and applied through caster's ops.
- **Engine questions, recovery and limits**: agents ask through `ask_add`; a waiting step resumes when its answers arrive or the owner releases it with defaults. The engine follows live processes by pid and start time, applies completed streams after a restart, resumes lost or stopped agents within bounded retry rules, and records per-step cost. A usage limit holds agent steps while mechanical work continues, with a visible reset and bounded repeated cuts.
- **Mechanical integration with fix steps**: the engine stages and finishes clean merges. FIX items and conflicts instead start a fixer in the lane, which merges the integration branch there and commits through the gate. Fix records admit no unreviewed content beyond the allowed FIX files, adjacent tests and conflicted paths; a fixed head remains covered by its review, including a squash merge that preserves conflict resolution.
- **The React desktop app (U0-U3, E4)**: Tauri 2 + WebView2, with the launcher, Overview, Needs you, Agents, Work map, Budget, Decisions, queue, Settings and Diagnostics. The Engine panel starts, stops and resumes the process behind native confirms; Agents shows live step streams; Needs you records answers and Send answers releases waiting steps. Owner acts use the app owner check and provenance `app`, and no text, keypress or Enter is sent to a session.
- **Adoption through the app (E5a)**: Git, Adopt with an editable gate command, Set up, Check, Commit the adoption and optional Private origin. `caster adopt commit` makes one gated commit of init's recorded files on the integration branch; the origin step adds a checked remote address and records the owner's private-origin attestation.
- **The Claude Code plugin**, embedded in the binary and installed from a local marketplace: nine skills, eight agents (planner and decider included), hooks and MCP registration. Generated files stay in sync with their templates.
- **Economy and measurement**: quota readers, pace, a cost model learned from the ledger, budget calibration, `next` with ready payloads, `recover`, and the `measure` family. Engine steps record input, output, cache reads and estimated cost across resumes.
- **JSON Schemas** for every data contract under `schemas/v1/`, and the mdBook documentation with generated reference pages.
- **Packaging and diagnostics**: portable and per-user NSIS app packages, `xtask dist` and `install --app`, tray and safe window recreation, redacted support and diagnostics reports, and optional DevTools behind a native confirm. Notifications remain disabled until owner question Q-A1 allows them.
- **No hosted CI; a local one.** The pre-commit gate runs on each commit, and `cargo xtask ci` covers the wider local release checks, reporting missing tools as skipped. CONTRIBUTING.md maps the checks.
- **Private source distribution.** caster is never published: install from a clone, checked `xtask dist` binaries or the private remote with existing git credentials.

### Removed

- **Secondary executors**: the `caster-exec` and `caster-guard` crates; Kimi, Codex and generic adapters; `caster run` and executor ops; executor config, setup, doctor checks, app panel, docs and rules. The engine starts only Claude.
- **The terminal cockpit**: `caster-cockpit`, `caster cockpit`, its guide and screenshots. Old config keys and ledger lines remain readable or warn as compatibility requires.
- **The orchestrator session**: `caster up`, its one-time registration token, `/caster:orchestrate`, the plugin's orchestrate skill, the Start orchestrator button, and the standing background Claude Code loop. The engine replaces its planning, delegation, brief handling, review recording, decisions and push work. Old registrations and ledger lines still read; the hook still denies the old command as defence against an older binary.
- **The merger agent and merge contract**: `caster:merger`, its plugin template and snapshots. The engine performs clean merges; a fixer handles FIX items and conflicts in the lane. `Role::Merger`, `Actor::Merger` and old config keys remain for acceptance-policy and config compatibility.
- **Answer and tell**: the app's nudge, clipboard hand-off and `session_send`. Answer only records; the engine resumes waiting steps itself.
- **The 0.1 executor and session setup path**: adding a secondary executor through the app, starting a visible console for the background loop, and the fresh-project prompt that relied on that loop. The engine's plan step and the app's engine controls replace them.

### Decisions

- **MSRV 1.95**, with toolchain 1.99.1 pinned so new stable lints do not unexpectedly break `-D warnings`.
- **`caster.toml` at the repository root** holds project process facts; `.caster/` holds git hooks. Machine facts stay in user config.
- **The repository is private, all rights reserved**, distributed from source only, with no hosted CI.
- **Rendered reviews are committed** by default. The plugin installs from a local marketplace embedded in the binary.
- **Tauri 2 with WebView2 and React** for the desktop app; webview pages have no direct plugin commands.
- **One project per window.** The app is a launcher plus one open project; Delete uses the Recycle Bin only.
- **The app runs no lane or integration work actions.** It performs checked adoption and owner acts, including engine start, stop and answer release, each behind native confirmation.
- **Compatibility is kept where old state must load**: the merger role for acceptance policy and `[roles.merger]` and `[orchestrator]` config keys remain, although their sessions and plugin agent are gone.
- **Notifications are built but off** until owner question Q-A1 is answered. The per-user uninstaller leaves caster's data in place.

### Not in 0.2

These are deliberate omissions:

- a Codex plugin manifest or secondary executors;
- translated docs;
- a public docs site, published package or release download;
- signed or attested release binaries (`xtask dist` writes SHA-256 sums only);
- generated release notes;
- hosted CI or a hosted OS test matrix;
- skill evals and real-provider runs in `xtask ci` (they need separate owner-approved local runs);
- a caster HTTP service, an app-run loop, or a `caster update` command.

### Known gaps

- R-OWN-02 is soft: terminal owner-act detection is a heuristic that a detached process with a new console can pass. Typed prompts and confirmed app actions are stronger provenances.
- Without hosted CI, checks outside the commit gate hold only where someone runs `cargo xtask ci` or `xtask dist`; missing tools are skipped explicitly. Linux and macOS need local runs.
- R-GIT-01 is soft on the client: `--no-verify` and other forge API clients bypass git hooks. Owner-configured remote branch protection is the hard backstop.
- The secret lint and capability scan are pattern matching; unknown or obfuscated forms can pass.
- Claude Code facts that need live sessions ship with conservative fallbacks and doctor `FCT001` until confirmed locally. E6's real `claude -p` acceptance remains owner-gated.
- Hooks are soft; unobserved tool paths rely on git hooks, the merge gate and the remote.
- The reference has no generated doctor-check or file-format pages yet.
- Real-desktop owner checks remain manual: window launch provenance, native confirms and notifications if allowed.
- The app's own workspace remains outside the root gate until owner question Q-A8 allows the `app gate` step.
