# Commands

Every command takes `--json` and prints one envelope; `--plan` previews any command that writes. Effects:
R read, O ops dir, P repository, M machine, Rm remote, W owner only. MCP names are in parentheses; `doctor`,
`merge_plan` and `runs` are served only with `caster mcp serve --families ...,admin`.

## State (R)

| Command | Use |
|---|---|
| `caster status --card` (`status`) | the StatusCard |
| `caster next` (`next`) | ranked actions with `do` payloads |
| `caster slice list` (`slices`), `slice show` / `explain <ID>` (`slice`) | slices, stages, evidence |
| `caster budget` (`budget`), `caster quota` (`quota`) | verdict, quota readings |
| `caster recover` (`recover`) | actions after a cut |
| `caster owner state` (`owner_state`), `caster ask list` (`questions`) | hold, gates, open questions |
| `caster doctor` (`doctor`) | health checks with fixes |

## Flow

| Command | E | Use |
|---|---|---|
| `caster slice new <ID>` | P | plan a slice |
| `caster brief new <ID>` / `lint` (`brief_lint`) / `show` / `commit <ID>... -m` | P/R | briefs |
| `caster lane plan <ID>` (`lane_plan`) | R | the lane prompt and base; refuses an uncommitted brief |
| `caster lane setup --id <ID>` / `lane commit <ID> -m` | P | the lane's first command; its commit |
| `caster lane show <ID>` (`lane_report`), `lane list`, `lane clean --merged` | R/P | reports, worktrees |
| `caster gate run [--detach]`, `gate wait --timeout 540`, `gate last` (`gate_last`) | O/R | the gate |
| `caster review packet <ID>` (`review_packet`) | O | the reviewer's prompt, recorded |
| `caster review decide <ID> <N> fix\|no-change\|later` (`decide`) | O | one decision per finding |
| `caster review show <ID> --digest` (`review_digest`), `review check` | R | review state |
| `caster merge plan` (`merge_plan`), `merge stage` / `finish` / `abort <ID>` | R/P | merges |
| `caster push` | Rm | the only route to the remote |
| `caster ask add` (`ask_add`), `caster queue note` (`queue_note`) | O | questions, notes |
| `caster run <ID> --executor <name>` | O | an executor run, started in the background |
| `caster executor fetch <name> <ID>`, `executor runs` (`runs`) | P/R | executor results |
| `caster workflow render lanes\|review-fix --ids <ID>...` | R | Workflow scripts with the hold preamble |
| `caster measure cost\|timeline\|context\|forks` (`cost`) | R | measurements |

## Owner only (W)

`caster hold`, `go`, `signoff <gate>`, `ask answer`, `allow-protected <ID>`, `attest-private`, `up`,
`decision add <text>`. Agents never run them; the hooks deny them.

## Refusals worth knowing

| Code | Means | Do |
|---|---|---|
| `HOLD_ACTIVE` | the owner put the project on hold | merge finished work; start nothing |
| `BRIEF_UNCOMMITTED` | the brief is not on the integration branch | `caster brief commit` |
| `REVIEW_STALE`, `REVIEW_UNDECIDED` | the review does not cover the lane head, or a finding lacks a decision | review again, or decide |
| `PROTECTED_PATH_TOUCHED` | the lane changed a protected path | ask the owner for `allow-protected <ID>` |
| `GATE_RUNNING` | a detached gate is running | `caster gate wait --timeout 540` |
| `NOT_PRIVATE`, `PUSH_REMOTE`, `NOT_FAST_FORWARD` | the push checks failed | report; never work around them |
| `RUN_ACTIVE` | an executor run already holds the slice's lock | wait for its completion notice |
| `REPORT_INVALID` | a lane report does not parse | fix the report to the lane report format and send it again |
