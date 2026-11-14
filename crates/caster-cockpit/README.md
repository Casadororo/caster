# caster-cockpit

The owner's terminal view of a caster project, centred on its orchestrator: the one Claude Code session that briefs
lanes, reviews and merges. The cockpit shows what the orchestrator is doing and saying, what it needs from you, where
each slice of work stands, and how the quota windows are going. The orchestrator opens embedded in a pane.

Lanes and subagents are the orchestrator's business; the cockpit shows them only as the work they move (the pipeline)
and as what the orchestrator waits on.

## Run

```
cargo xtask install                 # installs caster and caster-cockpit
caster cockpit                      # the cockpit, for the project of the current directory
caster cockpit --print              # one snapshot as text (scripts, a quick look)
caster cockpit --json               # one caster.status/1 snapshot as JSON, the same document as caster status --full
caster cockpit --frame [W H]        # the main states drawn once as plain text (default 160 x 45)
caster cockpit --config             # where the settings come from, and the keys the cockpit reads
caster cockpit --migrate-config [FILE] [--dry-run]
                                    # convert an old cockpit config file (below)
```

`-C <dir>` runs as if started in `<dir>`; `--project <id>` opens a project the user config lists under
`[projects.<id>]`; `--user-config <file>` reads another user config (else `CASTER_CONFIG`, else the default place).
Outside a project, the cockpit opens the one project the user config lists.

`--json` exits with the error's code when there is no project to read, never with an empty snapshot.

Windows Terminal, and any terminal with truecolor, is the target.

## The cockpit

One screen. The orchestrator on the left at full height; on the right a rail with what needs you, the work, and the
budget. At 160 x 45 the orchestrator takes 94 columns and the rail 60; at 120 x 36, 68 and 47 with the rail folded;
under 100 columns one part shows at a time (Tab moves).

| Key | Part | Shows |
|---|---|---|
| 1 | Orchestrator | a status block (its state; what it is on or blocked on; its needs; Claude Code's recap; the subagents it waits on, each with a spinner and a clock), then the conversation: a time gutter, a reading measure, the latest exchange in full colour, your words on a cyan band, tool runs folded to one line (t unfolds them), day dividers. Nothing is cut; it scrolls |
| 2 | Needs you | the asks from typed state, ranked by what each unblocks (below). The focused ask unrolls into a card |
| 3 | Work | stage counts, the open slices, and a mini map: one bar per area (`[[areas]]` in `caster.toml`), planned slices included |
| 4 | Budget | the Claude 5 h and week windows as thin gauges with a pace tick, the window budget once calibrated, an executor's quota |

z reads the focused part whole: the conversation full screen, a question with its full text and answers, the work map
(a tile of six stage cells per slice, by area; the tiles the focused ask touches light up). m opens the map too; Esc
goes back.

### Needs you

The asks come from `caster.status/1` and the ledger, never from the orchestrator's words:

| Rank | Ask | From |
|---|---|---|
| 0 | go: the work is on hold | the card's hold (the owner's `hold` and `go` acts in the ledger) |
| 1 | reply: the orchestrator's session waits | the session's own state, when nothing holds the work |
| 10 | a question that blocks slices | the questions file (`Blocks:`) |
| 20 | the budget says hold | the card's budget verdict |
| 30 | a rejected slice awaits a diagnosis decision | the slice's `rejected` flag without `diagnose` |
| 38 | a push is owed | the integration branch ahead of the remote |
| 40 | an owner gate waits for a sign-off | the card's `owner.gates_waiting`, linked to the slices the gate covers |
| 45 | a question with no default that blocks nothing | the questions file |
| 60 | the budget says slow | the card's budget verdict |
| 90 | later: the questions that wait with their defaults | the questions file |

The go card lists what the state says comes next once you say go (the card's `next` actions). The question card
shows the typed question: its options, its default, what it blocks and when it was asked.

The `legacy-prose` feature builds the older reader instead, which takes the asks from the orchestrator's prose (its
"on go" list, the questions the conversation names, the sign-offs it mentions). It is kept for projects that still
run that way; the default build reads typed state only.

### Talking to the orchestrator

Talking to the orchestrator is always yours and always asked. Each of these asks y or n, then opens the session in
the left column (`claude attach`) and pastes the text into Claude's input, bracketed and without a carriage return:
you press Enter there.

| Key | Pastes |
|---|---|
| g | the project's go word (its locale's, else the first of `[owner] go_words`) |
| a | `Q<n>: <answer>` for the focused question; number keys pick its options |
| d | `Q<n>: …` with the question's defaults taken as the answer |
| s | `signoff <gate>` for the focused owner gate |
| S | stop |
| `:` | `:reply <text>`, `:go`, `:stop`, `:answer <n> <text>`, `:signoff <gate>` |

Each pasted text is an owner act the orchestrator's prompt hook records once you send it. H is the one key that writes
by itself: on y it appends a `hold` act to the ledger with the provenance `cockpit_key` (`:hold [reason]` gives the
reason). A hold already in force is named, not written twice.

The owner keys, and opening or attaching a session, are refused while the terminal carries agent markers (an agent's
shell, a sandbox): the cockpit says so and does nothing. Run it in your own terminal.

o or Enter opens the session without text; Ctrl+] or F12 leaves it (the session keeps running). Nothing is sent on a
timer. Other keys: Tab Shift-Tab, ↑↓ j k, PgUp PgDn, Home End, n (a new `claude`), r (refresh), u (quotas now), ?
(keys), i (notes), q (quit).

## Where it reads

The cockpit has no config file of its own: it reads `caster.toml` and the user config through `caster::context`
(`caster cockpit --config` lists the keys). It writes one thing, the hold act of the H key.

| Source | Gives |
|---|---|
| caster-state (`caster.status/1`) | every slice's stage and flags, the hold, the owner gates waiting, the budget verdict, executor runs, the owner's questions, the integration branch's counts, the quota readings |
| the ledger | when each question was asked (read on from where it stopped) |
| caster-claude | the orchestrator's session (by `[projects.<id>] orchestrator`, or the session working in the repository), its transcript (read on from where it stopped), its recap, model and context, and its subagents |
| caster-io's git reader | the integration branch's recent commits and each slice's brief, lane and merge commits, asked again only when a watched git file changed (or after a minute) |
| the shared quota cache | the quota history for the pace (numbers only) |

The project state is computed again only when the state stamp moves; quotas are read on their own thread, through
the providers caster wires (the vendor tokens never pass through the cockpit), so a slow network never stalls a
refresh.

## The old config file

Before caster, the cockpit had its own file, `<config dir>/cockpit/config.toml`. While no user config exists, the
cockpit still reads it as a fallback, and says so: its machine facts fill the user config, and its repository is
where the project is looked for when nothing else names one.

`caster cockpit --migrate-config [FILE]` converts it. The machine facts (the Claude home, the project's repository and
orchestrator, an executor, the window share, the quota refresh) are merged into the user config: a table the user
config lacks is added, a key it already has is kept, a key it lacks under a table it has is listed to add by hand,
and a key the user-config check refuses is reported and left out, so the written file always loads. A second run
changes nothing. The project keys (name, milestone, git branches, the questions file, areas) are printed as TOML to
add to `caster.toml`; the cockpit never writes the project file. `--dry-run` prints both and writes nothing.

`fixtures/legacy/origin.caster.toml` is a complete, scrubbed `caster.toml` of a project that ran the old cockpit, with
the pt-BR locale. The config and migration tests read it.

## Tests

`cargo test -p caster-cockpit` runs the unit tests, the TestBackend goldens of the main frame at 160 x 45 and 120 x 36
(`src/ui/snapshots/`, wall-clock times masked), and `tests/frame.rs`, which runs the built binary on a fixture
repository with an isolated machine (an empty environment, an empty Claude home, quotas off). `cargo test -p
caster-cockpit --features legacy-prose` runs the same with the prose reader.

## Design notes

- A subagent the orchestrator stops never marks itself finished. The cockpit reads the orchestrator's task
  notifications: an agent whose last notification is newer than its last line has ended; a resumed one writes again
  and counts.
- The pipeline needs no bookkeeping of its own: stages come from caster-state (the plan, briefs, commit trailers and
  subjects, the ledger, reviews, runs and the remote).
- The embedded pane is a ConPTY (portable-pty) feeding a vt100 parser. ConPTY asks for the cursor position at start and
  waits; the cockpit answers it in one write (a split reply is ignored).
- A paste never carries a carriage return or a line feed: its lines are joined, control characters dropped, and the
  text bracketed, so nothing reaches the orchestrator before you press Enter.
