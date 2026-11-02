# waggle

A terminal dashboard for a project run by AI agents, centred on its orchestrator: the one Claude Code session that
briefs lanes, reviews and merges. waggle shows what the orchestrator is doing and saying, what it needs from you, where
each slice of work stands, and how the Claude and Kimi limits are going. The orchestrator opens embedded in a pane.

Bees report where the work is with the waggle dance; this is that dance for an agent hive. It was built for the
cinderhive methodology (`docs/process/methodology.md` in that repository): one orchestrator session, up to four Claude
lanes in git worktrees, Kimi lanes in a separate clone, blind reviews, serialized merges into one integration branch.
Lanes and subagents are the orchestrator's business; waggle shows them only as the work they move (the pipeline) and
as what the orchestrator waits on.

## Run

```
cargo install --path .      # puts waggle in ~/.cargo/bin
waggle                      # the dashboard
waggle --print              # one snapshot as text (scripts, a quick look)
waggle --frame [W H]        # the main states drawn once as plain text
waggle --init-config        # writes %APPDATA%\waggle\config.toml to edit
```

Windows 11 with Windows Terminal is the target. Rust 1.88+ (edition 2024).

## The cockpit

One screen. The orchestrator on the left at full height; on the right a rail with what needs you, the work, and the
budget. At 160 x 45 the orchestrator takes 94 columns and the rail 60; at 120 x 36, 68 and 47 with the rail folded;
under 100 columns one part shows at a time (Tab moves).

| Key | Part | Shows |
|---|---|---|
| 1 | Orchestrator | a status block (its state; what it is on or blocked on; its needs; Claude Code's recap; the subagents it waits on, each with a spinner and a clock), then the conversation: a time gutter, a reading measure, the latest exchange in full colour, your words on a cyan band, tool runs folded to one line (t unfolds them), day dividers. Nothing is cut; it scrolls |
| 2 | Needs you | the asks ranked by what each unblocks: go (from the job's state and needs, with the "on go" list), the open questions the conversation named (the older ones grouped as "later", each with a default), the sign-offs the job names, a push owed. The focused ask unrolls into a card |
| 3 | Work | stage counts (brief, lane, commit, review, merge, pushed), the open slices, and a mini map: one bar per area, planned slices included (from the study commits) |
| 4 | Budget | Claude 5 h and week as thin gauges with a pace tick, the methodology's 17 % per 5 h window under the 5 h gauge, Kimi (or what the orchestrator last said of Kimi's quota when its token has expired) |

z reads the focused part whole: the conversation full screen, a question with its full text and answers, the work map
(a tile of six stage cells per slice, by area; the tiles the focused ask touches light up). m opens the map too; Esc
goes back.

Talking to the orchestrator is always yours and always asked: g (go), S (stop), a (answer the focused question; number
keys pick its options), d (take its defaults) and the `:` line (`:reply <text>`, `:go`, `:stop`, `:answer N <text>`)
each ask y or n, then open the session in the left column (`claude attach`) and paste the text into Claude's input
without pressing Enter: you send it there. o or Enter opens the session without text; Ctrl+] or F12 leaves it (the
session keeps running). Nothing is sent on a timer. Other keys: Tab Shift-Tab, ↑↓ j k, PgUp PgDn, Home End, n (a new
`claude`), r (refresh), u (quotas now), ? (keys), i (notes), q (quit).

## Where it reads (all read-only)

| Source | Gives |
|---|---|
| `~/.claude/jobs/<id>/state.json` | the orchestrator's job (config `orchestrator`: its name or short id): state, detail, what it needs, tasks in flight, tokens |
| `~/.claude/sessions/<pid>.json` + the process table | whether it is alive, busy or idle |
| `~/.claude/projects/*/<session>.jsonl` (its last 16 MiB at first, then only what is appended) | the conversation, its recap, model and context, and which subagents reported an end |
| `~/.claude/projects/*/<session>/subagents/agent-*.{meta.json,jsonl}` | its subagents: what runs now (the pipeline's "now", what it waits on) |
| `git` in the repository and the Kimi clone | integration branch vs origin, lane branches `worktree-agent-*`, `kimi/<ID>` branches; the slices and their stages and the study commits (with bodies) that plan slices, all `plan_days` back; git is asked again only when HEAD, the index or a branch ref changed (or after a minute) |
| `<ops_dir>/<id>_review.md`, the questions file | reviewed slices, the owner's questions |
| `<kimi_clone>/build/kimi/<ID>.{jsonl,summary.json}` | Kimi runs |
| `https://api.anthropic.com/api/oauth/usage` | Claude 5 h and weekly use (the `/usage` numbers), every 5 min |
| `<kimi base_url>/usages` | Kimi 5 h and month use, every 5 min |

Tokens come from each CLI's own credentials file, go only to that vendor's endpoint, and are never shown, logged or
stored. waggle keeps only the numbers of each reading in `%LOCALAPPDATA%\waggle` (the last one per vendor, and a
history line per reading for the charts and the pace). Nothing else is written. Kimi's token is refreshed only while
the Kimi CLI runs, so between runs waggle shows the last cached Kimi reading.

## Design notes

- The orchestrator is found by its job's name, newest live one first, so a restarted orchestrator is picked up; a fork
  of it (named "cinderhive ⑂") is not.
- A subagent the orchestrator stops never marks itself finished. waggle reads the orchestrator's task notifications:
  an agent whose last notification is newer than its last line has ended; a resumed one writes again and counts.
- The pipeline needs no bookkeeping: stages come from commit subjects (`Agents: <ID> (...)`, `<ID>: ...`,
  `<ID> merged ...`), lane branches, review files and running subagents.
- Local sources refresh every 2 s on a collector thread; quotas on their own thread; transcripts are tail-read and
  cached by size and mtime, so a 300 MB orchestrator transcript and 200+ subagents cost little.
- The embedded pane is a ConPTY (portable-pty) feeding a vt100 parser. ConPTY asks for the cursor position at start and
  waits; waggle answers it in one write (a split reply is ignored).
