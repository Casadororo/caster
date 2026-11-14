# Security policy

caster runs AI agents with write access to a repository, next to the owner's credentials. Its security model, trust boundaries and known limits are documented in [docs/src/security.md](docs/src/security.md); read that first to tell a vulnerability from a documented limit.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x | yes |

Only the latest release receives fixes.

## Reporting a vulnerability

The repository is private. Report a vulnerability through GitHub's private vulnerability reporting on the repository (**Security → Report a vulnerability**), or, if that is not available to you, by a direct message to the repository owner. Do not open a public issue, and do not include a working credential in the report.

Please include:

- the caster version (`caster version --json`) and your OS;
- the rule or boundary affected (a rule ID from [`methodology/rules.toml`](methodology/rules.toml) where one applies);
- the smallest sequence of commands or tool calls that shows it;
- what you expected and what happened.

`caster report --out FILE` writes a redacted bundle (versions, effective config with home paths replaced, the doctor report, recent ledger lines without prompt text, the hooks error log) that is safe to attach. It never contains credentials or transcripts; check it before sending anyway.

You will get an acknowledgement, an assessment of the rule or boundary involved, and a fix or a documented limit. Fixed issues are listed in [CHANGELOG.md](CHANGELOG.md).

## In scope

- An agent producing an owner act, or running an owner command (R-OWN-01, R-OWN-02).
- Work reaching the integration branch or the remote without the gate, the review decisions or `caster push` (R-GATE-01, R-GIT-01).
- A credential reaching anything other than its vendor's pinned endpoint: a log, a cache, an error message, a report, a redirect target (R-CRED-01).
- A secret written into a committed file or the ops dir (R-SECRET-01).
- A secondary executor reaching the primary, or seeing anything that names it (R-EXEC-01).
- A hard rule bypassed, or a soft rule bypassed in a way its backstop does not catch.

## Out of scope

The limits documented on the security page, unless the report shows they are worse than stated. In particular: hooks are soft by design; the executor clone's history is not scrubbed; caster is not a sandbox, a firewall or a container.
