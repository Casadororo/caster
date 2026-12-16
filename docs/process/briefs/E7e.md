# E7e: Remove the secondary executors, step 5: templates, plugin and docs
<!-- caster mode=FULL executor=claude effort=medium -->
## Goal
The last of the five steps of docs/design/engine.md §11. With the code gone (E7a to E7d), every template, plugin
file, eval, methodology chapter, guide and root document that sets up, routes, runs or describes a secondary
executor goes or is reworded, and the generated files follow. The fenced lists below are the whole job: do exactly
them. Line numbers are foundation b02286b; where an earlier step moved a line, find it by the text named.

## Decisions
```text
- The record of who built a slice stays: brief meta `executor=`, plan `executor`, STATUS's `(<executor> <sha7>)`,
  the `Caster-Executor` trailer (guides/merges.md:63), the case study (only its links to chapter 13 go),
  docs/design/engine.md, docs/design/build-plan.md and docs/process/**.
- Chapter numbers do not change: 13 leaves a gap and no chapter file is renamed. Numbered lists and README.ai.md's
  sections that lose an item are renumbered.
- architecture.md and app.md keep their executor sections as history under a banner (app.md §10.8 is E7a's).
- Lines that also name the cockpit keep what E8 left; this step drops only `caster-guard` from them.
- AGENT_HOSTS's `codex` (security.md:97) stays: it is an agent host, not an executor.
- CHANGELOG: the 0.1 executor bullets go; E5 writes the 0.2 entry.
```

## Inputs
- docs/design/engine.md §11 and §13 (the E7a-E7e row).

## Behaviours
- `templates_render_no_executor_section`
- `templates_presets_are_complete`
- `plugin_skills_follow_the_skill_rules`
- `plugin_skill_evals_cover_the_router`

## Code map
- templates/caster.toml.j2:44 - the `[executors.<name>]` loop
- crates/caster-templates/src/lib.rs:227 - `executors` and `executor_tools` in `init_ctx`
- crates/caster-templates/src/tests.rs:544 - the launcher and vendor-block tests
- crates/caster-templates/src/plugin_tests.rs:268 - the skill list
- plugin/skills/caster/SKILL.md:39 - the router's executor row
- methodology/rules.toml:343 - R-LANE-04's text
- docs/src/security.md:36 - Executor isolation
- scripts/screenshots-demo.sh:96 - the demo's `[executors.codex]`

## Delete
```text
templates/executors/brief.md.j2
templates/executors/codex.block.toml.j2
templates/executors/kimi.block.toml.j2
templates/executors/launcher.cmd.j2
templates/executors/launcher.sh.j2
crates/caster-templates/src/snapshots/caster_templates__tests__executors_brief_md_j2.snap
crates/caster-templates/src/snapshots/caster_templates__tests__executors_codex_block_toml_j2.snap
crates/caster-templates/src/snapshots/caster_templates__tests__executors_kimi_block_toml_j2.snap
crates/caster-templates/src/snapshots/caster_templates__tests__executors_launcher_cmd_j2.snap
crates/caster-templates/src/snapshots/caster_templates__tests__executors_launcher_sh_j2.snap
crates/caster-templates/src/snapshots/caster_templates__tests__variant_executor_caster_toml.snap
plugin/skills/executor/SKILL.md
plugin/skills/caster/references/executors.md
evals/skills/caster/trigger-route-executor/prompt.md
evals/skills/caster/trigger-route-executor/graders/answer.md
evals/skills/caster/trigger-route-executor/graders/skill-fired.md
methodology/13-executors.md
docs/src/methodology/13-executors.md
docs/src/guides/adding-an-executor.md
```

## Edit
```text
# templates
caster.toml.j2:1-2          "... The owner decides them; lanes and fixers never change this file. ..." (rewrap)
caster.toml.j2:44-55        delete the `{% for e in executors %}` ... `{% endfor %}` block
AGENTS.md.j2:1-2            comment: "AGENTS.md: the contract every agent reads. The parts caster owns sit between"
                            (drop the executor and leak-lint clauses; rewrap)
CLAUDE.md.j2:1              drop "Executor clones hide this file."
claude.gitattributes.fragment:2   drop "This file sits in a directory executors never see."
claude.gitignore.fragment:1       "# caster: the worktrees of agent lanes."
contracts/brief.md.j2:9-10  "(`--mode spike` for a question with a time box). It writes `<briefs>/<ID>.md` ..."
contracts/brief.md.j2:28-30 delete the executor-brief rule
hooks/pre-commit.sh.j2:9    "... so commits by people and by agents are verified the same way."
plugin/skills/brief/SKILL.md.j2:3   description: drop "; also the executor variant"
presets/{dotnet,generic,go,node,python,rust}.toml:16-18   delete the blank line, `[executor]` and `tools`
# crates/caster-templates
src/lib.rs:29-30            delete the `executors` and `executor_tools` rows
src/lib.rs:39-40            drop "the executor files (`executors/*`),"
src/lib.rs:172              doc: "... as JSON: `gate`, `lane` and `merge`."
src/lib.rs:227-231          delete the `executors` and `executor_tools` values
src/tests.rs:54-76          delete the three `executors/*` context arms
src/tests.rs:163-171        delete the variant_executor_caster_toml snapshot
src/tests.rs:357            path list without ["executor", "tools"]
src/tests.rs:544-667        delete templates_launchers, templates_vendor_blocks_are_tables_only and
                            templates_codex_block_wires_the_guard
src/tests.rs:760-764        delete the five `executors/*` names
src/tests.rs:841            finish("a.cmd.j2", ...) (the CRLF rule stays)
src/tests.rs:891            comment: "The files under `.claude/` get their rules from the fragment inside it."
                            new test templates_render_no_executor_section: caster.toml.j2 for every preset parses
                            with no `executors` key, no preset has `executor`, list("executors/") is empty
src/plugin_tests.rs:268     delete ("executor", true, true)
src/plugin_tests.rs:287     "the 11 skills of §10.2"
src/plugin_tests.rs:350     refs.len() == 5
src/plugin_tests.rs:533     (4, 5, 9)
# plugin (hand-written; agents/brief-writer.md and skills/brief/SKILL.md are rendered, never edit them)
README.md:9                 drop "`executor`, "
skills/caster/SKILL.md:39   delete the "Route to a secondary executor" row
skills/caster/SKILL.md:46-47   "- Foreground commands only, with a timeout of 600000 ms or less."
skills/caster/SKILL.md:62   delete the references/executors.md line
skills/caster/references/commands.md:35-36,55   delete the `caster run`, `executor fetch` and RUN_ACTIVE rows
skills/caster/references/economy.md:15   "| `slow` | finish and merge first; prefer small slices; a lane launch asks first |"
skills/caster/references/economy.md:36   delete the executor bullet
skills/caster/references/lifecycle.md:15   "| `building` | a lane started and has not reported |"
skills/caster/references/lifecycle.md:33   delete the `run_dead` bullet
skills/caster/references/owner.md:24     "- Lanes and brief writers do not start (`owner.hold_blocks`)."
skills/caster/references/recovery.md:16-17,32   delete the two executor rows and the `run_dead` bullet
skills/orchestrate/SKILL.md:22   "   - `cmd`: the Bash tool, in the foreground."
skills/orchestrate/SKILL.md:29   "prefer small slices." (drop "and executor routes")
skills/recover/SKILL.md:3        description: drop ", fetch or rerun executor runs"
skills/recover/SKILL.md:17-18    delete the two executor items
skills/adopt/SKILL.md:14         drop " (add `--executor <name>` for a secondary executor)"
# evals
mcp_budget.toml:14          "admin tools (doctor, merge_plan)"
# methodology
00-on-one-page.md:20        delete item 12; renumber :21-22 to 12 and 13
00-on-one-page.md:28        "Hooks, git hooks and CLI refusals enforce them;"
01-principles.md:7          "(a hook, a CLI refusal, a git hook, or discipline only)"
01-principles.md:15         drop "; executors are adapters"
02-roles.md:10              orchestrator's "may": drop ", run `caster run` in the background"
02-roles.md:18              delete the executor row
02-roles.md:28              "1. `CASTER_SANDBOX` or an executor marker in the environment: `digest`, which reads
                            through the reviewers' allowlist and writes nothing;"
03-slices-and-ids.md:28     "| building | a lane started without a report, or an unmerged lane commit |"
03-slices-and-ids.md:29     "| built | an accepted report, or a lane commit with a gate record |"
04-briefs.md:9              delete "An executor brief has its own, usually smaller, limit."
04-briefs.md:32,38          "| BR002 | over `max_words` |"; delete the BR008 row
06-gates.md:8               "so humans are gated too"
10-owner.md:16              "no lane and no brief-writer"
11-economy.md:10            delete the "Route by provider" bullet
11-economy.md:23            end the sentence after "is reached"
12-resilience.md:12         delete the executor-run item
12-resilience.md:21         "..., or a `resumeFromRunId` for a workflow."
12-resilience.md:25         "`caster next` lists cut lanes to resume or relaunch, and stalled lanes."
14-safety.md:8              "(a merge refusal, a git hook, the remote)"
14-safety.md:13             drop "`sandbox:`, "
15-machine-hygiene.md:23    "reads of credential paths;"
16-measurement.md:16        "owner acts, cuts and `cost` rows"
17-adoption.md:7            drop `caster-guard` from the tools installed per machine
case-study.md:53,55         delete " ([13](13-executors.md))"
case-study.md:57            "([11](11-economy.md))"
rules.toml:102              R-LOC-01 why: "... runs in every clone. Keeping it global ..."
rules.toml:343              R-LANE-04 text: "Lanes and fixers never change protected paths. ..."
rules.toml:354              R-PATH-01 text: "Nobody reads credential paths, no agent reads ..."
# docs/src
SUMMARY.md:25,39            delete both lines
introduction.md:14          delete the secondary executors row
introduction.md:20          "seventeen short chapters"
introduction.md:23          delete the `caster-guard` item; fix the binary count above it
start/install.md:3          drop `caster-guard`; fix the count
start/install.md:32         delete "Every route installs the guard ... as `cargo xtask guard-scan` does."
start/install.md:36         "builds the binaries in release, scans `caster` as `xtask guard-scan` does"
start/install.md:55,60      "By hand:"; delete the `caster-guard` install line
start/adopt.md:25           "`CLAUDE.md` is the one file init creates that no rule names (kept from 0.1);"
security.md:9               drop "the executor's separate clone and home, "
security.md:24              delete the "primary and executor" row
security.md:31              drop "; each executor adapter pins the hosts its vendor documents"
security.md:33              "denies reads of credential paths to every role"
security.md:36-47           delete "## Executor isolation" through the blank line after it
security.md:55              drop `kimi_quota_canary_absent`, `kimi_quota_host_pinned`
security.md:57              delete the R-EXEC-01 row
security.md:89,94,98        delete the three executor limits
guides/budget-and-calibration.md:12   delete "An executor's quota is read ... is what there is."
guides/budget-and-calibration.md:33   "| `slow` | asks | proposes launches | ask before adding work |"
guides/budget-and-calibration.md:53   delete "(one executor's quota ... cache reads free)"
guides/budget-and-calibration.md:81   delete the "Route by provider" bullet
guides/merges.md:28                   "4. Cherry-picks the lane commits without committing."
guides/orchestrator-as-background-job.md:63   delete the `caster run` sentence
guides/recovering-from-a-cut.md:9,32-33       delete the executor bullet and rows
guides/app.md:41                      drop `caster-guard` from the installed list
# docs/design (history)
architecture.md:6           new banner after :5: "> **Secondary executors removed (owner, 2026-11-20), overrides
                            anything below.** caster 0.2 has no secondary executors, `caster-exec` or `caster-guard`
                            (docs/design/engine.md §11). §7.6's guard, §7.8, §11's guard and §12 are history."
app.md:4                    the same banner after :3, naming §10 as history
# root
README.ai.md:11             drop "the `caster-guard` policy binary,"
README.ai.md:40,92,165      delete the Executor, R-EXEC-01 and Executors rows
README.ai.md:107-109        delete the executor-isolation bullet
README.ai.md:159            drop both " [--executor N]"
README.ai.md:198,245        drop ", executors"; drop "`executor`, "
README.ai.md:266-287        delete "## 10. Executors"; renumber the sections after it
README.ai.md:298            "... a running lane's. It proposes no ..."
README.ai.md:342            "chapters 00 to 12 and 14 to 17"
README.ai.md:348            "secret lint"
README.ai.md:350,352        delete the caster-guard and caster-exec rows
README.ai.md:363            "a fake agent CLI"
README.ai.md:379            delete the "adding an executor" link
SECURITY.md:34              delete the bullet
SECURITY.md:39              drop "the executor clone's history is not scrubbed; "
CONTRIBUTING.md:79          "only in `caster-claude`,"
CONTRIBUTING.md:90          "Audience-`all` rules end up in the `AGENTS.md` block."
.github/PULL_REQUEST_TEMPLATE.md:14   "(an OS, a live Claude Code fact)"
CHANGELOG.md:20,70,78,82    delete the four executor bullets
CHANGELOG.md:74             "- R-OWN-02 is soft in 0.1 (release review R1): a terminal owner act is a heuristic
                            (...) that a detached process with a new console passes ([security model](...))."
# screenshots
scripts/screenshots-demo.sh:85      "... an owner gate."
scripts/screenshots-demo.sh:95-97   delete the blank line and the [executors.codex] table
scripts/screenshots-demo.sh:256     "W1-DLQ: briefed."
scripts/screenshots-demo.sh:259     drop " codex"
```

## Regenerate
```text
cargo run -q -p caster-templates --example render -- plugin plugin
cargo run -q -p xtask --locked -- rules
INSTA_UPDATE=always cargo test --workspace --locked --features caster-claude/canary-endpoint
cargo build -p caster --bins --locked
cargo run -q -p xtask --locked -- screenshots
Read every changed .snap and image: each diff is a removed executor line.
```

## Acceptance
```acceptance
run: cargo test --workspace --locked --features caster-claude/canary-endpoint
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo run -q -p xtask --locked -- check
run: cargo run -q -p xtask --locked -- screenshots --check
entry: `cargo run -q -p caster-templates --example render -- caster.toml.j2 node` prints no `[executors`, and `git grep -l -i -E 'secondary executor|--executor|kimi' -- templates plugin evals methodology docs/src README.ai.md SECURITY.md CONTRIBUTING.md ':!docs/src/guides/app.md'` lists only methodology/case-study.md
```

## Out of scope
- The Rust contract surface (E7d); guides/app.md's executor text and app.md §10.8 (E7a).
- README.md:21-23, the cockpit image (E8).

## Coordination
After E7a, E7b, E7c, E8 and E7d.
touches: templates/**, crates/caster-templates/**, crates/caster-adopt/tests/snapshots/**, plugin/**, evals/**, methodology/**, docs/src/**, docs/design/architecture.md, docs/design/app.md, docs/assets/**, scripts/screenshots-demo.sh, README.ai.md, SECURITY.md, CONTRIBUTING.md, CHANGELOG.md, .github/PULL_REQUEST_TEMPLATE.md

## Stop rule
Time box 3 hours.

## Effort
medium

## Owner-gated
`.caster/hooks/pre-commit:9` keeps "by people and by executors" until the owner runs `caster gate install` after
this merges and commits the result with allow-protected. Nothing checks the comment, so the gate passes meanwhile.
`caster.toml` and `AGENTS.md` name no executor.
