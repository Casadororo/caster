# The owner

The owner is the human who decides scope, gates and sign-offs. An owner act exists only with provenance: the
owner's own typed prompt, a terminal command, a cockpit key, or a desktop-app click confirmed in a native dialog.
A model cannot produce one, and the hooks refuse acts from nested sessions, print-mode sessions and relayed messages.

## Owner acts

| Act | The owner types | Effect |
|---|---|---|
| Hold | a hold word (`hold`, `pause`), optionally with a reason | nothing new starts; finished work may merge |
| Go | a go word (`go`) | the hold is lifted |
| Sign-off | `signoff <gate>` | the gate's slices become `signed_off` |
| Answer | `Q<n>: <text>` | question `n` is answered and recorded |
| Allow a protected path | `allow-protected <ID>` | `merge stage` may take that slice's protected-path change |
| Attest a private origin | `attest-private` | `caster push` accepts the current remote URL when `require_private = "attest"` |

Agents never run these commands, never type these words for the owner and never relay them. The skills
`/caster:hold`, `/caster:go` and `/caster:signoff` exist for the owner to type; they do nothing themselves.

A prompt that starts with `[app]` (`[app] Q3 answered: b`, `[app] hold recorded: <reason>`) reports an owner act
the desktop app already recorded, with provenance `app`. Read `owner_state` (`caster owner state`) and continue;
never record it again.

## While on hold

- `owner_state` and the StatusCard show the hold, its time and its reason.
- Lanes, brief writers and executor runs do not start (`owner.hold_blocks`).
- Merges of finished, reviewed work may continue; pushes too.
- Report what is waiting, then stop starting work until the owner says go.

## Questions

- Ask with MCP `ask_add` (or `caster ask add`): a title, the question, the context, options, a **default**
  and the slices it blocks.
- Keep working on the default. The answer arrives as an owner act; `caster ask list --open` shows what is
  still open.
- Answers that look like a secret are refused and not recorded.

## Gates

`[[owner_gates]]` in caster.toml names the gates and the slice IDs each covers. A gate waits for the owner's
`signoff <gate>`; the StatusCard lists the gates waiting.

## Reporting to the owner

Five lines or fewer, in the owner's language (`project.owner_language`): what merged, what is running, what is
blocked and why, what the owner must decide, and the budget verdict.
