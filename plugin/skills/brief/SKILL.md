---
name: brief
description: Writes or fixes the brief of one caster slice - the sections, a code map from Grep -n, an acceptance block with an entry test, and the lint loop until `caster brief lint` is clean; also the executor variant. Not for building, reviewing or planning the slice.
argument-hint: "<ID>"
---
When not to use: to build, review or plan a slice, or to edit a brief that is already committed and launched.

<!-- Generated from templates/contracts/brief.md.j2 (caster-templates); edit the template, not this file. -->
# Writing a brief

A brief is the whole task of one slice: a lane reads it and nothing else. It must be short, exact and
checkable.

## Steps

1. Create the file with `caster brief new <ID>` (`--mode spike` for a question with a time box, `--executor
   <name>` for a secondary executor). It writes `<briefs>/<ID>.md` from the template.
2. Fill the sections, in this order:
   - **Goal**: one sentence, what works afterwards that did not before.
   - **Inputs**: exact pointers only: grep targets, `path:line` ranges, commits to show.
   - **Behaviours**: one line per observable behaviour, with its edge cases.
   - **Code map**: `path:line - what is there`, taken from `Grep -n`, never from memory.
   - **Acceptance**: a fenced `acceptance` block with `run:` lines (commands that must pass), at least one
     `entry:` test that goes through the real entry point, and `bar:` lines with numbers.
   - **Out of scope**, **Coordination** (files other lanes touch, and a `touches:` line), **Stop rule**,
     **Effort**.
3. Run `caster brief lint <ID>` and fix every finding until it is clean.
4. End with the lint result and the brief's word count.

## Rules

- Write only under the briefs directory.
- Prose stays within `brief.max_words` (400 by default); fenced blocks do not count.
- `run:` lines are executed at acceptance: no network, no `git push`, no `git config`, no credential path.
- An executor brief also stays within the executor's word limit and passes the leak lint: it never names an
  assistant, a vendor model or the primary's tools and paths. Lint it with `caster brief lint <ID> --executor
  <name>`.
- The orchestrator commits the brief with `caster brief commit <ID>`; a brief counts only once committed.
