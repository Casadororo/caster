---
name: adopt
description: Adopts caster in a repository - the init plan, the owner's approval, init, setup and doctor, then the first slice end to end. Not for a repository that already has caster.toml (run `caster doctor`), and not for upgrading (re-run `caster setup`).
disable-model-invocation: true
---
When not to use: in a repository that already has caster.toml (run `caster doctor` instead), or to upgrade caster (re-run `caster setup`).

# Adopt caster

1. **Plan**: `caster init --plan`. It detects the preset (rust, node, python, go, dotnet or generic), any hook
   manager and Git LFS, and prints every file it would write as a diff. It writes nothing.
2. **Approval**: show the owner the plan in 5 lines: the preset and its gate command, the files, the chained
   hook managers, the git settings. Ask for the gate command when the preset is generic. Wait for the owner.
3. **Init**: the owner runs `caster init --yes` (add `--executor <name>` for a secondary executor). It is one
   transaction; `caster rollback <txn>` undoes it.
4. **Setup**: the owner runs `caster setup` once per machine: the user config, the ops directory and the
   plugin. Re-running it later is how caster upgrades.
5. **Doctor**: `caster doctor --json`. Fix each failing check with the command it names; warnings for
   unverified Claude Code facts (`FCT001`) are expected.
6. **Commit** the adoption files after the owner reviews them.
7. **First slice**, end to end: `caster slice new`, a brief through `caster:brief-writer`, `caster brief commit`,
   `caster lane plan` and `caster:lane`, the review packet and `caster:reviewer`, decisions, `caster:merger`,
   `caster push`. Report each step's result to the owner.
