# 17. Adoption

**Principle.** A project should be able to try the method without giving anything up. Adoption adds plain files and a few settings, shows every change before making it, keeps the hooks and settings the project already has, and can be undone exactly.

## Rule

- **Tools go on the machine, not into the project.** `caster`, `caster-engine` and the desktop app are installed once per machine. The project receives `caster.toml`, agent instructions, process docs and POSIX git hooks.
- **The app carries the whole setup path.** Open or create a folder, then follow Git, Adopt, Set up, Check, Commit the adoption and the optional Private origin step. Every write is planned again and confirmed natively.
- **The gate command is part of adoption.** A preset fills it in; the generic preset starts with a bootstrap command that passes until the owner supplies the project's real verify command.
- **Plan first, write second.** Every adoption step prints its plan as diffs and writes only after an explicit yes.
- **Add, never take over.** caster writes its own text between `>>> caster` markers, merges JSON settings key by key, and never edits content it did not create.
- **Chain what is already there.** Existing hook managers and Git LFS keep running after caster's own checks.
- **Project facts and machine facts stay apart.** `caster init` writes the project side and is committed; `caster setup` writes the machine side and is never committed (R-SCOPE-01).
- **Commit the adoption through the gate.** The app's Commit step runs `caster adopt commit`, which stages only init's recorded files and makes one commit on the integration branch.
- **A private origin is explicit and optional.** Private origin adds the configured remote and records the owner's attestation for its exact address. Until then there is no push.
- **One slice end to end before running in parallel.** Start the engine and let it plan or brief, build, review, decide, merge and push once, then raise the concurrency limits.
- **Adapt the method in writing.** Project variations go into `docs/process/methodology.md`, next to their evidence.
- **Every step is reversible.** A transaction can be rolled back, and uninstalling removes exactly what was added.

## How caster enforces it

- `caster init --plan` prints unified diffs; `caster init --yes --verify <CMD>` applies one journaled transaction. It detects a preset (`rust`, `node`, `python`, `go`, `dotnet` or `generic`) for the gate and lane setup.
- `init` renders the config, agent rules, process docs and hooks, sets `core.hooksPath` and chains existing hook managers and Git LFS. A second init with nothing new changes nothing.
- `caster setup --plan`, then `caster setup --yes`, writes the user config and ops dir and installs the plugin. The default local marketplace is embedded in the binary, so plugin and binary versions match.
- `caster adopt commit --plan` lists the adoption paths and subject. The real op refuses unrelated staged paths, runs on the integration branch (including an unborn one) and commits through the configured pre-commit gate.
- The app validates gate commands and remote addresses as single checked inputs, shows them verbatim in the native confirm and keeps them out of traces. A remote already present is shown, never replaced.
- `caster doctor` checks config, hooks, plugin version, MCP, agents, paths and live rules. `GIT003` warns while the bootstrap verify command is still in use.
- `caster rollback --list` and `caster rollback <TXN>` restore files and git config; `caster uninstall --scope project` or `--scope machine` removes what init or setup added.
- Upgrading is installing the new binaries and re-running `caster setup`. The `/caster:adopt` skill can guide the same path in the owner's own session, with the owner approving every write.

## What it costs when skipped

Setting `core.hooksPath` silently disables every hook a repository already runs, and a repository on Git LFS stops uploading its objects on push: an adoption that replaces instead of chaining breaks the project on day one. The first real adoption also showed that an agent outside the main checkout cannot finish the owner's setup for them. Native app acts for the gate, adoption commit and private origin keep those steps both possible and owned by the human.
