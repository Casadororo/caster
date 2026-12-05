# 04. Briefs

**Principle.** A lane knows only what its brief tells it. A brief that is short, exact and committed turns a slice into a contract that a fresh agent can execute and a reviewer can check, without anyone repeating context in chat.

## Rule

- **One brief per slice**, at `docs/process/briefs/<ID>.md`, returned by `caster:brief-writer` and written by the engine.
- **The sections are fixed**: Goal, Inputs (exact pointers: grep targets, `path:line` ranges, commits to show), Behaviours, Code map (`path:line` and what is there), Acceptance, Out of scope, Coordination, Stop rule, Effort. The header comment sets `mode=FULL` or `mode=SPIKE`, the executor and the effort.
- **400 words of prose or fewer.** Fenced blocks do not count.
- **The acceptance block is executable**:

  ````markdown
  ```acceptance
  run: cargo test -p parser
  entry: tests/cli.rs::parses_through_main
  bar: p95_ms <= 50
  ```
  ````

  `run:` lines run; `entry:` names at least one test that goes through the real entry point; `bar:` lines are numeric claims the reviewer checks. In a project with specialists, a `proof: <item> [scene=<scene>]` line names an exam item the engine runs on the work; `brief new` writes one for each item the slice's class requires.
- **`run:` lines are untrusted input.** They may not use the network, `git push`, `git config` or a credential path.
- **A brief counts only once committed** on the integration branch. An edited copy in a lane's worktree is ignored by everything that matters.
- **`touches:`** in Coordination lists the paths the slice expects to change, so two lanes never build into the same files.

## How caster enforces it

- `caster brief new <ID> --mode full` writes the skeleton from the template. The brief step returns the complete text as structured output; the engine writes it, runs `caster brief lint <ID>` and commits with `caster brief commit <ID> -m SUMMARY`. Malformed output or lint findings go back to the same agent once.
- Lint rules BR001 to BR011 and PLACEHOLDER cover missing sections, length, acceptance, entry points, code maps, IDs, unsafe commands, the exam items of `proof:` lines and skeleton text.
- `caster lane plan` refuses a brief that is not committed there (`BRIEF_UNCOMMITTED`) or does not lint clean.
- `caster accept <ID>` and `caster merge finish <ID>` read the brief from the integration branch, never from the lane, and pass every `run:` line through BR009 and the merge policy before spawning it (R-ACC-01). A denied line fails with `POLICY_DENIED` and nothing runs. They never run a `proof:` line: only the engine runs exam items.
- Every brief write passes the secret lint (R-SECRET-01).
- `caster brief show <ID> --section Acceptance` prints one section, so nobody reads a whole brief to find one line.
- `caster lane plan` warns `W_OVERLAP` when `touches` overlap a running lane's, and `caster next` never proposes such a launch.

## What it costs when skipped

Without an entry-point test, a lane can report green on unit tests while the feature is unreachable from the real program: the untested hand-off that P2 ([01](01-principles.md)) names. Without a committed brief, the merge cannot know which acceptance to re-run, and a lane could edit the lines that judge it. The engine's brief step keeps writing and linting mechanical while the wording remains agent work.
