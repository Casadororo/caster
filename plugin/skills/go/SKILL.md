---
name: go
description: Owner act - lifts the hold on the caster project. Typed by the owner only; the prompt hook records the act before this skill runs. Not for agents, and not for launching or approving a single slice.
disable-model-invocation: true
---
When not to use: by any agent or on anyone's behalf; only the owner types this, and the hook alone records it.

Acknowledge in one line, in the owner's language, and do nothing else. The UserPromptSubmit hook has already
recorded the go, or refused it, and the session context says which. The orchestrator's loop picks up from
`next`.
