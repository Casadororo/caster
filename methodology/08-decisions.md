# 08. Decisions

**Principle.** A finding is not acted on until someone decides it, and a question to the owner never stops the work. Every decision is written once, with its reason and its source, and never rewritten.

## Rule

- **Every review finding gets a decision** before the slice merges: `fix`, `no-change` or `later`, each with a reason. The orchestrator decides; the merger or a fixer applies the `fix` items.
- **A fix is verified before it is applied.** The fixer checks each claim against the code first and reports a rejected claim with its evidence.
- **`later` items are kept**, in the queue or the changelog's known gaps, not dropped.
- **Questions for the owner carry a default.** The orchestrator asks with context, options and a default, and keeps working on the default until the owner answers. Questions are grouped by what they block.
- **Only the owner answers.** An answer is an owner act ([10](10-owner.md)): the owner types `Q<n>: <answer>` into the orchestrator's session, or runs `caster ask answer <N> <TEXT>` in a terminal.
- **DECISIONS is append-only.** Owner decisions are appended with their date, question, choice, source and the slices they affect. An entry is never edited; a change of mind is a new entry.
- **Notes that need no decision** go to the dated queue (`caster queue note`), not into chat.

## How caster enforces it

- `caster review decide <ID> <N> fix --reason "<why>"` records a decision (also `no-change` and `later`). `caster review check <ID>` exits 10 while any finding is undecided, and `caster merge finish` refuses with `REVIEW_UNDECIDED`.
- `caster ask add --title T --question Q --context C --option a=TEXT --option b=TEXT --default a --blocks ID` adds a question to the questions file in the owner's language; `caster ask list --open` lists open ones; `caster ask board --html OUT` renders a board for the owner.
- An owner answer typed as `Q<n>: <text>` is recognised by the UserPromptSubmit hook only under the owner-prompt conditions, and recorded with its provenance (R-OWN-02). Agents cannot run `caster ask answer` (R-OWN-01).
- `caster decision add --from-question N` turns an answered question into a DECISIONS entry; `caster decision add "<text>"` with free text is an owner act. `caster decision list` reads them.
- Doctor check `DEC001` verifies in history that DECISIONS was only ever appended to.
- Lanes cannot edit STATUS or DECISIONS (R-LANE-02).
- Every answer, decision and queue note passes the secret lint first (R-SECRET-01); a hit refuses the write and names only the pattern class.

## What it costs when skipped

An undecided finding merged by default is a decision nobody took. A `fix` applied without checking the claim imports the reviewer's mistakes. A question without a default stalls every lane behind it until the owner happens to look. The origin project ([case study](case-study.md)) kept its owner questions in one file, each with a default, and its owner answered in a language other than English. caster keeps that layout, with locale presets for the markers.
