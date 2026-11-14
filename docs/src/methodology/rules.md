# The rules file

`methodology/rules.toml` is the single source of the rule matrix: one entry per rule ID, with its text, its reason, its strength, the roles it applies to, its audience, the mechanisms that enforce it and the tests that prove it. Chapter 14's table, the `AGENTS.md` and `CLAUDE.md` rule blocks that `caster init` writes, and `caster doctor --rules` are all generated from it. `cargo xtask rules` fails when an enforced rule has no matching test or a chapter cites an unknown rule.

```toml
{{#include ../../../methodology/rules.toml}}
```
