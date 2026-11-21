# 10. The owner

**Principle.** The owner is the only source of authority in the team, and the owner's time is the scarcest resource. Agents prepare decisions with defaults; the owner takes them with a few typed words, and nothing an agent writes can pass for one.

## Rule

- **The owner decides** scope, owner gates, sign-offs, answers to questions, holds and goes. Everything else is delegated.
- **Owner acts are short typed forms**, entered by the owner into the orchestrator's session:
  - a go word (English: `go`);
  - a hold word with an optional reason (English: `hold`, `pause`);
  - `signoff <gate>`;
  - `allow-protected <ID>`;
  - `attest-private`;
  - an answer, `Q<n>: <text>`.
  The same acts exist as terminal commands (`caster hold`, `caster go`, `caster signoff <GATE>`, `caster allow-protected <ID> --path GLOB`, `caster attest-private --remote R`, `caster ask answer <N> <TEXT>`) and as confirmed actions in the desktop app.
- **A hold lasts until go.** While on hold nothing new starts: no lane, no brief-writer, no executor run (`[owner] hold_blocks`). Finished work may still merge. A new day, a new session or a resumed cut is not a go.
- **Owner gates are named and declared**: `[[owner_gates]]` in `caster.toml` lists each gate and the ID globs it covers. A slice is signed off only by the owner's `signoff <gate>`.
- **The orchestrator starts only by the owner's hand**: `caster up` in the owner's terminal, or `/caster:orchestrate` typed by the owner.
- **The orchestrator reports in five lines**, in the owner's language, and asks through questions with defaults ([08](08-decisions.md)).

## How caster enforces it

- An owner act exists only as an `owner.act` ledger line with a provenance: `user_prompt` (the UserPromptSubmit hook), `tty` (a terminal command) or `app` (a confirmed desktop-app action) (R-OWN-02).
- The prompt hook accepts an act only when the trimmed prompt matches a form exactly, and refuses it in a session started by an agent (the agent-shell marker), in a print or SDK session, or when the prompt carries a relay marker of a forwarded message.
- Agents cannot reach a terminal; SessionStart marks every agent Bash command with the agent-shell variable; the policy denies agent launches of `claude` in print, background, attach or resume modes (R-CLAUDE-01) and every owner command (R-OWN-01). Owner ops refuse to run under agent markers or without a TTY.
- `caster up` writes a one-time token that expires after 10 minutes and starts the orchestrator as a background session; the session is registered as orchestrator only when it presents that token, which is consumed on first use.
- The Agent launch hook and `caster run` refuse new work during a hold (`HOLD_ACTIVE`); SessionStart and every owner prompt state the active hold as a fact.
- `caster owner state` shows the hold, open questions and gates waiting for sign-off; the app's "Needs you" screen shows the same.
- No MCP tool acts for the owner, and tools never send the owner anything by themselves (R-SEND-01).

## What it costs when skipped

In the origin project ([case study](case-study.md)) the owner had to correct how a pause was read: nothing new starts until the owner says go, even on a new day. A rule kept in conversation is lost with the session; a hold recorded in the ledger is not. The milestone target was also redefined during the project, the second time with an explicit "no extra scope", which is why gates and their coverage live in config rather than in chat. An owner act that an agent could produce would make every such gate as weak as the weakest prompt.
