---
name: hire
description: Owner-typed - drafts a specialist under build/hire/ from a template (visual or basic) with the owner's answers, then prints the one `caster specialist hire` command for the owner's terminal. Not for hiring (the owner runs that command), not for editing caster.toml or specialists/, and not for agents.
disable-model-invocation: true
argument-hint: "[id]"
---
When not to use: by any agent or on anyone's behalf; to hire without a draft, to edit `caster.toml` or `specialists/`, or to run the hire.

# Hire a specialist: draft only

You help the owner write a draft. You write nothing but files under `build/hire/<id>/` (the main checkout's
`build/`, gitignored), you never write `caster.toml` or `specialists/`, and you never run `caster specialist hire`:
only the owner runs it, from their terminal, and the op is the act. Do not run any other caster command that writes.

1. **Ask**, a few questions at a time, in the owner's language. Skip what the owner already said.
   - `id`: lowercase letters, digits and hyphens, starting with a letter, at most 32 characters; it must not exist
     in `[specialists]` already (read `caster specialist list`).
   - Template: `visual` (a front whose output a person looks at) or `basic` (a code front, no pipeline slice).
   - Display name and one-line scope; the charter track `<TRACK>0` (capital letters then 0) and slice globs
     (default `<TRACK>*`); the paths it owns (globs); optional lenses.
   - Classes: a name each, its paths inside the owned paths, and either `taste = true` (every deliverable reaches
     the owner) or `sample` from 0.05 to 1 (the share the owner spot-checks).
   - Optional: what it produces (`path` and the specialist it goes to) and a research dossier the owner already
     has (a path to cite, never copy secrets).
2. **Draft** under `build/hire/<id>/` (create it with plain file writes; no symlinks, files under 256 KB):
   - `hire.toml`: `template = "visual"` or `"basic"`.
   - `specialist.toml`: exactly one `[specialists.<id>]` table with its `classes`, in the shape of
     `templates/specialist/<template>/specialist.toml.j2` (name, scope, slices, charter, owns, lenses, produces).
   - Optional, only when the owner wants to change the template's version: `canon/charter.md`,
     `canon/standards.md`, `proof/exam.toml`, `slices.toml` (the preparation slices, in the format of
     `templates/specialist/<template>/slices.toml.j2`). What the draft lacks comes from the template.
   - `research/dossier.md` when the owner has research: cite its source path inside it; do not paste secrets.
3. **Check by eye**, then show the owner the file list and the `specialist.toml`. The op validates (CFG030 to
   CFG035, the secret lint) and shows the diff before it writes anything.
4. **Print the command and stop**, for the owner to run in their own terminal:

   ```
   caster specialist hire <id> --from build/hire/<id>
   ```

   Say that it commits through the gate, records the act and opens the preparation slices, and that `caster doctor`
   reports a draft problem.
