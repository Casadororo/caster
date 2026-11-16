# D5b: The app's Session screen
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The app shows the orchestrator's conversation as chat (Markdown rendered safely, folding, paging, live deltas) and lets the owner compose a message that reaches the session only through the hand-off after a native confirm, with drafts kept within caps and never persisted when they hold a secret; the README gains the Session image.

## Inputs
- `docs/design/app.md` §7 "D5b": the single source for owner paths, work and acceptance; read §2.4, §2.8 (send), §3.4 (D5b rows), §3.5 (`feed:appended`), §3.8 (transcript watch), §3.9, §4.3, §4.5, §6.5 and the D5b names in §6.2.
- `docs/design/build-plan.md` §1; `crates/caster-claude/src/feed.rs` and `attach.rs` (D4).

## Behaviours
- `feed.rs` in the app follows `caster_claude::feed::FeedFollower`; the transcript watch emits `feed:appended`; `session_feed` pages with `before?`, and a `replaced` delta makes the screen start over.
- `session_send` sanitises the text, lints it for secrets, opens the native confirm, then hands it off (clipboard from Rust plus `open_terminal`); `seen_at` comes from the feed; nothing writes a keystroke.
- `session_open_terminal` opens the session's console only after a click.
- `Markdown.svelte` renders no raw HTML, no remote images and no `javascript:` links (`app_markdown_renders_no_html`).
- Drafts in `settings_set` are capped (8,000 characters each, 64 KB in total), and a draft that matches a secret pattern stays in memory only.
- `--feed-from fixtures/transcripts/orchestrator.jsonl` in `--dump-ipc` feeds the `app-session.png` screenshot and its `app-shots.json` entry.

## Code map
- crates/caster-claude/src/feed.rs:62 - `FeedFollower` (`latest`, `after`, `before`)
- crates/caster-claude/src/attach.rs:1 - `sanitize`, `open_terminal`
- crates/caster-app/src/settings.rs:1 - settings; drafts are new
- xtask/src/screenshots.rs:1 - the app images (D2)
- fixtures/transcripts/orchestrator.jsonl:1 - the generic fixture conversation

## Acceptance
```acceptance
run: CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D5b/target-app --locked
run: cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D5b/target-app --all-targets --locked -- -D warnings
run: npm --prefix app run check
run: npm --prefix app test
run: cargo run -p xtask --locked -- app gen --check
run: cargo run -p xtask --locked -- app smoke
run: cargo run -p xtask --locked -- screenshots --check
run: cargo run -p xtask --locked -- capabilities
run: cargo run -p xtask --locked -- rules
entry: an app test sends a two-line message through session_send with the fake confirm and finds it on the fake clipboard exactly once, and nothing on Cancel
bar: raw HTML elements rendered from transcript Markdown == 0
```

## Out of scope
Tray and notifications (D6b), pressing Enter (D7, not planned), packaging (D6a), the core crates and caster-claude.

## Coordination
D6a may still be open in xtask dist/install and the guide.
touches: crates/caster-app/**, app/**, xtask/src/screenshots.rs, docs/assets/app-session.png, docs/assets/app-shots.json, methodology/rules.toml, methodology/14-safety.md

## Stop rule
Time box 3.5 hours. Stop and report when the hand-off cannot reach a session without a keystroke from the app.

## Effort
high
