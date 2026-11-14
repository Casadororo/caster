---
name: signoff
description: Owner act - signs off an owner gate of the caster project, which marks the slices it covers as signed off. Typed by the owner only; the prompt hook records the act before this skill runs. Not for agents, reviews or merges.
disable-model-invocation: true
argument-hint: "<gate>"
---
When not to use: by any agent or on anyone's behalf; only the owner types this, and the hook alone records it.

Acknowledge in one line, in the owner's language, naming the gate, and do nothing else. The UserPromptSubmit
hook has already recorded the sign-off, or refused it, and the session context says which.
