# 17. Adoption

**Principle.** A project should be able to try the method without giving anything up. Adoption adds plain files and a few settings, shows every change before making it, keeps the hooks and settings the project already has, and can be undone exactly.

## Rule

- **Tools go on the machine, not into the project.** `caster`, `caster-guard` and the desktop app are installed once per machine. The project receives `caster.toml`, agent instructions, process docs and POSIX git hooks that run without caster installed.
- **Plan first, write second.** Every adoption step prints its plan as diffs and writes only after an explicit yes.
- **Add, never take over.** caster writes its own text between `>>> caster` markers, merges JSON settings key by key, and never edits content it did not create.
- **Chain what is already there.** Existing hook managers (husky, lefthook, the pre-commit framework, hooks in `.git/hooks/`) and Git LFS keep running after caster's own checks.
- **Project facts and machine facts stay apart.** `caster init` writes the project side and is committed; `caster setup` writes the machine side (user config, ops dir, plugin) and is never committed (R-SCOPE-01).
- **One slice end to end before running in parallel.** Brief, lane, review, decision, merge and push once, by hand if need be, then raise `max_parallel`.
- **Adapt the method in writing.** The project's own variations go into `docs/process/methodology.md`, next to the evidence they rest on, instead of living in chat.
- **History before adoption still counts.** Commits made before caster are read by their subjects, so a project keeps its past stages.
- **Every step is reversible.** A transaction can be rolled back, and uninstalling removes exactly what was added.

## How caster enforces it

- `caster init --plan` prints the whole change as unified diffs; `caster init --yes` (or a `y` on a terminal) applies it as one journaled transaction. It detects a preset (`rust`, `node`, `python`, `go`, `dotnet` or `generic`) for the gate commands and lane setup; `--preset` overrides it.
- `init` renders `caster.toml`, the `AGENTS.md` and `CLAUDE.md` blocks generated from `methodology/rules.toml`, the `docs/process/` files (methodology, STATUS, DECISIONS, plan, pipeline log, the brief template), `.caster/hooks/pre-commit` and `pre-push`, the `.gitattributes` and `.gitignore` fragments, and the settings fragment. It sets `core.hooksPath` and, on Windows, `core.longpaths`. A second `init` with nothing new to add changes nothing.
- R-LOC-01: `init` writes no executables except the generated sh hooks (`init_writes_no_executables`), and doctor `AGT003` checks that nothing was vendored.
- Before planning, `init` looks for an existing `core.hooksPath`, non-sample hooks in `.git/hooks/`, `.husky/`, `lefthook.yml`, `.pre-commit-config.yaml` and `filter=lfs`. It records the previous hook dir in `git.hooks_chain`, and each generated hook runs caster's check first and then the chained hooks (`init_chains_existing_hooks`). With LFS, the generated hooks end with `git lfs <hook>` (`init_delegates_lfs`). `--hooks refuse` refuses instead of chaining.
- `.claude/settings.json` is merged by key, with key order and indentation kept. A file with comments, or one that does not re-serialise identically, is left alone and the entries to add are printed. Uninstalling removes exactly the journaled entries while they are unchanged (`settings_json_merge_roundtrip`).
- Doctor `GIT004` reports a hook manager that later resets `core.hooksPath` (husky does this on install), and `GIT005` reports LFS without the delegates.
- `caster setup --plan`, then `caster setup --yes`, writes the user config and the ops dir and installs the plugin. The default `--plugin local` materialises the plugin embedded in the binary as a local marketplace, so its version always equals the binary's and no repository access is needed; `--plugin github` installs from the repository instead, and `--plugin none` skips it. `--economy` adds the optional economy profile.
- `caster doctor` checks the result: config and scope, git hooks, plugin version (`PLG002`), MCP and hook commands (`MCP001`, `HK001`), agent types (`AGT002`), path length on Windows (`WIN001`) and the rules that are live (`caster doctor --rules`). Each finding carries its fix command.
- `caster config validate`, `caster config explain <KEY>` and `caster config paths` show what each file holds and why a key belongs where it is.
- `commits.legacy_direct = true` (the default) counts a bare `<ID>: ...` commit on the integration branch as merged; `ids.legacy_studies = true` reads planned slices from older study commits that name a range.
- `caster rollback --list` and `caster rollback <TXN>` restore files and git config byte for byte; `caster uninstall --scope project` or `--scope machine` removes what `init` or `setup` added.
- Upgrading is re-running `caster setup` after installing a new binary; it reinstalls the plugin when its content changed.
- The `/caster:adopt` skill walks an agent through these steps, with the owner approving the plan.

## What it costs when skipped

Setting `core.hooksPath` silently disables every hook a repository already runs, and a repository on Git LFS stops uploading its objects on push: an adoption that replaces instead of chaining breaks the project on day one, quietly. In the origin project ([case study](case-study.md)) the hooks path itself was the trap: it was found rewritten to an absolute path, commits stopped running the verify hook without any error, and the stopgap was a manual check before every commit. Its dashboard also kept machine paths and project defaults in one file, so it served exactly one project on one machine; extracting the method into a generic toolkit meant splitting that file in two, which is the scope rule above.
