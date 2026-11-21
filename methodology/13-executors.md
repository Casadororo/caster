# 13. Secondary executors

**Principle.** A second provider's agent (Kimi Code today, Codex CLI, or any CLI agent) can take narrow work when it runs unattended in a world of its own. It builds in a separate clone, sees only what it needs, and never reaches or learns of the primary team.

## Rule

- **Route only narrow slices with a known cause.** The brief is short (`brief_max_words`), exact, and written for an agent that knows nothing of the primary.
- **A/B before routing.** A new executor or a new kind of slice runs one comparison against the primary first ([11](11-economy.md)).
- **The executor lives in a separate clone**, never a worktree of the primary, with its own home, a scrubbed environment and a guard. It commits on its own branch and never pushes.
- **The primary fetches the work back**, and reviews and merges it like a lane's.
- **The executor never learns of the primary.** Nothing it can see names the primary's tools, models, sessions or data.
- **The project decides which executors are allowed** (`[executors.<name>]` in `caster.toml`, none by default); the machine says where they live (`[[executors]]` in the user config).

## How caster enforces it

The sandbox has five layers (R-EXEC-01):

1. **Separate clone.** `caster executor clone <N>` clones from origin with no alternates, sets the push URL to a disabled value, sets `core.hooksPath=.caster/hooks` so the same gate runs without caster, and uses a sparse checkout that hides `CLAUDE.md`, `.claude/`, `docs/process/` and `.caster/` (except the hooks), plus the project's `hide` list.
2. **Isolated home.** The vendor CLI runs with its own home; caster records the location and never reads credentials there, except through the adapter's quota reader.
3. **Scrubbed environment.** `caster run` clears the environment, keeps a short system list plus `env_pass`, points `HOME` and `USERPROFILE` into the executor home with a minimal `.gitconfig`, and builds `PATH` from an allowlist: system dirs, `path_extra`, and a shim dir with links to exactly the tools in `[executors.<name>] tools`.
4. **Guard.** `caster executor install <N>` writes the `caster-guard` binary, a guard policy whose only writable root is the clone, and a managed block in the vendor config that calls the guard before every tool use. The guard's messages are neutral and it fails closed.
5. **Fetch-back by the primary only**: `caster executor fetch <N> <ID>` fetches the executor branch into `refs/caster/<N>/<ID>`.

Around the layers:

- The executor brief is rendered from a template with no primary references and must pass BR008, which rejects the leak terms, the primary's paths and the project's `forbidden_terms`. The same leak lint covers the guard policy, the vendor block, and the clone's sparse tree (doctor `EXE003`); the agent rules block in the clone's `AGENTS.md` holds only rules whose audience is all agents.
- `caster run <ID> --executor N` is foreground and blocking; the orchestrator launches it with the Bash tool's background option, and Claude Code's own completion notice reports its end. It refuses during a hold, refuses an uncommitted or failing brief, holds a run lock (`RUN_ACTIVE`), and writes the stream and a summary to the ops dir.
- `caster executor smoke <N>` checks that the CLI is logged in and that the guard blocks a write outside the clone.
- Quota readers go only to the adapter's pinned https hosts, follow no redirects and keep numbers only (R-CRED-01).
- `caster merge stage` refuses an executor commit that touches a protected path (R-LANE-04), and `caster push` stays the only route to the remote (R-GIT-01).

## What it costs when skipped

In the origin project ([case study](case-study.md)) the owner's rule was asymmetric: the primary may read the executor's data, and the executor must never reach or even know of the primary. A guard that only stripped quotes could not hold that line, and an executor home that inherits the real `HOME` reaches everything under it. The executor's quota also behaved differently (output plus uncached input, cache reads free) and its token refreshed only while its CLI ran, so the terminal dashboard showed the last cached reading between runs. The clone's history is not scrubbed; see the security page.
