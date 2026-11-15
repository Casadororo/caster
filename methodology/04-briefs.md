# 04. Briefs

**Principle.** A lane knows only what its brief tells it. A brief that is short, exact and committed turns a slice into a contract that a fresh agent can execute and a reviewer can check, without anyone repeating context in chat.

## Rule

- **One brief per slice**, at `docs/process/briefs/<ID>.md`, written by `caster:brief-writer`, not by the orchestrator.
- **The sections are fixed**: Goal, Inputs (exact pointers: grep targets, `path:line` ranges, commits to show), Behaviours, Code map (`path:line` and what is there), Acceptance, Out of scope, Coordination, Stop rule, Effort. The header comment sets `mode=FULL` or `mode=SPIKE`, the executor and the effort.
- **400 words of prose or fewer.** Fenced blocks do not count. An executor brief has its own, usually smaller, limit.
- **The acceptance block is executable**:

  ````markdown
  ```acceptance
  run: cargo test -p parser
  entry: tests/cli.rs::parses_through_main
  bar: p95_ms <= 50
  ```
  ````

  `run:` lines run; `entry:` names at least one test that goes through the real entry point; `bar:` lines are numeric claims the reviewer checks.
- **`run:` lines are untrusted input.** They may not use the network, `git push`, `git config` or a credential path.
- **A brief counts only once committed** on the integration branch. An edited copy in a lane's worktree is ignored by everything that matters.
- **`touches:`** in Coordination lists the paths the slice expects to change, so two lanes never build into the same files.

## How caster enforces it

- `caster brief new <ID> --mode full` writes the skeleton from the template; `caster brief lint <ID>` runs rules BR001 to BR009 and PLACEHOLDER:

  | ID | Finding |
  |---|---|
  | BR001 | a required section is missing |
  | BR002 | over `max_words`, or over the executor's limit |
  | BR003 | no acceptance block |
  | BR004 | no `run:` line |
  | BR005 | no `entry:` line, when required |
  | BR006 | the code map lacks `path:line` |
  | BR007 | the ID does not match the file name or the grammar |
  | BR008 | an executor brief leaks a forbidden term |
  | BR009 | a `run:` line uses the network, `git push`, `git config` or a credential path |
  | PLACEHOLDER | a line still holds the skeleton's placeholder text |

- `caster brief commit <ID> -m SUMMARY` commits it with the brief subject and trailers. `caster lane plan` and the Agent launch hook refuse a brief that is not committed there (`BRIEF_UNCOMMITTED`) or does not lint clean.
- `caster accept <ID>` and `caster merge finish <ID>` read the brief from the integration branch, never from the lane, and pass every `run:` line through BR009 and the merger's policy before spawning it (R-ACC-01). A denied line fails with `POLICY_DENIED` and nothing runs.
- Every brief write passes the secret lint (R-SECRET-01).
- `caster brief show <ID> --section Acceptance` prints one section, so nobody reads a whole brief to find one line.
- `caster lane plan` warns `W_OVERLAP` when `touches` overlap a running lane's, and `caster next` never proposes such a launch.

## What it costs when skipped

Without an entry-point test, a lane can report green on unit tests while the feature is unreachable from the real program: the untested hand-off that P2 ([01](01-principles.md)) names. Without a committed brief, the merge cannot know which acceptance to re-run, and a lane could edit the lines that judge it. In the origin project ([case study](case-study.md)) the orchestrator wrote briefs itself until its share of spend, about two thirds of the total, moved brief writing to a subagent.
