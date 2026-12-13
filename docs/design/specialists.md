# Specialists: a team on caster

Status: proposed, 2026-11-26; made generic the same day.

This document designs specialists for caster 0.3: a mechanism any project can use. It came from a seven-way research
sweep, four competing designs scored by three judges, and five critiques of the merged result (invariants,
feasibility, owner, scenarios, simplicity). Anchors are `path:line` in caster at `4139e08`, checked against the code.

**Everything named here is an example.** The fronts (graphics, skills, design), the display names ("Blable",
"Zezinho", "Tati") and the paths come from an imagined game project, because a game has the hardest fronts to prove
(look, feel, sound). A project chooses its own specialists when it hires them; their names live in that project's
`caster.toml`, never in caster's code and never in a prompt. caster ships the mechanism only: no specialist, no
roster. caster's own development does not use it (AGENTS.md).

## The idea

**What the owner gets.** A team. The **Head**, today's development front promoted to senior, plans all work and builds
what nobody else owns. Under it work **specialists**, mid-level staff with a name the owner chose and an area. In the
example game project, Blable runs graphics, Zezinho builds skills, and Tati designs and hands its skill work to
Zezinho; a web project might hire a front for its screens and a review-only front for security. Each one first
prepares: it researches its area with sources, writes the rules it will follow for the owner to approve, builds its
pipeline, and gets an exam it cannot edit. Then the owner asks by name, and what comes back carries a proof they can
open.

**How it feels.** These are the lines the owner will see (example names and work):

- Hiring: "Blable entrou na equipe (frente: gráficos). Pesquisa hoje; as regras chegam para você aprovar (~10 min).
  Enquanto isso ele já trabalha, com selo provisório."
- Asking, in their own Claude Code session: `Zezinho, faz uma skill de chain lightning` → "Anotado para o Zezinho
  (R12). Começa em 1 min; `cancela R12` se mudou de ideia."
- The quote: "Zezinho precisa de uma spec da Tati antes. Tati escreve a spec, Zezinho faz a gema, Blable o raio, o
  Head põe um som provisório. 4 tarefas; pronto amanhã cedo."
- Delivery: "Chain lightning pronta · comprovada: DPS a +2,1% do alvo nos níveis 1, 10 e 20; nunca acerta o mesmo
  alvo duas vezes [ver captura]."
- A correction: "Isso é correção do GFX4-S9 (raio fino). Proposta: vira teste 'arco ≥ 3 px na câmera de jogo'.
  [confirmar] [é só gosto]", then "Pronto: raio fino agora reprova sozinho."
- Morning: "Ontem: Zezinho entregou 2 skills comprovadas; Blable espera você em 3 capturas (~9 min); Tati tem 1
  pergunta."

**The Head and the specialists.** Every step still runs on one of caster 0.2's confined roles. A specialist adds text
and data to those steps (its charter, its standards, the owner's notes, the checks its work must pass), never a right.
The Head is the specialist with the reserved ID `head`: it plans for everyone, owns the architecture and the measuring
instruments, and its review lenses apply to every slice.

**The lifecycle in five lines.**

1. **Hire.** The owner names an area; caster drafts the specialist; they confirm once.
2. **Prepare.** Research, rules (the owner approves), pipeline, exam (the owner approves). Work starts at once, marked
   provisional.
3. **Trial.** Real work under the new rules, compared blind against a plain lane; the owner confirms the hire.
4. **Work.** Requests by name; every merge carries a receipt; taste comes to the owner, measurable work is spot-checked.
5. **Learn.** A correction the owner confirms becomes a check every later deliverable must pass.

**What makes quality proven.** The engine, not the specialist, runs the checks: programs defined on the integration
branch, measuring the would-be merge result, writing evidence with hashes. A merge without a passing receipt is refused.
The specialist drafts its rules and exam only in slices an owner act opened, the owner approves each change bound to one
commit, and a ratchet refuses any change that weakens the exam. What a program can measure never escapes twice; what
only the owner can judge becomes a rule and an item on their checklist.

**The MVP, in three cuts.**

- **MVP-1, the team (9 items).** Specialists, per-specialist steps, names in the app, hiring, requests by name, and
  rules that change only in slices the owner opens, with their commit-bound Allow. A project can hire and work with
  specialists here; every deliverable is provisional and judged by the owner.
- **MVP-2, the proof (11 items).** Proof jobs, evidence for the reviewer, merge refusals, the ratchet, machine leases,
  baseline acceptance. Receipts read `passed` or `claimed`.
- **Cut B, oversight and learning (11 items).** Trials, certification, sampling, corrections, teach notes, hand-off
  follow-ups, the Team view, the digest. Only then can a deliverable read *comprovado*.
- Each cut is built and tested on fixture projects, cut into one-session changes when it starts (§11). Once all three
  have merged, the 0.3 acceptance runs all of 0.3 end to end on a new project made for the test (§11).

## 1. Principles and vocabulary

### 1.1 Two rules, and what they promise

- **The gate and the merge stay mechanical.** Every check that can fail a merge is a program the engine runs, defined
  on the integration branch. No model runs inside the gate or the merge (R-GATE-01, R-ACC-01).
- **A specialist never holds the pen on its judge.** It drafts its canon and exam only in charter slices an owner act
  opened; each change merges only with the owner's Allow bound to one commit; the ratchet refuses weakening; the
  evidence comes from the engine.

The run-time promise, stated exactly: the engine runs no command line a model wrote (BR011), and runs a model-written
program as a judge only after the owner allowed its exact bytes. Model-written code does run as the measured subject
(the project's build and its tests), as it already does in 0.2's gate, with the owner's user rights (§7.9).

### 1.2 The owner's words

The owner needs at most ten words, all pt-BR, all used by the app and the digest: **equipe** (the Head and the
specialists); **Head** (sênior) and **especialista** (pleno); **frente** (a specialist's area; *abrir frente* is to
hire); **regras** (the canon); **prova** (the exam); **comprovante** (the receipt: *comprovado*, *provisório*, *medido*,
*aprovado por você*, *sem comprovante*); **período de experiência**, **efetivado**, **em observação** (uncertified,
certified, after an escape); **escapou** (a defect the owner reports); **ensina** (a note the owner adds); **orçamento**
(a request's size and time).

### 1.3 Terms

caster's terms keep their meaning (README.ai.md §2). New ones:

| Term | Meaning |
|---|---|
| Specialist | An area declared in `[specialists.<id>]`: tracks, a directory, owned paths, task classes, derived state. It specializes existing role steps; it is neither a role nor a persona. |
| Display name | The owner's label in the app, CLI, questions and digest; replaced by the specialist ID before any prompt. |
| Specialist directory | `specialists/<id>/`: `canon/` (charter, standards, owner notes) and `proof/` (the exam), both protected; `playbook/` and `research/`. Data and text, never executable code. |
| Item | One check of the exam. A **producer** item runs the project (a game, an app, a simulation) and records artifacts; a **judge** item analyzes files. |
| Instrument | The program an item runs; only under `[proof] instrument_paths`, written by the Head's charter slices. |
| Class | A kind of deliverable (`graphics.vfx`) with path globs: **verifiable**, **taste** or **unjudged**. The unit of oversight. |
| Charter track | `<TRACK>0` (`GFX0`, the Head's `HQ0`). Steps `S<n>` change the directory; trials `T<n>` and controls `C<n>` never do. |
| Proof job | The one new step kind: mechanical, run by a worker process outside the tick, on the would-be merge commit. |
| Receipt | The ledger line `proof.ran` for one (lane head, integration head) pair. |
| Golden, known-bad, mutant | An artifact an item must pass; one it must fail; a known-bad a Head operator makes from a golden. |
| Ratchet | The check that an exam change never weakens the exam: static at merge, a kill table in a proof job. |

## 2. Per-project settings, with defaults

caster decides nothing about a project's team. Which specialists exist, their names, areas and order of hiring are
the project's, chosen by its owner when they hire (§6.1); a project that hires none runs as in 0.2, the Head alone.
What the owner can tune lives in the project's `caster.toml`, with these defaults:

| Setting | Where | Default |
|---|---|---|
| What always reaches the owner | `taste = true` on a class (§3.1) | the templates mark as taste every class whose quality only the owner can judge: look, feel, all audible content, layout feel, a feel spec; every other class is verifiable and spot-checked |
| Asking by name in their own Claude Code session | `[owner] vocative` | `false`; the owner turns it on once facts U1 and F-ENTRY are confirmed on that machine (§13); the terminal and the app work regardless |
| Grace before intake | `[owner] request_grace_s` | 60 seconds, so a misfire costs one `cancela` |
| Quotes that wait for the owner's go | `[owner] quote_hold_over` | above 15 tasks |
| Spot-check rate per verifiable class | `sample` on the class | set by the template per class (for example vfx 0.33, shader 0.2, pipeline 0.1); never below 0.05 |
| Observation after an escape | fixed | ten deliverables sampled at 1.0 |
| Absence | `[owner] away_after_days` | 3 |

pt-BR words for every new act, English kept, as for 0.2's acts. Asked in each hire's research slice with no default,
since money and legal are the owner's: AI-generated shipped content, purchases, paid generation. Not a setting:
instruments are protected, because the locks of §7.7 rest on it.

## 3. A specialist

### 3.1 Configuration: trusted, protected, owner-written

The example game project, with the Head and one graphics front; every value below is that project's, not caster's:

```toml
schema = 2                     # required once a table below exists: caster 0.2 refuses the file

[proof]
instrument_paths   = ["tools/proof/**", "game/testbed/**", "bench/budgets.toml"]   # Head charter only
night              = "01:00-07:00"
keep_caches        = ["game/.godot/", "obj/", "bin/"]
unmeasured         = ["assets/src/**", "refs/"]        # sparse checkout skips them in proof trees
env                = ["MSBUILDDISABLENODEREUSE=1", "UseSharedCompilation=false"]   # added to the cleared environment
fingerprint        = ["godot --version", "dotnet --version", "blender --version"]   # recorded in every receipt
evidence_cap_mb    = 64
evidence_keep_days = 90
max_jobs           = 1

[specialists.head]             # the reserved ID
name    = "Head"
slices  = ["F*", "CORE*", "H*"]  # the project's own tracks; the digit is its milestone
charter = "HQ0"
owns    = ["src/Core/Stats/**", "src/Core/Sim/**", "src/Core/Commands/**", "src/Core/Probe/**", "tools/dev/**", "schemas/**"]
lenses  = ["architecture", "budgets", "correctness", "tests"]

[specialists.graphics]
name     = "Blable"
scope    = "The game's look and its pipeline: art bible, look-dev presets, shaders and outlines, VFX, Blender pipeline."
slices   = ["GFX*"]
charter  = "GFX0"
owns     = ["game/shaders/**", "game/look/**", "game/vfx/**", "game/data/effects/**", "tools/blender/**"]
lenses   = ["look", "readability", "correctness", "tests"]
produces = [{ path = "game/look/*.tres", to = ["world"] }]

[specialists.graphics.classes]
look     = { taste = true,  paths = ["game/look/**"] }
vfx      = { sample = 0.33, paths = ["game/vfx/**", "game/data/effects/**"] }
shader   = { sample = 0.2,  paths = ["game/shaders/**"] }
pipeline = { sample = 0.1,  paths = ["tools/blender/**"] }
```

- The directory is always `specialists/<id>/`. `specialists/*/canon/**`, `specialists/*/proof/**` and
  `tools/proof/**` join caster's built-in protected defaults (`crates/caster-contracts/src/config.rs:240-251`), so
  the hooks' degraded mode, built from `ProjectConfig::default()` (`crates/caster-hooks/src/spec.rs:266-272`), still
  protects them.
- `caster.toml` is protected and read only from the trusted copy (R-CFG-01): no lane can hire, rename, unpause or
  widen a specialist, or narrow a class's paths.
- A front may own nothing (`owns = []`): its items and lens still apply through `affected_by` (§3.3), so a
  review-only front (security, accessibility) is configuration, not a caster feature.
- Retiring a specialist is `paused = true`, kept: it starts nothing, and its items keep guarding through `affected_by`.

### 3.2 Its directory

```
specialists/graphics/
  canon/     PROTECTED           charter.md, standards.md, notes.md (engine-written)
  proof/     PROTECTED, RATCHET  exam.toml, rubric.toml, mutants.toml, data/, golden/ (Git LFS), known-bad/,
                                 debt.toml (engine-written)
  playbook/                      procedures/*.md, lessons.md (cites slice IDs, never findings)
  research/                      dossier.md, with sources
```

Nothing here is executable. Instruments live only under `[proof] instrument_paths`, so a charter lane cannot write a
program the engine will run as a judge.

### 3.3 The exam

```toml
# proof/exam.toml (caster.exam/1)
[items."graphics.capture"]
kind        = "producer"
tier        = "baseline"
label       = "captura igual à de referência"          # owner-facing
instrument  = "tools/proof/capture.py"
uses        = ["tools/proof/capture.py", "tools/proof/lib/**"]   # the whole tool chain
args        = "--scene {scene} --out {out}"
scenes      = ["lookdev", "zone1"]                     # accepted values; the engine always adds the first
lease       = "display"
affected_by = ["game/**", "src/Core/**"]               # what can move its result, whoever owns it
threshold   = { flip_mean_max = { value = 0.06, direction = "lower_is_tighter", noise_floor = "GFX0-S3@3f2a91c0" } }

[items."graphics.palette"]
kind        = "judge"
tier        = "metric"
instrument  = "tools/proof/palette.py"
uses        = ["tools/proof/palette.py", "tools/proof/lib/**"]
from        = "graphics.capture"                       # analyzes that item's artifacts
inputs      = ["specialists/graphics/proof/data/palette.toml"]
args        = "--sheet {from}/sheet.png --palette {input:0}"
affected_by = ["game/**"]
threshold   = { de00_max = { value = 4.0, direction = "lower_is_tighter" } }

[classes.vfx]
required     = ["graphics.capture", "graphics.palette", "graphics.flash", "graphics.particle-budget"]
fail_to_pass = ["graphics.particle-budget"]

[regression]                   # run when a diff touches an item's affected_by but none of its classes
items      = ["graphics.capture", "graphics.palette"]
args       = { scene = ["lookdev", "zone1"] }
budget_min = 10

[nightly]                      # quiet items: the integration head at night, never per slice
items = ["graphics.frame-share"]

# proof/mutants.toml: specs the Head's operators turn into known-bad artifacts
[[mutant]]
item   = "graphics.outline"
op     = "line_erode"          # an operator under tools/proof/mutate/
params = { px = [1, 3] }       # each run draws from OS randomness and records the value
golden = "golden/g2.png"
```

The exam lint (SP10) checks at proof and at merge:

- **No severity on items.** Every required item must pass, and a failure is a MUST finding; severity stays on rubric
  items. Membership lives on the class (`required`, `fail_to_pass`).
- **Every file an item runs or reads is trusted.** `instrument` and `uses` lie under the instrument paths; `inputs`
  lie under protected paths and outside the measured specialist's `owns`; a threshold may come from a hand-off file
  through `threshold_from = { path, key }`, read at the integration head, never from the lane tree.
- **Thresholds** carry a `direction` or a band `{ min, max }`. A noise-floor threshold cites a receipt, and a noise
  floor of zero is refused: a deterministic render is not a noise model.
- **Quiet items never appear in a class's `required`**; bench, frame-time share, soak and long mix captures run in
  `[nightly]` (§8).

As built (SP10.a): the types are `caster_contracts::proof` (`caster.exam/1`, every struct `deny_unknown_fields`);
`caster_formats::exam::parse` refuses an unknown key at any level with its line, then the argument grammar: `args` is
words split on whitespace (no quoting, no shell) with the placeholders `{scene}`, `{out}`, `{from}`, `{input:N}` (within
`inputs`) and `{seed}`, `{from}` needs `from`, `label` is one visible line of at most 200 characters, and a scene or a
`[regression] args` value passes `arg_value_ok` (`[a-z0-9][a-z0-9._=-]*`); only `scene` is settable from outside.
`caster_core::proof::lint(exam, cfg, specialist)` returns every finding, EX001 to EX014 (its module's table), against
the integration head's config. Beyond the rules above: an item is named `<specialist>.<name>` (no further dot, so
`--loosen <item>.<field>` stays unambiguous) and needs a `kind` and a program `tier` (static, metric, baseline,
simulation); a path or glob spelled so that Windows could read it as another file (`\`, `:`, `.` or `..`, a trailing dot
or space, `~`, a device name) is refused (an `affected_by` glob may end in `/`, as an `owns` glob it copies may), a file
is matched with the merge's own matcher (case ignored), and a `uses` glob, which holds no `?` or class, is contained by
the `CFG033` algebra over the instrument globs it decides exactly; the instrument starts by its exact extension (`.py`
as `python -I`, `.ps1`, `.sh`, `.exe`; `caster_core::proof::runner_of`); an input or a `threshold_from` path is never
inside the measured specialist's `owns` (an overlap is enough) and is protected or inside a `produces` path another
specialist hands to it; a threshold has one metric (`result.json` has one value), finite numbers, a band with both ends;
`threshold_from` gives the value of that one metric, which keeps its `direction` and holds no value of its own; a noise
floor is `<slice>@<sha8>` (eight lower-case hex digits, a slice of the ID grammar); `from` names another item and closes
no cycle; a `fail_to_pass` item is in its class's `required`; an item with `lease = "quiet"` is in `[nightly]`, and no
quiet item is in a class or in `[regression]`. An exam class that `caster.toml` no longer has is not refused. An item
with no threshold, no scenes or no arguments is legal and not armed. The templates' instruments are
`tools/proof/<name>.py`, in the exam skeleton and in the preparation's needs.

### 3.4 Who writes what

| Path | Who may write it | Mechanism |
|---|---|---|
| `[specialists.*]`, `[proof]` | the owner | `caster.toml` is protected; R-CFG-01; schema 2 |
| `canon/**` (but `notes.md`), `proof/**` | the lane and fixer of that specialist's charter `S` slice; the owner | hook exemption (soft, §9.3); at merge, the charter check and an Allow bound to the commit (hard); the ratchet |
| instrument paths | the Head's charter `S` slices; the owner | the same; the kill table runs only after the Allow (§7.6) |
| `notes.md`, escape known-bads, accepted goldens, `debt.toml` | the engine, from owner acts (`debt.toml`: after a first exam's merge, no act) | engine commits, each recorded as `engine.committed {sha, kind, act}` |
| `playbook/**`, `research/**` | any slice | ordinary blind review |
| owned paths | any slice | every affected item runs (R-SPEC-03); a `produces` file only on its producer's track |

### 3.5 What a specialist changes in a step

| Item | MVP | Later |
|---|---|---|
| Role | `--agent caster:<role>` as in 0.2 (`crates/caster-claude/src/headless.rs:252-253`); text and data only | — |
| Contract | `@ops/engine/contracts/<kind>-<id>-<rev8>.md`: the 0.2 contract plus a block rendered from the integration head: the charter's never-list and the no-penalty exit first and never cut, the standards index, the class's required items, the owner's notes quoted as data (≤ 2,000 characters); ≤ 8,000 in all. One file per (kind, specialist, rev) ends the shared-file race (`crates/caster-engine/src/claude.rs:1107-1115`). | — |
| Tools, MCP | the role's allowlist, unchanged; pipelines as CLIs (in the example, a headless 3D tool and the game engine's headless mode); no MCP server | read-only servers for SPIKE lanes |
| Skills, rules | none loaded; briefs cite playbook procedures by path | after facts S3, S5, RL |
| Model | `models.<role>` overrides `[roles.<role>]` | per-specialist effort |
| Lenses | the specialist's plus the Head's plus any the plan entry adds, never fewer; MUST rubric items always appear | — |
| Questions | `ask_add` with `group` = the specialist ID; the app shows "<nome> pergunta" | — |

No prompt says "you are <name>": personas give no reliable gain and irrelevant persona detail costs up to about 30
points (Zheng et al. 2024), while curated knowledge plus verifiers helps (SkillsBench: +16.6 points).

## 4. The Head

- **The senior.** `[specialists.head]` has the same directory (`specialists/head/`); its exam holds the architecture
  items (in the example game: an allocation-free tick, a replay hash, a schema harness), and its charter track `HQ0`
  writes the instruments. It is not a role; its steps run as in 0.2.
- **Planning.** The plan step runs when the plan is empty (0.2) and when a request has no intake outcome (§5.1). "Plan
  milestone 5" is itself a request, so nothing past the current plan starts without an owner act. Only hired,
  unpaused specialists are offered, one deliverable finished before the next is widened.
- **Routing, deterministic first:** the named specialist; the one whose `owns` hold the touched paths; the one whose
  class paths match; the planner's judgment. Each entry records `route {rule, why}`. `check_plan`
  (`crates/caster-engine/src/mech.rs:281`) refuses charter-track IDs, a request to S with no slice on S's tracks, and
  a class of another specialist than the slice's track.
- **Architecture and budgets.** The Head owns the project's core APIs, schemas, the dev CLI, the instruments and the
  budgets file (`bench/budgets.toml` in the example), an instrument path, so no production lane can raise its own cap.
  A specialist needing a contract change reports it under `Open:`; the planner makes it a Head slice its slice depends
  on, shown as seniority: "Zezinho precisa mudar a API de stats: pediu ao Head (CORE4-S2), que entra antes."
- **Instruments behind a narrow surface.** A project gives its instruments one narrow way into the product (a probe
  module, `src/Core/Probe/**` in the example), so most refactors never touch them. A refactor that must change an
  instrument is a Head charter slice that changes both; the owner allows the instrument diff, and its proof runs with
  the allowed instrument (§7.6).
- **Seams** (a feature and its visual effect): charters state the split; `owns` may not overlap (CFG030); a conflict
  shows up as another owner's item failing, and the Head asks the owner with `group = "seam"`.
- **Shared hot files** (translation tables, registries, credits) are sharded and rebuilt by `[merge] regen`
  (`crates/caster-merge/src/merge.rs:530-553`), outside every class's paths and every `affected_by`.
- **Never.** The Head never judges a deliverable alone and never edits a specialist's exam; its production lanes are
  not exempt from protection. Writes stay single-threaded per lane.

As built (fix after the first real acceptance pass, `crates/caster-engine/src/contract.rs` `takes_block`): the owner
may declare `[specialists.head]` in `caster.toml` by hand (at adoption, or later) instead of hiring it (§6.1), and
then nothing writes `specialists/head/canon/`. Such a Head runs as in 0.2 until it has a canon: while no file of
`specialists/head/canon/` is at the integration branch's head nor in any commit it reaches (any case), and the ledger
records no `hire` act of `head`, its steps get the plain contract of their kind, with no specialist block and no
contract nonce, so no echo is asked (§9.2). The engine decides it once per start, read fresh from the integration
head, and the contract and the echo ask both follow that one answer; a canon that cannot be read fails the start. The
Head's block, and its nonce, come with the first canon file that lands there (its charter track, under the owner's
Allow) and never go again: a Head that has had a canon or was hired (the hire commits its canon) is refused without
its charter, as every hired specialist is, whatever the machine's ledger holds; so is a Head whose canon has notes or
standards but no charter (the owner's words would not reach the model). Writing an initial Head canon at adoption from
a template was rejected: it covers only a Head declared at adoption, and the code-front template's rules ("never
write outside the owned paths", nothing under `specialists/`) would be wrong for a Head that owns everything no other
specialist does, written as protected canon the owner never wrote.

## 5. How work flows

### 5.1 Asking by name

- **Forms.** The terminal, `caster request <name|head> "<texto>"` (`Effect::Owner`); the app's request box; in the
  owner's Claude Code session, the vocative `<Nome>, <texto>` or `<Nome>: <texto>` (`Zezinho, faz ...` in the example),
  or two names joined by `e`. `Equipe,`, `Pessoal,` and `Head,` go to the Head.
- **Vocative gating.** `match_request` sits beside `match_owner_act` (`crates/caster-core/src/owner.rs:103-113`). It is
  on only with `[owner] vocative = true` and only from an allowlist of interactive entrypoints (fact F-ENTRY), never
  from today's denylist (`crates/caster-hooks/src/prompt.rs:42-46`). The hook runs with `timeout 5` and `onFailure:
  continue` (`plugin/hooks/hooks.json:15`), so a failed hook hands the prompt to the model: the vocative stays off
  until fact U1 is confirmed on the owner's machine. The terminal and the app work regardless. As built (SP7.b):
  the allowlist holds `cli` alone, every entrypoint the session states must be on it and one must be stated; the
  vocative reads only in a project that declares specialists; a name is a display name or a team word, never an
  ID (IDs are plain words that start ordinary sentences); a name part with ` e ` is read every way, and one that
  reads as different specialists is refused with a question.
- **Recording.** `owner.act {act: request, to, text}` with provenance; the text is secret-linted as answers are
  (`prompt.rs:153-158`); the hook blocks the prompt with the acknowledgement as its reason.
- **Prompt forms** are request, cancel (`cancela R12`) and, in cut B, teach. Acts that approve or weaken a judge
  (Allow, accept, certify, escape, audit, charter) are terminal or app only, apart from 0.2's short form
  `allow-protected <ID>`, which now must carry the sha8.
- **Display names never reach a prompt.** The engine replaces each one (whole word, case and accents ignored) with
  "the graphics specialist (`graphics`)" before intake or a brief sees the text; the ledger keeps the owner's words.
  As built (SP7.d): the replacement sits at the one door a text the engine writes leaves for a step (a run's
  stdin: every start's prompt and every resume's message, the owner's answers included), so a later prompt such as
  intake's inherits it; `caster_core::config::DisplayNames`. The step contract is caster's own template text and
  is not rewritten (a name that is also an ordinary word would only mangle it); owner text that joins it (a
  specialist block's notes) must pass `DisplayNames`. A name glued to a word by `/`, `\`, `.`, `-`, `@` or `:`, or
  led by `-` or `.`, is part of a path, an identifier or a flag and stays (so do two names glued that way); a name
  that folds to a specialist's ID is the key already; a name that is also an ordinary word is replaced wherever
  it is a whole word. CFG034 compares duplicates and IDs accents aside too. What a step reads for itself (the
  config, the interactive orchestrator's `caster lane plan` and `review packet`) is not the engine's text.
- **Grace.** Intake waits `request_grace_s` (60 s), so a misfire costs one `cancela`.
- **Intake** is a plan step (planner, sonnet) with the roster, the named specialist's charter and the request. It
  returns `work` (slices with class, touches, lenses, depends, route, optional `rebaseline`) or `answer` (≤ 15 lines
  from the canon, citing paths, building nothing). Cut B adds `correction` and `lesson` (§6.4). Each outcome has a
  one-line pt-BR `resumo`. The card shows the task count and an ETA; above `quote_hold_over` (15) it waits for go.
  As built (SP8.b, first part; `crates/caster-engine/src/intake.rs`): a plan step whose record names a request
  (`StepRecord.request`) is intake; its output is `{outcome, summary, slices | answer}` (`summary` in the request's
  language), refused keys included. The roster is every declared specialist but a retired one (`paused`), the Head
  always; a project with none has the Head alone on every track. The engine sets each route itself (`named`, `owns`,
  `class`, else `judgment` with the planner's one-line `why`). The outcome is recorded under the ops-dir lock after
  the request is read again there: `request.planned {request, step, slices, summary}` then `@ops/engine/plan.json`,
  or `request.answered {request, step, summary, answer}`; a request cancelled meanwhile gets none. The trigger is
  SP8.d's (below).
  As built (SP8.c, the quote; `caster_core::owner::plan_quote`): a request's tasks are its slices (the larger of the
  `request.planned` line's and the plan file's), and the estimate is the median time from a slice's first step to
  its merge over the newest 20 merged slices, times the rounds of `[engine] max_agents` slices at once (none below 5
  merged slices); both end the intake step's result line. A plan of more tasks than `quote_hold_over` (read when
  checked) waits in `@ops/engine/plan.json`: the tick starts no `slices` step and no plan step, its reason names the
  quote and the way on (state `waiting` when nothing else runs), and the `slices` step refuses it (`HOLD_ACTIVE`).
  The go is `caster go --request R<n>` (the terminal; the app's button comes later), recorded as `owner.act {act: go,
  request}` under the ops-dir lock only while that quote waits; it counts only after that request's
  `request.planned` line, and it moves no hold (`owner::moves_the_hold`; the hook's ledger tail reads it so too). A
  typed `go: R<n>` or `hold: R<n>` is refused with the way to do it. Removing the plan file drops a held quote.
  As built (GAP.b): `caster cancel R<n>` also drops a held quote, under the ops-dir lock with every read made again
  there, only while that quote is held and none of its slices has started (no entry of the plan file, and no slice
  of the request, in the plan; no step or lane started for an entry). The cancel is recorded, then the plan file
  removed, so the hold on intake lifts and the next request is taken in; a quote that waits for no go, or a
  request intake answered, is still refused. A cancel naming the request, wherever it lies
  (`owner::request_cancelled`), makes its quote `cancelled` (never held): the `slices` step drops such a plan
  instead of adding it, `slice new` refuses a slice of the request under its lock (the step read its file before the
  cancel), and intake's output applied again after a crash writes no plan back. `owner state` lists the requests
  the owner can act on (`requests`: the open ones, and the held quote with its tasks and estimate); the app's
  request box lists them with Go… (`act_go_request`, op `go --request`) and Cancel… (`act_cancel`) through the
  owner dialog. The typed `cancela R<n>` still withdraws only an open request.
- **`requests_open`** counts Request acts with neither an intake outcome nor a cancel. The plan trigger
  (`crates/caster-engine/src/engine.rs:567-584`) becomes `(plan_empty || requests_open) && !plan_pending`, so
  planning stops once intake has answered. As built (SP8.c): `caster_core::owner::requests_open` is
  `open_requests` less those younger than `request_grace_s` (or dated after now); the trigger (SP8.d) reads it.
  As built (SP8.d): `TickView.requests_open` is that list as `R<n>`, oldest first (empty is the design's false).
  The plan step the trigger starts takes in the oldest open request before an empty plan's milestone (the owner's
  ask first; an answer leaves the plan empty, and the milestone follows); its start and record name the request,
  and its `why` is `intake_why` ("the owner's request R<n> is open: take it in"), so each request counts its own
  attempts. A request whose intake failed `max_attempts` times in a row in this engine run, or whose intake step
  ended done with the request still open (a loop guard: a done intake always closes it), is left to the owner and
  the next one is taken in. A held quote holds intake too, and its reason names the requests that wait. The
  StatusCard counts the open requests (`owner.open_requests`, grace included).

### 5.2 A chain and its hand-offs

In the example game, one request to the skills front needs a spec from the design front first:

```
GD4-S7   Gem spec: chain lightning (data row, spec, cue sheet)          R12
SKL4-S3  Chain lightning gem: behaviour, data                           depends GD4-S7
GFX4-S9  Chain lightning VFX: arc and impact, cost class B              depends GD4-S7
H4-S2    Placeholder cue sfx.gem.chain_lightning.zap (no sound front)   depends GD4-S7
```

- `unmet_depends` (`crates/caster-state/src/next.rs:267-277`) holds the consumers until the spec merges.
- A consumer item takes its target through `threshold_from`, read at the integration head. A consumer never edits the
  spec: `merge stage` refuses `FOREIGN_HANDOFF` for a change to a file another specialist's `produces` lists, off that
  specialist's tracks; its lane reports under `Open:`.
- A missing cue gets a placeholder, so each slice merges alone; a Head nightly item checks that every cue resolves,
  and the release check refuses `placeholder = true`.
- **Cut B.** When a `produces` file merges, the engine appends `handoff.open {file, sha, to}` and the plan trigger
  adds `|| handoffs_open`, so intake plans consumer slices against the merged spec: that is how a design front's table
  of six gems becomes six skills without guessing the gems in advance. Entries pin `inputs =
  ["GD4-S7@<sha>"]`; when a merge changes a pinned file, one card lists the consumers built on the old version.

### 5.3 Someone else changes a specialist's paths

Allowed, and judged by the owner's items: every item whose `affected_by` the diff touches runs, whoever owns the
paths, with its `[regression]` arguments, and the packet adds that specialist's lens. In the example, a Head change
confined to `src/Core/Stats/**` runs the skills front's DPS items, because they declare `affected_by = ["src/Core/**",
"game/data/gems/**", "game/data/balance/**"]`. Undeclared, `affected_by` defaults to the specialist's `owns` plus the
Head's.

### 5.4 When proof fails

- The proof job runs before review. Each failing item becomes an engine-authored MUST finding (`Finding` gains
  `source = "proof"`, `crates/caster-contracts/src/review.rs:114-126`) with the evidence path, which the reviewer
  cannot drop; review, decide and fix run as for any finding.
- The fixer's commit triggers one proof job. After two proof-and-fix rounds with a failing item, the slice is flagged
  `blocked` (new `Flag`, `crates/caster-contracts/src/state.rs:53-75`) with an owner card.

  As built (SP13.d): every reader takes the receipts from `caster_io::receipts` (`Receipts::index`, and
  `Receipts::read` over an ops dir), where SP14.a put them, as tier-3 crates never depend on each other.
  `review record` and the reviewer's SubagentStop hook both call `caster_formats::review::add_proof_findings`: a
  reviewer's finding with any `source` is refused (`REVIEW_INVALID`; the engine's reviewer schema leaves the field
  out), then the newest counting receipt whose lane head is the reviewed commit and that is not `claimed`
  (`Receipts::judged`: `claimed` proves nothing, so it hides no older failure) adds one MUST finding per run that is
  not `pass` (lens and source `proof`, no file, the summary naming the item, its arguments and how it ended, the
  evidence as `@ops/<dir>`, the note as the failure; a `failed` receipt with no such run adds one), numbered after
  the review's highest. A ledger, or a steps directory, that cannot be read refuses the record, never "no receipt"
  (`caster_io::opsfs::read_steps_checked`; an evidence error for `next`). With no file named, a fix of a proof
  finding is never recorded as the review's fix (`FixRecord::Beyond`): the lane goes back to proof, then review.
  When the newest receipt that judged the lane head failed, a review with no proof finding, or one that covers the
  head only through the engine's fix, is `stale_review`, so the next review carries them. A round is a lane head:
  `caster_io::receipts::blocked` flags a slice once its `failed` receipts since its newest `passed` one measured two
  lane heads (a re-run on a moved integration head is no round; `claimed` neither counts nor lifts). `next` then
  ranks no review, decision or merge of it, keeps its proof for a new lane head (the owner's own fix), and adds an
  owner action first among the owner's; the engine starts no fix of it (from a merge or a conflicted proof subject),
  and at each tick raises the block's card once: a question titled
  `<ID> is blocked: its proof failed in two rounds since <sha8>` under the slice's specialist
  (`caster_state::proof::raise_card`, the engine's source), found again by that title in the questions file or the
  engine's `ask.added` lines. The merge's proof gate refuses a blocked slice `PROOF_MISSING` whatever receipt
  stands (only a `claimed` one could pass), unless its selection runs nothing. A passing receipt lifts the flag; the
  card stays until the owner answers it.
- **Cut B.** The decider gains `blocked-upstream <ID|specialist>`: it parks the slice and opens a request to the
  input's owner ("SKL4-S3 espera a Tati: alvo de DPS inalcançável com GD4-S7"). A suspected origin is a suggestion;
  only the owner's Escape charges a specialist.

### 5.5 Talking to the team

One question is a request answered by intake. A conversation (cut B) is `/caster:consult <nome>` or `/caster:consult
Head`, owner-typed skills (fact F-DMI) that load the charter, standards, notes and the engine fields of the last ten
receipts (never instrument output) as quoted data; for the Head, the roster, plan and open requests ("Head, como está
o marco atual?"). They edit nothing and end with a line the owner can send.

## 6. Lifecycle

### 6.1 Hire

`/caster:hire <area>`, an owner-typed skill, asks a few questions and drafts in `build/hire/<id>/` the config block, a
charter skeleton from a template (`visual` or `basic`), the class paths and the preparation slices, citing any
research dossier by path. It prints one command for the owner's terminal, or the owner confirms in the app:
`caster specialist hire graphics --from build/hire/graphics`.

That op is an owner act (`Effect::Owner`: a terminal on stdin and stdout, no agent marker, no agent host among the
ancestors, `crates/caster-op/src/env.rs:203-222`). It validates (CFG030-035), shows the diff, writes the block and the
directory skeleton, commits, records `hire`, and opens the preparation slices with `depends`, plus `HQ0` slices for
any instruments or operators the template needs that the Head lacks. It flags evidence media the app cannot show
(video, string tables) as caster work.

As built (SP9.c and SP9.d, `crates/caster-adopt/src/hire_act.rs`): `caster specialist hire <id>
[--from build/hire/<id>]` reads the draft only from `build/hire/<id>/` of the main checkout (the ID checked by CFG032's
grammar first; no link on the way). Every text it commits passes the secret lint. It writes in the integration
worktree, on the integration branch, with nothing staged, `caster.toml` committed as it is and no `specialists/<id>`
yet. The block must add no error or warning to `config validate`'s findings; it is appended as drafted (`schema`
raised to 2 when lower), and the new file must parse to the old one plus exactly `specialists.<id>`. The plan shows
every write as a diff and applies after `--yes` or a `y` (one journaled transaction); the commit, subject from
`[commits] owner`, holds those paths only, and when the gate refuses it everything is put back and nothing is hired.
The act is `owner.act {act: hire, specialist, sha}`, `sha` the hire commit. The project without a Head hires `head`
first (CFG031).

The slices (SP9.d) open through the charter path `charter open` uses (caster-state's `CharterOpening`, reached
through the `CharterPath` provider since tier-3 crates never depend on each other), right after the hire commit, as the
act itself: under one hold of the ops-dir lock, the act, one `charter.opened` record per slice naming the act's `ts`,
then the plan, committed alone through the gate. First the Head's `HQ0` slice for each `[[need]]` of the preparation
whose path holds nothing in the integration worktree (one already planned with the same title is waited for instead),
then the preparation's slices, each the next `S<n>` of its track (on a new track, the draft's IDs), with the draft's
`depends` and the Head's slice of each need whose `needed_by` names it. The opening is rehearsed without writing before
anything is written, so its refusals come first. A failure after the commit leaves the block committed with no act and
no record, which no lane can use (CHARTER_SCOPE, no exemption); the same command run again finds the block committed
as the draft has it and the commit this hire made (`caster.toml` and exactly the draft's files), and with no hire act
for that commit records the act and opens the slices. An act naming a commit opens once, checked under the lock.
`owner::charter_opened` counts a record whose act is the `hire` (with its commit) of the same specialist, or, for the
Head's slices, the `hire` of any specialist; the hooks' exemption reads the record only, as for `charter open`.

As built (GAP.a): each slice the hire opens carries a goal into its plan entry (`goal`): a preparation slice the
`goal` of its `slices.toml` entry, the Head's slice for a need that need's `purpose` (a need whose Head slice is
planned already, by an earlier hire, is waited for and adds nothing to it). `CharterOpening` keeps it with `\n` line
breaks and no other control, invisible or bidi character but a tab (what the owner confirms is what the brief writer
reads), at most 4,000 characters, and the secret lint reads it with the titles. The brief step's prompt quotes the
slice's title and goal line by line after `> ` and calls them data that changes no rule of the step; it names the
slice by ID only, and no other slice's goal reaches it. The hire's confirmation shows each goal under its slice, as
the brief step will quote it. An older plan, with no `goal`, reads as it is.

### 6.2 Preparation

The example graphics front's charter track, `GFX0`:

| Slice | What happens | Owner act |
|---|---|---|
| `GFX0-S1` research | A SPIKE lane with web tools writes `research/dossier.md` with sources; taste questions carry defaults. | answers |
| `GFX0-S2` canon | Charter, standards and `proof/data/`, under the exemption. Merge refuses; the card renders each file at the refused commit. | Allow, bound to it |
| `GFX0-S3` pipeline | Tools and production code in owned paths, with tests; its proof job runs the noise-floor item (one capture ten times). | none |
| `GFX0-S4` exam | Items citing S3's noise floor; goldens accepted from evidence (§6.5); mutant specs; the kill table runs. | Allow; accept |
| `GFX0-S5` rubric, playbook | Binary rubric items, each tied to a golden; procedures. | Allow |

Production does not wait: until certification every deliverable is provisional. A specialist never opens its own
charter slice, approves its own canon or confirms its own hire.

**Its own preparation is not held to its unarmed items.** The hire's exam skeleton is not armed (no threshold, no
arguments, no scenes, §3.3), and a front's real work that touches its class's paths waits for an armed exam: its
unarmed items end `not_armed`, which fails. The preparation itself cannot wait for that: its pipeline step builds
production tools in the owned paths before its exam step arms the items. As built (`caster_core::proof::preparing`,
`SelectedRun::preparation`): in a step `S<n>` of a specialist's charter track that an owner act opened (the shape
the directory exemption reads, `caster_core::config::charter_exempt`, and its `charter.opened` record with the act,
`caster_core::owner::charter_opened`), each selected run of an item of that specialist's own exam that the exam at
the integration head leaves unarmed (`caster_core::proof::armed`, the rule of `caster_formats::exam::not_armed`)
and that no brief line or plan `rebaseline` names is still selected and recorded `not_armed`, its receipt line
marked `preparation` with a note saying so, and counts toward nothing: not the label, not `covered`, not a review's
proof finding, not a block. A receipt with nothing else to judge is `claimed`: nothing proved the touched paths. The
merge decides the same runs from its own selection (`caster_core::proof::shortfall`: such a run must be in the
receipt and may end `not_armed`), never from the mark. Armed items are always judged, so the exemption ends item by
item as the exam step's merge arms them; another specialist's items, a trial `T<n>`, a control `C<n>`, a charter step
no owner act opened and every slice off the charter track are held to every item. The pipeline step's noise floor is
not measured by this: an unarmed capture does not run.

**Existing content.** When a specialist's first exam merges into an area that already holds work (Head-built UI,
placeholder cues), the engine runs its regression items over the integration head and commits `proof/debt.toml`: the
current failures per item and path. Regression runs then fail only on new debt, class-required items stay absolute,
and the ratchet lets the list only shrink; a card offers the owner a backfill request.

As built (SP19.c, `crates/caster-engine/src/commit.rs`, `crates/caster-merge/src/merge.rs`): the trigger is the
history, not the merge event: when the integration head holds a usable exam of a configured specialist whose
`[regression] items` give a run, and no `specialists/<id>/proof/debt.toml` ever was in its history, the engine runs
those runs in one proof job on the integration head itself (no subject commit; the step's slice part is `debt@<id>`),
and records each run whose value its threshold judges off (a value, so a crash, timeout or missing result is not
debt), with its value and the `failing` paths its `result.json` listed. It commits the file even when nothing failed:
the file in the history is the record that the measurement was made, so it is made once. The commit is an engine
commit (below). A regression run is one selected only because the diff touches the item's `affected_by` (or feeds
its inputs): a class, plan class or brief line makes it absolute. Such a run that fails passes within the debt the
integration head's `debt.toml` records for its item and arguments: with `failing` paths, when every path it lists is
one of them; without, when its value is no worse in the threshold's direction (a band: no farther from it). Its
receipt item says `pass` and names the debt (`debt = "<path>@<sha8>"`), and `debt.toml` is one of the files a
receipt depends on, so a change to it makes receipts stale. The owner's card is a question naming the runs in debt
and the `caster request <id> "..."` that asks for the backfill.

**Engine commits** (SP19.c, §3.4, `engine.committed`). The engine commits through `merge finish`'s commit path
(`caster_merge::merge::engine_commit`): in the integration worktree, under the merge lock (which then names the
engine's commit, so `merge stage` and `merge plan` say it is held), never while a merge is staged or the worktree
holds a change, only to the paths its kind names (`debt`: the specialist's `debt.toml`), the gate run on the staged
tree with `verify` from the integration head, the commit through the main root's hooks with `Caster-Stage: engine`,
recorded `engine.committed {sha, commit_kind, act}` (`act` empty for `debt`). A step hands its commit to the tick's
batch, committed once per tick before anything new starts and not while the owner's hold is on; a refused commit
fails its step with the reason. A lock an engine left is resolved when the next engine opens: the line written when
the commit landed, else the files put back.

Beside the night job (§8, batch-9 fix): the debt job waits while the night job is due and not left to the owner, or
starts in the same tick, so it never takes the night job's start or its proof slot (the night job is due only inside
its window, so the debt waits no longer than that); and the batch commits nothing while the night job is under way,
its step saying it waits: a commit runs the gate, the load a quiet item must not measure, as a merge's does.

### 6.3 Trial and certification (cut B)

- **Trial slices** (`GFX0-T1`, `T2`) are real work on the charter track, with no directory-write exemption; BR010
  applies with the class they test.
- **The control** (`GFX0-C2`) rebuilds T2 as a real baseline: a brief without the block or playbook citations, reads of
  `specialists/graphics/**` soft-denied and recorded, the same items, proof only. The comparison is mechanical (items
  passed first time, cost from `step.ended`); the owner's blind A/B is for taste classes. A persona arm runs once in the
  same comparison, which settles the persona question.
- **Certify.** `certify <name> <classes>` (*efetivar*) is an owner act carrying `{exam_hash, models, trials}`:
  `exam_hash` over `proof/**`, `models` the resolved IDs from each step's `system/init` line (fact F-MODEL). It is not
  an `[[owner_gates]]` entry: a sign-off is permanent (`crates/caster-core/src/owner.rs:45-49`), its card never
  returns (`crates/caster-state/src/next.rs:238-252`), and it would mark later charter slices signed off
  (`crates/caster-state/src/derive.rs:587-594`).
- **Class state is derived:** `certified` when the latest certify act is newer than the latest void, else
  `provisional`. A void is a loosening of an item the class requires, or a resolved model ID that differs from the pin
  (an unreadable one counts). Tightening, notes and accepted baselines never void. After a void, the certification
  card returns once 10 audited deliverables passed, or when the owner asks.

### 6.4 Oversight (cut B)

| Class kind | Merges on | The owner sees | After an escape |
|---|---|---|---|
| Verifiable | proof, review, decide | a hidden sample after merge at its dial (0.5 while provisional, never below 0.05) | `watch`: sampled at 1.0 for 10 deliverables |
| Taste | proof, review, decide; marked `medido` | every deliverable, batched in Needs you | a failed audit is an escape |
| Unjudged | proof, review, decide | nothing; receipts stay `claimed`; the charter names an outside review | — |

- **Samples.** OS randomness after the merge commit exists, so no lane knows it will be audited; the owner answers
  before seeing the reviewer's verdict; a sample never holds a merge.
- **Escape and correction.** An escape yields a pending known-bad, a fix slice and a charter check slice opened by the
  same act; the check slice merges without another Allow when the ratchet finds it strictly tightening. Intake's
  `correction` outcome proposes the escape with the slice and cause the Head chose, and the owner's one click is the
  act. When no program can catch the defect (sound character), it adds a similarity-to-rejected item or an owner-tier
  note.
- **Teach.** `ensina <nome>: <texto>` appends a note at once (engine commit); past 2,000 characters, a card proposes
  promoting notes into canon.
- **The headline number** is the repeat rate: an escape is a repeat when its known-bad names an item locked when the
  escaped deliverable merged, or when the owner marks it "de novo", so taste repeats count too.
- **Absence.** After `[owner] away_after_days` (3) without an act, no new taste build starts, nor any slice depending
  on an unaudited taste deliverable. Samples older than 7 days collapse into one return batch ranked by dependents; a
  failed audit raises one look-back card listing what was built on it.
- **Dependencies.** `audit:<ID>` waits for a taste deliverable's audit; `gate:<name>` for a milestone gate.

### 6.5 Moving a baseline

A ratchet that only tightens would deadlock on every intended change: a new generator moves the expressive range, a
float reordering moves the replay hash, a new look moves every golden. Three acts move a reference, each bound to a
commit, none by the specialist.

- **Accept, with the change that causes it.** A plan entry may carry `rebaseline = ["world.expressive-range"]`; its
  proof job runs those items in report mode and keeps their evidence as candidate goldens. `merge stage` refuses
  `REBASELINE_PENDING` until the owner's `accept <ID> <sha8>` on a before-and-after card, then writes the accepted
  evidence into `proof/golden/` inside the same merge commit, as it writes regen output. Every mutant must still fail
  against the new goldens. The certificate stands.
- **Re-measure the environment.** Every receipt records a fingerprint (the output of `[proof] fingerprint`, the GPU
  driver, the OS build). When it changes, a proof job re-measures the noise floors and re-captures every golden at the
  integration head; one card shows old against new with a FLIP map each, and the owner's accept commits them.
  Thresholds never move.
  Until then, baseline items whose goldens carry another fingerprint report `env-changed`: they do not count as passed
  and do not block. This is the one deliberate non-gating case, for the owner's own toolchain updates only.
- **Loosen.** `allow-protected <ID> <sha8> --loosen <item>.<field>=<value>`: the ratchet accepts exactly those
  changes, and every class requiring the item loses its certificate.

As built (SP19.b): the owner's act is `caster baseline accept <ID> <sha8>` (`ActKind::Accept`, `OwnerAct.id` and `sha`;
`caster accept` stays the acceptance check) or the typed `accept <ID> <sha8>` (`Locale.accept`: `aceito` and `accept`
in pt-BR), an approval act (§7.9). Its digits resolve against the slice's open `REBASELINE_PENDING` refusal
(`owner::refused_commit_of`, SP6.b's rules), and the act records the full commit. The merge's proof judge
(`crates/caster-merge/src/proof.rs`) asks for it last: once every counted run passed, each rebaselined item needs a run
in the receipt that stands (`caster_core::proof::rebaseline_unrun`, else `PROOF_MISSING`), then an accept whose `sha` is
that of the slice's latest `REBASELINE_PENDING` refusal, that refusal's commit the one judged, in ledger order the
standing receipt's `proof.ran` line, that refusal, the accept (`owner::accepted_rebaseline`): a proof job that runs
again for the same commit keeps new candidates and needs a new refusal and a new accept, and an accept given after
it to the older refusal binds nothing. `next` offers the merge once so the refusal is recorded
(`owner::rebaseline_refusal`), then an owner card whose command is the accept, then the merge again. The goldens
themselves are written by SP19.d. A slice whose merge also waits for the owner's Allow of a protected refusal at its
lane head shows both cards, the Allow's first, as the merge judges protected paths before the proof (batch-9 fix:
the rebaseline's card had been left out with the merge, and the Allow's left out for the rebaseline).

As built (SP19.d): a rebaselined item's candidate golden is the evidence of its rebaseline run, the one the plan entry
selects (the item's first scene; its other scenes' runs keep their goldens), read through the receipt that stands and
the run's `manifest.json` (`caster_merge::proof::Golden`: the receipt's slice, step and subject, the run's item and
arguments, `candidate`, within `[proof] evidence_cap_mb`, every file non-empty at a plain path, no 8.3 short name, no
two alike case ignored). The proof job that keeps it also runs the kill table of the item's specialist, the candidate
standing for `golden/<item>/` (`caster_engine::proof::candidate_files`, every file hashed again): each judge reading the
item must pass it, each mutant made from it must fail, and kills nothing (the integration head does not hold it). The
merge asks, in order, once every counted run passed: the candidate reads (else `PROOF_MISSING`), the table that same
proof step recorded passes and no candidate file holds the content of a known-bad of the specialist at the integration
head (else `RATCHET`, recorded at the lane head), then the accept (`REBASELINE_PENDING`). With the accept, `merge stage`
writes each candidate after the picks and before `merge.regen`, under the merge lock: `golden/<item>/` becomes exactly
the candidate's files (a file the old golden had and the candidate lacks goes, as a judge is given the directory whole),
every file read again without following a link and hashed against its manifest before anything is written, then staged;
a file git stages as other bytes (a filter) is refused `POLICY_DENIED`. `merge finish` counts a path under such a
directory as the accept's, out of `CHARTER_SCOPE`, `FOREIGN_HANDOFF`, `EXAM_INVALID`, `PROTECTED_PATH_TOUCHED` and the
ratchet, only while the worktree holds the candidate's bytes there, staged as they are (or no longer holds a file the
candidate lacks); other bytes are the lane's. The proof judged last still wants the accept, so without it nothing
merges. The table judged is the receipt's step's, not the pair's: a receipt that stands across integration-head moves
keeps its table.

As built (SP19.e): the environment a specialist's goldens were captured in is `specialists/<id>/proof/env.toml`
(`GoldenEnv`: `measured`, the integration head; `step`; `golden`, the directories; `[fingerprint]`, the receipt
fingerprint), one per specialist, written only by the engine (the ratchet refuses a slice that creates, changes or
deletes it). A specialist without one is not tracked: nothing is `env_changed` and nothing is re-measured (until an
accepted rebaseline writes it). A proof job reads the records of its baseline runs' specialists at its start
(`ProofJob.env`); a baseline run judged `pass` or `fail` whose specialist's record holds another fingerprint digest
than the step's ends `env_changed` (`caster_core::proof::env_changed_item`), never in report mode, never a metric or
static item, never under a fingerprint not measured whole (no OS, or a command that failed or timed out:
`caster_io::receipts::fingerprint_failed`); a timeout, crash, missing or unarmed run stays a failure. The receipt is
`claimed` when every counted run passed but those. The merge judges the hole itself
(`caster_core::proof::shortfall_env`, the records read at the integration head): an `env_changed` run is excused only
for such an item, only
under a whole fingerprint the engine's own re-measure measured too (a receipt of id `remeasure` under the same digest,
`Receipts::measured_under`: a failed or unsteady fingerprint command opens nothing), and `claimed` passes only when one
was excused and every other counted run passed; until that re-measure exists `next` offers no merge of the slice, so
its attempts are not spent. `depends` names `env.toml` for baseline items, so the accepted re-measure makes the
receipts it excused stale. The re-measure is due when a record differs from the newest receipt's whole fingerprint and
no re-measure under that fingerprint waits (`crate::commit::remeasure_due`, `remeasure_waiting`): one proof job
(slice part and receipt id `remeasure`, `caster_core::proof::remeasure_runs`) on the integration head runs each golden
directory's item once (`golden/<item>[@<scene>]`), each cited noise floor's item twice (the golden's run counting as
one) and the judges' sources; it ends done and raises one card, old against new per golden and noise floor. The
owner's `caster baseline accept --env <sha8>` (an `accept` with no `id`, the re-measured head in `sha`; from a terminal,
or the app's re-measure card below) lets the engine commit, through `land`, the kind `remeasure` (`EngineCommitKind::Remeasure`, the act's time
in `act`): each golden file the head holds there from the run's evidence (sha-checked against its manifest), each
re-measured specialist's `env.toml`, and the noise floors whose two values differ cited `remeasure@<sha8>` (EX009 and
the ratchet's citation check read it as the receipt of id `remeasure` at that lane head). `engine_commit` refuses a
`remeasure` exam that differs from the head's in anything but `noise_floor` (`caster_merge::merge::citations_only`),
a golden file the head does not hold and a record that does not parse. The engine commits nothing when the
specialist's `proof/` directory or the instrument paths changed between the re-measured head and the integration head
(an accepted rebaseline is never overwritten), and a re-measure whose fingerprint was not measured whole fails (its
attempts count) and asks nothing. A commit refused for good spends that re-measure (a new one runs); a dirty tree or a
staged merge waits. A golden directory not captured again (its run did not pass, it holds a link) is kept as it is
under the new record, named on the card: its baseline item is judged against it again, which errs toward failing.
No FLIP map yet: the card names the files whose bytes changed.

As built (batch-10, SP19.d with SP19.e): the accept that writes a specialist's goldens into the merge also writes its
`env.toml` when the integration head holds none (no entry of that name, in any case), recording the fingerprint of
the receipt whose candidates become the goldens, its integration head as `measured`, its step and the golden
directories written (`caster_merge::proof::EnvRecord`); a fingerprint not measured whole records none. The stage
writes it after the goldens and stages it, refused `POLICY_DENIED` when git would stage other bytes, and finish counts
it as the accept's only while the worktree holds those bytes. So the first accepted rebaseline starts tracking the
specialist's environment: a later run under it is judged, a run under another one is `env_changed` and re-measured.
A record the head holds is kept as it is: under the same fingerprint a rewrite would only make receipts stale, and
under another one the specialist's other goldens were captured under the old one, so the re-measure the engine runs
for the new fingerprint (the accepted rebaseline spends any re-measure already waiting, as it changes `proof/`)
captures every golden again, the accepted ones too, and records it.

As built (SP19.f): the app's accept card. `owner state` lists each rebaseline that waits (`rebaseline`: slice, items,
the refused commit in full, the proof step and the commit its runs measured), read by the rule of `next`'s card
(`next::rebaseline_at`) for the slices `next` would merge (no proof due, none held or blocked); `proof show` marks
report runs (`report`), names each judge's `from`, and lists after the rubric goldens every file of `golden/<item>/` at
the integration head for each item a receipt ran in report mode (`baseline`), which `evidence file golden` serves. Needs
you draws one card per row: per item, each candidate file beside the golden file it replaces, by its path under the
item's directory, and a diff or FLIP image the run or a judge reading it (`from`) kept; files are read by position only.
*Accept…* is enabled once the card read the receipt and holds a report run of every item; it (`act_baseline_accept`)
takes the commit and the proof step the card rendered, never forwards them, and refuses, writing nothing, when `owner
state`'s row no longer names both, before the native dialog and again after the confirm; the op checks the commit once
more (`owner::refused_commit_of`). An approval act: refused while a proof job runs. The card's frame takes any receipt
and commit, for the re-measure's card later.

As built (batch-10, SP19.e with SP19.f): the re-measure's card. `owner state` lists the re-measure that waits
(`remeasure`, at most one: the newest re-measure receipt that counts, under the newest whole receipt's fingerprint, no
`accept` of its head recorded after it, its specialists' records at the integration head still another fingerprint):
the head in full, its proof step and subject, the specialists, how each fingerprint changed, and each golden directory
it captures again with its run (`caster_core::proof::remeasure_runs` at the re-measured head), or why one is kept as
the engine's accept keeps it (its run did not pass, its manifest does not read, or it lacks a file the golden holds;
the engine alone also checks each file's bytes). `proof show remeasure` and `evidence file remeasure` read the
re-measures' receipts as a slice's, listing as `baseline` the files of each directory captured again. Needs you draws
one card: per directory, the run's files beside the golden files they replace (only the files the golden holds: the
capture adds none), and each kept directory with why. *Accept…* (`act_remeasure_accept`) is enabled once the card read
the receipt and holds the run of every directory it captures; it takes the head and the proof step the card rendered,
never forwards them, refuses, writing nothing, when `owner state`'s row no longer names both, before the native dialog
and again after the confirm, and records `caster baseline accept --env` with the head in full. An approval act:
refused while a proof job runs. The noise floors' values stay on the engine's question card.

Known gaps of the proof's as-built (open ends recorded while building, none a 0.3 blocker; each fails closed unless
said otherwise):

- Rebaseline (SP19.d): only the rebaseline run (the item's first scene) becomes `golden/<item>/`. The candidate table is
  the receipt's step's, measured on that step's integration head. Candidate evidence that is gone, or a step that
  recorded no table, refuses (`PROOF_MISSING` / `RATCHET`) and only a new lane commit runs a new proof. The ops dir is
  lane-writable, so the merge re-hashes against a manifest that lives there (a digest in the receipt would need a
  contract change). An accepted golden under an LFS, eol or autocrlf filter is refused `POLICY_DENIED`; case-variant
  golden paths stay the lane's. A stage resumed after a conflict rewrites each golden directory whole.
- Environment (SP19.e): a volatile fingerprint command makes every receipt a new environment and nothing names the
  cause; the debt job (SP19.c) and the night job ignore the environment; an accept spends the re-measure when the
  specialist's `proof/` or the instrument paths changed, and product code merged in between is not captured again; a
  noise floor whose item takes `{seed}` gets the same seed twice (its citation is kept); a spent re-measure lives in
  the engine's memory, so a restart tries the accept once more; `.proof/caches.json` is writable by lane-built code
  (soft). The re-measure job yields only to a night job started in the same plan, does not wait for the `machine` act
  when its items take `@machine/*`, and the evidence gc keeps only the newest counted re-measure's bundle.
- Cards (SP19.f): the accept binds the commit, not the proof step, in the milliseconds between the app's recheck and
  the op's ledger line; the golden listing reads at most about 16k files and keeps 4096, with no truncation marker;
  card text is English only; no FLIP map on the re-measure card.
- Proof trees (SP12.a): a tracked file edited in place with its size and dates restored survives a checkout of the
  same blob; a stale `index.lock` makes `prepare` fail until removed; one proof job runs per tree at a time. Jobs have
  no Job Object: `taskkill /T /F` ends the tree on Windows, and a process that left it is not ended.
- A hire in a project whose `[proof] instrument_paths` misses `tools/proof/**` writes an exam that fails EX006; the
  merge refuses it (SP10.b) and the hire does not warn beforehand.
- The timing tests of `crates/caster-engine/tests/claude.rs` fail on a loaded machine and pass alone (TK.c).

A change of taste ("menos saturado") is a charter change of the standards (one Allow) plus a production slice with
`rebaseline` items (one accept). A sweep listing merged work that fails the new reference comes later.

## 7. Proof

### 7.1 Labels

A receipt is `passed` (every required and affected item ran and passed), `failed`, or `claimed` (no exam covers the
touched paths, or only `env-changed` items are missing). A timeout, crash, deferral or missing result is a failure.

| Class | Passed, class provisional | Passed, class certified | After the owner's audit |
|---|---|---|---|
| Verifiable | `provisório` | `comprovado` | `comprovado · conferido` |
| Taste | `medido` | `medido` | `aprovado por você` |

`unkilled` items (§7.6) may fail work, but their passes never count toward `comprovado`. Until cut B every class is
provisional.

### 7.2 Tiers

| Tier | Examples | Check of the check | Fails work | Passes work alone |
|---|---|---|---|---|
| static | schemas, a minimum warning time, a licence allowlist, asset sidecars, a type check | kill table | yes | yes |
| metric | palette ΔE00, contrast, flash rate, true peak, bundle size | noise floor; kill table | yes | yes |
| baseline | FLIP mean against a golden screenshot, golden output tables, seed-sweep histograms | golden provenance; kill table | yes | yes |
| simulation | 1,000-seed sweeps, balance simulations, load runs | named RNG streams, replay hash, seed offset | yes | yes |
| judge | rubric items the reviewer answers from evidence | goldens; later, owner labels | a FAIL is a finding | never |
| owner | look, feel, sound character, tone of copy | the owner is the reference | as an escape | yes |

Vision models score 45-53% on visual regression and fine detail (VideoGameQA-Bench), LLM judges fail bad work under
25% of the time, and audio metrics barely track listeners: a judge FAIL is information, a judge PASS is weak.

### 7.3 The proof job

The engine runs every mechanical step to its end inside one tick (`crates/caster-engine/src/engine.rs:14-16`,
`:1358-1380`), and recovery fails a mechanical step it stopped in (`engine.rs:870-887`); a capture set or a seed sweep
cannot run there. So `Proof` runs as a **job**: the engine starts a worker process through a `Jobs` trait beside
`Agents` (start, poll, alive, cancel), tracks it by pid and start time, and reconciles results in tick step 1. Jobs
count against `[proof] max_jobs`, not `max_agents`; recovery re-attaches a live worker and re-runs only items with no
result. The worker is no registry op, so no agent can call it, and a run the engine did not start yields no receipt.

1. **When.** After a build, after each fix commit, and before merge when the receipt is stale.
2. **Subject.** The would-be merge commit: `git merge-tree --write-tree` (wrapped at
   `crates/caster-io/src/gitx.rs:581`) plus `git commit-tree`. On a conflict the slice first takes 0.2's conflict path.
3. **Items.** The required items of every class whose paths the diff touches, plus the planner's class; every item
   whose `affected_by` the diff touches, with its `[regression]` arguments; the brief's `proof:` lines. Definitions
   come from the integration head. The planner's class is only a lower bound, so a VFX change classed `pipeline` still
   runs the VFX items.

   As built (SP13.a, `caster_core::proof::select`): one pure function, which the engine (to run) and the merge (to
   check a receipt covers it) call with the same inputs: the integration head's exams that parse (by specialist) and
   `caster.toml`, every path of the slice's diff, the plan entry's class and the brief's `proof:` lines as data. It
   gives one run per (item, arguments), each with its reasons: the required items of every exam class whose `paths`
   in `caster.toml` the diff touches and of every exam class named as the planner's class (a required name the exam
   does not define is still listed, and can only end `missing`); every item whose `affected_by` the diff touches,
   whoever owns it (empty: its specialist's `owns` and the Head's; any path when `caster.toml` lacks the
   specialist), with each scene of its exam's `[regression] args` that its `scenes` accept (`[regression] items`
   does not narrow this: R-SPEC-03 says every affected item); each `proof:` line, a line naming no item, a quiet
   item, a key other than `scene` or a scene the item does not accept being refused (the engine records it
   `missing`); and the item each selected judge's `from` names, down the chain, so the artifacts it reads exist. A quiet item never runs. An item that takes `{scene}` always runs with its
   first scene too; one that takes none runs once with no value. Paths match as the charter scope matches (case
   ignored, read as Windows reads them), a glob ending in `/` as `/**`, and a glob that does not compile matches
   every path. In a specialist's own preparation the runs of its unarmed items are marked and count toward nothing
   (§6.2).
4. **Tree.** Two persistent engine-owned worktrees, `<worktrees>/.proof/display` and `.proof/headless`, gitignored
   and outside every path the project's tools scan. Each run:
   - every git command runs with `-c core.hooksPath=<an empty engine dir> -c core.fsmonitor=false`, since the
     project's hooks path is relative (`crates/caster-hooks/src/spec.rs:290`) and a checkout would run the lane's hooks;
   - `checkout -f --detach <subject>`, then `clean -ffdx` except `[proof] keep_caches`;
   - each trusted path (instrument paths, every `proof/`, every item's `inputs`) is emptied and restored from the
     integration head, so files the lane added there are gone; a path missing at the integration head fails closed;
   - sparse checkout skips `[proof] unmeasured` (in the example, source art and the owner's references), and
     `lfs.fetchinclude` covers only what items read and the goldens, so imports and builds stay incremental.

   As built (SP12.a, `crates/caster-flow/src/proof.rs`): `ProofTrees::subject` takes full SHAs or
   `refs/heads/` refs only (a tag can shadow a short branch name), resolves them, and commits the merged tree with
   the integration head as first parent, identity `caster <proof@caster.invalid>` and date `@0 +0000`, so the same
   pair always gives the same SHA; no ref names it, and a conflict is `SubjectOutcome::Conflicts` with the paths
   (`ready()` makes it `MERGE_CONFLICT`). Every git call, on the main checkout or in a tree, goes through a pinned
   handle (`caster_io::gitx::Git::open_pinned`): `-c core.hooksPath=<worktrees>/.proof/no-hooks -c
   core.fsmonitor=false -c submodule.recurse=false` and the NTFS and HFS+ `.git` alias checks, placed after the
   call's own `-c` options, and the call is refused (`POLICY_DENIED`) unless `no-hooks` is still an empty real
   directory. A tree is made once with `worktree add --force --detach --no-checkout`. `prepare` refuses
   (`POLICY_DENIED`) a tree or `.proof` that is not a real directory, and a tree that is not its own: its top level,
   its git common dir, and its git dir, which must be an admin dir under `<common>/worktrees/` pointing back at the
   tree (a rewritten `.git` file could name another worktree's), checked with a fresh handle before the checkout
   and again before the clean. It checks out only a full SHA, clears skip-worktree and assume-unchanged marks a
   run left and checks out again, empties each gitlink's directory (submodules are never checked out, and `clean`
   keeps a gitlink's content), and keeps each `keep_caches` entry as a directory anchored at the tree's root
   (`--exclude=/<path>/`; an entry with a glob, `..` or `.git` is `CONFIG_INVALID`; a kept cache reached through a
   link is refused). Kept caches are not integrity-checked, and a tracked file lane code edits in place with its
   stat put back survives a checkout of the same blob (§7.9); the trusted overlay rewrites the trusted paths.
   `lease = "display"` uses `.proof/display`, every other item `.proof/headless`.

   As built (SP12.b): `prepare(tree, subject, &Harness { integration, proof, items })` returns `Prepared { dir,
   pointers, unfetched }`. The integration head must be the subject's first parent or the subject itself (`USAGE`).
   Before the tree is touched it lists the integration head's tree and refuses a run whose items need a file it lacks
   (the instrument, a `uses` entry naming one file, an input: `NOT_FOUND`) or one under no trusted path
   (`POLICY_DENIED`), and a symbolic link or gitlink under a trusted path there (`POLICY_DENIED`). The trusted paths are
   `specialists/*/proof/**` and the bare `specialists/*/proof`, every `[proof] instrument_paths` glob and each item's
   inputs, matched by `caster_core::config::PathScope`, which `CharterScope` now wraps (case ignored, each path as
   Windows reads it). After the reset the overlay walks only the directories on the way to or inside a trusted glob's
   literal prefix (never `.git`, never through a link), removes every file the scope holds, kept caches included, and
   each held directory left empty; a link the scope holds, on the way to a prefix or to a restored file is refused
   (`POLICY_DENIED`), never followed. It then restores the integration head's trusted files with `git
   --literal-pathspecs --attr-source=<integration> checkout --ignore-skip-worktree-bits <integration>` through the
   pinned handle, so the integration head's `.gitattributes`, not the lane's, give their filters and line endings, and
   checks each is a file. `unmeasured` makes the checkout sparse without touching the repository's config: the tree's
   own `<admin dir>/info/sparse-checkout` (`/*`, then `!/<glob>` for each entry), and `-c core.sparseCheckout=true -c
   core.sparseCheckoutCone=false -c sparse.expectFilesOutsideOfPatterns=false` on the tree's checkout only (every other
   checkout there passes `core.sparseCheckout=false`), so git removes a file a run left at a left-out path and sets
   every skip-worktree mark from the patterns again; an entry with braces, `\`, `:`, a leading `!` or `#`, surrounding
   spaces, a `.` or `..` part or a `**` inside a part is `CONFIG_INVALID`, since git would read it otherwise; trusted
   paths are restored even where it leaves them out. Every checkout in a tree passes `lfs.fetchinclude=<the leading
   parts of each trusted glob git-lfs reads as written (`specialists/*/proof`, `tools/proof`) and each input>` (no
   restriction when a glob has none), an empty `lfs.fetchexclude` and `lfs.skipdownloaderrors=true`, whether or not the
   repository tracks LFS files (only git-lfs reads them): a failed download leaves a pointer, and a restored trusted
   file still a pointer is in `pointers` and fails each item that needs it (its instrument, the files its `uses` match,
   its inputs, its specialist's `proof/golden/`) through `unfetched`. Lane-built content can still reach git-lfs through
   the subject's `.lfsconfig` (another LFS server; objects are checked by hash).
5. **Arguments.** Values match `[a-z0-9][a-z0-9._=-]*` (BR011: no leading `-`), a `{scene}` must be in the item's
   `scenes`, and each value fills the item's own template. The engine runs no command a model wrote.
6. **Run.** Each instrument starts with a cleared environment plus an allowlist (`PATH` from the trusted config,
   `SystemRoot`, a fresh `TEMP`, and `[proof] env`), Python with `-I`, in a Windows Job Object, with a per-item
   timeout. It writes `result.json {value}` and artifacts into a fresh directory
   outside the ops dir. A seed offset and camera jitter within the item's range are drawn and recorded.

   As built (SP12.c, `crates/caster-flow/src/proof.rs`): `ProofTrees::stage_item(&Prepared, &Harness, &ItemCall
   { step, name, values, from, seed, timeout })` makes the item's scratch fresh and returns what runs; `run_item`
   runs it. The item must be one the tree was prepared for from the same integration head (`Prepared` records
   both). Nothing runs for an item that is not armed (`not_armed`: no arguments, no threshold, or `{scene}` with no
   `scenes`) or one in `unfetched` (`Missing`). Each word of `args` is filled: `{scene}` from `values` (only a key
   the item's `args` holds, passing `arg_value_ok`, in `scenes`; the runner never picks one), `{out}` a fresh
   `<worktrees>/.proof/tmp/<step>/<item>/out/` (beside `temp/` and `output.log`), `{from}` the absolute real
   directory the caller names, `{input:N}` the tree's file, `{seed}` the caller's `u32` (no exam field gives a
   range, so there is no jitter); paths are absolute and `/`-separated, and an instrument or input must be a plain
   repository path (`caster_core::proof::plain_path`, as EX004) under a trusted path, reached through no link. The
   program follows the exact extension: `.py` as `python -I` (`python3`, then `python`, off Windows), `.ps1` as
   `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File` (`pwsh` off Windows; a client's default
   `Restricted` would refuse every script, and a policy Group Policy sets still wins over the process's), `.sh` as
   `sh` (else Git for Windows' own, else `/bin/sh`), `.exe` directly, any other refused (`POLICY_DENIED`); an
   interpreter is looked for on the proof `PATH` only. The working directory is the tree. The environment is only
   `PATH` (the one `[proof] env` sets, else the engine's, kept to its absolute entries, since a relative one would
   name a directory of the tree), `SystemRoot`, the `[proof] env` entries, then `TEMP`, `TMP` and `TMPDIR` naming
   the fresh `temp/` and `CASTER_PROOF_OUT` naming `{out}`, which no entry replaces (an item whose `args` has no
   `{out}`, as a judge that only reads, still knows where to write). The instrument runs through
   `caster_io::proc::run_tree`: stdout and stderr on the log, its process tree killed at the caller's timeout (no
   exam field sets one): on Unix its own process group, killed again when it ends; on Windows `taskkill /T /F`,
   which misses a process that left the tree or outlives a child that ended on its own (no Job Object without
   `unsafe`). One the runner cannot start or wait for is its own `IO` error, not the item's end. It ends
   `TimedOut`, `Crashed` (any code but 0, or killed: a value is then not read), `Missing` (exit 0 and no
   `result.json` that is a file of at most 64 KiB holding a JSON object with a finite number `value`) or `Value`;
   any other field, `pass` included, is ignored. The caller compares the value with the threshold. A producer's
   lane code can rewrite the tree's trusted files for the items after it: the caller prepares the tree again before
   each item. `ProofTrees::fingerprint(step, proof)` records `caster_io::proc::os_build` (the OS name, kernel
   version and architecture, read without a process) and each `[proof] fingerprint` command's output (stdout and
   stderr, trimmed, secrets redacted, 1,000 characters; `exit <n>: ` before it on another code, `timed out` after a
   minute, `not found on the proof PATH`), each split on whitespace with no shell, its program a bare name on the
   proof `PATH` (on Windows `<name>.exe`) or an absolute path (a relative one is `CONFIG_INVALID`), run like an
   instrument in `.proof/tmp/<step>/.fingerprint/`, never in a tree.
7. **Results.** The engine kills the job object's tree, hashes the artifacts, moves them to
   `@ops/evidence/<ID>/<sha>/<item>/` with a manifest, and compares `value` with the integration head's threshold
   itself; an instrument's own `pass` is ignored.
8. **Fail-to-pass.** Flagged items run on the integration head too and must fail there; base results are cached by
   (item, args, integration sha).

   As built (SP13.c, `crates/caster-engine/src/proof.rs`): a run is fail-to-pass when a class it is selected for
   (`Reason::Class`, its paths touched, or `Reason::Planned`) lists it in `fail_to_pass`; one selected only by
   `affected_by`, a brief line or a judge's need is not. Its base run is a job item of the same proof job with
   `base = true`: `ProofTrees::prepare` with the integration head as the subject (its own harness), the same
   overlay, evidence under `@ops/evidence/<ID>/<integration head>/<run>@base/`; a fail-to-pass judge's sources run
   there too, each feeding the next. The base runs come right after the fingerprint, before the slice's own runs,
   so this slice's lane code has not run in the trees during the job (earlier jobs' may have: kept caches, §7.9;
   the job's result files stay writable by lane code while its runs go on, as every result file is).
   It must fail there: only a value the engine judges off its threshold counts. A pass there makes the receipt
   item `fail` ("passes without the change"); a timeout, crash, missing result or unarmed run there shows nothing,
   and the item ends `missing`; an item already failing on the subject keeps its own result. The receipt lists
   only the slice's runs. Readings are cached in `@ops/proof/base-cache.json` (engine-only, not a contract, newest
   256 entries) by item, arguments, integration head and a definition hash: SHA-256 of the integration head's
   `[proof]`, each run of the chain (the item, then its judge sources) with its definition and `threshold_from`
   bound, and the step's seed when one of them takes `{seed}`. Only a pass or a fail is cached, never a seeded
   chain's (no later step draws its seed), by the tick, after the step's record says done; reads of the cache and of
   the result files it names are capped and never follow a link. The ops dir is writable by lane code, so an
   entry counts only when the engine's own records give it again: a done proof step of the same integration head
   whose `job.json` (in its job directory) has the digest the record holds, whose job item at the entry's number is
   a base run of the same item and arguments hashing to the same definition, and whose result file, judged again
   under that job's fingerprint, gives the same reading; anything else is a miss and the item runs again. That
   raises the bar, it does not close it (a lane can forge records too, §7.9). A cached reading taken under another
   fingerprint than the step's (only for a run that passed on the subject) fails the step without a receipt, and
   the failed step forgets the cached readings it used that were taken under another fingerprint, so the next proof
   runs them on the integration head again. A judge's source runs on the same commit as the judge (`jobs::check`).
9. **Receipt.** `proof.ran {id, lane_head, integration, subject, items, variation, fingerprint, label}`.

   As built (SP13.a, `caster_contracts::proof::Receipt`, contract `caster.receipt/1`): `proof.ran {id, step,
   lane_head, integration, subject, items: [{item, args, value, result, evidence}], variation: {seed}, fingerprint:
   {os, commands: [{command, output}]}, label}`. `step` names the proof step, so a receipt counts only with that
   step's done record of the same slice and lane head; `args` are the run's settable values (`scene`), its identity
   besides the item; `result` is `pass`, `fail`, `timeout`, `crash`, `missing` or `not_armed`; `variation.seed` is
   the one seed the step drew for every `{seed}`; `label` is `passed`, `failed` or `claimed`. A field a line lacks
   reads with a default that never passes (`missing`, `failed`). The fingerprint is caster-flow's, now this contract
   type. `StepKind::Proof` (no role, not an agent) and `ActionKind::Proof` exist; nothing ranks or runs them yet.

   As built (SP13.b, `crates/caster-state/src/proof.rs`, `crates/caster-engine/src/proof.rs`): `next` reads one
   proof view per evidence read: the integration head (`refs/heads/<integration>`), the exams and config committed
   there, and the receipts indexed once. A receipt counts only when its `step` names a done proof step record of the
   same slice that measured the same lane head and integration head and holds the SHA-256 of that very line
   (`StepRecord.proof.receipt`): lane code can append a ledger line (§7.9), even one naming a real step, but not
   write the engine's step records through any op. A built or reviewed slice whose lane head has no receipt for the
   exact pair and whose selection is not empty ranks `proof` before review and merge, which wait for it; a new lane
   head or integration head makes it due again (`PROOF_STALE` at the merge is SP14.a's). Exams git cannot list, or a
   selection it cannot read, make the slice due with the reason, so its proof step fails with it and the merge
   still waits; nothing at the merge refuses a slice for want of a receipt until SP14.a. The diff's paths come from
   `Git::slice_paths` (`<integration>...<lane>`, both sides of a rename), the merge's own reading; the brief's
   `proof:` lines from `caster_formats::brief::proof_line` (SP10.c) on the brief committed at the integration head,
   a line that does not read so kept whole, so it is refused and recorded `missing`. The exams are read by
   `caster_flow::exam::exam_at`'s rules (a regular file, at most 256 KiB, under a specialist ID); caster-state
   cannot call caster-flow, so it applies them itself, and a caster-engine test holds the two readers to one answer.
   The engine runs the step as a job that takes no `max_agents` slot; like a merge it is no agent step, so the agent
   holds and a paused specialist do not hold it back, and it does not close the tick's plan. Every job shares the
   two proof trees, so one proof job runs at a time: `[proof] max_jobs` above 1 waits for trees of each job's own.
   In the tick it makes the subject (a conflict fails the step `MERGE_CONFLICT` with the paths, and the slice's next
   proof is a fix step, as a conflicted merge's is), draws the seed when an item takes `{seed}`
   (`caster_adopt::try_nonce`, the first 8 hex characters), reads each `threshold_from` bound at the integration
   head, and writes every run into `job.json`: the fingerprint first, then each item in an order that puts a judge
   after its source (`check_run` refuses a source that is not an earlier run). A run recorded without running is
   never dropped: a refused brief line or a class item the exam does not define (`missing`), an item that is not
   armed (`not_armed`), a bound that does not read, a judge whose source has no run or whose sources loop back to it
   (`missing`). The worker runs each item in-process: the tree prepared again with that item's harness alone, a
   judge's `{from}` a private copy of the source run with the same scene, else the source's first-scene run, the
   instrument's pid in `running.json` so a later worker or a cancel kills its tree, the tree killed after 30 minutes
   (no exam field gives a timeout). A runner error (a tree that cannot be prepared, an instrument that cannot start)
   is that run's `missing` with its reason, never the job's failure. With a result for every run and a recorded
   fingerprint, the tick judges each value against the integration head's threshold itself
   (`caster_core::proof::meets`), appends one `proof.ran`, then records the step done with the line's digest (a line
   that cannot be appended fails the step): `passed` when every run passed and some run was selected by a class's
   paths or an item's `affected_by`, `claimed` when every run passed and none was, `failed` otherwise; the step's
   result lists each run that did not pass with why (`ReceiptItem.note`). Fail-to-pass: step 8 (SP13.c).

`lane setup` moves onto the same runner (it runs inside the tick today, `crates/caster-engine/src/mech.rs:443-481`),
so a lane's first long import or build never freezes the loop.

As built (SP11.b, docs/design/engine.md §3.4): the tick polls job steps in its step 1 beside agent steps, and job
steps take no `max_agents` slot. Recovery follows a live worker again and gives a gone one a new worker once (a fresh
token for the same `job.json`), which runs only the items with no result; an item an earlier worker started is failed,
never run twice. A launch's worktree step keeps `git worktree add` and `lane setup`'s record, links and copies in the
tick (`no_steps`) and runs its `[lane] setup` commands as a job, one item per command; the build starts on the tick
that reads the job's end, from the plan's rule for a done worktree step that is its slice's last step. `engine stop`
leaves a job's worker running. A process that left its tree is still missed (no Job Object).

### 7.4 Evidence

- **Canonical copy.** `@ops/evidence/<ID>/<sha>/<item>/` plus `manifest.json` (sha256, item, instrument hash,
  command, bytes), outside git.
- **Caps.** An item over `evidence_cap_mb` fails (`EVIDENCE_TOO_LARGE`); instruments write contact sheets and 1:1
  crops of at most 1,000 px, at most 12 images per review (fact F-IMG).
- **Retention.** An unmerged slice keeps its latest bundle, a merged one `evidence_keep_days`; the engine's `evidence
  gc`, which has no op, deletes the rest.
- **For the reviewer.** The engine creates `<worktrees>/.evidence/<nonce>/`, outside the lane's worktree and the ops
  dir, refuses any reparse point on the path, writes every file create-new and read-only, adds the goldens the rubric
  references (from the integration head), and requires the listing to equal the manifest. It re-hashes before the
  review and again before `review record`. The lane's scratch (`build/{id}`,
  `crates/caster-contracts/src/config.rs:342`) is never used, and a build step's process tree is now killed when it
  ends normally too, not only on stop, timeout or stall (`crates/caster-engine/src/claude.rs:690-697`, `:736-770`).
  R-REV-02 blinds reviewers only to reviews, decisions and the ops dir (`crates/caster-policy/src/engine.rs:1155-1167`),
  so no rule changes.
- **The app** shows evidence by hash beside goldens and plays audio with meters; the owner's gitignored references are
  shown from the owner's disk, never carried by an agent or packet.

As built (SP13.b, `crates/caster-engine/src/proof.rs`): a run's evidence is `@ops/evidence/<ID>/<subject>/<run>/`,
`<run>` the item and `@<key>=<value>` per value (`run-<n>` when that is no plain file name), always a fresh directory.
After the instrument's tree is dead and before the next item runs, the worker hashes every file of the run's `{out}`
(`fsx::sha256_hex`), moves it there and writes `manifest.json` (`caster_contracts::proof::EvidenceManifest`: the
slice, step, subject, item, args, instrument and its hash, argv, files with their hashes and sizes, total bytes). A
run over `[proof] evidence_cap_mb` keeps only the manifest (`over_cap`) and fails with `EVIDENCE_TOO_LARGE` (flow,
exit 5) in its receipt line's `note`. Retention is `evidence gc` (SP15.c, below); job directories stay under
`@ops/engine/jobs/`.

As built (SP15.a, `crates/caster-engine/src/evidence.rs`): the reviewer's copy is staged in `Engine::launch_agent`,
before a review step's agent starts (so a step started again after a restart stages afresh), when the slice has a
receipt that counts (`caster_io::receipts::Receipts::index`) at the lane worktree's `HEAD`, the newest one; without
one nothing is staged.
Each receipt run with evidence becomes `<run>/` in the copy: its `manifest.json` and every file it lists (none when
`over_cap`); the source directory must hold exactly those, with no link, and each file must hash to its manifest
line. The rubric's goldens are read for each specialist with a run in the receipt: `specialists/<id>/proof/rubric.toml`
at the receipt's integration head, `[[item]]` tables whose optional `golden` is a path under `proof/`
(`caster_formats::rubric::goldens`, which reads only that; the rest of the format and its lint are SP16.b's), each a
regular file there (`git cat-file blob`, `Git::show_bytes`), a Git LFS pointer read from the LFS store under the git
common dir and checked against its oid; they go to their repository paths in the copy. A rubric that does not
read, or a golden that is missing or not fetched, fails the step. No link may lie below `[engine] worktrees` on the way
to a directory made or a file written (`fsx::link_below`, the check `Txn` uses). The listing (every file and its
SHA-256) goes to `@ops/engine/steps/<step>.evidence.json`; the copy is hashed against it right after staging and again
before `review record` applies (`apply_review`, and the scripted fake's review), and a difference fails the step with
`TXN_CONFLICT` and nothing recorded. The review's prompt names the copy. The copy is removed when the review ends (not
when a stop cancels it to resume); `Engine::recover` removes every copy no live review step names; the listing stays.
A step's run kills what it left running whenever its process ends, at a normal end too
(`caster_claude::headless::kill_left_tree`), for every agent step, not only a build's, best effort: on Windows each live
descendant by parent links, started no earlier than its parent (and before a later holder of the run's pid); on Unix
the run's process group, only while no other process holds its pid. A process whose parent ended first (Windows) or
that left the group (Unix) survives; the recheck, not the kill, is what guards the copy. The listing also keeps each
file's write time, and the recheck refuses a file written since (even with its bytes put back) or no longer read-only;
the review's start refuses a copy whose receipt measured another lane head than the packet's commit.

As built (SP15.c, `caster_engine::evidence::gc`): the engine runs `evidence gc` at a tick when its last run, kept in
`@ops/engine/evidence-gc.json`, is a day old or more. A bundle is a directory `@ops/evidence/<ID>/<sha>/` named by a
full SHA. An unmerged slice (no `merged` ledger line) keeps the bundles of its newest receipt that counts (its
`subject` and its `integration`, whose base runs it holds), whatever their age, and loses every other: nothing reads a
bundle no counted receipt names. A merged slice keeps all of its bundles until `evidence_keep_days` after its newest
`merged` line, then loses them. Nothing of a slice goes while a proof or review step of it may still run (queued,
running, waiting, limited, or cancelled to resume). An `evidence` directory that is or lies under a link is left
whole, a slice directory that is a link is skipped, a bundle that is a link is removed itself, and no other entry is
touched.
The directories of the jobs that measure the integration head itself are no slice's (batch-9 fix): the night job's
`nightly` (its step has no slice) and a debt job's `debt@<specialist>` (any name with `@`). Nothing of one goes while
its job may still run, the same live rule keyed by the directory the step writes; then it keeps the bundle of its
newest done step whatever its age (the night receipt the failure card reports, the measure a debt commit holds),
each other done step's for `evidence_keep_days` after that step ended, and none that no done step measured. A
`merged` line or a receipt under such a name keeps nothing.

### 7.5 The merge gate

`merge stage` (`crates/caster-merge/src/merge.rs:361`) keeps `PROTECTED_PATH_TOUCHED` and gains:

| Refusal | When |
|---|---|
| `PROOF_MISSING` | no receipt for (lane head, integration head) with every required and affected item `pass` |
| `PROOF_STALE` | the integration head moved and the diff touches an `affected_by` of a receipt item; only a proof job re-runs, with no lane commit and no new review |
| `CHARTER_SCOPE` | a change under any `specialists/*/canon|proof` or the instrument paths, unless the slice is that specialist's charter `S` slice with a `charter.opened` record (the Head's for instruments) |
| `FOREIGN_HANDOFF` | a change to a file another specialist's `produces` lists, off that specialist's tracks |
| `RATCHET` | the static check fails, or the kill table's receipt is missing or failing |
| `REBASELINE_PENDING` | `rebaseline` items without the owner's accept for this commit |
| `EXAM_INVALID` | an exam that does not parse at the integration head: every slice touching its class paths or `affected_by` is refused (SP14.c); and a slice whose changed exam does not parse or lint clean (SP10.b, as built below) |

As built (SP4.c, `crates/caster-merge/src/lane.rs` `charter_refused`): the scope is
`caster_core::config::charter_scoped`, every directory's `specialists/*/canon|proof` whether a specialist is
configured for it or not, a file or link at `specialists` or `specialists/*`, and the instrument globs, each path
read as Windows reads it (trailing dots and spaces, stream suffixes, the 8.3 name of `specialists`); a slice may change only what `config::charter_exempt` grants
its charter step in the hooks (so `notes.md` is refused, and the Head's instrument globs that exemption leaves out,
and caster's process paths an instrument glob covers, are the owner's alone), and only with the `charter.opened`
record and the owner `charter` act it names (`caster_core::owner::charter_opened`). It runs before
`PROTECTED_PATH_TOUCHED`, is recorded as `merge.refused`, is a `merge plan` blocker and runs again at `merge finish`
on everything the commit would carry; an Allow never lifts it.

As built (SP14.b, `caster_core::config::foreign_handoffs`, `crates/caster-merge/src/merge.rs` `refuse_handoff`):
`FOREIGN_HANDOFF` (owner, exit 6) refuses a change to a file a specialist's `produces` lists (`Handoffs`, its globs
matched as `CharterScope` reads a path: case ignored, Windows' reading; a part with `~` and a digit, a possible 8.3
short name, read as any name in its directory) from a slice `specialist_of` does not give to that specialist
(another specialist's, the Head's, none, an ID outside the grammar); a file two specialists list is changed by a
slice of either. It runs right after `CHARTER_SCOPE` at stage, plan and finish (on everything the commit
would carry), is recorded as `merge.refused` with the hand-off files at the judged lane head, and no Allow lifts it;
the refusal names each file's producer and says the change goes under `Open:` and to the producer by the owner's
request. No §9.6 row: a mechanical refusal. The engine reads a `threshold_from` bound at the step's start from the
integration head's blob (`caster_core::proof::threshold_value`: a `.toml` or `.json` file, a dotted key, a finite
number); a missing file or key or a value that is no number records the run `missing` without running it.

As built (SP10.b, `crates/caster-merge/src/proof.rs`): `EXAM_INVALID` (owner, exit 6) also refuses a slice whose
diff changes a `specialists/<id>/proof/exam.toml` that does not parse or lint clean (§3.3, EX001-EX014) against the
integration head's config, read at the lane head at stage and plan and in the integration worktree at finish. It
runs after `CHARTER_SCOPE` and before `PROTECTED_PATH_TOUCHED`, is recorded as `merge.refused` at the judged commit,
and no Allow lifts it. An exam is a regular file spelled exactly so: a name Windows or a case-insensitive file system
reads as it (the charter scope's reading, case ignored, and a `~` name with the extension `.tom` in its place), or a
link, a submodule or a directory replacing it, is refused. A deleted exam is not linted (the ratchet's).
The integration head's own exam made invalid by an owner change of `caster.toml` is SP14.c's.

As built (SP14.c, `caster_core::proof::unusable` and `Unusable::guards`, `crates/caster-merge/src/proof.rs`
`guarding_exams`): an exam at the integration head cannot be used when it is no exam to the readers (an entry at
exactly `specialists/<id>/proof/exam.toml` that is not a regular file, is too large or does not parse:
`exams_read_at`, the same rules and words in caster-merge and caster-state) or when it lints with findings against
`caster.toml` there. It guards, and `EXAM_INVALID` refuses at stage, plan and finish (right after the changed exams,
recorded at the lane head with the exam's path), a slice whose diff touches its specialist's class paths in the config
or an item's `affected_by` (undeclared, or the exam unparsable: the specialist's `owns` plus the Head's, any path for
an exam of no configured specialist, as `select` reads it), whose plan entry's class is the specialist's, or whose
brief has a `proof:` line naming its item; quiet marks are not trusted. A slice that changes that exam is judged on the
exam it carries (and the ratchet leaves the change of an unparsable exam to the owner). `next` holds such a slice (no
proof, review or merge ranks; `ProofView::held`) and raises one `ask_owner` card per such exam, naming the slices,
with `caster merge plan <IDs>` as its `do`; the card sets `needs_owner`. The engine records an item of such an exam
`missing` instead of running it.

As built (SP14.a, `crates/caster-merge/src/proof.rs` `judge`, `PROOF_MISSING` and `PROOF_STALE`, gate, exit 5): after
`RATCHET`, at stage, plan and finish (the staged pair again). The merge selects with `caster_core::proof::select` from
the exams usable at the integration head (`caster_merge::exams_at`, the rules of `caster_state::proof::exams_at`), the
config and the brief's `proof:` lines committed there (`caster_formats::brief::proof_lines`), the plan entry's class
read as the engine's evidence reads the plan, and `Git::slice_paths`; zero selected runs need no receipt. Receipts are
read through `caster_io::receipts::Receipts::index` (moved there from caster-state so the merge, `next` and the engine
share it): a line counts with its done proof step record of the same slice and pair holding its digest. A receipt passes
(`caster_core::proof::shortfall`) when labelled `passed` (or `claimed` when no selected run has a class-path or
`affected_by` reason: the engine's label of a selection only the plan class or the brief made), every selected run (item
and arguments) and every run it holds ended `pass` (a run of the slice's own preparation may end `not_armed` and
covers nothing, §6.2), and no brief line was refused. The receipt for the pair is judged;
without one, the newest one of the lane head on an older integration head stands unless the integration head no longer
holds that head, or `caster_core::proof::stale` finds a run whose `affected_by`, exam file, instrument, `uses`,
`inputs`, `threshold_from` file or `caster.toml` the change since touches (the exam's declared dependencies are trusted:
an undeclared file a run reads does not make it stale), an item no longer in an exam, or a selected run the receipt
lacks: then `PROOF_STALE`. `next` reads the same rule (`caster_state::proof::view`): a receipt that still stands makes
no proof due, a stale one ranks only the proof job. Each refusal is recorded as `merge.refused` at the lane head, with
the exams whose items it selects. Not measured: a conflict resolution or `merge.regen` output written after the stage
(the gate and the review cover it).

`require_base` (`merge.rs:203-218`) still aborts a stage whose base moved. Engine commits are batched per tick.
Acceptance is unchanged (R-ACC-01).

### 7.6 The ratchet

**Static, in `merge stage`, no code run.** The two exams are normalized and compared:

- items are never removed; an item's `kind`, `tier`, `instrument`, `uses`, `inputs`, `args`, `from`, `lease` and
  `threshold_from` change only where an Allow's `loosen` names that item and field; `scenes` and `affected_by` only
  grow; a threshold moves only in its `direction`, which never changes; a band never widens;
- a class's `required` and `fail_to_pass` only grow, and classes are never removed; `[regression]` only grows;
- known-bad files and mutant specs are never removed or retargeted; a golden is replaced only by the owner's accept;
- `debt.toml` (§6.2) only shrinks: an entry or a failing path may be removed, nothing added or changed, and only the
  engine creates it;
- a new golden's bytes equal evidence in a `proof.ran` receipt whose required items all passed, or come from the owner's
  accept, or from the owner's own commit: an integration commit no `merged` or `engine.committed` ledger line names
  (author, committer and trailers are never read);
- rubric items may be added; changing or removing one needs a `loosen`; each is one binary question of at most 200
  characters, with no imperative and no "pass" or "answer";
- a `caster.toml` class with no exam class is refused once the specialist has an exam.

As built (SP16.a, `crates/caster-merge/src/ratchet.rs`, `RATCHET`, owner, exit 6): the first two bullets and the
noise floor. Both exams are read where `EXAM_INVALID` reads them (the lane head at stage and plan, the integration
worktree at finish, against the integration head), parsed, and compared on values: defaults applied (`affected_by`
empty reads as the specialist's `owns` and the Head's), `uses`, `scenes` and `affected_by` as sets (globs case
ignored, a trailing `/` as `/**`, no containment, so a rewrite into a wider glob is refused), `inputs` in order,
`args` by words. An item `[nightly]` lists counts as `lease = "quiet"`. A field the integration head's item leaves
empty may be filled while that item is not armed (no threshold, no arguments, or `{scene}` and no scenes), its lease
never. A threshold's value or band moving the wrong way, or a value set where `threshold_from` gave one, is a change
of `threshold`; its metric removed or renamed, its direction changed, a value or band end dropped are never loosened.
`[regression] budget_min` only grows, and 0 (none given) stays 0. A field caster does not know, compared on its
serialized value, counts as changed. A loosening `<item>.<field>=<value>` lifts the per-item changes of that field
when `<value>` is the lane's new value as the field reads (`none` for empty, `<min>..<max>` for a band,
`<path>#<key>` for `threshold_from`, `,` between entries), and counts only on the acts bound to the slice's latest
`PROTECTED_PATH_TOUCHED` refusal at the judged commit (`caster_core::owner::bound_loosen`); removals, class and
`[regression]` shrinks are never loosened. A noise floor new to its item's metric must cite the engine's `proof.ran`
(`src.engine`) of one lane head of that slice whose runs of the citing item with the same arguments differ; the proof
step repeats no run yet, so every such citation is refused until one does. The check runs after
`PROTECTED_PATH_TOUCHED`, is a `merge plan` blocker, runs again at `merge finish`, and is recorded as `merge.refused`.

As built (SP16.b, the same `RATCHET`): the third, fourth and fifth bullets, and the rubric's lint. Every other path of
`specialists/<id>/proof/` the slice changes is read where the exam is, spelled exactly (a part Windows or a
case-insensitive file system reads otherwise, or an 8.3 short name such as `KNOWN-~1` for the specialist's directory or
a part below `proof/`, is refused unread; so is a new file such a file system reads as a file of the integration head
or as another path the merge carries). `rubric.toml` parses strictly
(`caster_formats::rubric::parse`: `[[item]]` with `id`, `question`, `severity` `must`|`should`|`nice`, optional
`golden`); an item removed is lifted by `<id>.question=none`, a `question`, `severity` or `golden` changed by
`<id>.<field>=<new value>`; every item the slice adds or changes lints clean, its id (`<specialist>.<name>`, once)
included, never loosened (`caster_formats::rubric::lint`, RB001-RB007: one line of printable ASCII of at most 200
characters, opening with an English auxiliary or modal, ending with its only `?`, no `!`, `;`, quote, backtick, `: `,
`. ` or second clause such as `, is` or `and does`, none of pass, fail, answer, ignore, yes, reviewer or verdict, a
severity, a plain golden path; a floor, not a judge of intent), and a golden such an item names must be a file the
merge carries. An item the integration head holds as it is is not linted again. A hire commits `proof/rubric.toml`,
and for the `visual` kind `proof/mutants.toml`, with no entry and a header that gives this format and the lint's
rules, and the preparation slices that write them are told to follow it: nothing else a slice reads shows it.
`lane commit` reads the proof files a lane changes the same way before its gate (`caster_flow::exam::lane_problems`,
the rubric's lint through the one `caster_formats::rubric::lint_changed` the ratchet uses): an exam, rubric or mutant
specs that does not parse, an exam that does not lint, a rubric item the lane adds or changes that does not lint or
names a golden that is no file, or a noise floor new to its item's metric that the ledger's receipts do not back (the
one `caster_core::proof::noise_floor_problem` the ratchet uses) is refused there (`EXAM_INVALID`), where the lane can
fix it; a refusal that does not parse names the file's format. What a loosening can lift stays the merge's alone.
`mutants.toml` parses strictly (`caster_formats::exam::parse_mutants`: `[[mutant]]` with `item`, `op`, `params` as
`[low, high]` integer or number ranges, `golden`), and every spec of the integration head's must stay as it is, as
often as it is there, compared on parsed values (an integer range respelled as numbers is another spec). A `known-bad/**` or `golden/**` file must stay with the same content (a Git LFS pointer read
as the SHA-256 it names); the owner's accept, which replaces a golden, is SP19's. A new golden is never empty nor the
content of one of the specialist's known-bads at the integration head. Its provenance: its content equals a file listed
by the `manifest.json` of a run of an item of the specialist's in a `passed` receipt that counts
(`caster_io::receipts`), the manifest at `evidence/<ID>/<subject>/<run>/` naming the same slice, step, subject, item and
arguments and not over the cap; or an integration commit on the integration head's first-parent history that no
`merged` and no `engine.committed` line names brought the same blob to a path that is no known-bad
(`git log --first-parent --find-object`), as it is or as the canonical Git LFS pointer of its content. `engine.committed {sha, commit_kind, act}` (`commit_kind`: `notes`, `known_bad`, `golden`, `debt`;
`act`, the owner act's `ts`) is in the ledger's contract; SP19 writes it (SP19.c: `debt`, §6.2). `debt.toml` parses
strictly (`caster_formats::exam::parse_debt`: `measured`, `step`, `[[debt]]` with `item`, `args`, `value`, `failing`);
an entry may be removed, and a failing path from an entry that lists paths; an entry added, a value changed, a path
added, an entry turned between per path and per item, `measured` or `step` changed, or the file created where the
integration head holds none (it would stop the engine's measurement) is refused, never loosened. The
manifests, like the ledger and the step records, are writable by lane code (§7.9).

**The kill table, in a proof job.** Every judge item of the candidate exam runs against every golden (must pass) and
every locked known-bad and mutant (must fail on its item). Mutant parameters are drawn per run from OS randomness and
recorded, so an instrument cannot memorize mutant outputs. Judge items read files, so this takes seconds and no lease.
Producer items are ratcheted statically (cameras, seeds, frame counts and durations never shrink). A game-state mutant
("outline off") is captured once by an engine proof job and kept as an engine known-bad; a behaviour escape keeps the
failing artifact (the DPS table, the trace), never a commit.

- **Which items count.** An item is killed by a known-bad from an escape, the owner or the engine, or by a mutant a
  Head operator made from an engine-evidence golden that fails by a near miss (its value within twice the threshold),
  so "paint it black" does not qualify. Other items are `unkilled`.
- **Exam data changes** run the integration head's instruments, so nothing a model wrote runs before the owner's Allow;
  the card shows the kill table.
- **Instrument changes** show the code diff on the Allow card, never a table that code produced. Only after the owner's
  Allow for that commit does the engine run the kill table and the slice's proof with the allowed instruments.

As built (SP17.a, `crates/caster-engine/src/proof.rs`, `caster_core::proof::kill_table_dir`, the same `RATCHET`): a
slice whose diff against the integration head changes a specialist's `proof/exam.toml`, `rubric.toml`,
`mutants.toml` or a file under `golden/` or `known-bad/` (case ignored), and no instrument path, gets the kill table
in its proof job: rows after the fingerprint and the selection's runs, job items `kill-<n>` of the same worker; with
nothing selected the job runs the table alone and records no receipt. The candidate exam is the subject's, parsed
(`EXAM_INVALID` lints it at stage). Rows: each armed judge (§7.3) that reads `{from}` against each golden directory
of its `from` item (`golden/<from>/` or `golden/<from>@<name>/`, its files given as `{from}`), which it must pass,
and against each of its own known-bads (`known-bad/<item>/<name>`, a file given as `{from}/<name>`, a directory as
`{from}`) and mutant specs, which it must fail. Rows that do not hold, with why: a known-bad or spec of a judge that
reads no `{from}`, a spec whose golden is not under its judge's `golden/<from>[@<name>]/`, and a known-bad or spec that
names no item of the candidate exam or the rubric. An item that is no armed judge takes none (arming it changes the
exam, so the table runs again; disarming one is the static ratchet's). Case files are the subject's blobs, written
fresh to `<worktrees>/.proof/tmp/<step>/.case-<n>/`, never over each other; a link, a submodule, a path not every file
system takes, two paths this file system reads as one, a Git LFS pointer, or more than `[proof] evidence_cap_mb` leave
the row without a result. A mutant: the spec's golden is moved out of a copy of its directory, the operator
`tools/proof/mutate/<op>.<ext>` (one instrument extension, a regular file at the integration head, under the
instrument paths) runs in the proof tree with `--in <golden> --out <file>` and `--<name> <value>` per parameter, each
value drawn from OS randomness (`caster_adopt::try_nonce`) inside the spec's inclusive range when the job is planned
(an integer for an integer range, a number for a number range), recorded, never cached; then the judge runs on the
copy, the operator and the judge sharing the row's one timeout. Instruments and operators are the integration head's
(the trusted overlay); judges take no lease. The engine judges each value against the candidate definition
(`threshold_from` read at the integration head): a row holds when a golden passes or a known-bad or mutant fails; a
timeout, a crash, no value or an unarmed run shows nothing. The step records `ratchet.ran {id, step, lane_head,
integration, subject, exam, rows: [{item, against, expect, value, ok, note}], params}` and keeps the line's digest
(`StepProof::kill_table`); like a receipt, a table counts only so (`caster_io::receipts::KillTables`). A table is
for its pair (lane head, integration head): `next` wants the proof step until the pair has one, so the table runs
again when the integration head moves. At `merge stage`, `plan` and `finish`, once the static checks hold, such a slice
needs the pair's table to pass, and a failing one of the pair decides whatever line follows it (`RATCHET`, recorded at
the lane head naming the exams; no loosening lifts it).

As built (SP17.b, the same files; `caster_flow::proof::Harness::allowed`, `caster_state::proof::instruments_allowed`):
the rows judge kills. A known-bad row kills only when the integration head holds the case as it is (every file, none
added or dropped) and the newest commit of its first-parent history that brought each blob to its path (`git log
--first-parent -m --find-object`) is named by no `merged` line: the owner's own commit or the engine's; one a slice
brings or changes holds or fails as before and kills nothing. A mutant row kills only when the integration head holds
its golden's directory as it is (its provenance was checked at its merge, or it is the owner's) and its judge fails it
by a near miss: beyond the threshold by at most the threshold's own distance from zero (up to twice a lower-is-tighter
threshold, down to half a higher-is-tighter one, within one band width outside a band; a threshold of zero or a band
of no width has none, so only a known-bad kills such an item). A far mutant's row still holds. An item is killed when
every row of it holds and one kills; every other item of the candidate exams, producers included, is listed in
`ratchet.ran`'s `unkilled`, and a row that holds but kills nothing says why. A receipt lists in its own `unkilled` the
items of its runs no table killed: for each, the newest table that counts and planned it with the same definition,
threshold bound and instruments (the digest of every file under `[proof] instrument_paths` the runs used) decides, the
step's own first; tables written before kills were judged decide nothing. Nothing reads `unkilled` before cut B's
labels. Instruments after the Allow: a slice whose diff changes an instrument path is not due at all, neither its
proof nor a table, until an Allow bound to its latest `PROTECTED_PATH_TOUCHED` refusal at its lane head covers those
paths (`next` ranks its review and merge, so the merge records the refusal the owner answers); the proof step reads
the ledger again when it starts and fails `POLICY_DENIED` without it. Then its runs and its table, which covers every
specialist with an exam at the subject, restore the instrument paths from the subject, each entry (mode and blob, or
none) the integration head's or the allowed lane head's, so a merge of both that the owner never saw is refused, and
the mutant operators are listed there too. At the merge, an instrument change needs the pair's passing table too,
named on every specialist's exam; exam data with an instrument path is no longer refused outright. Not built:
known-bads from escapes, the Allow card's table, the table in `caster proof show`.

### 7.7 Why a specialist cannot weaken its own judge

| # | Lock | Strength |
|---|---|---|
| 1 | Canon, exam and instrument paths are protected; the hook exempts only the lane and fixer registered for a charter `S` step, for their own directory, with strict containment (§9.3). | soft |
| 2 | Changes to them merge only from that specialist's charter `S` slice opened by an owner act (`CHARTER_SCOPE`). | hard |
| 3 | An Allow naming those paths and the refused commit; a later commit needs a new one. | hard |
| 4 | The static ratchet over the normalized exam. | hard |
| 5 | The kill table; unkilled items never prove. | hard |
| 6 | Golden provenance by ledger records, never commit metadata. | hard |
| 7 | Every file an item runs or reads is protected and outside the measured `owns`, or a hand-off read at the integration head (R-PROOF-02). | hard |
| 8 | The subject is measured under a harness rebuilt from the integration head, hooks off; the engine computes pass. | hard for files; soft against lane code (§7.9) |
| 9 | The rubric enters the hashed packet from the integration head; a rubric rewrite is reviewed under the old one. | soft, hashed |
| 10 | Escapes become known-bad items by engine commit (cut B). | mechanical |

### 7.8 Model judges

- **MVP.** The reviewer is the only model judge. Its hashed packet (R-REV-03) carries the rubric from the integration
  head; the review gains a verdict per item (`pass`, `fail`, `cant_tell`); `fail` is a finding of the item's severity,
  `cant_tell` an owner card with no penalty. Every contract keeps the no-penalty exit: when a task is impossible,
  underspecified or a taste call, ask with `blocks` (ImpossibleBench: such an exit cut cheating from 54% to 9%).
  As built (SP15.c): `Review.items` holds the verdicts (`{item, verdict, note}`). `review record` reads the rubric of
  the packet recorded for the reviewed commit (whole: its prompt hashes and prints from its fields), none without one,
  and requires one verdict per item and none for another (`REVIEW_INVALID`). A `fail` adds a finding of the item's
  severity with `source = "rubric"`, after the proof's; a `cant_tell` adds an `ask.added` question under the item's
  specialist, titled by the slice, the commit and the item (once per review), that blocks the slice with no step
  waiting on it; a `pass` adds nothing, and no proof gate reads it. The review step's schema requires each verdict's
  `item` and `verdict`; it cannot require one per item (no `minItems` has passed `--json-schema` live). The prompt
  names the evidence, with or without a copy: the tree at the reviewed commit (its code, data and documents, read and
  not run) and the evidence copy when one comes; each question asks about that tree, whatever the change touched. The
  rubric template's header tells the item's author the same: the reviewer reads the question alone, never its `#`
  comments, and runs nothing, so a program's output counts only where a committed file or a proof run's log holds it.
- **Later.** Judge steps on the Reviewer role, never on Digest, the fail-closed sink
  (`crates/caster-hooks/src/role.rs:24`); a judge PASS counts only once owner-labelled negatives measure its
  true-negative rate.
- **Never** inside the gate or the merge.

### 7.9 What stays soft

- **Hooks are soft;** the merge refusals, the proof job and the ratchet are the hard backstop.
- **Lane code runs with the owner's rights.** A lane's Bash and a proof job's build can write any file the owner
  can, the ops dir and ledger included, and can synthesize input into the owner's windows. caster 0.2 already lives with
  this for lanes; this design also runs lane-built code unattended. Mitigations: evidence staged outside the ops dir and
  hashed after the tree is killed; the engine computes pass; receipts only for jobs it started; approval acts (Allow,
  accept, certify) from a prompt or the app refused while a proof job runs ("espera a prova terminar, ~4 min"). The real
  fix, a separate low-privilege Windows account for agent steps and proof jobs, is later work.

  As built (SP18.c): `caster_core::owner::APPROVAL_ACTS` is the one list (today `allow_protected`; SP19.b adds
  `accept`), and `waits_for_proof` refuses an approval from any provenance but `tty`.
  `caster_io::proofjob::running_proof` (in caster-io so the hook shares it; `caster_state::engine` re-exports it) is
  the one reading of "a proof job
  runs": each proof step record's worker and its `running.json` item, by pid and start time, and the steps
  `state.json` lists as running whose record does not read, when their `job.json` is a proof job's; a stale record or
  state never holds the owner up, and a worker a stopped engine left running still counts, as does, for two minutes
  after its start, a running record whose worker pid the engine has not recorded yet. The UserPromptSubmit hook
  refuses the typed act after its shape checks and before the ops lock; the app refuses before its dialog, and the
  op (`owner_act_line`) again right before it records, so a job that starts while the dialog is open still refuses it
  (`RUN_ACTIVE`). The reply and the error say why, with the wait in the owner's words (`espera a prova terminar,
  ~4 min` in pt-BR, `wait for the proof to finish, ~4 min` otherwise; `caster_core::owner::proof_wait`): each item
  left counts its duration in the newest of the ten earlier proof jobs that ran an item of its name to exit 0, or its
  timeout, and the item under way what is left of it. They name no step or slice (record text lane code can write
  never reaches the session), and say that the terminal form does not wait. Nothing is recorded.
- **Caches** kept between proof runs are written by lane-built code, so they are cleared on every fingerprint change
  and weekly.

  As built (SP19.e): the worker calls `caster_flow::proof::ProofTrees::clear_caches` after it records the step's
  fingerprint and before any run: when the fingerprint's digest is not the one `.proof/caches.json` records, or seven
  days have passed since, it removes each `[proof] keep_caches` directory of both trees (never through a link) and
  records the digest and the time; a record that does not read counts as none. A failure fails the job.
- **Product code can special-case measurement** (detect the capture camera). Run-time variation, review's Goodhart lens,
  samples and escapes reduce it; nothing closes it. caster is not a sandbox.

## 8. Machine leases and nightly runs

- **Two tokens.** `@machine/display` and `@machine/quiet` are a new convention in `touches`; `overlaps`
  (`crates/caster-state/src/next.rs:357`) already serializes lanes declaring the same token. The engine's `plan` also
  counts a running proof job and a fix step whose slice touches the token, since `touches` count today only for
  slices in `Building` (`next.rs:285-333`).

  As built (SP18.b): one reading, `caster_state::Leases` (`crates/caster-state/src/next.rs`), in `TickView::leases`,
  serves `next` and the engine's `plan`. A `touches` entry that starts with `@` is a token, which overlaps only the
  same token, never a path or a glob; `slice new` and the plan check (`mech::check_plan`) refuse any `@` word but the
  two (`unknown_tokens`), and intake's owned-path rules skip them. The holders are a building lane, a fix step under
  way (queued, running, waiting on the owner or on a usage limit) whose slice's plan entry or brief names the token,
  and a running proof job whose selected items take the lease (its due selection at the pair its record measures;
  otherwise, erring toward busy, every lease the exams name at the integration head and at the head the job
  measures, `ProofView::leases_at`). `next` launches nothing on a
  token that is held or that a due proof takes (a waiting proof goes first; one of a specialist that starts nothing
  reserves nothing), and its proof action says what it waits for. The engine starts no proof while another slice's
  work holds one of its leases, and no fix step while another slice's running proof job holds one of its slice's
  (a fix beside a building lane coexists, as before); a step started in a tick takes its leases at once for the
  steps after it, and the reason names each wait and its holder. A proof job past one item timeout per job item and
  one more since its start, or since the engine run's start when that is later (`proof_overdue`), has its worker and
  item killed by the next reconcile and fails, which releases its lease. A due proof left to the owner after `max_attempts` failures keeps reserving its lease.
- **Display** (captures, flash sequences) needs a visible, unminimized window, since a minimized window renders
  nothing, but not an idle owner. It runs by day, ideally on a second monitor or a virtual display the instrument
  places the window on.
- **Quiet** (bench, frame-time share, soak, long mix captures) needs an idle machine, or its timings are noise. Quiet
  items never gate a slice: `[nightly]` runs them on the integration head inside `[proof] night`, when it changed,
  with no agent step running. A failure raises one card listing the merges since the last pass and opens a Head
  request. The engine holds a keep-awake request while a night job is queued (`DEP caster-engine keepawake`); the
  owner keeps OS updates out of the night window.

  As built (SP18.d): the night job is a proof step with no slice (`caster_engine::proof::start_night`), its receipt a
  `proof.ran` line with the reserved `id` `nightly` that measures the integration head itself (lane head, integration
  head and subject the same commit), its evidence under `@ops/evidence/nightly/<head>/`; it counts only with its done
  step that has no slice (`caster_state::proof::night_runs`), and no slice's reader ever counts it. It runs every
  quiet item (`[nightly]`, or `lease = "quiet"`) of the usable exams at the integration head, with the scenes an
  affected item would run and the sources its judges read (`caster_core::proof::select_nightly`). `[proof] night` is
  read at the integration head as local wall-clock time (`NightWindow`): a start the clock skips opens the window at
  the jump, and the hour a clock repeats is the same window. `next` ranks the job first among the proofs while it is
  due: the window open, a quiet item at the head, the newest night receipt of another head (or none), and none
  recorded since the window opened (one run a night: a failed attempt with no receipt is tried again, up to
  `max_attempts`). Due with its leases free (`@machine/quiet` and its runs'), it drains: the engine starts no new
  agent step and resumes none, and it starts once no agent step runs and the proof job slot is free; under way, no
  agent step and no merge starts (a merge's gate is the load a quiet item must not measure), a push, a cleanup and
  a plan's slices go on. A failed newest night receipt shows one owner card in `next` naming the head, the failing
  runs and the slices whose `merged` commits lie since the last passing night receipt's head (or the first night
  receipt's, when none passed), only `merged` lines whose `id` is a slice ID of the project's grammar; its `do` is the
  owner's own `caster request head "..."`, plain words only: the engine opens no request. The keep-awake holder
  (`caster_engine::awake`) is a child process with no window and its stdin a pipe, while the job is under way (an
  owner's hold too) or queued with no hold: Windows `powershell -NoProfile -NonInteractive -EncodedCommand` with a
  fixed script that calls `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` through `Add-Type` and waits
  on stdin; macOS `caffeinate -i -w <engine pid>`; Linux `systemd-inhibit --what=idle:sleep --mode=block cat`. A
  release closes its stdin and kills its tree if it has not ended; the engine's stop releases it too. One that cannot
  start or ends on its own is noted once in the engine's log, and none is tried again in that run.
- **"Libera a máquina."** A one-click owner act (`machine`) lets queued display or quiet work run now: "<nome> precisa
  da tela por ~6 min. Liberar agora?"

  As built (SP18.e): a slice's due proof whose selected items take `@machine/display` or `@machine/quiet` runs only
  inside the night window or once the owner's act lets it (`ProofView::machine_free`). The engine queues each such proof
  at the pair it is due at (lane head, integration head) with the time it first saw it due, in `state.json`'s `machine`
  (`caster_state::proof::machine_queue`, kept across restarts); an act lets go the entries queued at or before its own
  time, so a stale act, or a card the owner answers late, never lets a later queue go, and a new lane head or
  integration head is a new job that waits again. A stopped specialist's proof is not queued, and one whose step is
  under way waits for nothing. Waiting, such a proof reserves nothing (`Leases::machine`: a lane on the same token
  launches by day), the engine's reason and `next`'s proof action say what it waits for, and the engine's word is
  `waiting` when nothing else starts or runs; let go, it reserves its lease and starts as any due proof, once the lease
  and the proof slot are free. `next` raises one owner card for the queued jobs, in the owner's language
  (`caster_core::owner::machine_card`): the specialists by ID (the app shows display names), about how long (each run's
  newest earlier duration, else its 30-minute timeout, `caster_io::proofjob::expected_secs`), and the night window; its
  `do` is `caster machine`. The act is `caster machine` (`ActKind::Machine`, an owner op on `caster.owner.act/1`,
  refused to agents by R-OWN-01's owner commands), or typed alone as a locale's machine word (`machine`; in pt-BR also
  `libera a máquina`), recorded with the prompt's provenance and replied with how many jobs the engine lists queued; the
  app's card is SP18.f's. It approves nothing, so it does not wait for a running proof job (§7.9). The night job is
  queued only inside its window, so the act has none of it to let go. Facts F-WIN and F-LOCK are recorded `unverified`
  with their fallbacks (`fixtures/claude-code-facts/SP18.toml`).

  A debt job (§6.2) whose regression runs take either lease waits the same way (batch-9 fix): the engine queues it as
  `debt@<specialist>` at the integration head it measures (lane head and integration head the same commit) and keeps
  its queue time across ticks and restarts while the debt is due there, so a retry after a failed attempt the act let
  go needs no new act; the next tick that plans the debt drops the entry of one no longer due, left to the owner or
  measured at another head. It starts inside the night window read at that head, or once an act at or after its queue
  time lets it go. `next`'s machine card lists it with its specialist and its runs' minutes (the proof view reads the
  integration head while such an entry is queued) unless its step is under way, and the engine's reason says what it
  waits for.

  As built (SP18.f): `status --full` carries the card's jobs structured (`machine`: each job's slice, the
  specialists whose runs take the lease, when it was queued; the minutes, display or quiet, the night window), built
  by the same function as `next`'s card, and the proofs due that have not started with what each waits for
  (`proofs`). The app shows the card on Needs you with display names (IDs when the config gives none) and records the
  act with Release… (`act_machine`) through the owner check and the native dialog. The op records only the act's
  time, so the app binds it to what the owner saw: the webview sends back the jobs the card showed (slice and queue
  time), and Rust computes the state afresh before the dialog and again after the confirm, refusing with nothing
  written when a job waits that the card, then the dialog, did not show, or when `state.json`'s queue grew while that
  was computed. A job the engine queues in the milliseconds between that last read and the act's ledger line is let
  go too. Agents and the Engine panel list the due proofs with their waits (a lease, the machine, or a specialist that
  starts nothing).
- **No idle probe.** `GetLastInputInfo` would need `unsafe`, which the workspace forbids (`Cargo.toml:13-14`); the night
  window and the owner's act cover it.

## 9. caster changes

### 9.1 Config and contracts (SP1, and the slice that adds each field)

- `ProjectConfig` (`crates/caster-contracts/src/config.rs:22-46`) gains `specialists` (with `classes`, `produces`,
  `models`, `max_parallel`, `paused`) and `proof` (with `instrument_paths`, `night`, `keep_caches`, `unmeasured`,
  `env`, `fingerprint`, the evidence caps and `max_jobs`); `OwnerSection` gains `request_grace_s`, `quote_hold_over`,
  `vocative` and `away_after_days`. All are `#[non_exhaustive]` with `Default`, and the defaults are §2's.
- **Schema 2.** A file holding these tables must say `schema = 2`, so a 0.2 binary refuses it (`ConfigSchemaNewer`,
  `crates/caster-core/src/config.rs:850-866`) instead of dropping them with a CFG020 warning (`config.rs:683-712`) and
  losing protection.
- **Protection.** `protected_paths` (`crates/caster-core/src/config.rs:219-226`) appends `specialists/*/canon/**` and
  `specialists/*/proof/**` (every directory under `specialists/`, declared or not: SEC.a), each specialist's `canon/**`
  and `proof/**` and the instrument paths; the hooks (`spec.rs:289`), the merge (`merge.rs:162`, `:230`) and
  `fix_scope` (`crates/caster-merge/src/review.rs:632`) already call it.
- **Codes.** Exam content is checked by the exam lint, never as a config error, so a bad exam cannot make the trusted
  config invalid and drop protection.

| Code | Refuses |
|---|---|
| CFG030 | `slices`, `owns` or class `paths` overlapping between specialists |
| CFG031 | a `charter` that is not `<TRACK>0` or not covered by `slices`; no `head` once a specialist exists |
| CFG032 | an ID outside `[a-z][a-z0-9-]{0,31}`; a `models` key that is not an engine role |
| CFG033 | class `paths` outside `owns`; a `sample` outside `[0.05, 1]` |
| CFG034 | a display name duplicated, equal to an act word (go, hold, sign-off, `cancela`, `ensina`, `aceito`, `escapou`, `efetivar` ...), or shaped like `Q<n>` or a slice ID |
| CFG035 | a `produces` path inside another specialist's `owns`, or naming an unknown specialist |

- **Contracts.** `PlannedSlice` (`crates/caster-contracts/src/flow.rs:153-165`) gains `class`, `request`, `route`
  and `rebaseline` (cut B: `inputs`); `SliceNewInput` gains `touches`, `lenses`, `class` and `request`.
  `ReviewPacket` (`flow.rs:375`) gains `rubric`, `evidence` and `affected`; `Finding` gains `source`; reviews gain
  per-item verdicts. `StepAgent` (`crates/caster-contracts/src/engine.rs:198`) gains `specialist`; `StepKind` gains
  `Proof` (`role()` `None`, not an agent, run as a job).
- **Acts and events.** `ActKind` (`crates/caster-contracts/src/ledger.rs:500-511`) gains `Request`, `Cancel`,
  `Charter`, `Hire`, `Accept` and `Machine`, then in cut B `Certify`, `Audit`, `Escape` and `Teach`. `OwnerAct` gains
  `sha`, `loosen`, `request`, `to`, `text`, `classes` and `cause`; `MergeRefused` gains `sha`. New ledger events:
  `proof.ran`, `ratchet.ran`, `charter.opened`, `engine.committed`, `request.planned`, `request.answered` (cut B:
  `handoff.open`, `audit.drawn`). New schemas: `caster.exam/1`, `caster.receipt/1`.
- Schemas and TS types regenerate in the slice that adds each type. `KIND_TEXT` (`app/src/lib/engine.ts:115-118`) is
  a `Record<StepKind, string>`, so it gains `proof` in the slice that adds the kind.

### 9.2 Engine (SP2, SP3, SP11-SP13)

- `write_contract` (`claude.rs:1107-1115`) writes `contracts/<kind>-<id>-<rev8>.md` through
  `caster_templates::specialist_contract`; a control gets no block, nor does a Head that runs as in 0.2 (§4 as built);
  unused revisions are pruned at engine start.
  As built (SP2.b, `crates/caster-engine/src/contract.rs`): `rev8` is the first 8 hex characters of the SHA-256 of
  the contract's text, so a name is one text and holds across commits that do not change it; the step records it
  (`StepAgent.contract_rev`); a session rebuilt after a restart points at that file without rendering again;
  "unused" is named by no step that may still run or resume.
  As built (SP10.d): for a step of a slice whose plan entry has a `class`, the block lists that class's `required`
  items from `specialists/<id>/proof/exam.toml` at the same head commit as the canon, in the class's order, one
  `` `<item>`: "<label>" `` line each (the label, lane-written text for the owner, quoted as a JSON string, display
  names replaced). No class, no exam, an exam that is not a regular file or does not parse, a class the exam does not
  have, or a class naming an item the exam does not define as `<id>.<name>`: the section is left out and the step
  goes on (the merge refuses later). Over budget, the items go after the notes and before the standards.
- **A nonce, not a probe.** Each contract carries a nonce that a specialist's first step after a Claude Code version
  change must echo (fact S4); otherwise the specialist pauses with a card. No probe step kind is added.
  As built (SP2.c): the nonce is the first 16 hex characters of a SHA-256 over the contract's text without it and the
  Claude Code version, which the engine reads with `claude --version` once a tick, for a specialist step (an unknown
  version is asked every time and never confirmed; facts S4 and ClaudeVersion in
  `fixtures/claude-code-facts/SP2.toml`). The ask is a paragraph of the step's prompt that names no nonce. For a step
  without a schema (build, fix) the echo is the nonce as the first line of the final message. A step with a schema
  (brief, review, plan, intake, decide) has no free-text final message: Claude Code makes it call `StructuredOutput`,
  and `result` is the output's JSON text (seen live on 2.1.337, engine §14). So the engine adds a required
  `contract_nonce` string to the schema it passes, at the start and on every resume, the ask names that field (the
  contract allows the nonce there), and the engine reads the field, then drops it before the output is applied. The
  first line of an assistant text still counts, and the ask names it for a turn that ends without its output (a
  waiting turn), though whether Claude Code lets a structured step end so is not confirmed (engine §14). The nonce is
  taken out of the output and out of the step's stream (the `StructuredOutput` call, `result` and
  `structured_output` included), also when the step fails without a result it could check (an error result, the
  timeout, a second stall, a run with no result line); a stopped or cut step keeps it in its stream until the run
  that resumes it is checked. A tool's input or output holding it, or a tool call naming the contracts directory,
  fails the check, the structured output's own call and Claude Code's answer to it aside. A missing echo fails the
  step unapplied and adds the specialist to `state.json`'s `paused_specialists` with an owner question (the card):
  no agent step of its slices starts (its merges go on) until the owner answers, which lifts the pause and asks the
  next step again. An echo records the version in `confirmed_contracts`. SP18 grows this pause with the config's and
  the owner's (`hold <name>`, `go <name>`).
- `ClaudeAgents::start` (`claude.rs:1701`) sets `agent.specialist`. `launch_agent` (`engine.rs:1392-1402`) and
  `may_run` (`engine.rs:497-500`) read `models.<role>` first, so the slow-verdict opus check sees the real model.
- **Fail-open fallbacks closed.** `role_model`'s `_ => &cfg.roles.lane` (`engine.rs:220`) and `launch_agent`'s
  `unwrap_or(Role::Lane)` (`engine.rs:1401`) become errors; `actor_of`'s `_ => Actor::Interactive`
  (`crates/caster-hooks/src/role.rs:101`) gets explicit `Interactive` and `Owner` arms and maps any other role to the
  confined actor.
- **Jobs** as in §7.3, with `lane setup` moved onto them.

### 9.3 Hooks, policy and acts (SP4-SP7)

- **Charter slices only by owner act.** `caster charter open <specialist> "<goal>"` (`Effect::Owner`) records the
  act; the engine adds the next `<TRACK>0-S<n>` in its own process and records `charter.opened {id, act}`. Hire,
  escape and teach promotion use the same path. `slice new` and `check_plan` refuse charter-track IDs. `slice new`'s
  agent check reads only environment markers (`crates/caster-state/src/ops.rs:700-701`,
  `crates/caster-op/src/env.rs:98-118`), which a lane could clear, so `CHARTER_SCOPE` at merge is the hard check.
  As built (SP4.b, `crates/caster-state/src/charter.rs`): the slice is added in the owner act's own process, which
  holds the owner capability the engine's process lacks, so no engine step is needed and it works with the engine
  stopped. `CharterOpening` (begin, open per slice, finish) is the one path, no registry op, and the one hire uses:
  under one hold of the ops lock it takes the next `S<n>` past the plan's and every `charter.opened` record's, then
  appends the act, a `charter.opened` per slice (`act` = the act line's `ts`) and writes the plan, so no planned
  charter slice lacks its record. Both refusals go by the ID's shape alone, whether or not a specialist charters the
  track. The goal is the slice's title (one line, at most 200 characters) and, since GAP.a, its plan entry's `goal`,
  which the slice's brief step quotes as data; there is no prompt form.
- **The exemption.** `Call::spec` (`crates/caster-hooks/src/lib.rs:130-141`) passes `(session_id, engine_step,
  agent_id)` into `spec::build` (`spec.rs:146-167`), which has no session parameter today. `files::step_slice` returns
  the registered slice on exactly `step_role`'s conditions (`crates/caster-hooks/src/files.rs:334-342`,
  `SessionEntry.slice` at `:182`), and `None` when the input carries an `agent_id`. For a charter `S` slice,
  `PolicySpec.protected_exempt` is that specialist's `canon/**` minus `notes.md` and its `proof/**`, plus the
  instrument paths for `head`.
  As built (SP5.b): `caster_core::config::charter_exempt` gives the globs, for merge to share: a `!` glob in any
  case and with any suffix takes `notes.md` out (`notes.md.` and `NOTES.md` are the notes on Windows); an instrument
  glob joins the Head's only when its first segment is a plain name other than `specialists` and it has no `..`, and
  `!` globs then take caster's own built-in process paths (config, `.caster`, hooks, workflows, plan, briefs, ...)
  back out. The `charter.opened` record for that slice and specialist is looked up once, when the
  step token registers the session (`SessionEntry.charter`; the ledger is append-only and PreToolUse never reads it
  whole), and every registration clears the mark first. `Call::spec` grants the globs only to a lane or fixer actor
  whose input has no `agent_id` and no `agent_type` but the registered role's own `caster:<role>` (the main thread
  of an `--agent` session may carry it, engine §14), on a config that loaded; `policy_spec`, built for no hook
  call, never.
- **Strict containment.** `PathSet::hits` is true for a tree or glob target whenever a protected literal lies inside
  it (`crates/caster-policy/src/paths.rs:303-330`), so reusing it would exempt `rm -rf specialists`. In
  `write_verdict` (`crates/caster-policy/src/engine.rs:1143`) a hit is exempt only for a single file inside an exempt
  glob, or a reach under which every protected literal is exempt. `fix_scope`
  (`crates/caster-merge/src/review.rs:617-645`) subtracts the same globs.
  As built (SP5.c): `fix_scope(repo, base, reviewed, id, files)` takes the slice ID and drops from its protected
  hits exactly what `CHARTER_SCOPE` keeps (`lane::charter_granted`, which `charter_refused` now uses too:
  `charter_exempt`'s globs over each path as Windows reads it), only when `owner::charter_opened` finds the record
  and the owner act it names; `never_fixable` and the lane's own changes still hold. The hooks' registration now
  asks `owner::charter_opened` too (`files::charter_opened`), so a record with no act behind it gives no exemption.
- **The commit-bound Allow.** For a specialist's directory and the instrument paths, `allowed_protected`
  (`crates/caster-core/src/owner.rs:54-65`) requires the act's `sha` to equal that of the slice's latest
  `merge.refused`, and an empty path list covers none of them (0.2's meaning stays for other paths). The app binds the
  sha of the card it rendered; today it sends the ID only (`app/src/screens/NeedsYou.tsx:115`).
  As built (SP6.a): the bound sha is the lane head the merge judged, which `merge.refused` records (`sha`); an
  act counts for these paths only when its `sha` is that of the slice's latest `PROTECTED_PATH_TOUCHED` refusal
  and that refusal's commit is still the one judged (the lane head at stage and plan, the staged head at finish),
  so neither an older refusal's commit, nor the integration head, nor a lane head no refusal names passes, and a
  fix after the refusal needs a new Allow. The paths are `caster_core::config::CharterScope`, the same matcher
  `CHARTER_SCOPE` refuses by (Windows readings included), and those paths count as protected however they are
  spelled. Finish records a refusal naming such a path, at the staged head, so a path `merge.regen` or a conflict
  resolution writes can still be allowed. `allow-protected --sha` resolves 8 to 64 hex digits against the slice's
  open protected refusal only (`owner::refused_commit`), needs `--path` and records the full sha; `--loosen` is shape-checked
  (`owner::loosen_well_formed`), needs `--sha`, and the ratchet reads it (SP16.a, §7.6).
  As built (SP6.b): the typed prompt `allow-protected <ID> <sha8> --path <glob>... [--loosen <item>.<field>=<value>]...`
  (the terminal's `--sha <hex>` reads too) passes the terminal's checks (`owner::allow_shape`) and resolves its digits
  with `owner::refused_commit` under the ops lock, recording the full sha or nothing with the reason; it takes 0.2's
  prompt gates, not the vocative's entrypoint allowlist. Digits that begin two refused commits of any slice bind
  neither, from either surface, since a lane can make a commit whose sha8 is that of one the owner saw refused. 0.2's
  typed form records and replies as before; when the slice's open refusal names scoped paths its reply adds how many
  it leaves out and the sha8 form, never the lane's file names.
- **Prompts.** The UserPromptSubmit handler (`crates/caster-hooks/src/prompt.rs:73-92`) tries `match_request` after
  `match_owner_act`; `OWNER_COMMANDS` (`spec.rs:56-71`) gains every new act. A go or hold whose reason equals a
  display name (`go: Blable`) is refused with a question, since today it parses as a global go (`owner.rs:127-136`).
  The new read ops stay off the reviewer allowlist, which today takes every `Effect::Read` op (`spec.rs:390-401`).
- **Ops.** Owner: `request`, `cancel`, `charter open`, `specialist hire`, `accept`, `machine`, `allow-protected --sha
  --loosen`, `hold <name>`, `go <name>`; cut B adds `certify`, `audit`, `escape`, `teach`. Their pt-BR words join
  `Locale` beside today's (`crates/caster-core/src/locale.rs:45-47`), English kept. Reads: `specialist list|show`,
  `proof show`, `evidence file`. The proof worker and `evidence gc` have no op.

### 9.4 Merge, review and scheduling (SP8, SP10-SP19)

- New modules `caster-flow/src/proof.rs` and `caster-merge/src/ratchet.rs`. BR010
  (`crates/caster-formats/src/brief.rs:190`) refuses a production brief missing a required item of its class; BR011
  as in §7.3.
  As built (SP10.c): a brief's acceptance block takes `proof: <item> [<key>=<value>]...` (`AcceptanceKind::Proof`;
  `caster_formats::brief::proof_line`), which `accept` and the merge's acceptance skip and the review packet does
  not list as a claim. BR011 refuses a line that is not that shape (an item `<specialist>.<name>` of at most 100
  characters, `key=value` words with keys `[a-z][a-z0-9_]*`, no key twice), a value outside `arg_value_ok`, and,
  with the exams at the integration head, an item no usable exam defines (only exams of specialists the trusted
  config declares; an exam that cannot be used defines none) and a value `caster_formats::exam::value_problem`
  refuses, the runner's own check (a key that is no settable placeholder of the item, a scene not among its
  `scenes`). It also refuses a line whose run can only fail: an item the exam at the integration head has not
  armed, or one that reads such an item through `from` (`caster_formats::exam::not_armed`, the runner's own test),
  unless the class of the slice's plan entry requires the item (BR010 asks for that line). The proof reads the exam
  at the integration head, never the lane's, so no commit of the slice arms it; a Head's instrument slice that named
  the judge its own front's exam slice arms later would be blocked by a proof that cannot pass (acceptance pass 8,
  local/diag-pass8.md). BR010 asks for a line per item the class of the slice's plan entry requires in the exam of the slice's
  specialist (`specialist_of`); no class, no specialist, or an exam or class that cannot be used: no BR010. Both read
  the exam through one reader, `caster_flow::exam` (`git ls-tree` and `cat-file` at the integration head, a regular
  file of at most 256 KiB that parses), which the contract block's required items (§9.2) share. `brief new` writes
  the class's lines into the skeleton; the hooks' launch check, which has no exams, checks the shape and the value
  grammar only.
- `packet` (`crates/caster-merge/src/review.rs:250`) fills `rubric`, `evidence` and `affected`; `packet_prompt`
  (`crates/caster-formats/src/review.rs:239`) prints them deterministically (R-REV-03). `Repo::lenses`
  (`crates/caster-merge/src/repo.rs:271`) returns the specialist's lenses, the Head's and the plan entry's.
  As built (SP15.b): the packet reads the selection the merge's proof gate makes at the integration head
  (`caster_merge::proof::selection`, under the config committed there, as the gate reads it). `affected` is each
  selected item with `Reason::Affected` and its specialist; `rubric` is every item of the rubric of the slice's
  specialist and of each specialist with a selected run, sorted by specialist, read there (a regular file of at most
  256 KiB that parses, else `EXAM_INVALID`; none when absent; an item with no severity weighs MUST; its golden by
  repository path). `evidence` comes from the engine's review step only: it passes its step ID
  (`ReviewPacketInput.evidence_step`, on no command line and in no schema), and the packet reads that step's listing
  (`caster_io::staged`, the one the engine re-hashes the copy against), refusing with `TXN_CONFLICT` a missing
  listing, one of another lane head, or a path or hash the engine never writes. It names every golden and every run's
  `manifest.json`, lets the reviewer open at most 12 images (goldens first, then runs in name order, which is item
  order) and names other run files up to 48 (`caster_formats::review::packet_evidence`); the rest are counted in
  `evidence_unlisted`, each named by its manifest's line. The prompt prints the rubric, the evidence and the affected
  items after the claims, each lane-written text a JSON string, never cut, with invisible, control and filler
  characters shown as `?`; the engine still appends where the copy is (`evidence_note`), text of its own. The lenses
  are the slice's specialist's, the Head's, those of the affected items' specialists (§5.3) and the plan entry's, each
  once, case ignored; `[review] lenses` when all are empty. `review record` accepts those, recomputed for the reviewed
  commit, and those of the recorded packet of that commit when its prompt still hashes to it and is the prompt its own
  fields print; a selection that cannot be made there refuses no review for a lens.
- `launches` (`next.rs:285-333`) skips paused or held specialists and caps each at `max_parallel`. `TickView`
  (`crates/caster-state/src/lib.rs:199-201`) gains `requests_open` (cut B: `handoffs_open`). In cut B,
  `unmet_depends` reads the ledger for `audit:` and `gate:` dependencies, which `slice new` refuses today
  (`ops.rs:717-724`).
  As built (SP18.a, R-SPEC-05): one function, `caster_state::engine::stopped_specialists`, unions the three sources
  (the trusted config's `paused = true`, the owner's holds, `state.json`'s engine pauses) with a reason line each;
  `next` (which offers no action that starts an agent on such a specialist's slices: launch, brief, review,
  decision, lane resume; its merges stay), `TickView.paused_specialists` and the engine's plan, `launch_agent`,
  resumes and recovery read it. The owner's hold is `caster hold <name>` / `caster go <name>` (an ID or display name the config declares; any
  other name is refused, never taken as a reason) and the typed `hold <Name>` / `go <Name>` (no colon), recorded as
  `hold` and `go` acts with `OwnerAct.specialist`; `moves_the_hold` ignores them, so neither moves the hold on all
  work, which neither lifts them. `owner state` lists them (`held`). The engine's pause still lifts only by the
  owner's answer. A restart resumes no step of a stopped specialist: one a stop cancelled stays resumable and a dead
  one becomes so, and a tick resumes them once it may start again. Each specialist's lanes (building slices and
  pending lanes, whoever started them) are capped at its `max_parallel` beside `[lane] max_parallel`; the Head
  included.

### 9.5 Skills, templates and app

- **Skills** (owner-typed, `disable-model-invocation`): `hire`, and in cut B `consult`. They print commands and write
  only drafts under `build/hire/`. The 8 plugin agents and their pinning test
  (`crates/caster-templates/src/plugin_tests.rs:369`) are unchanged.
- **Templates** `templates/specialist/{visual,basic}/`, generic, with no names and no project paths. `basic` serves
  code fronts: its exam starts as the project's tests and lints over the owned paths, with no lease, goldens or LFS.
  Each template's research slice produces the item list, the instruments and operators it needs, and its evidence
  media. Further templates are extracted from certified directories later.
- **App.** MVP-1: "<nome> · pleno · <frente> · lane · <slice>" on the Agents screen and Engine panel, the
  commit-bound Allow card, the request box. MVP-2: proof steps, the accept card, "libera a máquina", the evidence
  viewer. Cut B: the **Team** view; the **Profile** (three labels and two numbers: "81% medido por programa, 12% por
  você", "erros repetidos: 0"); audit cards hiding the reviewer's verdict until the owner answers; listening batches;
  correction, certification and look-back cards; machinery behind "detalhes"; every string from the locale ("tarefas",
  not "slices"); the mechanical digest with a weekly counts-only line per specialist.

### 9.6 Rules (`methodology/rules.toml`)

| Rule | Strength | Text | Enforced by |
|---|---|---|---|
| R-SPEC-01 | hard | A specialist's canon and exam, and the instrument paths, change only in that owner's charter `S` slice opened by an owner act, and merge only with the owner's Allow for those paths at that commit. | `cli:merge.stage`, `cli:slice.new` |
| R-SPEC-02 | soft | In the hooks, only the lane and fixer registered for a charter `S` step write their own specialist's canon and exam. | `hook:pre-tool-use` |
| R-SPEC-03 | hard | A slice merges only with a passing receipt for its would-be merge result: every required and affected item, run by the engine from the integration head. | `cli:merge.stage`, `cli:brief.lint` |
| R-PROOF-01 | hard | An exam change never weakens the exam; loosening needs an Allow naming the item, the field and the value. | `cli:merge.stage` |
| R-PROOF-02 | hard | Every file an item runs or reads is protected and outside the measured specialist's owned paths, or is a hand-off read at the integration head. | `cli:merge.stage` |
| R-SPEC-04 | soft | Engine-authored contract and prompt text carries no display name. | `cli:engine.start` |
| R-SPEC-05 | soft | A paused or held specialist starts nothing. | `cli:next` |

The owner approved these rows and R-OWN-01's new tests as written on 2026-11-26, the word AGENTS.md asks for before
`methodology/rules.toml`'s frozen fields change. Each row lands with its tests, its `RULES` entry
(`crates/caster-contracts/tests/rules_toml.rs`) and a regenerated
`methodology/14-safety.md`; enforcers use only the existing prefixes (`crates/caster-contracts/src/rules.rs:33`).
R-OWN-01 gains `request_`, `charter_open_`, `hire_` and `accept_is_an_owner_command`, and in cut B `certify_`,
`audit_`, `escape_` and `teach_is_an_owner_command`.

**Untouched:** the `Role` enum, `role_tools`, `resolve_role`, the plugin agents, the step token, the worktree model,
the gate log, push, R-REV-02's read denials and caster's MCP surface. **Relied on:** role confinement; fail-closed role
resolution (`role.rs:44-50`); R-LANE-04's hard half; R-CFG-01; R-ACC-01; R-GATE-01; R-REV-01 to R-REV-03; R-OWN-01 and
R-OWN-02 (every new act is provenance-only); R-PATH-01 and R-PATH-02; R-SEND-01 and R-WF-01 (hand-offs are files).

## 10. Example fronts

These show how the mechanism fits different kinds of work. caster ships, builds and configures none of them: a project
that wants one hires it (§6.1) and its specialist writes the canon and exam under the owner's Allow.

### 10.1 A visual front: preparation

The example game's graphics front ("Blable"):

1. **Research.** `GFX0-S1` writes the dossier: outline-shader pitfalls of the project's engine, contrast and
   flash-rate guidelines, ΔE00 thresholds, FLIP, asset kits with their licence and AI clauses, reference boards. It
   asks "peso da tinta? padrão: médio".
2. **Hire.** `/caster:hire graphics`, then `caster specialist hire graphics --from build/hire/graphics`, which adopts
   the dossier and opens `GFX0-S2` and the Head's `HQ0` slices for the template's instruments.
3. **Canon.** `GFX0-S2` writes `standards.md` (a palette per tileset, lightness per plane, outline colour for rarity
   only, telegraphs above player effects, at most 3 flashes per second) and `proof/data/palette.toml`. Merge refuses;
   Needs you shows the rules rendered at the refused commit; the owner's Allow binds it.
4. **Provisional work.** The front's first deliverables merge `provisório`, judged by the owner.
5. **Pipeline and exam.** `GFX0-S3` captures the look-dev scene ten times under the display lease: FLIP means of 0.011
   to 0.019. `GFX0-S4` writes items with `flip_mean_max = 0.06` citing that receipt and re-captures the scenes the
   owner already approved, which the owner accepts as goldens. The kill table shows the outline-off, LUT-swap and
   palette-shift mutants failing and every golden passing: Allow.
6. **Rubric** (`GFX0-S5`): "The outline is present on every actor silhouette in the sheet (golden G2)". Allow.
7. **Trial (cut B).** `GFX0-T1` and `T2` run the full loop; control `C2` rebuilds T2 without the block. The owner files
   one escape the reviewer passed (an outline gap in fog; a fog-contrast metric follows as a tightening check slice)
   and certifies.

The owner's cost: 4 Allows, 1 accept, about 8 answers and one trial sitting; about 2 hours.

A project whose first import is heavy (a game engine's asset cache) copies the cache into lanes with `copy_dirs`,
never `link_dirs`, which hard-links (`crates/caster-flow/src/lane.rs:413`) files the engine rewrites in place, and
runs the import in `setup`, so no lane meets R-LANE-01's 10-minute Bash cap.

### 10.2 A request across three fronts

With MVP-2 in place and the example's design, skills and graphics fronts provisional:

1. **The words.** `Zezinho, faz uma skill de chain lightning: raio que pula entre 5 inimigos, perde 20% de dano por
   pulo, raio azul de tinta`. The hook records R12 and answers "Anotado para o Zezinho (R12)".
2. **Intake** sees "the skills specialist (`skills`)". No spec exists, so `work`: the four slices of §5.2, "4 tarefas;
   pronto amanhã cedo".
3. **GD4-S7** (design): schema, cost-curve and cue-sheet items pass; it asks one question with a default and goes on
   with the default. It merges `provisório`.
4. **SKL4-S3** (skills): a DPS-target item (fail-to-pass, target read from GD4-S7's spec at the integration head) and
   the Head's allocation and replay items. The base fails; the subject passes at +2.1%. The reviewer fails the rubric
   item "fewer targets than chains: stops, never re-hits"; the fixer adds the rule and a test; one proof job; it
   merges `provisório`.
5. **GFX4-S9** (graphics): capture, palette, flash rate, particle budget (fail-to-pass), by day under the display
   lease. It merges `provisório`; in cut B the 1-in-3 draw picks it.
6. **H4-S2** (Head) merges a placeholder cue; the release check refuses to ship it.
7. **The owner's audit (cut B).** The arc is too thin at the gameplay camera. Intake proposes the correction; one
   click makes a pending known-bad, a fix slice and a check slice whose tightening merges without another Allow. From
   then on a thin arc fails the proof job.

### 10.3 Fronts no program can judge alone

- **Sound.** Claude cannot hear, so every slice that adds or changes audible content is in a taste class; a
  `mix-data` class is verifiable for routing, caps and metadata only. The charter names its source modes (an owner
  library, procedural synthesis; paid generation only after the owner's decision). Production is N candidates per cue
  and the owner's pick in a listening batch. Items: format, naming, cue resolution, sidecar; true peak ≤ −1 dBTP;
  loudness bands per category; variation distance at least the 10th percentile of accepted sets, with a
  "pitch-shifted copy" mutant that must fail. Long mix captures are nightly; the owner hears short excerpts. A
  rejected sound feeds a similarity-to-rejected item, so its escape can lock.
- **Generated content** (levels, maps). Verifiable classes for structure and a taste class for feel; a generator
  change touches both, so it counts as taste. Simulation over many seeds with an engine-chosen offset: connectivity,
  minimum area, generation time, dead-end ratio and cyclic fraction as bands. Baseline: expressive-range histograms
  (Smith and Whitehead 2010) by earth mover's distance. Mutants: a disconnected room, dropped cycle edges. "Mais
  labirinto" is a charter change plus a generator slice with `rebaseline` items.
- **Shipped assets** need provenance: a sidecar per asset (source, tool, model, licence, AI flag, placeholder flag), a
  static Head item checking sidecars against a licence list in the instrument paths, credits rebuilt by `[merge]
  regen`, and a release check refusing placeholders. That is the project's Head work on existing mechanisms, not
  caster code. No step receives a paid key: a lane needing generated content asks with `blocks`, and the owner
  generates it in their own session and commits it with its sidecar.

### 10.4 Fronts outside games

- **A screens front** in a web or desktop app: template `basic`; class `screens` (verifiable) on the screen sources;
  items: the app's tests, its type check, and a judge item over screenshots against goldens; lens `ui`.
- **A review-only front** owns nothing: a security front's items (a dependency audit, a secret scan) declare
  `affected_by` over the manifests and sources, and its lens joins every review that touches them.

## 11. Build plan

The SP IDs name this plan's items; they are not slice IDs. Under AGENTS.md each item is cut into changes that one
session finishes and verifies, each committed once through the gate with its mandated tests. Every test uses fixture
projects; no specialist is created by this work.

**MVP-1, the team.**

| ID | Goal | Mandated tests (among others) |
|---|---|---|
| SP1 | Config and protection (§9.1), schema 2, built-in defaults, schemas and TS | `specialist_dir_is_protected`, `degraded_mode_keeps_specialist_dirs_protected` |
| SP2 | Specialist contracts, block template, notes budget, nonce | `contract_carries_charter_from_integration_head`, `specialist_pauses_without_nonce_echo` |
| SP3 | Model override, `StepAgent.specialist`, `ask_add` group, fallbacks closed, names in the app | `unknown_role_model_is_an_error`, `actor_of_unknown_role_is_confined` |
| SP4 | `charter open`, `charter.opened`, engine-added charter slices, charter IDs refused elsewhere, `CHARTER_SCOPE` | `charter_slice_requires_owner_open_act`, `trial_slice_specialist_dir_change_refused` |
| SP5 | The charter exemption in the hooks, and `fix_scope` | `charter_tree_write_spanning_other_specialist_denied`, `agent_typed_subagent_in_charter_step_gets_no_exemption` |
| SP6 | Commit-bound Allow, `loosen`, rendered card, sha8 prompt form | `allow_binds_refusal_sha_not_current_head`, `non_charter_specialist_dir_change_refused_despite_allow` |
| SP7 | Request and Cancel acts, CLI, app, gated vocative, secret lint, locale words, name substitution | `vocative_refused_for_non_cli_entrypoint`, `display_name_never_reaches_any_prompt` |
| SP8 | Intake: `requests_open`, plan trigger, roster, `work` and `answer`, route, quote | `open_request_triggers_plan_step`, `planning_stops_after_intake` |
| SP9 | `specialist hire`, `/caster:hire`, `visual` and `basic` templates, reads kept from reviewers | `hire_opens_preparation_slices`, `reviewer_cannot_run_specialist_show` |

**MVP-2, the proof.**

| ID | Goal | Mandated tests (among others) |
|---|---|---|
| SP10 | `caster.exam/1` and its lint (§3.3), BR010, BR011, R-PROOF-02 | `item_input_in_measured_owns_refused`, `brief_lint_br011_refuses_leading_dash` |
| SP11 | `Jobs`, worker, per-item recovery, `max_jobs`, `lane setup` as a job | `long_proof_job_does_not_block_tick`, `recovered_job_reruns_only_missing_items` |
| SP12 | Proof tree: persistent trees, merge subject, trusted overlay, hooks off, cleared environment, fingerprint | `lane_added_file_in_instrument_path_is_absent_from_proof_tree`, `proof_tree_git_runs_no_lane_hook` |
| SP13 | `Proof` kind and `KIND_TEXT`, item selection, engine-computed results, fail-to-pass cache, receipts, MUST findings, `blocked` | `affected_item_runs_for_foreign_owner`, `timed_out_item_blocks_merge` |
| SP14 | `PROOF_MISSING`, `PROOF_STALE`, `FOREIGN_HANDOFF`, `threshold_from`, `EXAM_INVALID` | `stale_receipt_reruns_proof_only`, `consumer_change_to_producer_spec_refused` |
| SP15 | Evidence and rubric to review, `evidence gc`, per-item verdicts | `evidence_copy_refuses_reparse_point`, `evidence_extra_file_blocks_review` |
| SP16 | Static ratchet, bands, zero noise floor, `engine.committed`, golden provenance | `ratchet_refuses_required_shrink`, `new_golden_must_match_passed_receipt` |
| SP17 | Kill table, operators, randomized parameters, near miss, `unkilled`, instruments after the Allow | `far_mutant_does_not_count`, `instrument_kill_table_waits_for_allow` |
| SP18 | Leases, nightly runs, `machine` act, keep-awake, approvals refused during proof jobs, paused specialists | `approval_act_refused_while_proof_job_runs`, `paused_specialist_launches_nothing` |
| SP19 | `rebaseline`, `accept`, goldens in the merge commit, environment re-measure, `debt.toml` | `rebaseline_waits_for_accept`, `env_change_marks_baseline_items_claimed` |
| SP20 | Docs: README.ai.md §2, `methodology/18-specialists.md`, rule rows, CHANGELOG | `xtask rules` and `xtask manifests` clean |

**Cut B, oversight and learning (SP21-SP31):** certification as derived state; trials and the control baseline;
sampling, audits, `watch`, absence and look-back; escapes and the `correction` outcome; teach and `lesson`; hand-off
follow-ups, input pins and `blocked-upstream`; `audit:` and `gate:` dependencies; the Team view and Profile; the cards,
all strings from the locale; the digest and `/caster:consult`; the hand-edit card ("Você mudou `chain_lightning.json`
(SKL4-S3, há 2 dias): correção, gosto ou não relacionado?").

**Later, on evidence:** judge steps; a per-specialist write scope; specialist skills, rules and MCP; paid keys with
spend caps; directory export and import (portable as `specialists/<id>/` plus the instruments its exam names,
re-measured on import); a separate OS account for agents and proof jobs; a launch-fairness cap; the regression sweep.

**Order.** MVP-1, then MVP-2, then cut B, each started on the owner's yes. SP5 and SP6 (hooks and owner acts) get the
independent review and should expect more rounds than the rest. Re-plan after the first five changes merge. SP2's
nonce check lands last, just before the acceptance, since it rests on fact S4, which only a live run confirms.

**The 0.3 acceptance.** It replaces E6 (`docs/design/engine.md`), which the owner dropped on 2026-11-26. An agent runs
it with the harness of `docs/design/acceptance.md`, which plays the owner in-process on a new project it makes in the
system temp dir, never one of the owner's existing projects; the owner does no step (decided 2026-12-04). Its stages
run as their items merge (acceptance §5): adoption, the Head's first plan and slices, hiring a front
of each template and a review-only front, their preparation with every owner act, requests by name, proof jobs and
their refusals, the ratchet, a correction and a certification. It proves 0.3 as a whole, the engine included, and
confirms §13's facts and those of `docs/design/engine.md` §14. What fails is fixed during the run, each fix a change
through the gate, and the run goes on until all of 0.3 works. Its plan is `docs/design/acceptance.md`.

## 12. Risks and costs

### 12.1 Risks

1. **The directory does not beat a plain lane.** The control baseline measures it at the trial.
2. **Weak visual and audio judges.** Programs and goldens fail work; a reviewer PASS never passes a required item.
3. **Lane-built code runs with the owner's rights** (§7.9): soft until a separate account exists.
4. **One desktop, one GPU.** Display work by day, quiet work at night, never per slice.
5. **Allow fatigue.** About 5 Allows and accepts per preparation; tightening corrections need none.
6. **Over-scoping caster before a project uses it.** Owner-minute budgets, quota shares, size estimates, extra intake
   outcomes, an idle probe, a fact-probe step and two templates are cut.
7. **Claude Code drift** (S11): explicit flags, and the nonce pauses a specialist whose contract did not land.

### 12.2 Costs, per event

| Event | Cost |
|---|---|
| Slice-cycle | a sonnet brief, an opus lane of 1-2 hours, a review, a decision, and an expected 1.5 review-and-fix rounds |
| Proof job | no tokens; minutes for headless items, 5-15 display minutes for a capture set; quiet items at night |
| Overhead | about 2,500 cached contract tokens per step; a visual review 30-60k image tokens unless cropped |
| A request | one sonnet intake; `work` adds 3-7 slice-cycles |
| A correction (cut B) | 2 slice-cycles (fix and check) |
| A preparation | 9-12 slice-cycles with the Head's instruments; a visual front 14-16, since it needs instruments and goldens |
| A model change (cut B) | 2-3 slice-cycles per specialist |
| caster | 20 MVP items and 11 in cut B, each one to three one-session changes |
| Owner time | about 2 hours per preparation; then the open cards, with minute estimates, in the digest |

Quota per slice-cycle is unmeasured until the 0.3 acceptance and one calibrated week of real use. A project, its preparations and
caster's own development share the owner's subscription, and a weekly limit has already stopped work here once.

## 13. Claude Code facts to confirm

Facts are confirmed by their method (architecture §20) and recorded in `fixtures/claude-code-facts/<SLICE>.toml`; a
`live` fact ships its fallback and stays `unverified`. The 0.3 acceptance confirms the live ones, the engine's
(`docs/design/engine.md` §14) first.

| ID | Fact (method) | Fallback |
|---|---|---|
| Engine | hooks in `-p` worktrees, `dontAsk` with `--allowedTools`, `--json-schema` with `--agent`, `--resume` with a new prompt, the usage-limit form (the acceptance) | fixed during the acceptance |
| F-MCPENV, F-AT | the plugin MCP server inherits `CASTER_ENGINE_STEP`; `agent_type` and `agent_id` reach hook input (the acceptance) | the step record names the group; an `agent_id` means no exemption |
| F-BASH | a heavy first import or build exceeds the 10-minute Bash cap (the acceptance) | imports only in `lane setup` and proof jobs |
| S4 | the appended contract lands after the `--agent` prompt (nonce echo) | the specialist pauses |
| F-PNG, F-IMG | Read returns a worktree PNG as an image; 1-px lines in a 2,576×1,449 PNG survive (a lane reports) | crops ≤ 1,000 px, ≤ 12 images; image rubric items go to the owner |
| U1, F-ENTRY | a UserPromptSubmit block keeps the prompt from the model; the owner's sessions' entrypoints (a test by the owner in a scratch project) | the vocative stays off |
| F-DMI | `disable-model-invocation` holds for plugin skills (the owner's session) | the owner types `specialist hire` directly |
| F-WEB | WebSearch and WebFetch run under `-p` `dontAsk` (the first SPIKE) | the owner runs research interactively |
| F-WIN, F-LOCK | a window from a `-p` Bash call renders on the owner's desktop; a locked-session capture matches (one-frame captures) | captures only in proof jobs; an unlocked session or a virtual display |
| F-MODEL | `system/init` names the resolved model ID (step streams) | the class reads provisional |
| S11 | `--bare` becomes the `-p` default (changelog at each update) | explicit flags; refuse when hooks do not fire |
| S3, S5, RL | `skills:`, `--plugin-dir` and `.claude/rules` load in `-p` worktrees (live, before later work) | read by path |

Agent `memory:` is never used: it would give read-only roles Write and Edit.
