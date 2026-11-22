# Adopt in ten minutes

This page adopts caster in an existing repository and starts its engine. It assumes the binaries are [installed](install.md). The desktop app carries the whole path; every write is planned again and confirmed in a native dialog.

## 1. Open the folder

In the app's launcher, choose **Open folder as project** and pick the repository. **Create new project** instead makes a new folder and runs `git init`.

The setup flow shows one step at a time:

1. **Git**, only outside a repository: initialise git.
2. **Adopt**: review the files `caster init` will write, the preset and the gate command. **Show what changes** opens the text diffs; **Apply…** confirms the write.
3. **Set up on this machine**: review and run `caster setup`, which writes the user config and ops dir and installs the Claude Code plugin.
4. **Check**: run `caster doctor`. A failing check with a known fix keeps its button; **Try again** repeats a failed step.
5. **Commit the adoption**: review the paths and commit subject, then confirm one commit of init's files on the integration branch through the pre-commit gate.
6. **Private origin**, optional: enter the remote address, confirm adding it, then **Attest…** to record that this exact origin is private. **Skip and open project** leaves push unavailable until an origin is configured and attested.

Until setup is applied, **Undo init…** restores only the init transaction the app applied. **Back to projects** leaves at any step without changing anything further. See [the desktop app](../guides/app.md#the-setup-flow).

## 2. Check the gate command

Adopt shows `[gate] verify` in a field. A detected preset (`rust`, `node`, `python`, `go`, `dotnet`) fills in its command. The generic preset starts with a bootstrap command that passes until you replace it with the test command your project already trusts. Doctor `GIT003` warns while the bootstrap remains.

Every commit runs this gate through `.caster/hooks/pre-commit`, and every merge runs it again with the integration branch's trusted config. Existing hook managers and Git LFS are chained, not replaced.

The equivalent terminal path is:

```sh
cd your-repository
caster init --plan --verify "cargo test --workspace"
caster init --yes --verify "cargo test --workspace"
caster setup --plan
caster setup --yes
caster doctor
caster adopt commit --plan
caster adopt commit
```

Use your project's own gate command. `caster rollback --list` names the init transaction; `caster rollback <TXN> --yes` undoes it. `caster config validate` and `caster doctor --rules` show the resulting config and live rules.

## 3. Start the engine

Open the project and use **Start…** on Overview's Engine panel, then confirm. The terminal equivalent is the owner act:

```sh
caster engine start
caster engine status
```

With an empty plan, a plan step reads the project's milestone, `PROMPT.md` or README and returns the first slices. The engine checks and commits them mechanically. Otherwise, `caster next` already supplies the next brief, build, review, decision, merge or push.

[Your first slice](../guides/first-slice.md) follows that path, and [the engine guide](../guides/engine.md) covers steps, holds, usage limits, stopping and recovery.
