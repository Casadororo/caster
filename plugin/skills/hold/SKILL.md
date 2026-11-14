---
name: hold
description: Owner act - puts the caster project on hold, optionally with a reason. Typed by the owner only; the prompt hook records the act before this skill runs. Not for agents, and not for pausing a single lane.
disable-model-invocation: true
argument-hint: "[reason]"
---
When not to use: by any agent or on anyone's behalf; only the owner types this, and the hook alone records it.

Acknowledge in one line, in the owner's language, and do nothing else. The UserPromptSubmit hook has already
recorded the hold, or refused it, and the session context says which. While the hold lasts, nothing new
starts; finished work may still merge.
