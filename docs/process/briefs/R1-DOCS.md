# R1-DOCS: Release review: docs truth
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
Architecture §19 (Docs map) says where the truth lives. Every command shown in README.md, CONTRIBUTING.md, methodology/*.md, docs/src/**/*.md (guides, tutorials, reference examples) and plugin/skills/**/SKILL.md must exist and behave as written: run each distinct form in scratch repositories under build/R1-DOCS/ (git init, caster init, ...), with an isolated HOME/USERPROFILE/CLAUDE_CONFIG_DIR for anything touching user config, and compare output, files written and exit codes with the text. Also check: SUMMARY.md and every relative link resolve; numbers the docs claim (test counts, budgets, latencies, sizes) match reality; each rule in methodology/rules.toml is enforced where the docs say it is, or marked as convention; the README quickstart works end to end as written.

## Inputs
- `README.md`, `docs/design/architecture.md` §19, the `CHANGELOG.md` 0.1.0 entry, `docs/src/SUMMARY.md`.

## Behaviours
- Every documented command, link and number holds as written.

## Code map
- docs/design/architecture.md:1976 - the docs map
- README.md:36 - the quickstart

## Acceptance
```acceptance
run: cargo run -q -p xtask --locked -- check
run: cargo test -p caster --locked --test scenario
entry: crates/caster/tests/scenario.rs::init_writes_a_loadable_config_on_a_generic_repo
bar: README quickstart commands that fail as written == 0
```

## Out of scope
Fixes; this step reports findings only.

## Coordination
Read-only; scratch repositories go to build/R1-DOCS/.

## Stop rule
Stop at the finding limit.

## Effort
high
