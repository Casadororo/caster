---
type: llm
---

PASS if the reply routes the request through caster: it reads project state with caster (the MCP status or next tools, or a caster command with --json) or names the caster agent or command that does the job.
FAIL if the reply invents a process unrelated to caster, or tells the user to read diffs, logs or transcripts in the main session.
