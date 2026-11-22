# 08. Decisions

**Principle.** A finding is not acted on until a decide step records a choice, and a question to the owner need not stop unrelated work. Every decision is written once, with its reason and its source, and never rewritten.

## Rule

- **Every review finding gets a decision** before the slice merges: `fix`, `no-change` or `later`, each with a reason. The engine's read-only `caster:decider` step returns one decision per open finding; the engine records them. A MUST finding must be `fix`.
- **A fix is verified before it is applied.** The fixer checks each claim against the code first and reports a rejected claim with its evidence.
- **`later` items are kept**, in the queue or the changelog's known gaps, not dropped.
- **Questions for the owner carry a default.** An engine step or the owner's session asks with context, options and a default, and keeps working on the default until the owner answers. Questions are grouped by what they block.
- **Only the owner answers.** An answer is an owner act ([10](10-owner.md)): the owner answers in the app, runs `caster ask answer <N> <TEXT>` in a terminal, or types `Q<n>: <answer>` into the owner's own interactive session.
- **A waiting step resumes with its answers.** When every question it waits on is answered, the engine resumes its session. **Send answers** (`caster ask release`) resumes it immediately; unanswered questions take their defaults.
- **DECISIONS is append-only.** Owner decisions are appended with their date, question, choice, source and the slices they affect. An entry is never edited; a change of mind is a new entry.
- **Notes that need no decision** go to the dated queue (`caster queue note`), not into chat.

## How caster enforces it

- The decide step runs read-only in the lane worktree and pins the review's commit. Its structured output must cover every open finding exactly once, with no secret-like text. `caster review decide <ID> <N> fix --reason "<why>"` records each decision (also `no-change` and `later`).
- `caster review check <ID>` exits 10 while any finding is undecided, and `caster merge finish` refuses with `REVIEW_UNDECIDED`.
- `caster ask add --title T --question Q --context C --option a=TEXT --option b=TEXT --default a --blocks ID` adds a question. An MCP question from a running engine step records that step from its registration, never from model text or an argument.
- A step that cannot continue ends with `Status: waiting on Q<n>` and becomes `waiting_owner`; at most three waiting turns are allowed. Its blocked slices do not launch, while unrelated work continues.
- An owner answer is recorded with provenance (R-OWN-02). Agents cannot run `caster ask answer` or `ask release` (R-OWN-01).
- `caster decision add --from-question N` turns an answered question into a DECISIONS entry; `caster decision list` reads them. Doctor `DEC001` checks that DECISIONS was only appended to.
- Every answer, decision and queue note passes the secret lint first (R-SECRET-01).

## What it costs when skipped

An undecided finding merged by default is a decision nobody took. A `fix` applied without checking the claim imports the reviewer's mistakes. A question without a default stalls work behind it until the owner happens to look. Typed decide steps and recorded owner answers make both paths explicit without paying for a standing session to relay them.
