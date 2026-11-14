# 15. Machine hygiene

**Principle.** The machine is part of the process. Parallel agents share one disk, one CPU, one PATH and one set of credentials, so the machine needs the same care as the repository: clean worktrees, separate caches, a quiet state for measurements, and secrets that no agent can read.

## Rule

- **Tools are global; projects stay plain.** caster's binaries are installed once per machine. A project receives only config, docs and POSIX hooks.
- **Project facts and machine facts live apart.** Paths, homes, quotas and calibrations go in the user config; process facts go in `caster.toml`.
- **Each lane builds in its own tree.** Caches that are written in place (`target/`, `node_modules/`) are copied per lane, never shared through hard links; only immutable, content-addressed caches are linked.
- **Clean up merged worktrees** promptly; stale worktrees cost disk and confuse state.
- **Benchmarks run on a quiet machine.** Stop the lanes, pause heavy background applications, and loop every scenario, so a number measures the code and not the desktop.
- **Credentials stay where their CLI put them.** No agent reads a credential store, and no tool caches a token; quota caches keep numbers only.
- **Line endings are fixed by the repository**, not by each machine: LF for hooks, scripts and snapshots.
- **Paths stay short on Windows.** Lane worktrees nest under the main checkout, so a long root path approaches the Windows path limit.
- **One `caster` on PATH.** Another executable with the same name earlier on PATH shadows it.

## How caster enforces it

- R-LOC-01: `caster init` writes no executables except the generated sh hooks; doctor `AGT003` checks that no binaries were vendored.
- R-SCOPE-01: a key in the wrong file fails with `CONFIG_SCOPE`, naming the file that owns it; `caster config explain <KEY>` shows the owning file, the default and the documentation, and `caster config paths` shows where each file lives.
- `[lane] link_dirs` hard-links file by file, with a copy and a warning when a link fails across volumes; `[lane] copy_dirs` copies, with a reflink when the filesystem supports it. `caster lane setup` times each setup step.
- `caster lane clean --merged --plan` previews the removal of merged worktrees; doctor's `WT` checks report stale ones.
- R-PATH-01 denies every agent reads of credential paths and executor homes; the settings fragment that `caster init` merges adds native deny rules for credential paths, which apply without spawning anything. R-CRED-01 keeps tokens out of logs, caches and errors.
- `caster init` adds `.caster/hooks/* text eol=lf` to `.gitattributes`; on Windows it sets `core.longpaths=true`, and doctor `WIN001` warns when the main root path is longer than 80 characters.
- Doctor `BIN001` reports another `caster` executable earlier on PATH; `MCP001` and `HK001` check that the configured commands resolve.
- `caster setup --economy` applies an optional economy profile at project scope, such as the auto-compact window and disabled unused connectors.
- `caster report --out FILE` writes a redacted support bundle: versions, effective config with home paths replaced by `~`, the doctor report, recent ledger lines without prompt text, and the hooks error log; never credentials or transcripts.

## What it costs when skipped

In the origin project ([case study](case-study.md)) benchmarks got their own checklist: stop the lanes, pause a background desktop application that renders on the GPU through its command line, then loop all 7 scenarios. Parallel builders sharing one build cache serialise on its lock and invalidate each other's work, which is why caster's own build gives each builder a separate target dir. And a single orchestrator transcript passed 300 MB, so every tool that reads transcripts tails them instead of loading them whole.
