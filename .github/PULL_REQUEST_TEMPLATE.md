## What and why

<!-- One paragraph: the change and the problem it solves. Name the slice ID when there is one. -->

## Verification

<!-- Required. Every command you ran and the output you observed (trimmed), for example:
     cargo test -p caster-io --locked        -> 74 passed
     cargo run -p xtask --locked -- ci       -> ci: 15 passed, 0 failed, 6 skipped (paste the summary table)
     The repository has no hosted CI: nothing runs on this pull request unless you ran it. -->

## Not verified

<!-- Required. What this change was not tested against (an OS, a live Claude Code fact, a real executor),
     or "nothing". -->

## Checklist

- [ ] `cargo run -p xtask --locked -- ci` passes (fmt, clippy, tests, checks, scans, docs), or the failures are
      listed above; the steps it skipped for a missing tool are named under "Not verified"
- [ ] New rules or tests are mapped in `methodology/rules.toml`
- [ ] No secret, private path or origin-specific name in the diff
