# Adding an executor

A secondary executor is another vendor's coding CLI that builds narrow slices unattended, in a clone of its own. Kimi Code and Codex CLI have presets; any CLI agent can be driven through the generic adapter. The rules are in [Secondary executors](../methodology/13-executors.md); the isolation and its limits are on the [security page](../security.md).

## Before you start

- **Route narrow work only**: slices with a known cause and a short, exact brief. Anything exploratory stays with the primary team.
- **Compare first.** Run one slice on both routes with the same brief and compare cost and result (`caster measure cost --compare`) before the executor carries real work.
- **The project decides, the machine says where.** Allowing an executor is a project fact in `caster.toml`; where its clone and home live is a machine fact in the user config.

## 1. Allow it in the project

```sh
caster init --executor kimi --plan
caster init --executor kimi --yes
```

adds the block to `caster.toml` (a protected path, so this is the owner's change):

```toml
[executors.kimi]
enabled = true
brief_max_words = 300          # executor briefs are shorter than the primary's
forbidden_terms = []           # extra terms the leak lint rejects
tools = ["git", "cargo", "rustc"]   # binaries linked into the executor's PATH
hide = []                      # extra paths hidden from its sparse checkout
```

`tools` is the whole toolchain the executor gets: its PATH is built from the system dirs, `path_extra`, and links to exactly these binaries.

## 2. Say where it lives on this machine

For a preset kind, `caster setup --executor` writes the machine entry:

```sh
caster setup --executor kimi --plan
caster setup --executor kimi --yes
```

It adds one `[[executors]]` entry with the defaults below (`--executor` is repeatable), keeps an entry that is already there for the project, and refuses a name the project does not allow (remedy: step 1) or a `generic` kind, whose command template needs a hand edit. The entry is part of setup's transaction and record, so `caster uninstall --scope machine` removes it while it is unchanged. The defaults: the clone beside the main checkout as `<project id>-<N>`, the home `~/.<N>-<project id>`, the kind's own command, the quota read on.

To choose other places, or for a `generic` executor, add the entry by hand (`caster config paths` shows the file):

```toml
[[executors]]
name = "kimi"
kind = "kimi"                  # kimi | codex | generic
project = "acme-api"           # the [project] id
clone = "C:/work/acme-exec"    # a separate clone, never a worktree of the primary
home = "~/.kimi-code-acme"     # the vendor CLI's own home
cli = "kimi"
quota = true
path_extra = []
env_pass = ["RUSTUP_HOME", "CARGO_HOME"]
```

## 3. Clone and install

```sh
caster executor clone kimi
caster executor install kimi --plan
caster executor install kimi --yes
```

`executor clone` clones from the origin with no shared objects, disables the push URL, sets the hooks path so the same gate runs without caster, and uses a sparse checkout that hides the primary's process files (`CLAUDE.md`, `.claude/`, `docs/process/`, `.caster/` except the hooks) plus your `hide` list.

`executor install` writes into the executor home, outside the clone: a copy of `caster-guard`, a guard policy whose only writable root is the clone, the PATH shim with the `tools` links, a minimal home directory, and a managed block in the vendor's config that calls the guard before every tool use. Everything it writes passes the leak lint first.

Log the vendor CLI in with its home pointed at the executor home (for Kimi Code, the `KIMI_CODE_HOME` variable), so its credentials never touch your own home. caster records where that home is and never reads credentials there, except through the adapter's quota reader.

### From the app

The desktop app's Projects screen does steps 1 to 4 from its Executors section, each step behind a native confirm (the smoke is a read): **Allow**, **Configure**, **Clone**, **Install**, **Log in** and **Smoke**. **Log in** opens a terminal window running the launcher in the executor's clone; you log the vendor CLI in there and quit it, while the app asks `caster doctor --check EXE002` every 10 s whether a login exists and then runs the smoke. The app never sees the device code or the tokens. See [The desktop app](app.md).

## 4. Smoke test

```sh
caster executor smoke kimi
```

checks that the CLI is logged in and that the guard blocks a write outside the clone. Exit 10 means the guard let the write through: stop and fix the install. `caster doctor` adds the EXE checks, including `EXE003`, the leak lint over the clone's visible files.

## 5. Brief for the executor

```sh
caster brief new T5 --mode full --executor kimi
caster brief lint T5 --executor kimi
caster brief commit T5 -m "Add the CSV export"
```

An executor brief is rendered from a template that names nothing of the primary, stays under `brief_max_words`, and must pass BR008: no primary tool or model names, none of the primary's paths, none of the project's `forbidden_terms`. In `plan.toml`, give the slice `executor = "kimi"` (or `caster slice new T5 --executor kimi`), so `caster next` routes it.

## 6. Run it

The orchestrator follows the `launch_executor` action of `caster next`, which runs

```sh
caster run T5 --executor kimi --timeout 60
```

with the Bash tool's background option. `run` is a foreground, blocking command: it refuses during a hold, refuses an uncommitted or failing brief, takes a run lock (`RUN_ACTIVE` if one is live), renders the brief into the clone's scratch dir, starts the vendor CLI with a cleared environment, and writes the event stream and a summary to the ops dir. Claude Code's own completion notice tells the orchestrator when it ends; caster sends nothing.

```sh
caster executor runs           # recent runs and their summaries
caster executor list           # configured executors
```

A run whose stream goes silent past `lane.stall_min` appears in `caster next` as `check_run`; a run whose process died without a summary is flagged `run_dead`.

## 7. Fetch, review, merge

```sh
caster executor fetch kimi T5
```

fetches the executor's branch `kimi/T5` into `refs/caster/kimi/T5` in the primary. The executor never writes to the primary. From here the slice is reviewed and merged like any lane's ([Reviews and decisions](reviews-and-decisions.md), [Merges](merges.md)); `merge stage` refuses an executor commit that touches a protected path, as it does for lanes (R-LANE-04).

## Other CLIs

`kind = "codex"` drives Codex CLI (`codex exec --json` in the workspace-write sandbox, with no approvals). `executor install` merges the guard into `$CODEX_HOME/config.toml` as a `[[hooks.PreToolUse]]` group with no matcher, so every tool Codex hooks (shell, `exec_command`, `apply_patch`, MCP tools) goes through it, and each run switches hooks on and trusts that hook from the command line (`-c features.hooks=true` and `--dangerously-bypass-hook-trust`, taken from Codex's docs and unverified until a live run). Codex treats tool hooks as a guardrail: it lets a call through when the hook errors or times out, and it hooks no hosted tool such as web search. For Codex the workspace-write sandbox and the PATH shim are therefore the outer limits; `executor install` and `executor smoke` print this note, and `executor smoke` checks the guard itself, not Codex's call to it, which only a live run shows. `kind = "generic"` runs a command template with `{brief}`, `{clone}` and `{id}` placeholders and an optional map of its JSONL output fields; it has no quota reader. Every kind gets the same clone, home, environment, guard and leak lint (R-EXEC-01).
