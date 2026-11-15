# Skill trigger evals

The plugin's only model-invoked skill in the main session is `caster`, the router (architecture §10.2), so it is
the only skill with trigger evals: five requests that should load it and five that must not. Each case is a
directory with a `prompt.md` and its `graders/`, in the format of `claude plugin eval`; `plugins` points each
case at `plugin/`.

Run them locally, by hand (they need Claude credentials, so `cargo xtask ci` does not run them), one case file at a time from the repository root,
with the `caster` binary on `PATH`: the plugin's PreToolUse hooks block a tool call when `caster hook` cannot
run, so without it every case loses Read, Grep and Glob:

```sh
for f in evals/skills/caster/*/prompt.md; do claude plugin eval "$f" --runs 3; done
```

A trigger case passes when the `caster` skill fired (`skill-fired`, reported as an indicator) and the judged
answer routes through caster (`answer`). A no-trigger case passes when the skill never fired (`no-skill`,
scored in both arms). The `results/` directories a run writes are scratch: never commit them.
