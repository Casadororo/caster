# 03. Slices and IDs

**Principle.** Work is cut into slices small enough that one agent finishes one in a single sitting, and every artefact of a slice carries the same ID, so the project's state can be read off the evidence instead of being kept by hand.

## Rule

- **A slice is 3 to 4 hours of agent work** with one goal and a numeric acceptance. Anything bigger is split; anything with an unknown cause starts as a spike.
- **The ID keys everything**: the brief file, the lane branch, commit trailers, the review record, ledger events and the STATUS line.
- **IDs follow a grammar**, not ad-hoc regexes. The default is a track such as `T2` plus an optional step after a separator, as in `T2-S3`:

  ```toml
  [ids]
  track = "[A-Z]+[0-9]+"
  step = "[A-Z][A-Z0-9]*"
  separator = "-"          # must be non-empty
  step_required = false
  review_key = "{id|lower}"
  ```

  Patterns use a small subset (literals, classes with ranges, groups with `|`, and the quantifiers `? * + {m} {m,n}`), so one description compiles both to a Rust regex and to the POSIX ERE that `git log -E --grep` needs.
- **Only known IDs exist.** The grammar matches ordinary tokens such as `UTF8`, `SHA256` or `HTTP2`, so a match is only a candidate. An ID exists once it is in the plan, a brief file name, a `Caster-Slice` or `Caster-Plan` trailer, or a ledger event. A short ID shared by two slices names neither.
- **Stage is derived, never set.** The highest stage with evidence wins:

  | Stage | Evidence |
  |---|---|
  | planned | the ID in `plan.toml`, or a `Caster-Plan` trailer |
  | briefed | the brief committed on the integration branch |
  | building | a lane started without a report, an unmerged lane commit, or a running executor run |
  | built | an accepted report, or a lane commit with a gate record, or an executor summary with a fetched ref |
  | reviewed | a review record whose `sha` is a lane commit of the ID |
  | merged | a merge commit on the integration branch |
  | pushed | that merge commit reachable from the remote's integration branch |
  | signed_off | an owner sign-off for a gate that covers the ID |

  Flags sit next to the stage: `held`, `rejected`, `diagnose`, `stalled`, `cut`, `undecided`, `stale_review`, `gate_missing` and `run_dead`.
- **Commit subjects are for humans; trailers are for machines.** caster writes `Caster-Slice`, `Caster-Stage`, `Caster-Plan`, `Caster-Source` and `Caster-Executor` trailers, and parses a subject only when trailers are missing.

## How caster enforces it

- `caster slice new <ID> --title T --depends ID… --commit` adds a planned slice to `plan.toml` and commits it with the plan subject and trailer; `caster slice list --stage S` and `caster slice show <ID>` read state; `caster slice explain <ID>` prints the evidence chain behind the stage.
- An invalid pattern or an empty separator fails at load with `CONFIG_INVALID`, pointing at the key. Two known IDs whose review keys differ only by case raise `W_ID_CASE_COLLISION` on Windows and macOS.
- Brief lint rule BR007 rejects a brief whose ID does not match its file name or the grammar.
- `caster brief commit`, `caster lane commit` and `caster merge finish` write the subjects and trailers from `[commits]`, so evidence is uniform without anyone remembering a format.
- The grammar and its ERE twin are tested against real `git log -E --grep` over hundreds of generated IDs.

## What it costs when skipped

The origin project derived stages from commit subjects alone, and planned slices with study commits that named ranges of IDs. That needed no bookkeeping, and it is why caster derives stages too. The [case study](case-study.md) records where narrated state fails: a subagent that was stopped never marked itself finished, so only evidence could say where it stood. Subjects alone carry a second, structural risk: an ID pattern also matches tokens such as `SHA256` in a commit body, which would invent slices nobody planned. Trailers and the known-ID set remove both.
