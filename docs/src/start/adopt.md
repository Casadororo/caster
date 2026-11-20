# Adopt in ten minutes

This page adopts caster in an existing repository and plans a first slice. It assumes the binaries are [installed](install.md) and the machine is set up. Every step that writes shows its plan first.

You can do the same adoption from the desktop app's launcher: **Open folder as project** picks an existing folder, and **Create new project** makes a new one and runs `git init` in it. The setup flow then shows one step at a time: Git (only outside a repository), Adopt (`caster init`, with "Show what changes" for the text diffs), Set up on this machine (`caster setup`), and Check (`caster doctor`, run only after setup). Each step that writes asks first in a native dialog, and a failing check keeps its fix button. When nothing fails, **Open project** opens it. Until setup is applied, **Undo init…** restores only the init transaction the app applied, and **Back to projects** leaves at any step without changing anything. See [the desktop app](../guides/app.md#the-launcher).

## 1. Initialise the project

```sh
cd your-repository
caster init --plan          # the whole change, as diffs
caster init --yes           # apply it as one transaction
```

`init` detects a preset (`rust`, `node`, `python`, `go`, `dotnet`, or `generic`) and writes:

| File | What it is |
|---|---|
| `caster.toml` | the project's process facts: gate commands, ID grammar, paths, roles, protected paths |
| `AGENTS.md`, `CLAUDE.md` | a managed block with the rules for agents, generated from `methodology/rules.toml` |
| `docs/process/` | the project's methodology notes, STATUS, DECISIONS, the plan and the brief template |
| `.caster/hooks/pre-commit`, `pre-push` | POSIX sh hooks with the gate command baked in |
| `.gitattributes`, `.gitignore`, `.claude/.gitattributes`, `.claude/.gitignore`, `.claude/settings.json` | small additions, merged without touching existing content |

Line endings: the `.gitattributes` block marks each file and directory caster writes with `text eol=lf`, path by path (`/caster.toml`, `/AGENTS.md`, the `[paths]` files and directories, the hooks directory; `.claude/.gitattributes` does the same for the files under `.claude/`). It adds no `* text=auto` rule, so your own files keep the line endings they have. That includes a file of yours that init only adds a block to: an `AGENTS.md`, `.gitignore`, `.gitattributes`, `.claude/.gitignore` or `.claude/settings.json` that was there before the first init gets no rule, and the block goes in with the endings the file has. On a `core.autocrlf=true` machine `git add` then prints no line-ending warning for caster's files. `CLAUDE.md` is the one file init creates that no rule names, because executors see the root block; on such a machine init writes a new `CLAUDE.md` with CRLF, the endings git checks text out with there, and elsewhere with LF, so the file follows git's defaults like your own files. To normalise the whole repository, add `* text=auto eol=lf` yourself and run `git add --renormalize .`.

It sets `core.hooksPath` to `.caster/hooks`. Hook managers already in the repository (husky, lefthook, the pre-commit framework) and Git LFS are chained, not replaced. `caster rollback --list` shows the transaction, and `caster rollback <TXN> --yes` undoes it byte for byte (without `--yes`, it asks on a terminal and restores nothing elsewhere).

## 2. Set the gate

Open `caster.toml` and check `[gate]`:

```toml
[gate]
verify = "cargo test --workspace"   # any shell command your project already trusts
fast = "cargo fmt --check"          # for commits that touch only fast_paths; "" disables
fast_paths = ["**/*.md", "docs/**"]
```

The presets fill these in; with the `generic` preset you set `verify` yourself. Every commit now runs the gate through the pre-commit hook, and every merge runs it again.

## 3. Check the result

```sh
caster config validate
caster doctor
caster doctor --rules       # the rules that are live here, with their strength
```

Each doctor finding names its fix. Commit the adoption the way the project commits anything else; the pre-commit hook runs the gate for that commit too.

## 4. Plan a first slice

If you ran the README quickstart, `T1` is already planned and its brief skeleton is written: commit the plan (`git add docs/process && git commit`), then go on with [your first slice](../guides/first-slice.md) at `caster brief lint T1`. Otherwise:

```sh
caster slice new T1 --title "Parse the config file" --commit
caster brief new T1 --mode full
caster status --card
caster next
```

`slice new` adds the slice to `docs/process/plan.toml` and, with `--commit`, commits it; `brief new` writes the skeleton of `docs/process/briefs/T1.md`. A brief is 400 words of prose or fewer, with an executable acceptance block; `caster brief lint T1` says what is missing. The orchestrator normally has `caster:brief-writer` write it.

From here, [your first slice](../guides/first-slice.md) takes T1 through a lane, a review, a merge and a push, and [the orchestrator as a background job](../guides/orchestrator-as-background-job.md) hands the loop to Claude Code.

You can also leave the planning to the orchestrator. On a fresh adoption with an empty plan, a session started with `caster up` first asks for the gate's verify command, with a default. It then has `caster:digest` summarise the project's prompt (`PROMPT.md`, else `README.md`), adds the first milestone's slices with `caster slice new --commit`, reports the plan to you, and goes on with the loop.
