# caster plugin for Claude Code

This plugin makes the caster methodology executable inside Claude Code: an orchestrator session that decides
and delegates, lanes that build one slice each in their own worktree, blind reviewers, one merger at a time,
and owner gates that only the owner can open.

It ships:

- **Skills**: `caster` (the router), `orchestrate`, `brief`, `recover`, `executor`, `adopt`, the owner acts
  `hold`, `go` and `signoff`, and the contracts preloaded into agents (`lane-contract`, `review-contract`,
  `merge-contract`).
- **Agents**: `caster:lane`, `caster:reviewer`, `caster:fixer`, `caster:brief-writer`, `caster:merger`,
  `caster:scribe` and `caster:digest`.
- **Hooks** (`hooks/hooks.json`): every entry runs `caster hook <event>`, which enforces the project's
  policy for the role of the session or agent. A PreToolUse entry blocks the tool call when the binary cannot
  run, so the plugin needs the `caster` binary.
- **MCP** (`.mcp.json`): the `caster mcp serve` server, with read and ops tools only.

## Install

Install the `caster` binary, then run `caster setup` in your project. It installs this plugin from a local
marketplace embedded in the binary, with absolute command paths, so the plugin version always equals the
binary version; re-running it after a binary upgrade upgrades the plugin.

Teams that share access to the repository can install it from GitHub instead (`caster setup --plugin github`),
which relies on `caster` being on `PATH`. By hand, in a Claude Code session (2.1.275 or later), this adds the
marketplace and opens the plugin to install:

```
/plugin install caster --marketplace Casadororo/caster
```

On an older Claude Code, add the marketplace first, then install from it:

```
/plugin marketplace add Casadororo/caster
/plugin install caster@caster-team
```

Files under `agents/` and `skills/` marked as generated come from `templates/` and are checked for drift; edit
the template, then run `cargo run -p caster-templates --example render -- plugin plugin`.
