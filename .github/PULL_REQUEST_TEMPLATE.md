## What and why

<!-- One paragraph: the change and the problem it solves. Name the slice ID when there is one. -->

## Verification

<!-- Required. Every command you ran and the output you observed (trimmed), for example:
     cargo test -p caster-io --locked        -> 74 passed
     cargo run -p xtask --locked -- check    -> check: all passed -->

## Not verified

<!-- Required. What this change was not tested against (an OS, a live Claude Code fact, a real executor),
     or "nothing". -->

## Checklist

- [ ] `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` pass
- [ ] `cargo run -p xtask --locked -- check` passes, or the findings are listed above
- [ ] New rules or tests are mapped in `methodology/rules.toml`
- [ ] No secret, private path or origin-specific name in the diff
