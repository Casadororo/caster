# E5c: The plugin without the orchestrator; docs, methodology and CHANGELOG for the engine; version 0.2.0
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The last slice of release 0.2 (docs/design/engine.md §11, §13):
- **The plugin loses the orchestrator session**: the `orchestrate` skill, the `merger` agent, the
  `merge-contract` skill and their shared contract template go; `next` offers a merge as
  `caster merge stage <ID>`, since the engine merges; every other plugin file and template that names an
  orchestrator session, `caster up` or the merger says the engine or the owner's session instead.
- **The methodology describes the engine**: the chapters on the orchestrator session describe the engine (a
  caster process that runs `next`, does mechanical steps itself and starts a short `claude -p` step only for
  reasoning), its step roles, the mechanical merge with fix steps, the usage-limit hold, recovery and the
  owner's acts in the app.
- **The docs follow**: the start pages (adoption through the app: the gate command, Commit the adoption,
  Private origin), the guides, the security page (engine.md §12), README.md and README.ai.md;
  guides/orchestrator-as-background-job.md becomes guides/engine.md.
- **The CHANGELOG** gets its 0.2.0 entry.
- **Version 0.2.0** everywhere `xtask manifests` keeps in sync, in both lock files, the app's package lock and
  the app's version fixtures.

## Inputs
- docs/design/engine.md (all); docs/design/ui.md; CHANGELOG.md (E7e already deleted the 0.1 executor bullets).

## Behaviours
- `the_plugin_has_no_orchestrate_skill_and_no_merger_agent`
- `next_offers_a_merge_as_its_merge_command`
- `templates_name_no_orchestrator_session`
- `plugin_skills_follow_the_skill_rules`
- `every_manifest_carries_the_workspace_version`

## Decisions
```text
- Kept: Role::Merger and Actor::Merger (accept checks acceptance lines under the merger's policy), the
  [roles.merger] and [orchestrator] config keys (old configs load), the digest, scribe, recover, caster, adopt,
  go, hold and signoff plugin files (the owner's own session uses them), workflows (`caster workflow render`),
  and the doctor's AGENTS list without "merger".
- The case study, docs/design/build-plan.md, docs/process/** and engine.md stay as written: history.
- architecture.md and app.md get a banner after E7e's: "The orchestrator session is removed in 0.2
  (engine.md §11): `caster up`, its registration and the merger are history below."
- CHANGELOG: [Unreleased] becomes [0.2.0] - <the merge date>, opening with "The first tagged release; 0.1.0
  was never tagged." Added gains the engine (E1a-E3), the React app with the engine screens (U0-U3, E4) and
  the adoption steps (E5a). A Removed section lists the secondary executors, the cockpit, the orchestrator
  session (`caster up`, `/caster:orchestrate`, the Start orchestrator button, Answer and tell) and the merger;
  the 0.1 bullets that describe them move there.
- Every new text passes the genericity gate.
```

## Code map
- crates/caster-state/src/next.rs:103 - the merge action's payload; :68 `merge_prompt`; :671 its test
- crates/caster-templates/src/plugin_tests.rs:232 - the rendered files; :277 the skill rows; :394 the agents
- crates/caster-templates/src/lib.rs:240 - the contract skills
- crates/caster-doctor/src/checks/plugin.rs:25 - `AGENTS`
- templates/CLAUDE.md.j2:6 - "one orchestrator session … one merger"
- methodology/02-roles.md:9 - the role table
- docs/src/guides/orchestrator-as-background-job.md:1 - replaced by guides/engine.md
- CHANGELOG.md:5 - `[Unreleased]`
- Cargo.toml:7 - the workspace version; crates/caster-app/Cargo.toml:29 the app's
- xtask/src/manifests.rs:1 - what `xtask manifests` syncs

## Delete
```text
plugin/skills/orchestrate/SKILL.md
plugin/agents/merger.md
plugin/skills/merge-contract/SKILL.md
templates/plugin/agents/merger.md.j2
templates/plugin/skills/merge-contract/SKILL.md.j2
templates/contracts/merge.md.j2
crates/caster-templates/src/snapshots/caster_templates__tests__plugin_agents_merger_md_j2.snap
crates/caster-templates/src/snapshots/caster_templates__tests__plugin_skills_merge-contract_SKILL_md_j2.snap
crates/caster-templates/src/snapshots/caster_templates__tests__contracts_merge_md_j2.snap
docs/src/guides/orchestrator-as-background-job.md        (its successor: docs/src/guides/engine.md)
```

## Edit
```text
Lines: foundation 15104a9; E7e, E5a and E5b moved many: find each by the text named.
# code and templates
caster-state/src/next.rs:68,103,671   merge do = cmd "caster merge stage <ID>"; delete merge_prompt
caster-templates/src/plugin_tests.rs:232,237,277,278,394 and the skill and agent counts
caster-templates/src/lib.rs:240; caster-doctor/src/checks/plugin.rs:25
templates: CLAUDE.md.j2:6, process/methodology.md.j2:3-4, process/reviews/README.md.j2:5, contracts/brief.md.j2:31,
  contracts/review.md.j2:37, plugin/agents/lane.md.j2:3, workflows/review_fix.js.j2:3
plugin (hand-written): README.md, skills/caster/SKILL.md and references/*.md, skills/adopt, skills/recover,
  skills/go, agents/digest.md, agents/fixer.md, agents/scribe.md; .claude-plugin/plugin.json description
  new test templates_name_no_orchestrator_session: no rendered template says "orchestrator session",
  "caster up", "caster:merger" or "/caster:orchestrate"
# methodology (rules.toml rule texts too; then `xtask rules` rewrites 14-safety.md's table)
00, 01, 02 (role table: engine, planner, decider; no orchestrator or merger row; role resolution), 04, 05, 07,
08, 09 (mechanical merge, fix steps), 10 (engine start/stop, Send answers), 11, 12 (engine recovery), 14, 15,
16, 17 (adoption in the app); case-study.md unchanged
# docs/src
introduction.md, SUMMARY.md, security.md, start/adopt.md, start/install.md, guides/app.md,
guides/first-slice.md, guides/merges.md, guides/engine.md (new: start, stop, status, steps, holds, limits,
recovery), guides/recovering-from-a-cut.md, guides/reviews-and-decisions.md, guides/budget-and-calibration.md
# root and design
README.md, README.ai.md, CHANGELOG.md (Decisions), docs/design/architecture.md and app.md (banner)
# version 0.2.0
Cargo.toml:7, crates/caster-app/Cargo.toml:29; `xtask manifests` writes plugin/.claude-plugin/plugin.json,
crates/caster-app/tauri.conf.json, app/package.json and .claude-plugin/marketplace.json (Owner-gated);
app/package-lock.json:3,9; app/fixture/demo.ts:5,12,86,93; app/test/diagnostics.test.tsx:12,
app/test/fixtures.ts:56, app/test/project.test.tsx:88; xtask/src/screenshots.rs:1499,1621; README.ai.md:183
```

## Regenerate
```text
cargo run -q -p caster-templates --example render -- plugin plugin
cargo run -q -p xtask --locked -- manifests
cargo update --workspace
cargo update --workspace --manifest-path crates/caster-app/Cargo.toml
cargo run -q -p xtask --locked -- rules
cargo build -p caster --bins --locked
cargo run -q -p xtask --locked -- reference
INSTA_UPDATE=always cargo test --workspace --locked --features caster-claude/canary-endpoint
cargo run -q -p xtask --locked -- app build
cargo run -q -p xtask --locked -- screenshots
```

## Acceptance
```acceptance
run: cargo test --workspace --locked --features caster-claude/canary-endpoint
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
run: cargo run -q -p xtask --locked -- reference --check
run: cargo build -p caster -p caster-engine -p caster-testkit --locked --target-dir target
run: CASTER_TEST_CLI=target/debug/caster.exe cargo run -q -p xtask --locked -- app check
run: npm --prefix app run e2e
run: cargo run -q -p xtask --locked -- screenshots --check
bar: plugin agents and skills that serve only the orchestrator session == 0
entry: `caster version --json` reports 0.2.0, and `git grep -l -E 'caster up|/caster:orchestrate|caster:merger|orchestrator session' -- plugin templates methodology docs/src README.md README.ai.md ':!methodology/case-study.md'` lists nothing
```

## Out of scope
- Real `claude -p` runs and the facts of engine.md §14 (E6, behind the owner's go); new features.

## Coordination
After E7e and E5b (E5a before them): last of the wave.
touches: plugin/**, templates/**, crates/caster-templates/**, crates/caster-state/src/next.rs, crates/caster-doctor/src/checks/plugin.rs, methodology/**, docs/src/**, docs/design/architecture.md, docs/design/app.md, docs/assets/**, README.md, README.ai.md, CHANGELOG.md, Cargo.toml, Cargo.lock, crates/caster-app/Cargo.toml, crates/caster-app/Cargo.lock, crates/caster-app/tauri.conf.json, app/package.json, app/package-lock.json, app/fixture/**, app/test/**, xtask/src/screenshots.rs, plugin/.claude-plugin/plugin.json

## Stop rule
Time box 6 hours.

## Effort
high

## Owner-gated
- `.claude-plugin/marketplace.json` (protected `.claude-plugin/**`; not among this wave's approved paths): its
  `caster` entry's version becomes 0.2.0, or `xtask check` (MAN003) fails. Needs the owner's yes, then the
  orchestrator's edit at merge (`allow-protected E5c`).
- `.caster/hooks/pre-commit` and `pre-push` (approved): after the merge the orchestrator runs
  `caster gate install` (with E7e's comment fix) and commits them, now "Written by caster 0.2.0".
- `caster.toml` (approved): `[project] milestone = "0.2"`, and line 16's "v0.1.0" becomes "v0.2.0".
- AGENTS.md (approved): no change needed; its "orchestrator" is the human-run session that builds caster.
