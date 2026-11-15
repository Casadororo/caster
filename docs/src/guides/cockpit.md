# The cockpit

The cockpit is the owner's terminal view of the project: the orchestrator's session, what needs the owner, where each slice stands, and how the budget is going. It reads; it never sends anything by itself. The owner's part in the method is in [The owner](../methodology/10-owner.md).

## Start it

```sh
caster cockpit
```

`caster cockpit` runs the `caster-cockpit` binary, found next to `caster` or on `PATH`; any arguments are passed through. It finds the project from the current directory, or from the user config's `[projects]` entries.

| Form | What it does |
|---|---|
| `caster cockpit` | the interactive cockpit |
| `caster cockpit --print` | one snapshot as text, for a quick look or a script |
| `caster cockpit --json` | the `caster.status/1` contract, the same as `caster status --full --json` |
| `caster cockpit --frame` | the main screens drawn once as plain text |
| `caster cockpit --demo [W H] [--cells]` | the same screens for a built-in demo project, read from nothing on disk; `--cells` prints every cell with its colours as JSON (`cargo xtask screenshots` draws the README's images from it) |
| `caster cockpit --migrate-config` | converts an older cockpit config into user-config keys and prints the project keys to add to `caster.toml` |

## The screen

One screen, sized for a wide terminal, with the orchestrator at full height on the left and a rail on the right. On a narrow terminal one part shows at a time.

- **Orchestrator.** Its state, what it is doing or waiting on, the subagents it waits on, and the conversation. The session itself can be opened embedded in the pane.
- **Needs you.** Open questions with their defaults, gates waiting for sign-off, rejected slices awaiting a diagnosis decision, an active hold, and the budget verdict.
- **Work.** Stage counts, the open slices, and a map of every slice by area (`[[areas]]` in `caster.toml`), planned slices included.
- **Budget.** The 5-hour and weekly quota gauges per provider, with a pace tick.

`?` lists every key.

## Owner keys

The owner's acts from the cockpit work in two ways.

**Pasted, then sent by you.** These keys ask y or n, open the orchestrator's session in the pane, and paste the text into its input **without pressing Enter**. You read it and press Enter yourself; the prompt hook then records the act with its provenance.

| Key | Pastes |
|---|---|
| `g` | the go word |
| `a` | `Q<n>: <answer>` for the focused question |
| `s` | `signoff <gate>` |

**Written directly.** `H` records a hold in the ledger at once, with the provenance `cockpit_key`, so a hold works even when the orchestrator's session is busy or gone.

The cockpit refuses owner keys when it finds agent markers in its own environment: an agent that starts the cockpit cannot use it to act for the owner (R-OWN-01).

## What it never does

- It never sends a message, a keypress or an Enter on its own, and nothing runs on a timer that talks to a session (R-SEND-01).
- It never shows, logs or stores a credential. Quota tokens go only to their vendor's endpoint; the cockpit keeps the numbers of each reading and nothing else (R-CRED-01).
- It reads transcripts by their tail, so a very large orchestrator transcript costs little to watch.

## Settings

The `[cockpit]` section of the user config sets the refresh interval (`refresh_secs`), how many days of recent activity to show (`recent_days`) and how far back to look for planned slices (`plan_days`). Quota refresh is `[quota] refresh_secs`.
