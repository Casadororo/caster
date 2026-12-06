# 14. Safety

**Principle.** A rule is only as strong as the mechanism behind it, so every rule states that mechanism and how hard it is. Readers, agents and reviewers can then trust exactly what is enforced, and no more.

## Rule

- One ID is one rule. Groups such as git, owner or lane are tags, never IDs.
- Every rule has a **strength**: `hard` is a mechanism outside the agent's reach (a merge refusal, a git hook, the remote); `soft` is a Claude Code hook, which depends on hooks firing; `discipline` is prose only.
- Every enforced rule names its tests, and a rule without a passing test is not enforced.

## How caster enforces it

`methodology/rules.toml` is the single source. For each rule it holds the text, the reason, the strength, the roles it applies to, the audience, the mechanisms (`hook:`, `cli:`, `git:`, `xtask:`) and the test names. From it:

- `cargo run -p xtask -- rules` regenerates the table below, and fails when an enforced rule has no matching test, a chapter cites an unknown rule, or a policy rule ID is missing;
- `caster init` writes the agent rule blocks: rules for all agents into `AGENTS.md`, rules that only make sense to Claude Code agents into `CLAUDE.md`;
- `caster doctor --rules` shows which rules are live in a project, with their strength.

The full matrix of mechanisms and tests is on the security page. The table is generated; edit `rules.toml`, not the table.

<!-- >>> caster rules-table -->
| ID | Strength | Rule |
|---|---|---|
| R-SEND-01 | hard | Tools never initiate contact: no messages, notifications, keypresses or Enter. MCP is pull-only, and hooks answer only their own session's events. |
| R-CRED-01 | hard | Credentials go only to their vendor's pinned https host. They are never logged, printed, cached or stored, and redirects are never followed. |
| R-SECRET-01 | hard | Never write a secret into a committed file or the ops dir. Every free-text write passes the secret lint first and is refused on a hit. |
| R-LOC-01 | hard | Tools that read Claude Code data are global binaries outside project repositories. A project receives only plain files and POSIX git hooks. |
| R-CFG-01 | soft | Enforcement reads only the trusted config: the main root's caster.toml, or the integration branch's for merges. A known project with a missing or invalid config runs the universal rules. |
| R-GIT-01 | soft | Never run a raw git push. Only `caster push` reaches the remote: the private origin, the integration branch, a fast-forward, a gate pass, never forced. |
| R-GIT-02 | soft | Never skip git hooks or swap the hooks dir: no --no-verify or -n, no core.hooksPath override, no variables that disable hooks. |
| R-GIT-03 | soft | Never rewrite history on a protected branch: no hard reset, rebase, amend or filter there, and no forced delete or move of one. Never write a replace ref, on any branch. |
| R-GIT-04 | soft | Subagents stay on their own branch and leave git config alone: no checkout of a protected branch, no worktree add or remove, no git config writes. |
| R-GATE-01 | hard | Every commit runs the verify gate through the pre-commit hook. The merge re-runs gate and acceptance with the integration branch's config, and that run is the authority. |
| R-ACC-01 | hard | Acceptance commands come from the brief committed on the integration branch, pass lint rule BR009, and pass the merge policy check before they run. |
| R-OWN-01 | soft | Agents never run owner commands: hold, go, signoff, ask answer, allow-protected, attest-private, request, cancel, charter open, specialist hire, baseline accept, machine, decision add with free text, or the retired up (an older binary may still have it). Nor do they launch the desktop app (caster app or caster-app), directly or through Start-Process, start, explorer.exe, rundll32, a PowerShell command or a script file that names it; a script file the check cannot read in full as UTF-8 text is refused too. |
| R-OWN-02 | soft | An owner act exists only with provenance: the owner's typed prompt, a TTY, or a click the owner confirmed in the desktop app. |
| R-CLAUDE-01 | soft | Agents never start, attach to or resume Claude Code sessions: no print, background, attach, resume, continue or respawn modes. Nor do they run caster's hook entry (caster hook) by hand, which only Claude Code runs. |
| R-CTX-01 | soft | The owner's interactive context stays small: it reads the status card and next, never diffs, logs or long files, and sends reading to the digest agent. |
| R-LANE-01 | soft | Subagents never run background commands. Every command runs in the foreground with a timeout of 600000 ms or less. |
| R-LANE-02 | soft | Lanes never edit STATUS or DECISIONS, record reviews, decide findings nor run a merge. The engine's merge writes STATUS, only owner decisions reach DECISIONS, the engine records its steps' reviews and decisions, and no engine step role stages, finishes or aborts a merge. |
| R-LANE-03 | soft | Every lane ends with a parseable report of at most report_max_lines Key: value lines (Slice, Commit, Accepted, Changed, Numbers, Deviations, Open, Gate). |
| R-LANE-04 | hard | Lanes and fixers never change protected paths; the one exception is the charter step of R-SPEC-02, in the hooks. A commit that touches a protected path is refused at merge unless the owner allows that slice and those paths, and a specialist's canon and exam and the instruments also need R-SPEC-01's charter slice. |
| R-PATH-01 | soft | Nobody reads credential paths, no agent reads the engine's step tokens in the ops dir, and nobody writes the ops dir or the git-common caster dir except through caster itself. |
| R-PATH-02 | soft | Lanes and fixers write only inside their own worktree, and the brief writer only under the briefs dir. |
| R-PATH-03 | soft | Merge work writes only inside the integration worktree. |
| R-REV-01 | soft | Reviewers and digests only read: git read verbs, read-only utilities, read-only caster ops and the configured test commands, with redirections only into build/<ID>/. |
| R-REV-02 | soft | A review never sees other reviews or decisions: the reviews dir, DECISIONS and the ops dir are unreadable to reviewers and digests. |
| R-REV-03 | soft | A reviewer's prompt is exactly a review packet recorded by caster review packet: claims only, no opinions. |
| R-WF-01 | soft | SendMessage goes only to recorded Agent lanes and known sessions. Workflow lanes resume with resumeFromRunId; lost lanes are relaunched. |
| R-WF-02 | hard | Workflows never commit, push or send messages. Commits happen between workflow parts, through the engine or the owner's session. |
| R-SCOPE-01 | hard | Project process facts live in caster.toml and machine facts in the user config. A key in the wrong file fails with CONFIG_SCOPE. |
| R-SPEC-01 | hard | A specialist's canon and exam, and the instrument paths, change only in that owner's charter S slice opened by an owner act, and merge only with the owner's Allow for those paths at that commit. |
| R-SPEC-02 | soft | In the hooks, only the lane and fixer registered for a charter S step write their own specialist's canon and exam. |
| R-SPEC-03 | hard | A slice merges only with a passing receipt for its would-be merge result: every required and affected item, run by the engine from the integration head. |
| R-SPEC-04 | soft | Engine-authored contract and prompt text carries no display name. |
| R-SPEC-05 | soft | A paused or held specialist starts nothing. |
| R-PROOF-01 | hard | An exam change never weakens the exam; loosening needs an Allow naming the item, the field and the value. |
| R-PROOF-02 | hard | Every file an item runs or reads is protected and outside the measured specialist's owned paths, or is a hand-off read at the integration head. |
| R-PROJ-* | soft | Project rules from [policy] deny_bash deny the commands the project names, unless the rule's unless pattern matches. |
<!-- <<< caster rules-table -->

## What it costs when skipped

A soft rule fails silently when hooks do not fire, so each one has a hard backstop: the git hooks, the merge gate, the push checks or the remote. The origin project's guard ([case study](case-study.md)) stripped quotes instead of parsing commands; caster's guard parses, and the merge re-checks what any hook could have missed.
