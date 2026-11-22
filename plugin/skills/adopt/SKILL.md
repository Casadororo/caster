---
name: adopt
description: Adopts caster in a repository - the init plan, the owner's approval, init, setup and doctor, then the first slice end to end. Not for a repository that already has caster.toml (run `caster doctor`), and not for upgrading (re-run `caster setup`).
disable-model-invocation: true
---
When not to use: in a repository that already has caster.toml (run `caster doctor` instead), or to upgrade caster (re-run `caster setup`).

# Adopt caster

Prefer the desktop app's setup flow: **Open folder as project** or **Create new project**, then Git, Adopt, Set up, Check, Commit the adoption and the optional Private origin step. Each write is planned again and confirmed by the owner. Adopt includes the gate command; Commit runs `caster adopt commit` through the gate; Private origin adds the remote and records the owner's private-origin attestation.

In the owner's own session, the equivalent path is:

1. **Plan**: `caster init --plan`. It detects the preset (rust, node, python, go, dotnet or generic), any hook manager and Git LFS, and prints every file it would write as a diff. It writes nothing.
2. **Approval**: show the owner the plan in 5 lines: the preset and its gate command, the files, the chained hook managers, the git settings. Ask for the gate command when the preset is generic. Wait for the owner.
3. **Init**: the owner runs `caster init --yes --verify "<gate command>"`. It is one transaction; `caster rollback <txn>` undoes it.
4. **Setup**: the owner runs `caster setup` once per machine: the user config, the ops directory and the plugin. Re-running it later upgrades the installation.
5. **Doctor**: `caster doctor --json`. Fix each failing check with the command it names; warnings for unverified Claude Code facts (`FCT001`) are expected.
6. **Commit**: the owner runs `caster adopt commit` after reviewing its plan. It commits the adoption through the gate.
7. **Start**: the owner starts the engine in the app. With an empty plan, its plan step proposes the first slices; otherwise `next` supplies the brief, build, review, decide, merge and push steps. Report what needs the owner in 5 lines or fewer.
