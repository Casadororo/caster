# 15. Machine hygiene

**Principle.** The machine is part of the process. Parallel agents share one disk, one CPU, one PATH and one set of credentials, so the machine needs the same care as the repository: clean worktrees, separate caches, a quiet state for measurements, and secrets that no agent can read.

## Rule

- **Tools are global; projects stay plain.** caster's binaries are installed once per machine. A project receives only config, docs and POSIX hooks.
- **Project facts and machine facts live apart.** Paths, homes, quotas and calibrations go in the user config; process facts go in `caster.toml`.
- **Each lane builds in its own tree.** Caches that are written in place (`target/`, `node_modules/`) are copied per lane, never shared through hard links; only immutable, content-addressed caches are linked.
- **Clean up merged worktrees** promptly; stale worktrees cost disk and confuse state. The engine cleans its own lane after a merge and touches no other checkout.
- **Benchmarks run on a quiet machine.** Stop the engine, pause heavy background applications, and loop every scenario, so a number measures the code and not the desktop.
- **Credentials stay where their CLI put them.** No agent reads a credential store or the engine's step tokens, and no tool caches a token; quota caches keep numbers only.
- **Line endings are fixed by the repository**, not by each machine: LF for hooks, scripts and snapshots.
- **Paths stay short on Windows.** Engine worktrees default beside the main checkout, which avoids nesting every lane under an already long root path.
- **One `caster` on PATH.** Another executable with the same name earlier on PATH shadows it.

## How caster enforces it

- R-LOC-01: `caster init` writes no executables except the generated sh hooks; doctor `AGT003` checks that no binaries were vendored.
- R-SCOPE-01: a key in the wrong file fails with `CONFIG_SCOPE`; `caster config explain <KEY>` and `config paths` show the owning file and location.
- `[lane] link_dirs` hard-links immutable files, with a copy and warning when a link fails across volumes; `[lane] copy_dirs` copies mutable caches. `caster lane setup` times each setup step.
- Engine cleanup uses a plain slice ID, its configured worktrees root and git's own worktree removal; anything unexpected fails and leaves the directory in place. `caster lane clean --merged --plan` previews interactive cleanup, and doctor's `WT` checks report stale worktrees.
- R-PATH-01 denies agent reads of credential paths and engine tokens. R-CRED-01 keeps tokens out of logs, caches and errors.
- `caster init` adds `.caster/hooks/* text eol=lf`; on Windows it sets `core.longpaths=true`, and doctor `WIN001` warns about long roots.
- Doctor `BIN001` reports another `caster` earlier on PATH; `MCP001` and `HK001` check that configured commands resolve.
- `caster report --out FILE` writes a redacted support bundle, never credentials or transcripts.

## What it costs when skipped

In the origin project ([case study](case-study.md)) benchmarks needed a quiet-machine checklist, parallel builders sharing one build cache serialised on its lock, and a single coordinating transcript passed 300 MB. Separate worktrees and caches, bounded step streams and recorded cleanup keep those machine costs visible.
