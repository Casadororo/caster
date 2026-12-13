//! The merge's exam check, `EXAM_INVALID` (docs/design/specialists.md §3.3, §7.5, R-PROOF-02).
//!
//! A slice whose work changes a specialist's exam, `specialists/<id>/proof/exam.toml` (only that specialist's
//! charter slice gets past `CHARTER_SCOPE`), merges only when the exam it carries parses
//! (`caster_formats::exam::parse`, strict) and lints clean (`caster_core::proof::lint`) against the config committed
//! at the integration head, never the lane's: a lane that widens `[proof] instrument_paths` or narrows its `owns` in
//! the same commit changes nothing the lint reads, whatever `caster.toml`'s own protection says. `merge stage` reads
//! the exam at the lane head and `merge plan` reports it there as a blocker; `merge finish` reads it again from the
//! integration worktree, what the commit carries after a conflict resolution and `merge.regen`. The check comes
//! after `CHARTER_SCOPE` and before `PROTECTED_PATH_TOUCHED`, so the owner is never asked for an Allow on an exam
//! that cannot merge, and no Allow lifts it.
//!
//! An exam is a regular file spelled exactly `specialists/<id>/proof/exam.toml`, `<id>` as `caster.toml` writes it.
//! A path Windows or a case-insensitive file system reads as an exam is refused: another case, a trailing dot or
//! space, a stream suffix, a `\` for a `/`, the short name `SPECIA~1`, and a name with a `~` and the extension `.tom`
//! in the exam's place (`EXAM~1.TOM`). So is a link, a submodule, or a directory replacing an exam, so a checkout
//! shows the file the lint read. An exam the slice deletes is not linted: what its removal weakens is the
//! ratchet's.
//!
//! **Hand-offs, `FOREIGN_HANDOFF`** (§5.2, §7.5): a file another specialist's `produces` lists, changed from a slice
//! off that specialist's tracks, is refused right after `CHARTER_SCOPE` (`caster_core::config::foreign_handoffs`, the
//! paths read as the charter scope reads them), at stage, plan and finish; no Allow lifts it. A consumer reads its
//! targets from such a file at the integration head (`threshold_from`), so it never edits one.
//!
//! **The integration head's own exams** (§7.5, SP14.c): an owner's commit can leave an exam there that cannot be
//! used, one that is no exam to the readers ([`exams_read_at`]: not a regular file, too large, not parsing) or that
//! lints with findings against `caster.toml` there (an owner change of `caster.toml`, as an `owns` that now covers an
//! item's `inputs`). It refuses, with `EXAM_INVALID` too, every slice whose work it guards ([`guarding_exams`]: its
//! specialist's class paths, its items' `affected_by`, the default `owns` plus the Head's when it does not parse, a
//! plan entry of its class, a brief's `proof:` line naming its item), and nothing else; a slice that changes that
//! exam carries a new one, judged as above instead. Checked right after the changed exams, at stage, plan and finish.
//!
//! **The proof gate, `PROOF_MISSING` and `PROOF_STALE`** (§7.5, R-SPEC-03): the merge selects the runs again from the
//! integration head itself ([`judge`], `caster_core::proof::select` over the exams and config at the integration head,
//! the slice's diff `Git::slice_paths`, the brief's `proof:` lines committed there and the plan entry's class and
//! `rebaseline` items), never from the receipt's own list, and needs a passing receipt the engine wrote for the lane
//! head (`caster_io::receipts`, the reading `next` and the engine use). A receipt of an older integration head still
//! stands while nothing the integration branch changed since touches what its runs depend on; otherwise it is
//! `PROOF_STALE`, and only a proof job runs again. Zero selected runs need no receipt. A slice its proof blocks (failed
//! at two lane heads since it last passed, §5.4) has no passing proof until a passed receipt lifts the block. The
//! checks come after `RATCHET`; no Allow lifts them.
//!
//! **A specialist's own preparation** (§6.2): in a step `S<n>` of a specialist's charter track that an owner act
//! opened (`caster_core::proof::preparing`, the ledger's charter records), a run of an item of that specialist's exam
//! that the exam at the integration head leaves unarmed, and that no brief line or rebaseline names, may end
//! `not_armed` and covers nothing, so a receipt with no other covering run passes `claimed`. The merge decides which
//! runs those are from its own selection, never from the receipt's mark; an armed item, another specialist's item and
//! every run of any other slice must pass.
//!
//! **`REBASELINE_PENDING`** (§6.5): an item the plan entry rebaselines ran in report mode, its runs counting toward
//! nothing and its evidence a candidate golden. Once every run that counts passed, each such item needs a run in the
//! receipt that stands (`caster_core::proof::rebaseline_unrun`, else `PROOF_MISSING`: there is nothing to accept), and
//! then the owner's accept of the lane head (`caster_core::owner::accepted_rebaseline`): bound to the commit of the
//! slice's latest `REBASELINE_PENDING` refusal while it is the one judged, that refusal recorded after that receipt and
//! the accept after the refusal, so a new lane commit or a proof job that runs again needs a new refusal and accept.
//! Without it the merge refuses `REBASELINE_PENDING`, recorded at the lane head, the commit the owner's
//! `caster baseline accept <ID> <sha8>` binds to. Only the plan entry says which items wait, never the receipt's mark.
//!
//! **The accepted goldens** (§6.5, SP19.d). The candidate golden of a rebaselined item is the evidence its rebaseline
//! run kept (the run the plan entry selects, with the item's first scene), read through the receipt that stands and
//! its run's `manifest.json` ([`Golden`]); one that cannot be read is `PROOF_MISSING`, before any accept is asked.
//! The proof job that kept them ran the kill table against them in the same step (`caster-engine`'s proof: every
//! judge reading the item must pass the candidate, every mutant made from it must fail); the table that step recorded
//! must pass, else `RATCHET`, also before the accept. With the accept, `merge stage` writes them into
//! `specialists/<id>/proof/golden/<item>/` ([`Judged::goldens`]), and `merge finish` counts the paths whose bytes
//! are the candidate's as the accept's, never the lane's ([`accepted_paths`]).
//!
//! **The environment's hole** (§6.5, SP19.e): a run that ended `env_changed` neither passes nor blocks, and a receipt
//! labelled `claimed` stands when only such runs kept it from passing, but only for the items the merge reads so
//! itself ([`env_records`], `caster_core::proof::env_changed`): baseline items of a specialist whose `env.toml` at the
//! integration head records a fingerprint other than the receipt's, and only under a fingerprint measured whole
//! (`caster_io::receipts::fingerprint_failed`) that the engine's own re-measure on the integration head measured too
//! (a receipt of id `remeasure` under the same digest). A metric, static or simulation item never; a specialist with
//! no record never; and once the owner's accepted re-measure commits a new record, the receipt is
//! stale (`env.toml` is one of a baseline item's dependencies) and the proof runs again.

use crate::repo::Repo;
use caster_contracts::config::ProjectConfig;
use caster_contracts::ledger::LedgerLine;
use caster_contracts::proof::{EvidenceFile, EvidenceManifest, Exam, ItemResult, Receipt};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{CharterScope, charter_exempt, is_specialist_id};
use caster_core::proof::{
    ProofLine, REMEASURE, Reason, Selection, env_changed, rebaseline_unrun, select, shortfall_env, stale,
};
use caster_formats::exam::{EXAM_MAX_BYTES, exam_path as exam_file};
use caster_io::gitx::Git;
use caster_io::receipts::{Receipts, Standing, blocked};
use caster_io::text::one_line;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The exam's file name in a specialist's `proof/`.
pub(crate) const EXAM_FILE: &str = "exam.toml";

/// The most problems a refusal names per exam; the rest are counted.
const SHOWN: usize = 12;

/// One changed exam a merge would carry that cannot be used: its path as git names it, and every problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BadExam {
    pub path: String,
    pub problems: Vec<String>,
}

/// Where the exam a merge would carry is read.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Carried<'a> {
    /// At a commit, the lane head `merge stage` and `merge plan` judge: the blob git holds there.
    Commit(&'a str),
    /// In the integration worktree, what `merge finish` commits: the file, unless the index keeps a link or a
    /// submodule there.
    Worktree,
}

/// What a merge would carry at an exam's path.
pub(crate) enum Entry {
    /// Nothing: the slice deletes it.
    Absent,
    /// A link, a directory or a submodule.
    NotFile,
    /// A regular file's text.
    Text(String),
}

/// The exams of `paths` (the paths a merge would carry) that cannot be used, under `cfg`, the config at the
/// integration head: spelled as another file, not a regular file, not parsing, or with lint findings. Empty when
/// every changed exam may be used, and for a slice that changes none.
pub(crate) fn invalid_exams(
    repo: &Repo,
    cfg: &ProjectConfig,
    paths: &[String],
    at: Carried<'_>,
) -> Result<Vec<BadExam>, CasterError> {
    let scope = CharterScope::of(cfg)?;
    let mut out: Vec<BadExam> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for p in paths {
        // The path as git names it: where git runs, a `\` is a character of the name, which Windows reads as a
        // separator, so the path is compared and read as given.
        let path = p.trim_start_matches("./").to_string();
        if seen.contains(&path) {
            continue;
        }
        seen.push(path.clone());
        let Some((exact, specialist)) = exam_path(cfg, &scope, &path.replace('\\', "/")) else {
            continue;
        };
        let entry = match at {
            Carried::Commit(rev) => at_commit(repo, rev, &path)?,
            Carried::Worktree => in_worktree(repo, &path)?,
        };
        let problems = match entry {
            // A name with a `\` may not be found by its spelling where git reads `\` as a separator: refused, not
            // skipped as deleted.
            Entry::Absent if !path.contains('\\') => continue,
            _ if path != exact => vec![format!(
                "reads as the exam {exact} on Windows or a case-insensitive file system; an exam is spelled exactly \
                 so"
            )],
            Entry::Absent | Entry::NotFile => {
                vec!["is not a regular file: a link, a directory or a submodule".to_string()]
            }
            Entry::Text(text) => match caster_formats::exam::parse(&text) {
                Err(e) => vec![format!("does not parse: {e}")],
                Ok(exam) => caster_core::proof::lint(&exam, cfg, &specialist)
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
            },
        };
        if !problems.is_empty() {
            out.push(BadExam { path, problems });
        }
    }
    Ok(out)
}

/// The exam path `path` (`/`-separated) reads as, spelled exactly, and its specialist: when `path`, read as the
/// charter scope reads it (Windows' reading, case ignored), is `specialists/<id>/proof/exam.toml`, or names in the
/// exam's place a file with a `~` and the extension `.tom`, as an 8.3 short name of `exam.toml` (`EXAM~1.TOM`) does.
/// `<id>` is the configured specialist it names, in the config's spelling, or the directory as written when none
/// (another specialist's directory is `CHARTER_SCOPE`'s, checked first).
pub(crate) fn exam_path(cfg: &ProjectConfig, scope: &CharterScope, path: &str) -> Option<(String, String)> {
    let read = scope.reading(path)?;
    let parts: Vec<&str> = read.split('/').collect();
    let [top, dir, proof, file] = parts.as_slice() else {
        return None;
    };
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let short = file.contains('~') && file.to_ascii_lowercase().ends_with(".tom");
    if !is(top, "specialists") || !is(proof, "proof") || !(is(file, EXAM_FILE) || short) || dir.is_empty() {
        return None;
    }
    let specialist = cfg
        .specialists
        .keys()
        .find(|k| is(k, dir))
        .map_or_else(|| (*dir).to_string(), Clone::clone);
    Some((format!("specialists/{specialist}/proof/{EXAM_FILE}"), specialist))
}

/// The entry at `path` in commit `rev`: a regular file's blob (mode `100644` or `100755`), anything else in its
/// place, or nothing.
pub(crate) fn at_commit(repo: &Repo, rev: &str, path: &str) -> Result<Entry, CasterError> {
    let listed = repo.git_text(&["--literal-pathspecs", "ls-tree", "-z", "--full-tree", rev, "--", path])?;
    let Some(meta) = listed
        .split('\0')
        .filter_map(|e| e.split_once('\t'))
        .find(|(_, p)| *p == path)
        .map(|(meta, _)| meta)
    else {
        return Ok(Entry::Absent);
    };
    match meta.split_whitespace().collect::<Vec<_>>().as_slice() {
        [mode, "blob", object] if matches!(*mode, "100644" | "100755") => {
            Ok(Entry::Text(repo.git_text(&["cat-file", "blob", object])?))
        }
        _ => Ok(Entry::NotFile),
    }
}

/// The entry at `path` that `merge finish` would commit: the integration worktree's file (what `git add` stages),
/// not a regular file when the worktree holds something else there or the index keeps a link or a submodule
/// (which `git add` keeps where links are checked out as plain files).
pub(crate) fn in_worktree(repo: &Repo, path: &str) -> Result<Entry, CasterError> {
    let full = repo.dir.join(path);
    let io =
        |e: std::io::Error| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", full.display(), e.kind()));
    let meta = match std::fs::symlink_metadata(&full) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Entry::Absent),
        Err(e) => return Err(io(e)),
    };
    if !meta.file_type().is_file() {
        return Ok(Entry::NotFile);
    }
    let indexed = repo.git_text(&["--literal-pathspecs", "ls-files", "-s", "-z", "--", path])?;
    let kept = indexed
        .split('\0')
        .filter_map(|e| e.split_once('\t'))
        .filter(|(_, p)| *p == path)
        .any(|(meta, _)| !matches!(meta.split_whitespace().next(), Some("100644" | "100755")));
    if kept {
        return Ok(Entry::NotFile);
    }
    let bytes = std::fs::read(&full).map_err(io)?;
    Ok(Entry::Text(String::from_utf8_lossy(&bytes).into_owned()))
}

/// One problem as a refusal prints it: one line, invisible characters shown as `?`.
pub(crate) fn shown(problem: &str) -> String {
    let visible: String = problem
        .chars()
        .map(|c| if caster_formats::invisible(c) { '?' } else { c })
        .collect();
    one_line(&visible, 300)
}

/// Each exam of `bad` with its problems, the first [`SHOWN`] of each in full: `<path>: <problem>; <problem>`, exams
/// apart by ` | `.
pub(crate) fn summary(bad: &[BadExam]) -> String {
    bad.iter()
        .map(|b| {
            let mut s = format!(
                "{}: {}",
                shown(&b.path),
                b.problems
                    .iter()
                    .take(SHOWN)
                    .map(|p| shown(p))
                    .collect::<Vec<_>>()
                    .join("; ")
            );
            if b.problems.len() > SHOWN {
                s.push_str(&format!("; and {} more", b.problems.len() - SHOWN));
            }
            s
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// What the `EXAM_INVALID` refusal of a slice's own exam says right after the slice's ID: the slice fixes it
/// ([`crate::merge::lane_can_fix`]).
pub(crate) const OWN_EXAM: &str = "changes an exam that cannot be used (R-PROOF-02)";

/// The `EXAM_INVALID` refusal of slice `id` for `bad`. No Allow lifts it, so it names no `allow-protected` command:
/// the slice fixes its exam, or the owner changes `caster.toml` on the integration branch first.
pub(crate) fn refusal(id: &str, bad: &[BadExam]) -> CasterError {
    CasterError::new(
        ErrorCode::ExamInvalid,
        format!(
            "{id} {OWN_EXAM}, read against caster.toml at the integration branch's head: {}. No allow-protected act \
             lifts this: fix the exam in {id}, or the owner changes caster.toml on the integration branch first",
            summary(bad)
        ),
    )
}

// ───────────────────────────── the hand-offs (FOREIGN_HANDOFF)

/// Each hand-off file of `found` (`caster_core::config::foreign_handoffs`) with its producer, `<path> (produced by
/// <id>)`, apart by `, `.
pub(crate) fn handoff_summary(found: &[(String, String)]) -> String {
    found
        .iter()
        .map(|(path, by)| format!("{} (produced by {by})", shown(path)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The paths of `found`, as a `merge.refused` line names them.
pub(crate) fn handoff_paths(found: &[(String, String)]) -> Vec<String> {
    found.iter().map(|(p, _)| p.clone()).collect()
}

/// The `FOREIGN_HANDOFF` refusal of slice `id` for `found` (docs/design/specialists.md §5.2, §7.5). No Allow lifts
/// it, so it names no `allow-protected` command: a consumer never edits the spec it reads its targets from; the change
/// belongs in a slice of the producer's track, which the owner's request to the producer starts.
pub(crate) fn handoff_refusal(id: &str, found: &[(String, String)]) -> CasterError {
    let mut producers: Vec<&str> = found.iter().map(|(_, by)| by.as_str()).collect();
    producers.sort_unstable();
    producers.dedup();
    CasterError::new(
        ErrorCode::ForeignHandoff,
        format!(
            "{id} changes a file another specialist produces for its consumers, from outside that specialist's \
             tracks: {}; no allow-protected act lifts this. Drop these changes from {id} and name what it needs \
             there under Open: in its report; the change belongs in a slice of the producer's track, which the \
             owner's request starts ({})",
            one_line(&handoff_summary(found), 300),
            producers
                .iter()
                .map(|p| format!("caster request {p} \"<what to change>\""))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    )
}

// ───────────────────────────── the proof gate (R-SPEC-03)

/// The directory of every specialist at the root of a project.
const SPECIALISTS: &str = "specialists";

/// The usable exams at `rev`, by specialist ID, with the rules of `caster_state::proof::exams_at` (the engine's and
/// `next`'s reader, which this tier-3 crate cannot call): a regular file at exactly
/// `specialists/<id>/proof/exam.toml` under a directory whose name is a specialist ID, of at most
/// [`EXAM_MAX_BYTES`], that parses strictly. Anything else is no exam (`EXAM_INVALID` refuses a slice changing one,
/// and at the integration head every slice it guards). caster-engine's tests hold every reader to one answer.
pub fn exams_at(git: &Git, rev: &str) -> Result<BTreeMap<String, Exam>, CasterError> {
    Ok(exams_read_at(git, rev)?
        .into_iter()
        .filter_map(|(id, read)| read.ok().map(|exam| (id, exam)))
        .collect())
}

/// Every exam at `rev` as [`exams_at`] reads it, by specialist ID: the parse of each usable one, and for an entry at
/// exactly `specialists/<id>/proof/exam.toml` that is no exam, why (not a regular file, too large, not parsing). A
/// directory whose name is no specialist ID, or that is not a directory, holds no exam. The rules and the words of
/// `caster_state::proof::exams_read_at`.
pub fn exams_read_at(git: &Git, rev: &str) -> Result<BTreeMap<String, Result<Exam, String>>, CasterError> {
    let mut out = BTreeMap::new();
    for dir in git.children(rev, SPECIALISTS)? {
        let Some(id) = dir.path.strip_prefix("specialists/").filter(|id| is_specialist_id(id)) else {
            continue;
        };
        if dir.mode != "040000" {
            continue;
        }
        let path = exam_file(id);
        let Some(entry) = git
            .children(rev, &format!("{SPECIALISTS}/{id}/proof"))?
            .into_iter()
            .find(|e| e.path == path)
        else {
            continue;
        };
        let read = if !matches!(entry.mode.as_str(), "100644" | "100755") {
            Err("is not a regular file: a link, a directory or a submodule".to_string())
        } else if !entry.size.is_some_and(|n| n <= EXAM_MAX_BYTES) {
            Err(format!("is over {EXAM_MAX_BYTES} bytes"))
        } else {
            match git.show_file(rev, &path)? {
                Some(text) => caster_formats::exam::parse(&text).map_err(|e| format!("does not parse: {e}")),
                None => Err("cannot be read".to_string()),
            }
        };
        out.insert(id.to_string(), read);
    }
    Ok(out)
}

/// An exam at the integration head that cannot be used and guards a slice's work: its path, every problem, and what
/// of the slice it guards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Guarding {
    pub path: String,
    pub problems: Vec<String>,
    pub why: String,
}

/// The exams at the integration head `head` that cannot be used under `cfg`, the config committed there
/// (`caster_core::proof::unusable`: no exam, or lint findings), and that guard the work of slice `id` whose paths
/// are `paths` (`caster_core::proof::Unusable::guards`: its specialist's class paths, its items' `affected_by`, the
/// default for an exam that does not parse, the plan entry's class, the brief's `proof:` lines, as committed at
/// `head`). An owner's commit puts such an exam there; it refuses the work it guards with `EXAM_INVALID` until the
/// owner fixes the exam or `caster.toml`, and nothing else. A slice that changes that exam itself (its path as git
/// names it: `paths` are git's names) carries a new one, which [`invalid_exams`] and the ratchet judge: it is not
/// refused for the one it replaces.
pub(crate) fn guarding_exams(
    repo: &Repo,
    cfg: &ProjectConfig,
    id: &str,
    head: &str,
    paths: &[String],
) -> Result<Vec<Guarding>, CasterError> {
    let bad = caster_core::proof::unusable(&exams_read_at(&repo.git, head)?, cfg);
    if bad.is_empty() {
        return Ok(Vec::new());
    }
    // The exam a slice carries is the file git names exactly so: a name that reads as it only with a `\` for a `/` is
    // no exam of the slice (the changed-exam check refuses it). The guard matches `/`-separated paths, as the merge's
    // protection reads them.
    let carried = |path: &str| paths.iter().any(|p| p.trim_start_matches("./") == path);
    let read: Vec<String> = paths
        .iter()
        .map(|p| p.trim_start_matches("./").replace('\\', "/"))
        .collect();
    let class = entry_of(repo, head, id)?.class;
    let lines = brief_lines(repo, cfg, id, head)?;
    let mut out = Vec::new();
    for (specialist, u) in &bad {
        let path = exam_file(specialist);
        if carried(&path) {
            continue;
        }
        if let Some(why) = u.guards(cfg, specialist, &read, &class, &lines) {
            out.push(Guarding {
                path,
                problems: u.problems.clone(),
                why,
            });
        }
    }
    Ok(out)
}

/// Each exam of `held` with its problems and what it guards: `<path>: <problem>; <problem> (guards: <why>)`, exams
/// apart by ` | `.
pub(crate) fn guarding_summary(held: &[Guarding]) -> String {
    held.iter()
        .map(|g| {
            let bad = BadExam {
                path: g.path.clone(),
                problems: g.problems.clone(),
            };
            format!("{} (guards: {})", summary(std::slice::from_ref(&bad)), shown(&g.why))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The `EXAM_INVALID` refusal of slice `id` for the exams at the integration head that cannot be used and guard its
/// work. No Allow lifts it, and no commit of the refused slice fixes it: the owner's commit of the exam or of
/// `caster.toml` on the integration branch does, or, for an exam that parses, its specialist's charter slice carrying
/// a fixed one (the ratchet leaves the change of an exam that does not parse to the owner).
pub(crate) fn guarding_refusal(id: &str, held: &[Guarding]) -> CasterError {
    CasterError::new(
        ErrorCode::ExamInvalid,
        format!(
            "an exam at the integration branch's head guards the work of {id} and cannot be used, read against \
             caster.toml there: {}. No allow-protected act lifts this: the exam is fixed on the integration branch, \
             by the owner's commit of it or of caster.toml, or, for an exam that parses, by its specialist's charter \
             slice carrying a fixed one",
            guarding_summary(held)
        ),
    )
}

/// What the receipts say for a slice's selection ([`judge`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Proven {
    /// A passing receipt stands for the pair, or nothing is selected.
    Passed,
    /// No passing receipt: none counts for the lane head, or the one that stands lacks something, each in words.
    Missing(Vec<String>),
    /// The receipt was measured on an older integration head and no longer stands, each reason in words.
    Stale(Vec<String>),
    /// Every run that counts passed and every item the plan entry rebaselines ran, but the owner's accept of their
    /// candidate goldens for this lane head and receipt is not there (`REBASELINE_PENDING`): those items.
    Pending(Vec<String>),
    /// The candidate goldens read, but the kill table the proof step that kept them ran against them does not pass,
    /// or that step recorded none (`RATCHET`, SP19.d), each reason in words.
    Table(Vec<String>),
}

/// The proof of a slice judged at the integration head: what the receipts say, the exams whose items it selects
/// (what a `merge.refused` line records), the older integration head a receipt that no longer stands was measured
/// on, the candidate goldens of the items its plan entry rebaselines, when every one of them reads, and the goldens'
/// environment records the accept writes beside them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub proven: Proven,
    pub exams: Vec<String>,
    pub measured_on: String,
    /// The goldens the owner's accept takes ([`Golden`]): read whatever the accept says, so `merge finish` can tell
    /// them from the lane's paths; `merge stage` writes them only when [`Judged::proven`] is `Passed`.
    pub goldens: Vec<Golden>,
    /// The `env.toml` records the accept writes beside [`Judged::goldens`] ([`EnvRecord`]), read as they are.
    pub records: Vec<EnvRecord>,
}

/// The record of the environment a specialist's goldens were captured in (`specialists/<id>/proof/env.toml`,
/// specialists §6.5, SP19.e) that the owner's accept of a rebaseline writes beside its goldens, for a specialist that
/// has none at the integration head ([`env_records_written`]): the fingerprint of the receipt whose candidates become
/// the goldens, so a later run under that environment is judged, not `env_changed`, and a later change of environment
/// is re-measured.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EnvRecord {
    /// Its specialist.
    pub specialist: String,
    /// Its repository path, `specialists/<specialist>/proof/env.toml`.
    pub path: String,
    /// Its text, as `caster_formats::exam::render_env` writes it and `parse_env` reads it back.
    pub text: String,
}

/// A golden directory the owner's accept writes into the merge commit (specialists §6.5, SP19.d): the candidate
/// golden the proof job kept for an item the plan entry rebaselines, as its run's `manifest.json` lists it. The
/// directory becomes exactly these files: a judge is given a golden directory whole (`{from}`), so a file the old
/// golden had and the candidate lacks is removed with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Golden {
    /// The rebaselined item, `<specialist>.<name>`.
    pub item: String,
    /// Its specialist, the directory of its exam.
    pub specialist: String,
    /// Its golden directory, `specialists/<specialist>/proof/golden/<item>`.
    pub dir: String,
    /// The run's evidence directory, under the ops dir.
    pub bundle: PathBuf,
    /// Each file the manifest lists: its `/`-separated path under both directories, its SHA-256 and its size.
    pub files: Vec<EvidenceFile>,
}

/// The largest evidence manifest the merge reads.
const MANIFEST_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// A rebaselined item's run the plan entry selects: its specialist (the exam's directory), item and arguments.
type RebaselineRun = (String, String, BTreeMap<String, String>);

/// The plan entry of slice `id` the proof reads: its class and its `rebaseline` items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Planned {
    class: String,
    rebaseline: Vec<String>,
}

/// The plan entry of slice `id`, read as the engine's evidence reads it (`caster_state::evidence`): the configured
/// plan file (`@ops/<rest>` in the ops dir, else the integration worktree's), else the copy committed at `rev`; an
/// empty entry when there is none. The plan is a protected path (R-LANE-04), so a lane cannot steer the class or
/// drop a rebaseline.
pub(crate) fn entry_of(repo: &Repo, rev: &str, id: &str) -> Result<Planned, CasterError> {
    let rel = repo.cfg.paths.plan.trim();
    let (base, rest) = match rel.strip_prefix("@ops/") {
        Some(rest) => (repo.ops_dir(), rest),
        None => (repo.dir.as_path(), rel),
    };
    let file = rest
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .fold(base.to_path_buf(), |p, s| p.join(s));
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(_) if rel.starts_with("@ops/") => return Ok(Planned::default()),
        Err(_) => match repo.git.show_file(rev, rel)? {
            Some(t) => t,
            None => return Ok(Planned::default()),
        },
    };
    Ok(caster_formats::plan::parse(&text)
        .ok()
        .and_then(|p| p.slice.into_iter().find(|s| s.id.trim() == id))
        .map(|s| {
            let mut rebaseline: Vec<String> = Vec::new();
            for item in s.rebaseline.iter().map(|i| i.trim()).filter(|i| !i.is_empty()) {
                if !rebaseline.iter().any(|r| r == item) {
                    rebaseline.push(item.to_string());
                }
            }
            Planned {
                class: s.class,
                rebaseline,
            }
        })
        .unwrap_or_default())
}

/// The selection of slice `id`'s lane head `lane` at the integration head `head`, under `cfg` (its config) and
/// `exams` (its exams), for its plan entry `entry`: the inputs the engine's proof step selects from
/// (`caster_state::proof::selection_of`), whether the slice is a specialist's own preparation included
/// (`caster_core::proof::preparing`, over the ledger's owner acts and `charter.opened` records). The review packet
/// reads it too, for the items the diff affects and the rubrics it asks.
pub(crate) fn selection(
    repo: &Repo,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    id: &str,
    head: &str,
    lane: &str,
    entry: &Planned,
) -> Result<Selection, CasterError> {
    let paths = repo.git.slice_paths(head, lane)?;
    let lines = brief_lines(repo, cfg, id, head)?;
    // The ledger is read only for a charter step of a specialist: whether an owner act opened it.
    let events = if charter_exempt(cfg, id).is_some() {
        repo.charter_events()?
    } else {
        Vec::new()
    };
    let preparing = caster_core::proof::preparing(cfg, id, &events);
    Ok(select(
        cfg,
        exams,
        &paths,
        &entry.class,
        &entry.rebaseline,
        &lines,
        preparing,
    ))
}

/// The `proof:` lines of slice `id`'s brief as committed at `head` (`caster_formats::brief::proof_lines`); none when
/// it has no brief there.
fn brief_lines(repo: &Repo, cfg: &ProjectConfig, id: &str, head: &str) -> Result<Vec<ProofLine>, CasterError> {
    let brief = format!("{}/{id}.md", cfg.paths.briefs.trim_end_matches('/'));
    Ok(repo
        .git
        .show_file(head, &brief)?
        .map(|t| caster_formats::brief::proof_lines(&t))
        .unwrap_or_default()
        .into_iter()
        .map(|l| ProofLine {
            item: l.item,
            values: l.values,
        })
        .collect())
}

/// Judges the proof of slice `id` at its lane head `lane` against the integration head `head` (full SHAs), under
/// `cfg`, the config committed there, with `receipts`, the receipts that count, and `events`, the ledger's
/// `owner.act`, `merge.refused` and `proof.ran` lines in order (§7.5, R-SPEC-03):
///
/// - no exam at the integration head, or an empty selection: passed, no receipt needed;
/// - the receipt for the pair, when one counts: it must pass the selection (`caster_core::proof::shortfall`), or
///   `PROOF_MISSING`;
/// - else the newest one for the lane head on an older integration head: `PROOF_STALE` when the integration head no
///   longer holds that head, or what changed since touches what its runs depend on, or the selection runs something
///   it did not (`caster_core::proof::stale`); otherwise it stands and must pass, as above;
/// - no receipt at all: `PROOF_MISSING`;
/// - a receipt that passes while the slice is blocked (its proof failed at two lane heads since it last passed,
///   `caster_io::receipts::blocked`, specialists §5.4; only a `claimed` one can, which proves nothing):
///   `PROOF_MISSING`, as `next` offers no merge of it. A selection that runs nothing needs no receipt, blocked or not.
///
/// Report mode (specialists §6.5): the runs of an item the plan entry rebaselines are left out of what must pass (the
/// engine ran them in report mode, their results counting toward nothing). Once the rest passes, each such item needs
/// a run in the receipt that stands (`PROOF_MISSING` without one, whether or not anything else is selected: there is
/// no candidate to accept), then the owner's accept for the lane head and that receipt
/// (`caster_core::owner::accepted_rebaseline`), else [`Proven::Pending`]. A receipt that no longer stands is run
/// again first. Only the plan entry says which items are in report mode, never the receipt's own mark.
///
/// Before the accept is asked (SP19.d): each rebaselined item's candidate golden must read ([`candidates`], else
/// `PROOF_MISSING`: nothing to accept), and the kill table the receipt's own proof step ran against the candidates
/// must pass ([`candidate_table`]) with no candidate file holding the content of one of its specialist's known-bads
/// at `head` (else [`Proven::Table`]). The candidates are [`Judged::goldens`].
pub(crate) fn judge(
    repo: &Repo,
    cfg: &ProjectConfig,
    receipts: &Receipts,
    events: &[LedgerLine],
    id: &str,
    head: &str,
    lane: &str,
) -> Result<Judged, CasterError> {
    let entry = entry_of(repo, head, id)?;
    let (mut out, receipt, runs) = judged(repo, cfg, receipts, id, head, lane, &entry)?;
    if entry.rebaseline.is_empty() {
        return Ok(out);
    }
    out.exams.extend(
        entry
            .rebaseline
            .iter()
            .filter_map(|i| caster_formats::exam::item_specialist(i))
            .map(exam_file),
    );
    out.exams.sort();
    out.exams.dedup();
    let unrun: Vec<String> = rebaseline_unrun(&entry.rebaseline, receipt.as_ref())
        .iter()
        .map(|i| {
            format!(
                "{i} is rebaselined by the plan entry but ran in no proof job, so it kept no candidate golden to \
                 accept (a quiet item, or one the exam at the integration head does not define): the owner drops it \
                 from the plan entry"
            )
        })
        .collect();
    match (&mut out.proven, receipt) {
        // Without a receipt the proof job has not run yet: what it lacks says so.
        (Proven::Missing(why), Some(_)) => why.extend(unrun),
        (Proven::Passed, _) if !unrun.is_empty() => out.proven = Proven::Missing(unrun),
        (Proven::Passed, Some(r)) => {
            let (goldens, problems) = candidates(repo, cfg, id, &r, &runs);
            if !problems.is_empty() {
                out.proven = Proven::Missing(problems);
                return Ok(out);
            }
            let mut weak = candidate_table(repo, id, lane, &r)?;
            for g in &goldens {
                if let Some((bad, file)) = crate::ratchet::known_bad_among(repo, head, &g.specialist, &g.files)? {
                    weak.push(format!(
                        "the candidate golden of {} holds in {:?} the content of the known-bad {bad}: what is known \
                         bad is never golden",
                        g.item,
                        shown(&file)
                    ));
                }
            }
            out.records = env_records_written(repo, head, &r, &goldens)?;
            out.goldens = goldens;
            if !weak.is_empty() {
                out.proven = Proven::Table(weak);
            } else if !caster_core::owner::accepted_rebaseline(events, id, lane, &r) {
                out.proven = Proven::Pending(entry.rebaseline.clone());
            }
        }
        // A receipt that no longer stands is run again first: its candidates are not the ones to accept.
        _ => {}
    }
    Ok(out)
}

/// The candidate goldens of `runs` (the plan entry's rebaseline runs) in `r`, the receipt of slice `id` that stands,
/// under `cfg` (the integration head's config: its `[proof] evidence_cap_mb`), each read from the ops dir without
/// following a link ([`Golden`]), and why one cannot be written, in words. The run must be in the receipt, have ended
/// `pass` or `fail` (a value was measured; in report mode either one), and kept its evidence at
/// `evidence/<ID>/<subject>/<run>/`, whose `manifest.json` names the receipt's slice, step and subject and the run's
/// item and arguments, is a candidate, is within the cap and lists at least one file; each file a non-empty regular
/// file of the size it gives, at a path every file system takes as written with no 8.3 short name, no two of them one
/// path on a case-insensitive file system. The bytes are hashed against the manifest when the stage writes them, and
/// again in the worktree at finish ([`accepted_paths`]). Lane code can write the ops dir (§7.9): these reads guard
/// against a path that leaves the run's evidence, not against a forged manifest.
fn candidates(
    repo: &Repo,
    cfg: &ProjectConfig,
    id: &str,
    r: &Receipt,
    runs: &[RebaselineRun],
) -> (Vec<Golden>, Vec<String>) {
    let cap = u64::from(cfg.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
    let mut goldens = Vec::new();
    let mut problems = Vec::new();
    for (specialist, item, args) in runs {
        match candidate(repo, id, r, specialist, item, args, cap) {
            Ok(g) => goldens.push(g),
            Err(why) => problems.push(format!(
                "the candidate golden of {item} cannot be written: {why}; a proof job that runs again (a new lane \
                 commit) keeps a new one"
            )),
        }
    }
    (goldens, problems)
}

/// The goldens' environment records ([`EnvRecord`]) the owner's accept writes beside `goldens`, the candidates the
/// receipt `r` kept, at the integration head `head` (specialists §6.5, SP19.d with SP19.e): one for each of their
/// specialists that has no `proof/env.toml` at `head` (no entry of that name, in any case), recording `r`'s
/// fingerprint, its integration head and step, and the golden directories the accept writes for it. None when `r`'s
/// fingerprint was not measured whole (`caster_io::receipts::fingerprint_failed`: no OS, or a command that failed),
/// or when the record would not read back (`caster_formats::exam::parse_env`: an integration head that is no full
/// SHA). A record `head` holds is kept as it is: under the receipt's fingerprint nothing would change but the receipts
/// a new record makes stale, and under another one the specialist's other goldens were captured under that one, so
/// the record stays theirs and the re-measure the engine runs for the new fingerprint captures every golden again,
/// the accepted ones too, and records it.
fn env_records_written(
    repo: &Repo,
    head: &str,
    r: &Receipt,
    goldens: &[Golden],
) -> Result<Vec<EnvRecord>, CasterError> {
    let mut out = Vec::new();
    if goldens.is_empty() || caster_io::receipts::fingerprint_failed(&r.fingerprint) {
        return Ok(out);
    }
    let mut dirs: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for g in goldens {
        dirs.entry(g.specialist.as_str())
            .or_default()
            .insert(format!("golden/{}", g.item));
    }
    for (specialist, golden) in dirs {
        let path = caster_formats::exam::env_path(specialist);
        let held = repo
            .git
            .children(head, &format!("specialists/{specialist}/proof"))?
            .iter()
            .any(|e| e.path.eq_ignore_ascii_case(&path));
        if held {
            continue;
        }
        let mut env = caster_contracts::proof::GoldenEnv::default();
        env.measured = r.integration.trim().to_string();
        env.step = r.step.trim().to_string();
        env.golden = golden.into_iter().collect();
        env.fingerprint = r.fingerprint.clone();
        let Ok(text) = caster_formats::exam::render_env(&env) else {
            continue;
        };
        if caster_formats::exam::parse_env(&text).is_ok() {
            out.push(EnvRecord {
                specialist: specialist.to_string(),
                path,
                text,
            });
        }
    }
    Ok(out)
}

/// One rebaselined item's candidate golden ([`candidates`]), or why it cannot be written.
fn candidate(
    repo: &Repo,
    id: &str,
    r: &Receipt,
    specialist: &str,
    item: &str,
    args: &BTreeMap<String, String>,
    cap: u64,
) -> Result<Golden, String> {
    if !is_specialist_id(specialist)
        || !caster_formats::rubric::golden_ok(item)
        || item.contains('/')
        || crate::ratchet::short_name(item)
    {
        return Err("its name is no plain directory name".into());
    }
    let run = r
        .items
        .iter()
        .find(|i| i.item.trim() == item && &i.args == args)
        .ok_or("its rebaseline run is not in the receipt")?;
    if !matches!(run.result, ItemResult::Pass | ItemResult::Fail) {
        return Err(format!(
            "its run ended {}, so it measured nothing to keep",
            run.result.as_str()
        ));
    }
    let parts: Vec<&str> = run.evidence.split('/').collect();
    let plain = |p: &&str| caster_formats::rubric::golden_ok(p) && !crate::ratchet::short_name(p);
    if parts.len() != 4
        || !parts.iter().all(plain)
        || parts[0] != "evidence"
        || parts[1] != id
        || parts[2] != r.subject.trim()
    {
        return Err("its run kept no evidence of this receipt".into());
    }
    let bundle = walk(repo.ops_dir(), &run.evidence, false)?;
    let manifest = walk(&bundle, "manifest.json", true)?;
    let m: EvidenceManifest = std::fs::symlink_metadata(&manifest)
        .ok()
        .filter(|m| m.len() <= MANIFEST_MAX_BYTES)
        .and_then(|_| std::fs::read(&manifest).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or("its manifest does not read")?;
    if m.id != id || m.step != r.step || m.subject != r.subject || m.item != item || &m.args != args || !m.candidate {
        return Err(format!("its manifest is not the candidate step {} kept", r.step));
    }
    if m.over_cap || m.files.is_empty() || m.files.iter().map(|f| f.bytes).sum::<u64>() > cap {
        return Err("its manifest lists no file kept within the evidence cap".into());
    }
    let lowered: Vec<String> = m.files.iter().map(|f| f.path.to_lowercase()).collect();
    let mut seen: Vec<String> = Vec::new();
    for f in &m.files {
        let lower = f.path.to_lowercase();
        let dir = format!("{lower}/");
        if !caster_formats::rubric::golden_ok(&f.path)
            || f.path.split('/').any(crate::ratchet::short_name)
            || seen.contains(&lower)
            || lowered.iter().any(|o| o.starts_with(&dir))
        {
            return Err(format!(
                "{:?} is no path every file system takes as written, once",
                shown(&f.path)
            ));
        }
        seen.push(lower);
        let h = f.sha256.trim();
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) || f.bytes == 0 {
            return Err(format!("its manifest gives {:?} no content", shown(&f.path)));
        }
        let at = walk(&bundle, &f.path, true)?;
        if std::fs::symlink_metadata(&at).map(|m| m.len()).ok() != Some(f.bytes) {
            return Err(format!("{:?} is not the size its manifest gives", shown(&f.path)));
        }
    }
    Ok(Golden {
        item: item.to_string(),
        specialist: specialist.to_string(),
        dir: format!("specialists/{specialist}/proof/golden/{item}"),
        bundle,
        files: m.files,
    })
}

/// `base` joined with the `/`-separated `rel`, `base` and every part on the way read without following it: each a real
/// directory, the last a regular file when `file`. A link or reparse point anywhere, a part of another kind or one
/// that is not there is why not.
pub(crate) fn walk(base: &Path, rel: &str, file: bool) -> Result<PathBuf, String> {
    let check = |at: &Path, want_file: bool| -> Result<(), String> {
        let m = std::fs::symlink_metadata(at).map_err(|_| format!("{} is not there", at.display()))?;
        if caster_io::fsx::is_link(&m) {
            return Err(format!("{} is a link or a reparse point", at.display()));
        }
        if (want_file && !m.is_file()) || (!want_file && !m.is_dir()) {
            return Err(format!(
                "{} is not a {}",
                at.display(),
                if want_file { "file" } else { "directory" }
            ));
        }
        Ok(())
    };
    check(base, false)?;
    let parts: Vec<&str> = rel.split('/').collect();
    let mut at = base.to_path_buf();
    for (n, part) in parts.iter().enumerate() {
        at.push(part);
        check(&at, file && n + 1 == parts.len())?;
    }
    Ok(at)
}

/// Why the kill table against the candidate goldens of `r` (slice `id`'s receipt for its lane head `lane`) does not
/// hold, each in words; empty when it does. The proof step that kept the candidates ran it in the same job, from
/// them (`caster-engine`'s proof, SP19.d); only the table that step recorded and the ledger counts
/// (`caster_io::receipts::KillTables`) judged these bytes, so a table of another step decides nothing here. A failing
/// row names its item, what it ran against and why.
fn candidate_table(repo: &Repo, id: &str, lane: &str, r: &Receipt) -> Result<Vec<String>, CasterError> {
    let tables = repo.kill_tables()?;
    let mine: Vec<&caster_contracts::proof::KillTable> = tables
        .of(id)
        .iter()
        .filter(|t| t.step == r.step && t.lane_head == lane)
        .collect();
    let Some(t) = mine.iter().find(|t| !t.passed()).or(mine.last()) else {
        return Ok(vec![format!(
            "the proof step {} that kept them recorded no kill table against them",
            r.step
        )]);
    };
    Ok(t.rows
        .iter()
        .filter(|row| !row.ok)
        .map(|row| {
            let who = if row.item.is_empty() {
                "the table"
            } else {
                row.item.as_str()
            };
            format!(
                "{who} against {} (must {}): {}",
                row.against,
                row.expect.as_str(),
                row.note
            )
        })
        .collect())
}

/// The paths of `named` (what the merge commit would carry, by git's names) that are the owner's accept's, not the
/// lane's (SP19.d): under the golden directory of one of `goldens`, spelled exactly, either a file of the candidate
/// whose bytes in the integration worktree have the SHA-256 its manifest gives, or a file the candidate lacks that the
/// worktree no longer holds (the accept makes the directory the candidate's), with no link on the way, and that git
/// stages as it is (no filter changes it); or the path of one of `records`, spelled exactly, a regular file holding
/// exactly its text with no link on the way, staged as it is. Anything else there (another spelling, other bytes: a
/// conflict resolution or `merge.regen` that changed a golden or a record after the stage wrote it) stays the lane's,
/// and the merge judges it so.
pub(crate) fn accepted_paths(
    repo: &Repo,
    goldens: &[Golden],
    records: &[EnvRecord],
    named: &[String],
) -> Result<Vec<String>, CasterError> {
    let mut out = Vec::new();
    for p in named {
        if let Some(rec) = records.iter().find(|r| &r.path == p) {
            let full = p.split('/').fold(repo.dir.clone(), |at, part| at.join(part));
            let holds = caster_io::fsx::link_below(&repo.dir, &full).is_none()
                && std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file())
                && std::fs::read(&full).is_ok_and(|b| b == rec.text.as_bytes());
            if holds
                && repo.blob_name(rec.text.as_bytes())?
                    == repo.git_text(&["hash-object", "--", p])?.trim().to_lowercase()
            {
                out.push(p.clone());
            }
            continue;
        }
        let Some((g, rel)) = goldens
            .iter()
            .find_map(|g| p.strip_prefix(&format!("{}/", g.dir)).map(|rel| (g, rel)))
        else {
            continue;
        };
        let full = rel.split('/').fold(repo.dir.join(&g.dir), |at, part| at.join(part));
        if caster_io::fsx::link_below(&repo.dir, &full).is_some() {
            continue;
        }
        let accepted = match g.files.iter().find(|f| f.path == rel) {
            Some(f) => {
                let bytes = std::fs::symlink_metadata(&full)
                    .is_ok_and(|m| m.is_file() && m.len() == f.bytes)
                    .then(|| std::fs::read(&full).ok())
                    .flatten()
                    .filter(|b| caster_io::fsx::sha256_hex(b) == f.sha256.trim());
                match bytes {
                    // What the merge commit carries: git's filters may stage other bytes.
                    Some(b) => repo.blob_name(&b)? == repo.git_text(&["hash-object", "--", p])?.trim().to_lowercase(),
                    None => false,
                }
            }
            None => std::fs::symlink_metadata(&full).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        };
        if accepted {
            out.push(p.clone());
        }
    }
    Ok(out)
}

/// The candidate goldens of slice `id` at its lane head `lane` on the integration head `head`, under `cfg`, whatever
/// the accept says ([`Judged::goldens`]), and the environment records written beside them ([`Judged::records`]), for
/// `merge finish` to tell the paths the stage wrote from the lane's; none, and nothing judged, for a slice whose plan
/// entry rebaselines nothing.
pub(crate) fn candidate_goldens(
    repo: &Repo,
    cfg: &ProjectConfig,
    id: &str,
    head: &str,
    lane: &str,
) -> Result<(Vec<Golden>, Vec<EnvRecord>), CasterError> {
    if entry_of(repo, head, id)?.rebaseline.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let j = judge(repo, cfg, &repo.receipts()?, &repo.accept_events()?, id, head, lane)?;
    Ok((j.goldens, j.records))
}

/// The goldens the owner's accept takes for slice `id` at its lane head `lane` on the integration head `head`, under
/// `cfg` (the config committed there), when its proof passes with the accept ([`judge`]), and the environment records
/// written beside them ([`EnvRecord`]); none for a slice whose plan entry rebaselines nothing, or whose proof does not
/// pass (the merge refuses it, at stage and again at finish).
pub(crate) fn accepted_goldens(
    repo: &Repo,
    cfg: &ProjectConfig,
    id: &str,
    head: &str,
    lane: &str,
) -> Result<(Vec<Golden>, Vec<EnvRecord>), CasterError> {
    if entry_of(repo, head, id)?.rebaseline.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let j = judge(repo, cfg, &repo.receipts()?, &repo.accept_events()?, id, head, lane)?;
    Ok(if j.proven == Proven::Passed {
        (j.goldens, j.records)
    } else {
        (Vec::new(), Vec::new())
    })
}

/// [`judge`] without report mode: the selection at the pair for the plan entry `entry`, the runs of its `rebaseline`
/// items left out of what the receipt must pass, the receipt that stands when one was judged, and the runs the
/// selection gives the rebaselined items (with their first scene), whose evidence is each one's candidate golden.
fn judged(
    repo: &Repo,
    cfg: &ProjectConfig,
    receipts: &Receipts,
    id: &str,
    head: &str,
    lane: &str,
    entry: &Planned,
) -> Result<(Judged, Option<Receipt>, Vec<RebaselineRun>), CasterError> {
    let mut out = Judged {
        proven: Proven::Passed,
        exams: Vec::new(),
        measured_on: String::new(),
        goldens: Vec::new(),
        records: Vec::new(),
    };
    let exams = exams_at(&repo.git, head)?;
    if exams.is_empty() {
        return Ok((out, None, Vec::new()));
    }
    let sel = selection(repo, cfg, &exams, id, head, lane, entry)?;
    if sel.is_empty() {
        return Ok((out, None, Vec::new()));
    }
    let runs: Vec<RebaselineRun> = sel
        .runs
        .iter()
        .filter(|r| r.reasons.contains(&Reason::Rebaseline))
        .map(|r| (r.specialist.clone(), r.item.clone(), r.args.clone()))
        .collect();
    out.exams = sel
        .runs
        .iter()
        .map(|r| exam_file(&r.specialist))
        .chain(
            sel.refused
                .iter()
                .filter_map(|l| l.line.item.trim().split_once('.'))
                .filter(|(s, _)| exams.contains_key(*s))
                .map(|(s, _)| exam_file(s)),
        )
        .collect();
    out.exams.sort();
    out.exams.dedup();
    let receipt = match receipts.standing(&repo.git, id, lane, head)? {
        Standing::Current(r) => r,
        Standing::Older { receipt, moved } => {
            out.measured_on = receipt.integration.trim().to_string();
            let why = match &moved {
                None => vec![format!(
                    "the integration branch no longer holds {}, the head it was measured on",
                    sha8(&receipt.integration)
                )],
                Some(moved) => stale(receipt, &sel, cfg, &exams, moved),
            };
            if !why.is_empty() {
                out.proven = Proven::Stale(why);
                return Ok((out, None, runs));
            }
            receipt
        }
        _ => {
            let n = sel.runs.len() + sel.refused.len();
            out.proven = Proven::Missing(vec![format!(
                "no proof.ran receipt the engine recorded counts for this lane head ({n} selected run{})",
                if n == 1 { "" } else { "s" }
            )]);
            return Ok((out, None, runs));
        }
    };
    // The runs of a rebaselined item count toward nothing here: [`judge`] asks for the owner's accept instead.
    let report = |item: &str| entry.rebaseline.iter().any(|r| r == item.trim());
    let mut counted = sel.clone();
    counted.runs.retain(|r| !report(&r.item));
    let mut measured = receipt.clone();
    measured.items.retain(|i| !report(&i.item));
    // The environment's hole (§6.5): read again here, from the integration head's records and exams, never from the
    // receipt's marks; open only under a fingerprint measured whole that the engine's re-measure measured too on the
    // integration head, so a failed or unsteady fingerprint command never opens it.
    let digest = caster_io::receipts::fingerprint_digest(&receipt.fingerprint);
    let env = if !caster_io::receipts::fingerprint_failed(&receipt.fingerprint)
        && receipts.measured_under(REMEASURE, &digest)
    {
        env_changed(&exams, &env_records(&repo.git, head, &exams)?, &digest)
    } else {
        BTreeSet::new()
    };
    let short = shortfall_env(&counted, &measured, &env);
    if !short.is_empty() {
        out.proven = Proven::Missing(short);
    } else if let Some(b) = blocked(id, receipts.of(id)) {
        let heads: Vec<String> = b.heads.iter().map(|h| sha8(h)).collect();
        out.proven = Proven::Missing(vec![format!(
            "it is blocked: its proof failed at lane heads {} since it last passed, and only a passed receipt lifts \
             the block",
            heads.join(", ")
        )]);
    }
    Ok((out, Some(receipt.clone()), runs))
}

fn sha8(sha: &str) -> String {
    sha.trim().chars().take(8).collect()
}

/// The digest of the fingerprint each specialist of `exams` records for its goldens at `rev` (`env.toml`, §6.5), by
/// specialist: only the records that are a regular file and parse; a specialist with none has no hole.
pub(crate) fn env_records(
    git: &Git,
    rev: &str,
    exams: &BTreeMap<String, Exam>,
) -> Result<BTreeMap<String, String>, CasterError> {
    let mut out = BTreeMap::new();
    for specialist in exams.keys() {
        let path = caster_formats::exam::env_path(specialist);
        if let Some(text) = git.show_file(rev, &path)?
            && let Ok(env) = caster_formats::exam::parse_env(&text)
        {
            out.insert(
                specialist.clone(),
                caster_io::receipts::fingerprint_digest(&env.fingerprint),
            );
        }
    }
    Ok(out)
}

/// The reasons of a proof refusal, the first [`SHOWN`] in full, apart by `; `.
pub(crate) fn reasons(why: &[String]) -> String {
    let mut s = why.iter().take(SHOWN).map(|w| shown(w)).collect::<Vec<_>>().join("; ");
    if why.len() > SHOWN {
        s.push_str(&format!("; and {} more", why.len() - SHOWN));
    }
    s
}

/// The `PROOF_MISSING`, `PROOF_STALE`, `REBASELINE_PENDING` or (for the candidate goldens' kill table) `RATCHET`
/// refusal of slice `id` at its lane head `lane` on the integration head `head`; none when its proof passed. No Allow
/// lifts any: only the engine's proof step records a receipt and a table, and only the owner's accept of the refused
/// commit lifts `REBASELINE_PENDING`.
pub(crate) fn proof_refusal(id: &str, head: &str, lane: &str, j: &Judged) -> Option<CasterError> {
    match &j.proven {
        Proven::Missing(why) => Some(CasterError::new(
            ErrorCode::ProofMissing,
            format!(
                "{id} has no passing proof receipt for its lane head {} on the integration head {} (R-SPEC-03): {}. \
                 Only the engine runs a proof step (caster engine start); a run that fails is fixed in {id}'s lane, \
                 and no allow-protected act lifts this",
                sha8(lane),
                sha8(head),
                reasons(why)
            ),
        )),
        Proven::Stale(why) => Some(CasterError::new(
            ErrorCode::ProofStale,
            format!(
                "{id}'s proof receipt for its lane head {} was measured on the integration head {} and no longer \
                 stands on {} (R-SPEC-03): {}. Only a proof job runs again, which the engine starts (caster engine \
                 start): no lane commit and no new review",
                sha8(lane),
                sha8(&j.measured_on),
                sha8(head),
                reasons(why)
            ),
        )),
        Proven::Pending(items) => {
            let items: Vec<String> = items.iter().map(|i| shown(i)).collect();
            let at = sha8(lane);
            Some(
                CasterError::new(
                    ErrorCode::RebaselinePending,
                    format!(
                        "{id} rebaselines {}: the candidate goldens its proof kept at lane head {at} wait for the \
                         owner's accept of that commit (specialists §6.5). The owner looks at them (caster proof show \
                         {id}) and runs `caster baseline accept {id} {at}` in a terminal, or types `accept {id} {at}`; \
                         a new lane commit, or a proof job that runs again, needs a new accept",
                        items.join(", ")
                    ),
                )
                .with_run(&format!("caster baseline accept {id} {at}")),
            )
        }
        Proven::Table(why) => Some(CasterError::new(
            ErrorCode::Ratchet,
            format!(
                "{id}'s candidate goldens at lane head {} have no passing kill table (R-PROOF-01, lock 5): {}. Every \
                 judge that reads a rebaselined item must pass its candidate golden, and every mutant made from it \
                 must fail, in the proof job that kept it; no allow-protected act or accept lifts this: a new lane \
                 commit runs the proof and its table again",
                sha8(lane),
                reasons(why)
            ),
        )),
        Proven::Passed => None,
    }
}
