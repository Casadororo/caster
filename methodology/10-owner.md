# 10. The owner

**Principle.** The owner is the only source of authority in the team, and the owner's time is the scarcest resource. Agents prepare decisions with defaults; the owner takes them in the app, a terminal or a few typed words, and nothing an agent writes can pass for one.

## Rule

- **The owner decides** scope, owner gates, sign-offs, answers to questions, holds and goes. The engine handles the mechanical loop.
- **Owner acts have three surfaces**: confirmed actions in the desktop app, terminal commands, and exact forms typed into the owner's own interactive Claude Code session:
  - a go word (English: `go`);
  - a hold word with an optional reason (English: `hold`, `pause`);
  - `signoff <gate>`;
  - `allow-protected <ID>`;
  - `attest-private`;
  - an answer, `Q<n>: <text>`.
- **The app starts and stops the engine.** Start, Stop, Resume engine and Send answers each need the owner check and a native confirmation. The terminal equivalents are `caster engine start`, `caster engine stop` and `caster ask release`.
- **A hold lasts until go.** While on hold the engine starts no new step, mechanical or agent. A new day, a new process or a resumed cut is not a go.
- **Owner gates are named and declared**: `[[owner_gates]]` in `caster.toml` lists each gate and the ID globs it covers. A slice is signed off only by the owner's `signoff <gate>`.
- **Answers need no paste into another session.** Answer only records. The engine resumes a waiting step when its answers arrive; Send answers releases it immediately and applies defaults to questions left unanswered.
- **Reports stay short**: five lines in the owner's language, with what merged, what is running, what is blocked and what needs the owner.

## How caster enforces it

- An owner act exists only as an `owner.act` ledger line with a provenance: `user_prompt` (the UserPromptSubmit hook), `tty` (a terminal command) or `app` (a confirmed desktop-app action) (R-OWN-02).
- The prompt hook accepts an act only when the trimmed prompt matches a form exactly, and refuses it in a session started by an agent, in a print or SDK session, or when the prompt carries a relay marker.
- Owner ops refuse agent markers and, for terminal acts, require a TTY. The policy denies every owner command to agents (R-OWN-01) and denies agents launching Claude sessions (R-CLAUDE-01).
- The engine itself is not an agent and cannot make owner acts. Its start and stop operations are refused under its own `CASTER_ENGINE` marker.
- `caster owner state` shows the hold, open questions and gates waiting for sign-off; the app's Needs you screen shows the same and offers their actions.
- No MCP tool acts for the owner, and tools never send the owner anything by themselves (R-SEND-01).

## What it costs when skipped

In the origin project ([case study](case-study.md)) the owner had to correct how a pause was read: nothing new starts until the owner says go, even on a new day. A rule kept in conversation is lost with the session; a hold recorded in the ledger is not. Owner authority also cannot rest on model text: the app, terminal and typed-prompt provenance keep that authority with the human.
