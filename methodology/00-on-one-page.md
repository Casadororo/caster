# 00. The method on one page

**Principle.** A small team of AI agents can build a real project in parallel when every hand-off is a file, every gate is a command, and every decision that matters belongs to one human owner. caster is that method, plus the tools that make it executable and enforce it.

## Rule

The whole method, in the order work flows:

1. **The owner decides.** Scope, gates, sign-offs, answers, hold and go belong to a human, and nothing else needs the owner's time ([10](10-owner.md)).
2. **The engine runs the loop.** A caster process reads `next`, does mechanical work itself and starts a short `claude -p` step only when the work needs reasoning ([02](02-roles.md), [11](11-economy.md)).
3. **Work is cut into slices.** A slice is 3 to 4 hours of agent work with one goal and a numeric acceptance, keyed by an ID ([03](03-slices-and-ids.md)).
4. **Every slice has a committed brief** of 400 words or fewer, with executable acceptance lines ([04](04-briefs.md)).
5. **A lane builds one slice** in its own git worktree, commits through the gate and ends with a report of ten lines or fewer ([05](05-lanes.md)).
6. **The commit is the verify; the merge is the authoritative gate** ([06](06-gates.md)).
7. **A blind reviewer checks claims, not opinions** ([07](07-blind-review.md)).
8. **Every finding gets a decision**: fix, no change, or later, with a reason ([08](08-decisions.md)).
9. **The engine integrates one slice at a time** into one integration branch, with a fix step in the lane when needed, and `caster push` is the only route to the remote ([09](09-merge-and-push.md)).
10. **The budget sets the pace**: how many agent steps run, on which model, and when to slow down ([11](11-economy.md)).
11. **Cuts are recovered from evidence**, not from anyone's memory ([12](12-resilience.md)).
12. **Every rule is machine-checked**: it names its enforcement, its strength and the tests that prove it ([14](14-safety.md)).
13. **The machine is part of the process** ([15](15-machine-hygiene.md)), **the process is measured** ([16](16-measurement.md)), and **adoption is reversible** ([17](17-adoption.md)).
14. **A front with its own taste has a specialist, and its work is proven, not claimed**: charters, an exam the lane cannot lower, receipts, a ratchet and leases ([18](18-specialists.md)).

## How caster enforces it

- State is derived from evidence: commit subjects and trailers, the append-only ledger, and review records. `caster status --card` prints the whole project in 1,500 characters or fewer, and `caster slice explain <ID>` prints the evidence behind one slice's stage.
- `caster next` ranks what to do and gives each action a ready `do` payload. The engine validates and applies an agent's structured output through the same operations the CLI uses.
- The rules live in `methodology/rules.toml`, one row per rule ID, with strength, roles, mechanism and tests. Hooks, git hooks and CLI refusals enforce them; `caster doctor --rules` shows which are live in a project.
- Owner acts carry provenance (R-OWN-02), agents cannot run owner commands (R-OWN-01), only `caster push` reaches the remote (R-GIT-01), and the merge re-runs the gate under the trusted config (R-GATE-01, R-CFG-01).

## What it costs when skipped

Each chapter ends with what its rule cost when it was missing. In the origin project ([case study](case-study.md)) one coordinating Claude session took about two thirds of all Claude spend, its transcript grew past 300 MB across more than 200 subagents, a message to a workflow agent forked a second live copy into the same worktree, and the owner had to correct how a pause was read: nothing new starts until go, even on a new day. Each of those became a rule with a mechanism behind it. The engine removes the token cost of the mechanical loop itself.
