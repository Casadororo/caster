# E5a: Adoption sets the gate, commits and adds a private origin; the app's orchestrator session goes
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The adoption of docs/design/engine.md §10, and the orchestrator-session IPC that E4 left in the app (§11), so
that a new project goes from an empty folder to an engine that can start, through the app only:
- **Adopt asks for the gate command.** `caster init --verify <CMD>` writes `gate.verify`; `InitOutput` gains
  `verify` and `bootstrap`. A preset fills it in; when it leaves it empty (generic), init writes a bootstrap
  command that passes until the owner replaces it. The app's Adopt step shows the command in a field,
  prefilled from the plan; an edit reads the plan again, and Apply… runs `init --yes --verify=<text>`.
- **Commit the adoption** (new op `caster adopt commit`, `caster.adopt.commit/1`): one commit, on the
  integration branch, of the files init's last record names, through the gate. A new last setup step runs it
  after a native confirm; Open project waits for it.
- **Private origin** (optional step): the owner types the remote's address; after a native confirm the app
  runs `git remote add`, then Attest… records `attest-private`.
- **The orchestrator session leaves the app:** `session_feed`, `session_open_terminal`, `session_start`,
  `session_start_state`, the `feed:appended` and `start:changed` events, the Start console, the transcript
  follower (the step feed stays) and the compose drafts.
- engine.md §10 and ui.md §4 get an "As built in E5a" note.

## Inputs
- docs/design/engine.md §10, §11; docs/design/ui.md §4; docs/design/app.md §3.4 (input rules), §10.3.

## Behaviours
- `init_writes_the_verify_it_is_given`
- `init_writes_the_bootstrap_when_the_preset_has_none`
- `adopt_commit_commits_the_init_files_through_the_gate`
- `adopt_commit_refuses_other_staged_changes_and_another_branch`
- `adopt_commit_is_refused_in_an_agent_environment`
- `the_adopt_step_reads_the_plan_again_with_the_owner_command`
- `the_origin_step_adds_the_remote_and_attests_after_confirms`
- `gate_command_and_remote_address_are_checked_texts`
- `open_project_waits_for_the_adoption_commit`
- `the_app_has_no_session_command`
- `e2e_setup_shows_the_gate_command_commit_and_origin`

## Decisions
```text
- No webview string becomes a free argument (app.md §3.4). Two checked texts, new `manifest::Input` kinds:
  GateCommand (arg `verify`): one line, 1..=1000 chars, no control character, not starting with `-`, passes
  caster_formats::secrets::guard; it reaches the CLI as ONE argv element `--verify=<text>`, and the confirm shows
  it verbatim. RemoteAddress (arg `origin`): 1..=300 chars, no whitespace or control character, not starting with
  `-`; `https://host/path`, `ssh://[user@]host[:port]/path` or scp-like `user@host:path`; no password
  (`user:pass@`), no `file:` URL or local path, never `::` anywhere (git's transport helpers such as `ext::`
  run commands), and git gets it after `--`; passes the secret guard. app_ipc_takes_no_paths learns both.
- Adopt with a gate command, Commit the adoption and Private origin are owner acts in the app: `owner_gate`
  (the owner check) before the native confirm, as acts::run does; with owner acts off they show why. Tests
  for both refusals and for `ext::sh -c x`, `-u x` and `a::b` origins.
- The bootstrap is caster-adopt's `init::BOOTSTRAP_VERIFY`:
  echo "caster: bootstrap gate, no build yet; set gate.verify in caster.toml"
  init writes it; templates/presets/*.toml and caster_core::config::preset stay as they are, so a caster.toml
  that omits gate.verify still fails validation.
- `--verify` on an existing caster.toml: equal to its gate.verify changes nothing; anything else is USAGE
  ("caster.toml already sets gate.verify; change it there"), as --id and --lang are.
- adopt commit (Family::Adopt, Effect::Repo, CLI ["adopt", "commit"]): caster_op::refuse_agent_writer first;
  HEAD must be git.integration_branch (an unborn one counts), else GIT_FAILED with `git switch <branch>`; it
  stages the files of init's newest record under the main root that git shows as new or changed (on Windows,
  the record's `.caster/hooks/*` with `git add --chmod=+x`); any other staged path is DIRTY_TREE; nothing to
  commit is ok with committed=false; the subject is "Adopt caster (<preset> preset)"; Git::commit with the main
  root's hooks_path, so the pre-commit gate runs; `--plan` lists paths and subject only. No ledger event.
  Output AdoptCommitOutput {branch, subject, paths, sha, committed}.
- The remote's name is the folder's git.remote, read in Rust. A remote that already exists is shown, never
  replaced: the step then offers Attest… only. Push is unchanged (a first push stays the owner's).
- Open project needs the Commit step done or skipped (nothing to commit); Private origin is optional.
- The compose drafts (Settings.drafts) go with the Session screen: the IPC's only free-string map.
```

## Code map
- crates/caster-adopt/src/init.rs:375 - `config_new`; :403 the terminal question; :407 the render; :420 `config_existing`; :966 `InitOutput`
- crates/caster-adopt/src/ops.rs:71 - `RollbackOp`, the model; :220 `register`
- crates/caster-adopt/src/record.rs:181 - `read_all`, init's records
- crates/caster-flow/src/brief.rs:467 - `brief commit`, the staging model
- crates/caster-contracts/src/input.rs:135 - `InitInput`; adopt.rs:189 `InitOutput`; schema.rs:44 the catalog
- crates/caster-app/src/adopt.rs:50 - `CliCall`; :335 `NativeCli::run`; :493 `Adoption`; :855 `adopt_plan`; :1149 `apply_plan`
- crates/caster-app/src/ipc/manifest.rs:32 - `Input`; :439 `adopt_plan`
- crates/caster-app/src/checks.rs:216 - `attest_fix`
- app/src/components/SetupFlow.tsx:12 - `STEPS`; :100 `primary`
- crates/caster-app/src/console.rs:1 - the Start console, deleted
- crates/caster-app/tests/real_cli.rs:244 - `real_cli_create_to_open`

## Edit
```text
Lines: foundation 6eb1150. In crates/caster-app and app/ find each item by name: E4's merge moves them.
# CLI
caster-contracts/src/input.rs:148-150   InitInput gains `verify: Option<String>` (`--verify <CMD>`) after `hooks`
caster-contracts/src/input.rs:189       new AdoptCommitInput {} after RollbackInput (UpInput stays: E5b)
caster-contracts/src/adopt.rs:189-197   InitOutput gains `verify: String`, `bootstrap: bool`; new AdoptCommitOutput
caster-contracts/src/schema.rs:44       ("caster.adopt.commit/1", s::<adopt::AdoptCommitOutput>) after rollback
caster-contracts/tests/contracts.rs, inputs.rs   add the two types to the roundtrip lists; :992 catalog entry
caster-adopt/src/init.rs:375            after init_ctx: a given --verify (checked: one line, not empty) sets gate.verify
caster-adopt/src/init.rs:403            question: "...; empty for a bootstrap that passes until you set it:"
caster-adopt/src/init.rs:407            before render: an empty gate.verify becomes BOOTSTRAP_VERIFY (bootstrap = true)
caster-adopt/src/init.rs:459            config_existing: the --verify rule of Decisions
caster-adopt/src/init.rs:966            out.verify, out.bootstrap
caster-adopt/src/commit.rs              new: the op body; ops.rs: AdoptCommitOp + RenderText, registered after rollback
caster-adopt/tests/init.rs:52-57        the generic config now loads too; new verify and bootstrap tests
caster-adopt/tests/commit.rs            new: the adopt commit behaviours over a fixture repo with a passing gate
caster-adopt/tests/snapshots/init__init_tree_generic.snap   regenerate (the bootstrap)
caster/tests/registry.rs, json_everywhere.rs   the new op where they list ops
# app: adoption
ipc/types.rs:531        AdoptStepKind gains Commit, Origin (after Checks); PlanView gains verify, bootstrap
ipc/manifest.rs:32      Input::GateCommand, Input::RemoteAddress (as_str, max_chars); adopt_plan gains `verify?`,
                        adopt_apply gains `verify?` and `origin?`; each only with its step, else USAGE
adopt.rs:50             CliCall::InitPlan/InitApply carry the checked verify; AdoptCommitPlan, AdoptCommit
                        (timeout 45 min); RemoteAdd{remote, address} runs `git remote add` (program git, as GitInit)
adopt.rs:493            Adoption gains commit, origin steps and the verify text; view lists six steps
adopt.rs:824,855,1074   the Commit step plans and applies like init; Origin applies: confirm, RemoteAdd, attest_fix
adopt.rs:1374           ready_to_open also needs commit done or skipped
SetupFlow.tsx           the field `setup-verify` (bootstrap note), `setup-commit`, `setup-origin`, Skip/Open project
app/fixture/demo.ts:58  the setup fixture's six steps; tests/snapshots/launcher__setup_adopt.snap regenerate
tests/adopt.rs, app/test/adopt.test.tsx, app/e2e/app.spec.ts   the behaviours; real_cli.rs:244 the entry walk
real_cli_engine_panel_and_agents (E4)   adopt through Commit… before Open project, not its own `git commit`
# app: the orchestrator session
delete src/console.rs, tests/start.rs, tests/session.rs, snapshots start__*.snap, session__feed.snap,
       permissions/autogenerated/session_{feed,open_terminal,start,start_state}.toml
lib.rs:25,97-98,106-107,305   mod console, the four handlers, set_console
commands.rs:216-229,289-304   the four commands; command_list.rs:31-32,40-41; capabilities/main.json:35-36,44-45
ipc/manifest.rs:383,397,475,482,612,622,715   their specs, both events, StartState
ipc/types.rs:224,651-680      FeedAppended, StartWord, StartState, StartChanged; Settings/SettingsPatch.drafts
feed.rs:24-147,244-260        the transcript follower (keep PAGE_ITEMS and the step feed)
state.rs:41,56-60,117,128,204,328   feeds, starts, start_calls, console
watch.rs:302,391-392,438; worker.rs:13,48-49; reads.rs:338; acts.rs:163,444; settings.rs:44-80,108
app/src/lib/stores/app.ts (feedEvent), app/src/lib/ipc.ts:83,145-146, app/test/fixtures.ts:62-65,
app/test/engine.test.tsx:153 (use engine__step_feed.snap), app/fixture/demo.ts:111
# docs
docs/design/engine.md §10, docs/design/ui.md §4: "As built in E5a"
```

## Regenerate
```text
cargo run -q -p xtask --locked -- schemas
cargo build -p caster --bins --locked
cargo run -q -p xtask --locked -- reference
cargo run -q -p xtask --locked -- app build
INSTA_UPDATE=always cargo test -p caster-adopt -p caster-contracts --locked
cargo run -q -p xtask --locked -- screenshots
```

## Acceptance
```acceptance
run: cargo test -p caster-adopt -p caster-contracts -p caster --locked
run: cargo build -p caster -p caster-engine -p caster-testkit --locked --target-dir target
run: CASTER_TEST_CLI=target/debug/caster.exe cargo run -q -p xtask --locked -- app check
run: cargo run -q -p xtask --locked -- app gen --check
run: npm --prefix app run e2e
run: cargo run -q -p xtask --locked -- screenshots --check
run: cargo run -q -p xtask --locked -- reference --check
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
bar: app command arguments that are a string with neither an x-input kind, an enum nor a cap == 0
bar: app commands named session_* == 0
entry: real_cli.rs with CASTER_TEST_CLI and the fake `claude` (never the real one): Create… an empty folder; the Adopt step shows the bootstrap; an edited gate command reads the plan again and Apply… writes it to caster.toml; Run setup…; the checks pass; Commit… makes one commit on the integration branch and gate.log has a pass for its tree; Private origin adds https://example.invalid/acme/acme.git and Attest… records attest-private; Open project
```

## Out of scope
- `caster up`, the launcher provider and the orchestrator registration (E5b); the orchestrate skill, the merger
  agent, docs/src and methodology, the CHANGELOG and the version (E5c).
- A first push from the app, and `require_private = "verify"` for a forge other than GitHub.

## Coordination
After E4 (start from foundation once it merged); beside E7c, E7d and E7e. Shared with E7d in hunks that do
not touch: caster-adopt/src/init.rs (E7d :384-395, :473-560), caster-contracts/src/input.rs (E7d :145-147),
caster-contracts tests, app/fixture/demo.ts (E7d :21, :50). Generated files are regenerated by whichever
merges second.
touches: crates/caster-adopt/**, crates/caster-contracts/src/input.rs, crates/caster-contracts/src/adopt.rs, crates/caster-contracts/src/schema.rs, crates/caster-contracts/tests/**, crates/caster/tests/**, schemas/**, docs/src/reference/**, crates/caster-app/**, app/**, docs/assets/**, docs/design/engine.md, docs/design/ui.md

## Stop rule
Time box 6 hours.

## Effort
high

## Owner-gated
None: E5a changes no protected path.
